//! Zero-mutation, strictly read-only, indexed incremental SQLite watcher for
//! OpenCode (`opencode.db` & channel `opencode-*.db`, supporting both v2
//! `session_v2`/`session_message`/`session_part`/`job` and v1 `session`/`message`/`part`
//! schemas).
//!
//! Spec: `docs/specs/opencode.md` (instantiated from `docs/specs/AGENT_ADAPTER_SPEC.md`).
//!
//! Key guarantees:
//! - Opens via shared `sqlite_watch::open_sqlite_read_only` (`mode=ro&immutable=1`
//!   when no active `-wal`/`-shm` is present, 0-byte `-shm` SIGBUS guard, symlink
//!   rejection, 150ms busy timeout, 0 idle FDs, zero `-wal`/`-shm` creation when idle).
//! - Handles OpenCode's **in-place `UPDATE` mutations** (`streaming`/`pending`/`running`
//!   -> `completed`/`error` on the same `rowid`) without full-table scans or livelock:
//!   tuple keyset multi-pass drain per session + O(log N) PK lookups for tracked
//!   in-flight parts + restart-safe `job` and `subagent` correlation.
//! - First-run seeding visits newest sessions first (`ORDER BY time_updated DESC`,
//!   re-ordered chronologically before ingest) so older sessions never starve active work;
//!   bursts >256 advance via tuple keyset `(time_updated, message_id, ordinal)` /
//!   `(time_updated, id)` and persist the drained floor so zero events are lost even
//!   within the same millisecond.

use crate::{
    event::{
        BlobKind, EventKind, HostStatus, NewEvent, RawBlob, SourceKind, now_ms, sanitize_summary,
    },
    ingest::sessions::sqlite_watch::{
        StampGate, is_sqlite_busy, map_sqlite_io_err, open_sqlite_read_only,
        spawn_sqlite_wal_watcher,
    },
    platform,
    scope::ProjectScope,
    store::{SessionCheckpoint, Store},
};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    io::{self, Read},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, SystemTime},
};
use tokio::sync::watch;

const MAX_WATCHED_DBS: usize = 2;
const INITIAL_LOOKBACK_MS: i64 = 24 * 3600 * 1000;
const ACTIVE_SESSION_WINDOW_MS: i64 = 3600 * 1000;
const OVERLAP_MS: i64 = 1_000;
const MAX_ACTIVE_SESSIONS_PER_TICK: i64 = 24;
const ALWAYS_CHECK_RECENT_SESSIONS: i64 = 6;
const INITIAL_MAX_SESSIONS: i64 = 8;
const INITIAL_MAX_PARTS: usize = 64;
const BATCH_PART_LIMIT: i64 = 256;
const MAX_PASSES_PER_SESSION: usize = 4;
const MAX_INFLIGHT_PARTS: usize = 64;
const MAX_SEEN_PARTS: usize = 2048;
const MAX_CHILD_PARENT_MAP: usize = 256;
const MAX_MESSAGE_MODEL_CACHE: usize = 512;
const MAX_JSON_BYTES: usize = 4 * 1024 * 1024;
const MAX_CONFIG_BYTES: usize = 1024 * 1024;
const RECENT_DB_WINDOW: Duration = Duration::from_secs(24 * 3600);

/// Explicit single SQLite database override (`OPENCODE_DB_PATH`).
fn explicit_opencode_db_path() -> Option<PathBuf> {
    std::env::var_os("OPENCODE_DB_PATH")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// Platform default OpenCode data directory (respecting `OPENCODE_DATA` and XDG/LOCALAPPDATA).
///
/// Note: Even on macOS, OpenCode Desktop spawns the OpenCode backend and writes
/// `opencode.db` under `~/.local/share/opencode/`.
fn default_opencode_data_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("OPENCODE_DATA").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(dir));
    }
    #[cfg(unix)]
    {
        if let Some(xdg) = std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
            return Some(PathBuf::from(xdg).join("opencode"));
        }
        platform::home_dir()
            .ok()
            .map(|h| h.join(".local/share/opencode"))
    }
    #[cfg(windows)]
    {
        if let Some(local) = std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()) {
            let p = PathBuf::from(local).join("opencode");
            if p.exists() {
                return Some(p);
            }
            if let Ok(h) = platform::home_dir() {
                let xdg_fallback = h.join(".local\\share\\opencode");
                if xdg_fallback.exists() {
                    return Some(xdg_fallback);
                }
            }
            return Some(p);
        }
        platform::home_dir()
            .ok()
            .map(|h| h.join(".local\\share\\opencode"))
    }
}

fn is_regular_non_symlink(path: &Path) -> bool {
    std::fs::symlink_metadata(path)
        .map(|m| !m.file_type().is_symlink() && m.is_file())
        .unwrap_or(false)
}

/// Discover active OpenCode SQLite databases (`opencode.db` and channel `opencode-*.db`).
pub fn discover_opencode_db_paths() -> Vec<PathBuf> {
    if let Some(explicit) = explicit_opencode_db_path() {
        return if is_regular_non_symlink(&explicit) {
            vec![explicit]
        } else {
            Vec::new()
        };
    }
    let Some(dir) = default_opencode_data_dir() else {
        return Vec::new();
    };
    discover_opencode_db_paths_in(&dir)
}

/// Discover up to `MAX_WATCHED_DBS` regular non-symlink OpenCode SQLite DB files in `data_dir`.
fn discover_opencode_db_paths_in(data_dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(data_dir) else {
        return Vec::new();
    };
    let now = SystemTime::now();
    let mut primary: Option<(SystemTime, PathBuf)> = None;
    let mut others: Vec<(SystemTime, PathBuf)> = Vec::new();

    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() || !ft.is_file() {
            continue;
        }
        let name = entry.file_name();
        let name_s = name.to_string_lossy();
        if !is_opencode_db_filename(&name_s) {
            continue;
        }
        let mtime = entry
            .metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .unwrap_or(SystemTime::UNIX_EPOCH);
        let path = entry.path();
        if name_s == "opencode.db" {
            primary = Some((mtime, path));
        } else {
            others.push((mtime, path));
        }
    }

    others.sort_by(|a, b| b.0.cmp(&a.0));
    let mut selected = Vec::with_capacity(MAX_WATCHED_DBS);
    if let Some((mtime, path)) = primary {
        let primary_recent = now.duration_since(mtime).unwrap_or_default() <= RECENT_DB_WINDOW;
        if primary_recent || others.is_empty() {
            selected.push(path);
        } else {
            others.push((mtime, path));
            others.sort_by(|a, b| b.0.cmp(&a.0));
        }
    }
    for (_, path) in others {
        if selected.len() >= MAX_WATCHED_DBS {
            break;
        }
        selected.push(path);
    }
    selected
}

fn is_opencode_db_filename(name: &str) -> bool {
    name == "opencode.db" || (name.starts_with("opencode-") && name.ends_with(".db"))
}

/// Default OpenCode config paths (`opencode.json` / `opencode.jsonc`) for read-only
/// MCP discovery in `tt doctor`.
pub fn default_opencode_config_paths() -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut push_unique = |p: PathBuf| {
        if !out.contains(&p) {
            out.push(p);
        }
    };
    if let Some(cfg) = std::env::var_os("OPENCODE_CONFIG").filter(|v| !v.is_empty()) {
        push_unique(PathBuf::from(cfg));
    }
    if let Some(dir) = std::env::var_os("OPENCODE_CONFIG_DIR").filter(|v| !v.is_empty()) {
        let d = PathBuf::from(dir);
        push_unique(d.join("opencode.json"));
        push_unique(d.join("opencode.jsonc"));
    }
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
        let d = PathBuf::from(xdg).join("opencode");
        push_unique(d.join("opencode.json"));
        push_unique(d.join("opencode.jsonc"));
    } else if let Ok(h) = platform::home_dir() {
        let d = h.join(".config/opencode");
        push_unique(d.join("opencode.json"));
        push_unique(d.join("opencode.jsonc"));
    }
    out
}

/// Read-only, symlink-safe, size-bounded inspection of OpenCode's `"mcp"` object
/// in `opencode.json` or `opencode.jsonc`, returning `(total, wrapped)`.
pub fn inspect_opencode_mcp_config(path: &Path) -> Option<(usize, usize)> {
    inspect_opencode_mcp_config_detailed(path).map(|(total, wrapped, _, _)| (total, wrapped))
}

/// Detailed read-only inspection of OpenCode's `"mcp"` object returning
/// `(total, wrapped, stdio, http)` so `tt doctor` accurately distinguishes local
/// stdio servers from remote HTTP/URL servers.
pub fn inspect_opencode_mcp_config_detailed(path: &Path) -> Option<(usize, usize, usize, usize)> {
    if !is_regular_non_symlink(path) {
        return None;
    }
    let file = platform::open_regular(path).ok()?;
    let mut bytes = Vec::new();
    file.take((MAX_CONFIG_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > MAX_CONFIG_BYTES {
        return None;
    }
    let raw = String::from_utf8(bytes).ok()?;
    let stripped = strip_jsonc(&raw);
    let doc: Value = serde_json::from_str(&stripped).ok()?;
    let map = doc.get("mcp").and_then(Value::as_object)?;
    let mut total = 0usize;
    let mut wrapped = 0usize;
    let mut stdio = 0usize;
    let mut http = 0usize;
    for entry in map.values() {
        if !entry.is_object() {
            continue;
        }
        let has_command = entry.get("command").is_some_and(|v| !v.is_null());
        let is_remote = entry
            .get("type")
            .and_then(Value::as_str)
            .is_some_and(|t| t.eq_ignore_ascii_case("remote"))
            || entry.get("url").and_then(Value::as_str).is_some()
            || entry.get("serverUrl").and_then(Value::as_str).is_some()
            || entry.get("httpUrl").and_then(Value::as_str).is_some();
        total += 1;
        if !has_command && is_remote {
            http += 1;
            continue;
        }
        stdio += 1;
        let cmd_wrapped = entry
            .get("command")
            .and_then(Value::as_array)
            .is_some_and(|arr| {
                arr.get(1)
                    .and_then(Value::as_str)
                    .is_some_and(|s| s == "mcp-proxy")
            });
        let args_wrapped = entry
            .get("args")
            .and_then(Value::as_array)
            .and_then(|a| a.first())
            .and_then(Value::as_str)
            == Some("mcp-proxy");
        if cmd_wrapped || args_wrapped {
            wrapped += 1;
        }
    }
    Some((total, wrapped, stdio, http))
}

/// Strip `//` line comments, `/* ... */` block comments, and trailing commas outside
/// JSON string literals so `opencode.jsonc` parses cleanly with zero extra crates.
fn strip_jsonc(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut no_comments = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    let mut in_str = false;
    let mut escaped = false;

    while i < bytes.len() {
        let b = bytes[i];
        if in_str {
            no_comments.push(b);
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        if b == b'"' {
            in_str = true;
            no_comments.push(b);
            i += 1;
            continue;
        }
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                if bytes[i] == b'\n' {
                    no_comments.push(b'\n');
                }
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            continue;
        }
        no_comments.push(b);
        i += 1;
    }

    let mut out = Vec::with_capacity(no_comments.len());
    let mut j = 0usize;
    in_str = false;
    escaped = false;
    while j < no_comments.len() {
        let b = no_comments[j];
        if in_str {
            out.push(b);
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_str = false;
            }
            j += 1;
            continue;
        }
        if b == b'"' {
            in_str = true;
            out.push(b);
            j += 1;
            continue;
        }
        if b == b',' {
            let mut k = j + 1;
            while k < no_comments.len() && matches!(no_comments[k], b' ' | b'\t' | b'\r' | b'\n') {
                k += 1;
            }
            if k < no_comments.len() && matches!(no_comments[k], b'}' | b']') {
                j += 1;
                continue;
            }
        }
        out.push(b);
        j += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Strictly read-only session count for `tt doctor` (0 idle FDs, never creates `-wal`/`-shm`).
pub fn count_opencode_sessions(db_path: &Path) -> usize {
    let Ok(conn) = open_sqlite_read_only(db_path, 100) else {
        return 0;
    };
    let Ok(schema) = detect_schema(&conn) else {
        return 0;
    };
    let sql = match schema {
        Some(SchemaInfo {
            version: SchemaVersion::V2,
            ..
        }) => "SELECT COUNT(*) FROM session_v2",
        Some(SchemaInfo {
            version: SchemaVersion::V1,
            ..
        }) => "SELECT COUNT(*) FROM session",
        None => return 0,
    };
    conn.query_row(sql, [], |r| r.get::<_, i64>(0))
        .ok()
        .map(|n| n.max(0) as usize)
        .unwrap_or(0)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SchemaVersion {
    V2,
    V1,
}

#[derive(Clone, Copy, Debug)]
struct SchemaInfo {
    version: SchemaVersion,
    has_project: bool,
    has_session_message: bool,
    has_job: bool,
    has_v1_message: bool,
}

fn detect_schema(conn: &Connection) -> rusqlite::Result<Option<SchemaInfo>> {
    let mut stmt = conn.prepare(
        "SELECT name FROM sqlite_master
         WHERE type = 'table'
           AND name IN ('session_v2', 'session_part', 'session_message', 'job', 'session', 'part', 'message', 'project')",
    )?;
    let mut tables = HashSet::new();
    let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
    for row in rows {
        tables.insert(row?);
    }
    let has_project = tables.contains("project");
    if tables.contains("session_v2") && tables.contains("session_part") {
        Ok(Some(SchemaInfo {
            version: SchemaVersion::V2,
            has_project,
            has_session_message: tables.contains("session_message"),
            has_job: tables.contains("job"),
            has_v1_message: false,
        }))
    } else if tables.contains("session") && tables.contains("part") {
        Ok(Some(SchemaInfo {
            version: SchemaVersion::V1,
            has_project,
            has_session_message: false,
            has_job: false,
            has_v1_message: tables.contains("message"),
        }))
    } else {
        Ok(None)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum InFlightPartKey {
    V2 {
        session_id: String,
        message_id: String,
        ordinal: i64,
    },
    V1 {
        session_id: String,
        part_id: String,
    },
}

impl InFlightPartKey {
    fn session_id(&self) -> &str {
        match self {
            Self::V2 { session_id, .. } | Self::V1 { session_id, .. } => session_id,
        }
    }
}

#[derive(Clone, Debug)]
enum PartKeyset {
    V2 {
        time_updated: i64,
        message_id: String,
        ordinal: i64,
    },
    V1 {
        time_updated: i64,
        id: String,
    },
}

impl PartKeyset {
    fn time_updated(&self) -> i64 {
        match self {
            Self::V2 { time_updated, .. } | Self::V1 { time_updated, .. } => *time_updated,
        }
    }
}

#[derive(Default)]
struct DbRuntimeState {
    needs_continuation: bool,
    /// Exact primary keys of currently `Running` tool parts so completions are
    /// caught via O(log N) PK lookups without rewinding `part_since` by 1 hour.
    in_flight_parts: HashMap<InFlightPartKey, i64>,
    /// Per-session tuple keyset cursors for bursts that span multiple ticks (>1,024 parts).
    pending_cursors: HashMap<String, PartKeyset>,
    seen_parts: HashMap<String, (i64, String)>,
    child_to_parent_call: HashMap<String, String>,
    bg_shell_to_call: HashMap<String, String>,
    message_models: HashMap<String, Option<String>>,
}

/// Target mode for the OpenCode watcher: either a single explicit DB file
/// (`OPENCODE_DB_PATH`) or a data directory (`~/.local/share/opencode`).
#[derive(Clone, Debug)]
pub enum OpenCodeWatchTarget {
    ExplicitDb(PathBuf),
    DataDir(PathBuf),
}

impl OpenCodeWatchTarget {
    pub fn resolve_default() -> Option<Self> {
        if let Some(db) = explicit_opencode_db_path() {
            return Some(Self::ExplicitDb(db));
        }
        default_opencode_data_dir().map(Self::DataDir)
    }

    pub fn display_root(&self) -> PathBuf {
        match self {
            Self::ExplicitDb(p) => p.clone(),
            Self::DataDir(d) => d.join("opencode.db"),
        }
    }

    fn watch_parent_dir(&self) -> Option<PathBuf> {
        match self {
            Self::ExplicitDb(p) => p.parent().map(Path::to_path_buf),
            Self::DataDir(d) => Some(d.clone()),
        }
    }

    fn resolve_dbs(&self) -> Vec<PathBuf> {
        match self {
            Self::ExplicitDb(p) => {
                if is_regular_non_symlink(p) {
                    vec![p.clone()]
                } else {
                    Vec::new()
                }
            }
            Self::DataDir(d) => discover_opencode_db_paths_in(d),
        }
    }
}

/// Spawn a strictly read-only, indexed incremental watcher over OpenCode's
/// SQLite database(s) watching `data_dir` + up to 2 `.db` files and their `-wal`
/// sidecars (`0` FDs dormant, <= 8 FDs active on macOS / <= 6 on Linux, `0` idle SQLite handles).
pub fn spawn_opencode_db_watcher(
    target: OpenCodeWatchTarget,
    store: Arc<Store>,
    shutdown: watch::Receiver<bool>,
) -> io::Result<tokio::task::JoinHandle<()>> {
    let mut states: HashMap<PathBuf, (StampGate, DbRuntimeState)> = HashMap::new();
    spawn_sqlite_wal_watcher(
        "opencode db",
        move || {
            let parents = target.watch_parent_dir().into_iter().collect();
            (parents, target.resolve_dbs())
        },
        move |dbs| {
            let active_set: HashSet<&PathBuf> = dbs.iter().collect();
            states.retain(|p, _| active_set.contains(p));
            let mut needs_retry = false;
            for db_path in dbs {
                let (gate, state) = states.entry(db_path.clone()).or_default();
                let force = state.needs_continuation;
                let retry = gate.drain_if_changed(db_path, force, || {
                    let res = drain_opencode_db_once(db_path, state, &store);
                    if let Ok((_, caught_up)) = &res {
                        state.needs_continuation = !caught_up;
                    }
                    res
                });
                if retry {
                    needs_retry = true;
                }
            }
            needs_retry
        },
        shutdown,
    )
}

fn checkpoint_key_path(db_path: &Path) -> PathBuf {
    let canon = db_path
        .canonicalize()
        .unwrap_or_else(|_| db_path.to_path_buf());
    PathBuf::from(format!("opencode-db://{}", canon.display()))
}

#[derive(Clone, Debug)]
struct SessionRow {
    id: String,
    parent_id: Option<String>,
    directory: String,
    title: Option<String>,
    agent: Option<String>,
    model_json: Option<String>,
    time_updated: i64,
    project_worktree: Option<String>,
}

/// Strictly read-only, two-stage indexed drain of new or updated tool parts from OpenCode.
/// Returns `(ingested_count, caught_up)` and drops the SQLite connection immediately (0 idle FDs).
fn drain_opencode_db_once(
    db_path: &Path,
    state: &mut DbRuntimeState,
    store: &Store,
) -> io::Result<(usize, bool)> {
    let meta = std::fs::symlink_metadata(db_path)?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Ok((0, true));
    }
    let identity = platform::file_identity(&meta);

    let conn = open_sqlite_read_only(db_path, 150)?;

    let schema = match detect_schema(&conn) {
        Ok(Some(s)) => s,
        Ok(None) => return Ok((0, true)),
        Err(e) if is_sqlite_busy(&e) => {
            return Err(map_sqlite_io_err("opencode schema probe", e));
        }
        Err(_) => return Ok((0, true)),
    };

    let max_session_sql = match schema.version {
        SchemaVersion::V2 => "SELECT COALESCE(MAX(time_updated), 0) FROM session_v2",
        SchemaVersion::V1 => "SELECT COALESCE(MAX(time_updated), 0) FROM session",
    };
    let max_session_ts: i64 = match conn.query_row(max_session_sql, [], |r| r.get::<_, i64>(0)) {
        Ok(n) => n,
        Err(e) if is_sqlite_busy(&e) => {
            return Err(map_sqlite_io_err("opencode max session", e));
        }
        Err(_) => return Ok((0, true)),
    };
    if max_session_ts <= 0 {
        return Ok((0, true));
    }

    // Probe max timestamp across top recent sessions' parts + `job` table (all indexed!)
    // so checkpoint validation never falsely resets when a secondary session or background
    // job outpaces `MAX(session_v2.time_updated)`.
    let max_db_ts = probe_max_db_ts(&conn, schema, max_session_ts);

    let cp_key = checkpoint_key_path(db_path);
    let loaded = store.load_checkpoint(&cp_key).ok().flatten().filter(|cp| {
        (cp.dev, cp.ino) == identity
            && cp.offset <= (max_db_ts as u64).saturating_add(INITIAL_LOOKBACK_MS as u64)
    });

    let is_first_run = loaded.is_none();
    let cursor_ms: i64 = match loaded {
        Some(cp) => cp.offset as i64,
        None => max_db_ts.saturating_sub(INITIAL_LOOKBACK_MS),
    };
    let query_since = if is_first_run {
        cursor_ms
    } else {
        cursor_ms.saturating_sub(OVERLAP_MS)
    };
    let session_limit = if is_first_run {
        INITIAL_MAX_SESSIONS
    } else {
        MAX_ACTIVE_SESSIONS_PER_TICK
    };

    // Stage 1: query recently updated sessions + top recent active sessions within 1h
    // + sessions holding tracked in-flight parts, pending burst continuations, or
    // recently settled background shell jobs.
    let mut sessions = query_active_sessions(&conn, schema, query_since, session_limit)?;
    let mut seen_ids: HashSet<String> = sessions.iter().map(|s| s.id.clone()).collect();
    if !is_first_run {
        let recent_floor = max_db_ts.saturating_sub(ACTIVE_SESSION_WINDOW_MS);
        if let Ok(recent) =
            query_active_sessions(&conn, schema, recent_floor, ALWAYS_CHECK_RECENT_SESSIONS)
        {
            for s in recent {
                if seen_ids.insert(s.id.clone()) {
                    sessions.push(s);
                }
            }
        }
        let mut extra_sids: HashSet<String> = state
            .in_flight_parts
            .keys()
            .map(|k| k.session_id().to_string())
            .chain(state.pending_cursors.keys().cloned())
            .collect();
        if schema.has_job
            && let Ok(job_sids) = query_v2_completed_job_sessions(&conn, query_since)
        {
            extra_sids.extend(job_sids);
        }
        for sid in extra_sids {
            if !seen_ids.contains(&sid)
                && let Ok(Some(s)) = query_session_by_id(&conn, schema, &sid)
                && seen_ids.insert(s.id.clone())
            {
                sessions.push(s);
            }
        }
    }

    if is_first_run {
        // First run: newest sessions first so an older busy session NEVER starves the
        // user's active session out of the `INITIAL_MAX_PARTS` budget.
        sessions.sort_by(|a, b| b.time_updated.cmp(&a.time_updated));
    } else {
        // Incremental run: parents before children so parent `subagent`/`task` calls
        // populate `child_to_parent_call` before child session parts are processed.
        sessions.sort_by(|a, b| {
            a.parent_id
                .is_some()
                .cmp(&b.parent_id.is_some())
                .then_with(|| a.time_updated.cmp(&b.time_updated))
        });
    }

    let db_channel = db_channel_label(db_path);
    let mut batch: Vec<NewEvent> = Vec::new();
    let mut first_run_session_batches: Vec<Vec<NewEvent>> = Vec::new();
    let mut first_run_collected: usize = 0;
    let mut probed_parent_miss: HashSet<String> = HashSet::new();
    let mut observed_part_max_ts = cursor_ms;
    let mut caught_up = true;
    let mut incomplete_floor_ts: Option<i64> = None;

    // 1) Direct O(log N) PK check of tracked in-flight tool parts (never rewinds `part_since`!).
    if !is_first_run && !state.in_flight_parts.is_empty() {
        let sessions_by_id: HashMap<&str, &SessionRow> =
            sessions.iter().map(|s| (s.id.as_str(), s)).collect();
        let keys: Vec<InFlightPartKey> = state.in_flight_parts.keys().cloned().collect();
        for key in keys {
            let Some(session) = sessions_by_id.get(key.session_id()).copied() else {
                state.in_flight_parts.remove(&key);
                continue;
            };
            let settled = poll_single_inflight_part(
                &conn,
                schema,
                session,
                &key,
                db_channel.as_deref(),
                state,
                &mut probed_parent_miss,
                &mut batch,
                &mut observed_part_max_ts,
            )?;
            if settled {
                state.in_flight_parts.remove(&key);
            }
        }
    }

    // 2) Stage 2: unified indexed per-session drain on `session_part` (V2) or `part` (V1).
    for session in &sessions {
        if is_first_run && first_run_collected >= INITIAL_MAX_PARTS {
            break;
        }
        let max_passes = if is_first_run {
            1
        } else {
            MAX_PASSES_PER_SESSION
        };
        let mut sess_batch: Vec<NewEvent> = Vec::new();
        let target_batch = if is_first_run {
            &mut sess_batch
        } else {
            &mut batch
        };

        // Keep any pending burst cursor intact until the session finishes so a
        // transient `SQLITE_BUSY` mid-continuation never discards progress.
        let mut pass_cursor = if is_first_run {
            None
        } else {
            state.pending_cursors.get(&session.id).cloned()
        };
        for pass in 0..max_passes {
            let limit = if is_first_run {
                (INITIAL_MAX_PARTS.saturating_sub(first_run_collected) as i64)
                    .clamp(1, BATCH_PART_LIMIT)
            } else {
                BATCH_PART_LIMIT
            };
            let (mut rows, hit_limit) = query_tool_parts(
                &conn,
                schema,
                &session.id,
                query_since,
                pass_cursor.as_ref(),
                limit,
                is_first_run,
            )?;
            if is_first_run {
                rows.reverse();
            }
            let last_keyset = rows.last().map(|r| r.keyset.clone());
            for row in rows {
                if row.time_updated > observed_part_max_ts {
                    observed_part_max_ts = row.time_updated;
                }
                let before = target_batch.len();
                ingest_tool_part_row(
                    &conn,
                    schema,
                    session,
                    &row,
                    db_channel.as_deref(),
                    state,
                    &mut probed_parent_miss,
                    target_batch,
                )?;
                if is_first_run && target_batch.len() > before {
                    first_run_collected += target_batch.len() - before;
                }
            }
            if !hit_limit || is_first_run {
                state.pending_cursors.remove(&session.id);
                break;
            }
            let Some(next_keyset) = last_keyset else {
                state.pending_cursors.remove(&session.id);
                break;
            };
            if pass + 1 < max_passes {
                pass_cursor = Some(next_keyset);
            } else {
                let floor = next_keyset.time_updated();
                state
                    .pending_cursors
                    .insert(session.id.clone(), next_keyset);
                caught_up = false;
                incomplete_floor_ts =
                    Some(incomplete_floor_ts.map_or(floor, |prev| prev.min(floor)));
                break;
            }
        }

        if schema.version == SchemaVersion::V2 {
            // Always correlate completed V2 background shell `job` rows (restart-safe!).
            // On first run, query newest-first and only settle jobs matching parts already
            // included in the first-run window (preventing orphan overflow past `INITIAL_MAX_PARTS`).
            if schema.has_job {
                let mut jobs = query_v2_shell_jobs(&conn, &session.id, query_since, is_first_run)?;
                if is_first_run {
                    jobs.reverse();
                }
                for jrow in jobs {
                    if jrow.time_updated > observed_part_max_ts {
                        observed_part_max_ts = jrow.time_updated;
                    }
                    let call_id = match state.bg_shell_to_call.get(&jrow.id).cloned() {
                        Some(cid) => Some(cid),
                        None => lookup_v2_bg_shell_call_id(&conn, &session.id, &jrow.id)?,
                    };
                    let Some(call_id) = call_id else {
                        continue;
                    };
                    let job_key = format!("v2-job:{}:{}", jrow.id, jrow.status);
                    if !should_emit_part(state, &job_key, jrow.time_updated, &jrow.status) {
                        continue;
                    }
                    let in_batch = target_batch.iter().any(|e| {
                        e.session_id.as_deref() == Some(session.id.as_str())
                            && e.call_id.as_deref() == Some(call_id.as_str())
                    });
                    let preserve_existing =
                        in_batch || store.find_by_call_id(&call_id).ok().flatten().is_some();
                    if is_first_run && !preserve_existing {
                        continue;
                    }
                    if let Some(ev) = parse_v2_shell_job(
                        session,
                        &call_id,
                        &jrow,
                        db_channel.as_deref(),
                        preserve_existing,
                    ) {
                        if ev.host_status != Some(HostStatus::Running) {
                            state.bg_shell_to_call.remove(&jrow.id);
                        }
                        record_seen_part(state, job_key, jrow.time_updated, &jrow.status);
                        target_batch.push(ev);
                    }
                }
            }

            // Capture V2 inline user shell commands (`session_message.type = 'shell'`).
            if schema.has_session_message
                && (!is_first_run || first_run_collected < INITIAL_MAX_PARTS)
            {
                let shell_limit = if is_first_run {
                    (INITIAL_MAX_PARTS.saturating_sub(first_run_collected) as i64).clamp(1, 64)
                } else {
                    64
                };
                let mut shell_rows = query_v2_shell_messages(
                    &conn,
                    &session.id,
                    query_since,
                    is_first_run,
                    shell_limit,
                )?;
                if is_first_run {
                    shell_rows.reverse();
                }
                for srow in shell_rows {
                    if srow.time_updated > observed_part_max_ts {
                        observed_part_max_ts = srow.time_updated;
                    }
                    if srow.data.len() > MAX_JSON_BYTES {
                        continue;
                    }
                    let Ok(doc) = serde_json::from_str::<Value>(&srow.data) else {
                        continue;
                    };
                    let status_str = doc
                        .get("status")
                        .and_then(Value::as_str)
                        .unwrap_or("completed");
                    let msg_key = format!("v2-shell:{}", srow.id);
                    if !should_emit_part(state, &msg_key, srow.time_updated, status_str) {
                        continue;
                    }
                    if let Some(ev) = parse_v2_shell_message(
                        session,
                        &srow.id,
                        srow.time_created,
                        &doc,
                        db_channel.as_deref(),
                    ) {
                        record_seen_part(state, msg_key, srow.time_updated, status_str);
                        target_batch.push(ev);
                        if is_first_run {
                            first_run_collected += 1;
                        }
                    }
                }
            }
        }

        if is_first_run && !sess_batch.is_empty() {
            first_run_session_batches.push(sess_batch);
        }
    }

    if is_first_run {
        // Re-order sessions oldest-to-newest while preserving each session's internal
        // part-before-job chronological order.
        for mut sb in first_run_session_batches.into_iter().rev() {
            batch.append(&mut sb);
        }
    }

    // Explicitly close OpenCode's DB handle immediately (0 idle FDs!).
    drop(conn);

    // Advance persisted checkpoint strictly to the drained floor when a burst
    // remains incomplete (`caught_up == false`) so zero events are ever skipped,
    // and never rewind below a loaded checkpoint.
    let next_cursor_ms = if let Some(floor) = incomplete_floor_ts {
        floor.max(cursor_ms)
    } else {
        let max_seen_session_ts = sessions
            .iter()
            .map(|s| s.time_updated)
            .max()
            .unwrap_or(cursor_ms);
        if is_first_run {
            max_db_ts.max(observed_part_max_ts)
        } else {
            observed_part_max_ts.max(max_seen_session_ts).max(cursor_ms)
        }
    };

    // Prune stale in-flight parts older than 24h.
    let stale_cutoff = next_cursor_ms.saturating_sub(INITIAL_LOOKBACK_MS);
    state.in_flight_parts.retain(|_, ts| *ts >= stale_cutoff);

    let ingested = batch.len();
    if !batch.is_empty() {
        let _ = store.ingest_batch(batch);
    }

    let _ = store.save_checkpoint(
        &cp_key,
        &SessionCheckpoint {
            dev: identity.0,
            ino: identity.1,
            offset: next_cursor_ms.max(0) as u64,
            session_id: None,
            cwd: None,
        },
    );

    Ok((ingested, caught_up))
}

#[allow(clippy::too_many_arguments)]
fn poll_single_inflight_part(
    conn: &Connection,
    schema: SchemaInfo,
    session: &SessionRow,
    key: &InFlightPartKey,
    db_channel: Option<&str>,
    state: &mut DbRuntimeState,
    probed_parent_miss: &mut HashSet<String>,
    batch: &mut Vec<NewEvent>,
    observed_part_max_ts: &mut i64,
) -> io::Result<bool> {
    let row = match key {
        InFlightPartKey::V2 {
            message_id,
            ordinal,
            ..
        } if schema.version == SchemaVersion::V2 => conn
            .query_row(
                "SELECT message_id, ordinal, call_id, time_created, time_updated, data
                 FROM session_part
                 WHERE message_id = ?1 AND ordinal = ?2",
                params![message_id, ordinal],
                |r| map_v2_part_row(&session.id, r),
            )
            .optional()
            .map_err(|e| map_sqlite_io_err("opencode inflight v2", e))?,
        InFlightPartKey::V1 { part_id, .. } if schema.version == SchemaVersion::V1 => conn
            .query_row(
                "SELECT id, message_id, time_created, time_updated, data
                 FROM part
                 WHERE id = ?1",
                params![part_id],
                |r| map_v1_part_row(&session.id, r),
            )
            .optional()
            .map_err(|e| map_sqlite_io_err("opencode inflight v1", e))?,
        _ => return Ok(true),
    };
    let Some(row) = row else {
        return Ok(true);
    };
    if row.time_updated > *observed_part_max_ts {
        *observed_part_max_ts = row.time_updated;
    }
    let still_running = ingest_tool_part_row(
        conn,
        schema,
        session,
        &row,
        db_channel,
        state,
        probed_parent_miss,
        batch,
    )?;
    Ok(!still_running)
}

#[allow(clippy::too_many_arguments)]
fn ingest_tool_part_row(
    conn: &Connection,
    schema: SchemaInfo,
    session: &SessionRow,
    row: &ToolPartRow,
    db_channel: Option<&str>,
    state: &mut DbRuntimeState,
    probed_parent_miss: &mut HashSet<String>,
    batch: &mut Vec<NewEvent>,
) -> io::Result<bool> {
    if row.data.len() > MAX_JSON_BYTES {
        return Ok(false);
    }
    let Ok(doc) = serde_json::from_str::<Value>(&row.data) else {
        return Ok(false);
    };
    let status_str = doc
        .get("state")
        .and_then(|s| s.get("status"))
        .and_then(Value::as_str)
        .unwrap_or("");
    if !should_emit_part(state, &row.part_key, row.time_updated, status_str) {
        return Ok(matches!(status_str, "streaming" | "pending" | "running"));
    }
    let model = resolve_session_or_message_model(
        conn,
        schema,
        session,
        &row.message_id,
        &mut state.message_models,
    )?;
    let parent_call_id = resolve_parent_call_id(conn, schema, session, state, probed_parent_miss)?;
    let mut still_running = false;
    if let Some(ev) = parse_opencode_tool_part(
        session,
        &row.fallback_part_id,
        row.call_id.as_deref(),
        &row.message_id,
        row.time_created,
        &doc,
        model.as_deref(),
        parent_call_id,
        db_channel,
        schema.has_job,
        &mut state.child_to_parent_call,
        &mut state.bg_shell_to_call,
    ) {
        // Track only genuinely mutating tool parts (NOT backgrounded shells whose
        // `session_part` is already `completed` and whose completion arrives in `job`).
        still_running = matches!(status_str, "streaming" | "pending" | "running");
        if still_running {
            track_inflight_part(
                &mut state.in_flight_parts,
                row.inflight_key.clone(),
                row.time_updated,
            );
        } else {
            state.in_flight_parts.remove(&row.inflight_key);
        }
        record_seen_part(state, row.part_key.clone(), row.time_updated, status_str);
        batch.push(ev);
    }
    Ok(still_running)
}

fn track_inflight_part(
    map: &mut HashMap<InFlightPartKey, i64>,
    key: InFlightPartKey,
    time_updated: i64,
) {
    if map.len() >= MAX_INFLIGHT_PARTS
        && !map.contains_key(&key)
        && let Some(oldest) = map.iter().min_by_key(|(_, ts)| *ts).map(|(k, _)| k.clone())
    {
        map.remove(&oldest);
    }
    map.insert(key, time_updated);
}

fn db_channel_label(db_path: &Path) -> Option<String> {
    let name = db_path.file_name()?.to_str()?;
    if name == "opencode.db" {
        Some("default".to_string())
    } else {
        name.strip_prefix("opencode-")
            .and_then(|s| s.strip_suffix(".db"))
            .map(str::to_string)
    }
}

fn should_emit_part(
    state: &DbRuntimeState,
    part_key: &str,
    time_updated: i64,
    status: &str,
) -> bool {
    match state.seen_parts.get(part_key) {
        Some((prev_ts, prev_status)) => *prev_ts != time_updated || prev_status != status,
        None => true,
    }
}

fn record_seen_part(state: &mut DbRuntimeState, part_key: String, time_updated: i64, status: &str) {
    if state.seen_parts.len() >= MAX_SEEN_PARTS && !state.seen_parts.contains_key(&part_key) {
        let keep_after = time_updated.saturating_sub(ACTIVE_SESSION_WINDOW_MS);
        state.seen_parts.retain(|_, (ts, _)| *ts >= keep_after);
        if state.seen_parts.len() >= MAX_SEEN_PARTS {
            state.seen_parts.clear();
        }
    }
    state
        .seen_parts
        .insert(part_key, (time_updated, status.to_string()));
}

fn collect_sqlite_rows<T>(
    context: &str,
    rows: impl Iterator<Item = rusqlite::Result<T>>,
) -> io::Result<Vec<T>> {
    let mut out = Vec::new();
    for r in rows {
        match r {
            Ok(row) => out.push(row),
            Err(e) if is_sqlite_busy(&e) => return Err(map_sqlite_io_err(context, e)),
            Err(_) => {}
        }
    }
    Ok(out)
}

fn probe_max_db_ts(conn: &Connection, schema: SchemaInfo, max_session_ts: i64) -> i64 {
    let mut max_ts = max_session_ts;
    let (sess_sql, part_sql) = match schema.version {
        SchemaVersion::V2 => (
            "SELECT id FROM session_v2 ORDER BY time_updated DESC LIMIT ?1",
            "SELECT COALESCE(MAX(time_updated), 0) FROM session_part WHERE session_id = ?1",
        ),
        SchemaVersion::V1 => (
            "SELECT id FROM session ORDER BY time_updated DESC LIMIT ?1",
            "SELECT COALESCE(MAX(time_updated), 0) FROM part WHERE session_id = ?1",
        ),
    };
    if let Ok(mut stmt) = conn.prepare(sess_sql)
        && let Ok(rows) = stmt.query_map(params![ALWAYS_CHECK_RECENT_SESSIONS], |r| {
            r.get::<_, String>(0)
        })
    {
        for sid in rows.flatten() {
            if let Ok(ts) = conn.query_row(part_sql, params![sid], |r| r.get::<_, i64>(0)) {
                max_ts = max_ts.max(ts);
            }
        }
    }
    if schema.has_job
        && let Ok(job_ts) =
            conn.query_row("SELECT COALESCE(MAX(time_updated), 0) FROM job", [], |r| {
                r.get::<_, i64>(0)
            })
    {
        max_ts = max_ts.max(job_ts);
    }
    max_ts
}

fn session_select_prefix(schema: SchemaInfo) -> &'static str {
    match (schema.version, schema.has_project) {
        (SchemaVersion::V2, true) => {
            "SELECT s.id, s.parent_id, s.directory, s.title, s.agent, s.model, s.time_updated, p.worktree
             FROM session_v2 s LEFT JOIN project p ON p.id = s.project_id"
        }
        (SchemaVersion::V2, false) => {
            "SELECT s.id, s.parent_id, s.directory, s.title, s.agent, s.model, s.time_updated, NULL
             FROM session_v2 s"
        }
        (SchemaVersion::V1, true) => {
            "SELECT s.id, s.parent_id, s.directory, s.title, NULL, NULL, s.time_updated, p.worktree
             FROM session s LEFT JOIN project p ON p.id = s.project_id"
        }
        (SchemaVersion::V1, false) => {
            "SELECT s.id, s.parent_id, s.directory, s.title, NULL, NULL, s.time_updated, NULL
             FROM session s"
        }
    }
}

fn query_active_sessions(
    conn: &Connection,
    schema: SchemaInfo,
    since_ms: i64,
    limit: i64,
) -> io::Result<Vec<SessionRow>> {
    let sql = format!(
        "{} WHERE s.time_updated >= ?1 ORDER BY s.time_updated DESC LIMIT ?2",
        session_select_prefix(schema)
    );
    let mut stmt = conn
        .prepare(&sql)
        .map_err(|e| map_sqlite_io_err("opencode sessions", e))?;
    let rows = stmt
        .query_map(params![since_ms, limit], map_session_row)
        .map_err(|e| map_sqlite_io_err("opencode sessions", e))?;
    collect_sqlite_rows("opencode sessions", rows)
}

fn query_session_by_id(
    conn: &Connection,
    schema: SchemaInfo,
    session_id: &str,
) -> io::Result<Option<SessionRow>> {
    let sql = format!("{} WHERE s.id = ?1", session_select_prefix(schema));
    conn.query_row(&sql, params![session_id], map_session_row)
        .optional()
        .map_err(|e| map_sqlite_io_err("opencode session by id", e))
}

fn query_v2_completed_job_sessions(conn: &Connection, since_ms: i64) -> io::Result<Vec<String>> {
    let mut stmt = conn
        .prepare(
            "SELECT DISTINCT session_id
             FROM job
             WHERE kind = 'shell'
               AND status != 'running'
               AND time_updated >= ?1
             LIMIT 24",
        )
        .map_err(|e| map_sqlite_io_err("opencode job sessions", e))?;
    let rows = stmt
        .query_map(params![since_ms], |r| r.get::<_, String>(0))
        .map_err(|e| map_sqlite_io_err("opencode job sessions", e))?;
    collect_sqlite_rows("opencode job sessions", rows)
}

fn map_session_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<SessionRow> {
    Ok(SessionRow {
        id: r.get(0)?,
        parent_id: r.get(1)?,
        directory: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
        title: r.get(3)?,
        agent: r.get(4)?,
        model_json: r.get(5)?,
        time_updated: r.get::<_, Option<i64>>(6)?.unwrap_or(0),
        project_worktree: r.get(7)?,
    })
}

struct ToolPartRow {
    part_key: String,
    fallback_part_id: String,
    inflight_key: InFlightPartKey,
    keyset: PartKeyset,
    call_id: Option<String>,
    message_id: String,
    time_created: i64,
    time_updated: i64,
    data: String,
}

fn map_v2_part_row(session_id: &str, r: &rusqlite::Row<'_>) -> rusqlite::Result<ToolPartRow> {
    let message_id: String = r.get(0)?;
    let ordinal: i64 = r.get(1)?;
    let call_id: Option<String> = r.get(2)?;
    let time_created: i64 = r.get(3)?;
    let time_updated: i64 = r.get(4)?;
    let data: String = r.get(5)?;
    let part_key = format!("v2:{message_id}:{ordinal}");
    Ok(ToolPartRow {
        fallback_part_id: part_key.clone(),
        part_key,
        inflight_key: InFlightPartKey::V2 {
            session_id: session_id.to_string(),
            message_id: message_id.clone(),
            ordinal,
        },
        keyset: PartKeyset::V2 {
            time_updated,
            message_id: message_id.clone(),
            ordinal,
        },
        call_id,
        message_id,
        time_created,
        time_updated,
        data,
    })
}

fn map_v1_part_row(session_id: &str, r: &rusqlite::Row<'_>) -> rusqlite::Result<ToolPartRow> {
    let id: String = r.get(0)?;
    let message_id: String = r.get(1)?;
    let time_created: i64 = r.get(2)?;
    let time_updated: i64 = r.get(3)?;
    let data: String = r.get(4)?;
    Ok(ToolPartRow {
        part_key: format!("v1:{id}"),
        fallback_part_id: id.clone(),
        inflight_key: InFlightPartKey::V1 {
            session_id: session_id.to_string(),
            part_id: id.clone(),
        },
        keyset: PartKeyset::V1 { time_updated, id },
        call_id: None,
        message_id,
        time_created,
        time_updated,
        data,
    })
}

fn query_tool_parts(
    conn: &Connection,
    schema: SchemaInfo,
    session_id: &str,
    since_ms: i64,
    after: Option<&PartKeyset>,
    limit: i64,
    newest_first: bool,
) -> io::Result<(Vec<ToolPartRow>, bool)> {
    // V2 uses `session_part_session_message_idx(session_id, message_id, ordinal)`;
    // V1 uses `part_session_idx(session_id)` — zero full-table scan.
    let out = match (schema.version, after, newest_first) {
        (SchemaVersion::V2, _, true) => {
            let mut stmt = conn
                .prepare(
                    "SELECT message_id, ordinal, call_id, time_created, time_updated, data
                     FROM session_part
                     WHERE session_id = ?1
                       AND type = 'tool'
                       AND time_updated >= ?2
                     ORDER BY time_updated DESC, message_id DESC, ordinal DESC
                     LIMIT ?3",
                )
                .map_err(|e| map_sqlite_io_err("opencode v2 parts", e))?;
            let rows = stmt
                .query_map(params![session_id, since_ms, limit], |r| {
                    map_v2_part_row(session_id, r)
                })
                .map_err(|e| map_sqlite_io_err("opencode v2 parts", e))?;
            collect_sqlite_rows("opencode v2 parts", rows)?
        }
        (
            SchemaVersion::V2,
            Some(PartKeyset::V2 {
                time_updated,
                message_id,
                ordinal,
            }),
            false,
        ) => {
            let mut stmt = conn
                .prepare(
                    "SELECT message_id, ordinal, call_id, time_created, time_updated, data
                     FROM session_part
                     WHERE session_id = ?1
                       AND type = 'tool'
                       AND (
                         time_updated > ?2
                         OR (time_updated = ?2 AND (message_id > ?3 OR (message_id = ?3 AND ordinal > ?4)))
                       )
                     ORDER BY time_updated ASC, message_id ASC, ordinal ASC
                     LIMIT ?5",
                )
                .map_err(|e| map_sqlite_io_err("opencode v2 parts", e))?;
            let rows = stmt
                .query_map(
                    params![session_id, time_updated, message_id, ordinal, limit],
                    |r| map_v2_part_row(session_id, r),
                )
                .map_err(|e| map_sqlite_io_err("opencode v2 parts", e))?;
            collect_sqlite_rows("opencode v2 parts", rows)?
        }
        (SchemaVersion::V2, _, false) => {
            let mut stmt = conn
                .prepare(
                    "SELECT message_id, ordinal, call_id, time_created, time_updated, data
                     FROM session_part
                     WHERE session_id = ?1
                       AND type = 'tool'
                       AND time_updated >= ?2
                     ORDER BY time_updated ASC, message_id ASC, ordinal ASC
                     LIMIT ?3",
                )
                .map_err(|e| map_sqlite_io_err("opencode v2 parts", e))?;
            let rows = stmt
                .query_map(params![session_id, since_ms, limit], |r| {
                    map_v2_part_row(session_id, r)
                })
                .map_err(|e| map_sqlite_io_err("opencode v2 parts", e))?;
            collect_sqlite_rows("opencode v2 parts", rows)?
        }
        (SchemaVersion::V1, _, true) => {
            let mut stmt = conn
                .prepare(
                    "SELECT id, message_id, time_created, time_updated, data
                     FROM part
                     WHERE session_id = ?1
                       AND time_updated >= ?2
                       AND json_extract(data, '$.type') = 'tool'
                     ORDER BY time_updated DESC, id DESC
                     LIMIT ?3",
                )
                .map_err(|e| map_sqlite_io_err("opencode v1 parts", e))?;
            let rows = stmt
                .query_map(params![session_id, since_ms, limit], |r| {
                    map_v1_part_row(session_id, r)
                })
                .map_err(|e| map_sqlite_io_err("opencode v1 parts", e))?;
            collect_sqlite_rows("opencode v1 parts", rows)?
        }
        (SchemaVersion::V1, Some(PartKeyset::V1 { time_updated, id }), false) => {
            let mut stmt = conn
                .prepare(
                    "SELECT id, message_id, time_created, time_updated, data
                     FROM part
                     WHERE session_id = ?1
                       AND json_extract(data, '$.type') = 'tool'
                       AND (time_updated > ?2 OR (time_updated = ?2 AND id > ?3))
                     ORDER BY time_updated ASC, id ASC
                     LIMIT ?4",
                )
                .map_err(|e| map_sqlite_io_err("opencode v1 parts", e))?;
            let rows = stmt
                .query_map(params![session_id, time_updated, id, limit], |r| {
                    map_v1_part_row(session_id, r)
                })
                .map_err(|e| map_sqlite_io_err("opencode v1 parts", e))?;
            collect_sqlite_rows("opencode v1 parts", rows)?
        }
        (SchemaVersion::V1, _, false) => {
            let mut stmt = conn
                .prepare(
                    "SELECT id, message_id, time_created, time_updated, data
                     FROM part
                     WHERE session_id = ?1
                       AND time_updated >= ?2
                       AND json_extract(data, '$.type') = 'tool'
                     ORDER BY time_updated ASC, id ASC
                     LIMIT ?3",
                )
                .map_err(|e| map_sqlite_io_err("opencode v1 parts", e))?;
            let rows = stmt
                .query_map(params![session_id, since_ms, limit], |r| {
                    map_v1_part_row(session_id, r)
                })
                .map_err(|e| map_sqlite_io_err("opencode v1 parts", e))?;
            collect_sqlite_rows("opencode v1 parts", rows)?
        }
    };
    let hit_limit = (out.len() as i64) >= limit;
    Ok((out, hit_limit))
}

struct V2ShellMsgRow {
    id: String,
    time_created: i64,
    time_updated: i64,
    data: String,
}

fn query_v2_shell_messages(
    conn: &Connection,
    session_id: &str,
    since_ms: i64,
    newest_first: bool,
    limit: i64,
) -> io::Result<Vec<V2ShellMsgRow>> {
    // Uses `session_message_session_type_seq_idx(session_id, type, seq)`.
    let sql = if newest_first {
        "SELECT id, time_created, time_updated, data
         FROM session_message
         WHERE session_id = ?1
           AND type = 'shell'
           AND time_updated >= ?2
         ORDER BY time_updated DESC, seq DESC
         LIMIT ?3"
    } else {
        "SELECT id, time_created, time_updated, data
         FROM session_message
         WHERE session_id = ?1
           AND type = 'shell'
           AND time_updated >= ?2
         ORDER BY time_updated ASC, seq ASC
         LIMIT ?3"
    };
    let mut stmt = conn
        .prepare(sql)
        .map_err(|e| map_sqlite_io_err("opencode shell msgs", e))?;
    let rows = stmt
        .query_map(params![session_id, since_ms, limit], |r| {
            Ok(V2ShellMsgRow {
                id: r.get(0)?,
                time_created: r.get(1)?,
                time_updated: r.get(2)?,
                data: r.get(3)?,
            })
        })
        .map_err(|e| map_sqlite_io_err("opencode shell msgs", e))?;
    collect_sqlite_rows("opencode shell msgs", rows)
}

struct V2ShellJobRow {
    id: String,
    title: Option<String>,
    status: String,
    output: Option<String>,
    error: Option<String>,
    time_created: i64,
    time_updated: i64,
}

fn query_v2_shell_jobs(
    conn: &Connection,
    session_id: &str,
    since_ms: i64,
    newest_first: bool,
) -> io::Result<Vec<V2ShellJobRow>> {
    // Uses `job_session_idx(session_id)`.
    let sql = if newest_first {
        "SELECT id, title, status, output, error, time_created, time_updated
         FROM job
         WHERE session_id = ?1
           AND kind = 'shell'
           AND status != 'running'
           AND time_updated >= ?2
         ORDER BY time_updated DESC
         LIMIT 64"
    } else {
        "SELECT id, title, status, output, error, time_created, time_updated
         FROM job
         WHERE session_id = ?1
           AND kind = 'shell'
           AND status != 'running'
           AND time_updated >= ?2
         ORDER BY time_updated ASC
         LIMIT 64"
    };
    let mut stmt = conn
        .prepare(sql)
        .map_err(|e| map_sqlite_io_err("opencode jobs", e))?;
    let rows = stmt
        .query_map(params![session_id, since_ms], |r| {
            Ok(V2ShellJobRow {
                id: r.get(0)?,
                title: r.get(1)?,
                status: r.get(2)?,
                output: r.get(3)?,
                error: r.get(4)?,
                time_created: r.get(5)?,
                time_updated: r.get(6)?,
            })
        })
        .map_err(|e| map_sqlite_io_err("opencode jobs", e))?;
    collect_sqlite_rows("opencode jobs", rows)
}

fn extract_json_call_id(col_cid: Option<String>, data: &str) -> Option<String> {
    col_cid.filter(|s| !s.is_empty()).or_else(|| {
        serde_json::from_str::<Value>(data).ok().and_then(|d| {
            d.get("callID")
                .or_else(|| d.get("callId"))
                .or_else(|| d.get("id"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        })
    })
}

/// Restart-safe indexed lookup recovering the originating `shell` tool `call_id`
/// for a backgrounded `shellID` when in-memory `bg_shell_to_call` is cold.
fn lookup_v2_bg_shell_call_id(
    conn: &Connection,
    session_id: &str,
    shell_id: &str,
) -> io::Result<Option<String>> {
    let found: Option<(Option<String>, String)> = conn
        .query_row(
            "SELECT call_id, data
             FROM session_part
             WHERE session_id = ?1
               AND type = 'tool'
               AND json_extract(data, '$.state.metadata.shellID') = ?2
             ORDER BY time_updated DESC
             LIMIT 1",
            params![session_id, shell_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(|e| map_sqlite_io_err("opencode bg shell lookup", e))?;
    Ok(found.and_then(|(col_cid, data)| extract_json_call_id(col_cid, &data)))
}

/// Restart-safe indexed lookup recovering the parent `subagent`/`task` `call_id`
/// for a child session when in-memory `child_to_parent_call` is cold.
fn resolve_parent_call_id(
    conn: &Connection,
    schema: SchemaInfo,
    session: &SessionRow,
    state: &mut DbRuntimeState,
    probed_parent_miss: &mut HashSet<String>,
) -> io::Result<Option<String>> {
    let Some(parent_sid) = session.parent_id.as_deref() else {
        return Ok(None);
    };
    if let Some(cached) = state.child_to_parent_call.get(&session.id) {
        return Ok(Some(cached.clone()));
    }
    if probed_parent_miss.contains(&session.id) {
        return Ok(None);
    }
    let found = match schema.version {
        SchemaVersion::V2 => conn
            .query_row(
                "SELECT call_id, data
                 FROM session_part
                 WHERE session_id = ?1
                   AND type = 'tool'
                   AND (json_extract(data, '$.state.metadata.sessionID') = ?2
                        OR json_extract(data, '$.state.metadata.sessionId') = ?2)
                 ORDER BY time_updated DESC
                 LIMIT 1",
                params![parent_sid, session.id],
                |r| Ok((r.get::<_, Option<String>>(0)?, r.get::<_, String>(1)?)),
            )
            .optional()
            .map_err(|e| map_sqlite_io_err("opencode parent lookup v2", e))?
            .and_then(|(col_cid, data)| extract_json_call_id(col_cid, &data)),
        SchemaVersion::V1 => conn
            .query_row(
                "SELECT id, data
                 FROM part
                 WHERE session_id = ?1
                   AND json_extract(data, '$.type') = 'tool'
                   AND (json_extract(data, '$.state.metadata.sessionId') = ?2
                        OR json_extract(data, '$.state.metadata.sessionID') = ?2)
                 ORDER BY time_updated DESC
                 LIMIT 1",
                params![parent_sid, session.id],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
            )
            .optional()
            .map_err(|e| map_sqlite_io_err("opencode parent lookup v1", e))?
            .map(|(part_id, data)| extract_json_call_id(None, &data).unwrap_or(part_id)),
    };
    if let Some(cid) = &found {
        if state.child_to_parent_call.len() >= MAX_CHILD_PARENT_MAP {
            state.child_to_parent_call.clear();
        }
        state
            .child_to_parent_call
            .insert(session.id.clone(), cid.clone());
    } else {
        // Memoize misses only for the current drain tick so orphan/forked child sessions
        // pay O(1) lookup per tick while still self-healing if a parent flushes later.
        probed_parent_miss.insert(session.id.clone());
    }
    Ok(found)
}

fn parse_v2_shell_job(
    session: &SessionRow,
    call_id: &str,
    job: &V2ShellJobRow,
    db_channel: Option<&str>,
    preserve_existing: bool,
) -> Option<NewEvent> {
    let mut out_parts = Vec::new();
    if let Some(err) = job.error.as_deref().filter(|s| !s.trim().is_empty()) {
        out_parts.push(err.to_string());
    }
    if let Some(out) = job.output.as_deref().filter(|s| !s.trim().is_empty()) {
        out_parts.push(out.to_string());
    }
    let output_text = out_parts.join("\n\n");
    let exit_code = extract_opencode_exit_code("shell", None, &output_text);

    let (host_status, tool_error) = match job.status.as_str() {
        "running" | "pending" => (HostStatus::Running, None),
        "cancelled" | "canceled" | "aborted" | "killed" | "interrupted" | "stopped" => {
            (HostStatus::Cancelled, Some(true))
        }
        "timeout" => (HostStatus::Timeout, Some(true)),
        "completed" | "done" | "exited" | "ok" | "succeeded" => {
            let err = exit_code.is_some_and(|c| c != 0)
                || job.error.as_deref().is_some_and(|s| !s.trim().is_empty());
            (HostStatus::Completed, Some(err))
        }
        _ => (HostStatus::Failed, Some(true)),
    };

    let (scope, resolved_cwd) = resolve_opencode_scope(session, &Value::Null);
    let duration_ms = (job.time_created > 0 && job.time_updated >= job.time_created)
        .then_some(job.time_updated - job.time_created);

    // When completing an existing `Running` row in Store, preserve the original
    // start `ts_ms` (`job.time_created`), original command `summary` (passing `""`
    // lets `Store` keep existing summary and append ` (exit N)`), and original
    // `metadata` (`None` preserves `model`/`agent_mode`/`session_title`).
    let summary = if preserve_existing {
        String::new()
    } else {
        let mut s = job
            .title
            .as_deref()
            .filter(|t| !t.trim().is_empty())
            .map(|t| format!("shell: {t}"))
            .unwrap_or_else(|| format!("shell ({})", host_status.as_str()));
        if let Some(code) = exit_code.filter(|&c| c != 0) {
            s.push_str(&format!(" (exit {code})"));
        }
        sanitize_summary(&s)
    };

    let metadata = if preserve_existing {
        None
    } else {
        let mut meta_obj = serde_json::Map::new();
        meta_obj.insert("transport".into(), Value::String("opencode-sqlite".into()));
        meta_obj.insert("surface".into(), Value::String("opencode-job".into()));
        meta_obj.insert("job_id".into(), Value::String(job.id.clone()));
        if let Some(cwd) = resolved_cwd {
            meta_obj.insert("cwd".into(), Value::String(cwd));
        }
        if let Some(ch) = db_channel {
            meta_obj.insert("db_channel".into(), Value::String(ch.into()));
        }
        Some(Value::Object(meta_obj))
    };

    let ts_ms = if job.time_created > 0 {
        job.time_created
    } else if job.time_updated > 0 {
        job.time_updated
    } else {
        now_ms()
    };

    Some(NewEvent {
        ts_ms,
        project_id: scope.primary_id(),
        source_kind: SourceKind::Agent,
        source_name: "opencode".into(),
        session_id: Some(session.id.clone()),
        call_id: Some(call_id.to_string()),
        parent_call_id: None,
        event_kind: EventKind::ToolCall,
        tool_name: Some("shell".into()),
        host_status: Some(host_status),
        tool_error,
        exit_code,
        duration_ms,
        severity: None,
        summary,
        input: None,
        output: if output_text.is_empty() {
            None
        } else {
            Some(RawBlob::new(BlobKind::Output, output_text))
        },
        metadata,
    })
}

fn resolve_session_or_message_model(
    conn: &Connection,
    schema: SchemaInfo,
    session: &SessionRow,
    message_id: &str,
    cache: &mut HashMap<String, Option<String>>,
) -> io::Result<Option<String>> {
    if let Some(cached) = cache.get(message_id) {
        return Ok(cached.clone());
    }
    let from_msg = match schema.version {
        SchemaVersion::V2 if schema.has_session_message => {
            let raw: Option<String> = conn
                .query_row(
                    "SELECT data FROM session_message WHERE id = ?1",
                    params![message_id],
                    |r| r.get::<_, String>(0),
                )
                .optional()
                .map_err(|e| map_sqlite_io_err("opencode model lookup", e))?;
            raw.and_then(|s| serde_json::from_str::<Value>(&s).ok())
                .and_then(|doc| extract_model_label(doc.get("model").unwrap_or(&doc)))
        }
        SchemaVersion::V1 if schema.has_v1_message => {
            let raw: Option<String> = conn
                .query_row(
                    "SELECT data FROM message WHERE id = ?1",
                    params![message_id],
                    |r| r.get::<_, String>(0),
                )
                .optional()
                .map_err(|e| map_sqlite_io_err("opencode model lookup", e))?;
            raw.and_then(|s| serde_json::from_str::<Value>(&s).ok())
                .and_then(|doc| extract_model_label(&doc))
        }
        _ => None,
    };
    let resolved = from_msg.or_else(|| {
        session
            .model_json
            .as_deref()
            .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
            .and_then(|v| extract_model_label(&v))
    });
    if cache.len() >= MAX_MESSAGE_MODEL_CACHE {
        cache.clear();
    }
    cache.insert(message_id.to_string(), resolved.clone());
    Ok(resolved)
}

fn extract_model_label(v: &Value) -> Option<String> {
    let provider = v
        .get("providerID")
        .or_else(|| v.get("providerId"))
        .or_else(|| v.get("provider"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    let model = v
        .get("modelID")
        .or_else(|| v.get("modelId"))
        .or_else(|| v.get("id"))
        .or_else(|| v.get("model"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    match (provider, model) {
        (Some(p), Some(m)) => Some(format!("{p}/{m}")),
        (None, Some(m)) => Some(m.to_string()),
        _ => None,
    }
}

#[allow(clippy::too_many_arguments)]
fn parse_opencode_tool_part(
    session: &SessionRow,
    fallback_part_id: &str,
    col_call_id: Option<&str>,
    message_id: &str,
    row_time_created: i64,
    doc: &Value,
    model: Option<&str>,
    parent_call_id: Option<String>,
    db_channel: Option<&str>,
    has_job_table: bool,
    child_to_parent_call: &mut HashMap<String, String>,
    bg_shell_to_call: &mut HashMap<String, String>,
) -> Option<NewEvent> {
    // V2 uses `name`; V1 uses `tool`.
    let tool_name = doc
        .get("name")
        .or_else(|| doc.get("tool"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())?
        .to_string();

    let call_id = col_call_id
        .filter(|s| !s.is_empty())
        .or_else(|| {
            doc.get("callID")
                .or_else(|| doc.get("callId"))
                .or_else(|| doc.get("id"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        })
        .unwrap_or(fallback_part_id)
        .to_string();

    let state = doc.get("state").unwrap_or(&Value::Null);
    let status = state
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("running");
    let metadata = state.get("metadata").and_then(Value::as_object);

    // Track child subagent sessions spawned by `subagent` (V2) or `task` (V1).
    let child_session_id = metadata
        .and_then(|m| m.get("sessionID").or_else(|| m.get("sessionId")))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    if let Some(child_sid) = &child_session_id
        && matches!(tool_name.as_str(), "subagent" | "task")
    {
        if child_to_parent_call.len() >= MAX_CHILD_PARENT_MAP {
            child_to_parent_call.clear();
        }
        child_to_parent_call.insert(child_sid.clone(), call_id.clone());
    }

    // Parse input: V2 `streaming` stores raw string; other states store a JSON object.
    let parsed_input_owned: Option<Value>;
    let input_val: &Value = match state.get("input") {
        Some(Value::String(s)) => {
            parsed_input_owned = serde_json::from_str::<Value>(s).ok();
            parsed_input_owned
                .as_ref()
                .unwrap_or(state.get("input").unwrap())
        }
        Some(v) => v,
        None => &Value::Null,
    };

    let (input_blob, arg_hint) =
        format_opencode_input(&tool_name, input_val, metadata, state.get("title"));

    let output_text = extract_opencode_output(state, metadata);
    let exit_code = extract_opencode_exit_code(&tool_name, metadata, &output_text);

    // Track backgrounded shell jobs when V2 `job` table exists so we correlate
    // completion later without stranding `Running` rows.
    let bg_shell_id = metadata
        .filter(|m| m.get("status").and_then(Value::as_str) == Some("running"))
        .and_then(|m| m.get("shellID"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    let track_bg_shell = has_job_table && bg_shell_id.is_some();
    if let Some(sh_id) = bg_shell_id
        && track_bg_shell
    {
        if bg_shell_to_call.len() >= MAX_CHILD_PARENT_MAP {
            bg_shell_to_call.clear();
        }
        bg_shell_to_call.insert(sh_id.to_string(), call_id.clone());
    }

    let (host_status, tool_error) = classify_opencode_status(
        status,
        metadata,
        state.get("error"),
        &output_text,
        exit_code,
        track_bg_shell,
    );

    let output_blob = if output_text.is_empty() {
        None
    } else {
        Some(RawBlob::new(BlobKind::Output, output_text))
    };

    let v2_time = doc.get("time");
    let v1_time = state.get("time");
    let start_ms = v2_time
        .and_then(|t| t.get("ran").or_else(|| t.get("created")))
        .or_else(|| v1_time.and_then(|t| t.get("start")))
        .and_then(Value::as_i64)
        .unwrap_or(row_time_created);
    let end_ms = v2_time
        .and_then(|t| t.get("completed"))
        .or_else(|| v1_time.and_then(|t| t.get("end")))
        .and_then(Value::as_i64);
    let duration_ms = match (start_ms, end_ms) {
        (s, Some(e)) if s > 0 && e >= s => Some(e - s),
        _ => None,
    };
    let ts_ms = if start_ms > 0 { start_ms } else { now_ms() };

    let (scope, resolved_cwd) = resolve_opencode_scope(session, input_val);
    let project_id = scope.primary_id();
    let is_subagent = session.parent_id.is_some();

    let prefix = if is_subagent { "[subagent] " } else { "" };
    let mut summary = if arg_hint.is_empty() {
        format!("{prefix}{tool_name} ({})", host_status.as_str())
    } else {
        format!("{prefix}{tool_name}: {arg_hint}")
    };
    if let Some(code) = exit_code.filter(|&c| c != 0) {
        summary.push_str(&format!(" (exit {code})"));
    } else if host_status == HostStatus::Denied {
        summary.push_str(" (denied)");
    } else if host_status == HostStatus::Timeout {
        summary.push_str(" (timeout)");
    } else if host_status == HostStatus::Cancelled {
        summary.push_str(" (cancelled)");
    }

    let mut meta_obj = serde_json::Map::new();
    meta_obj.insert("transport".into(), Value::String("opencode-sqlite".into()));
    meta_obj.insert("surface".into(), Value::String("opencode".into()));
    meta_obj.insert("part_id".into(), Value::String(fallback_part_id.into()));
    meta_obj.insert("message_id".into(), Value::String(message_id.into()));
    if let Some(cwd) = resolved_cwd {
        meta_obj.insert("cwd".into(), Value::String(cwd));
    }
    if let Some(title) = session.title.as_deref().filter(|s| !s.is_empty()) {
        meta_obj.insert("session_title".into(), Value::String(title.into()));
    }
    if let Some(agent_mode) = session.agent.as_deref().filter(|s| !s.is_empty()) {
        meta_obj.insert("agent_mode".into(), Value::String(agent_mode.into()));
    }
    if let Some(m) = model {
        meta_obj.insert("model".into(), Value::String(m.into()));
    }
    if is_subagent {
        meta_obj.insert("subagent".into(), Value::Bool(true));
        if let Some(pid) = session.parent_id.as_deref() {
            meta_obj.insert("parent_session_id".into(), Value::String(pid.into()));
        }
    }
    if let Some(child_sid) = child_session_id {
        meta_obj.insert("child_session_id".into(), Value::String(child_sid));
    }
    if let Some(wt) = scope.worktree_name {
        meta_obj.insert("worktree".into(), Value::String(wt));
    }
    if let Some(ch) = db_channel {
        meta_obj.insert("db_channel".into(), Value::String(ch.into()));
    }

    Some(NewEvent {
        ts_ms,
        project_id,
        source_kind: SourceKind::Agent,
        source_name: "opencode".into(),
        session_id: Some(session.id.clone()),
        call_id: Some(call_id),
        parent_call_id,
        event_kind: EventKind::ToolCall,
        tool_name: Some(tool_name),
        host_status: Some(host_status),
        tool_error,
        exit_code,
        duration_ms,
        severity: None,
        summary: sanitize_summary(&summary),
        input: input_blob,
        output: output_blob,
        metadata: Some(Value::Object(meta_obj)),
    })
}

fn parse_v2_shell_message(
    session: &SessionRow,
    message_id: &str,
    row_time_created: i64,
    doc: &Value,
    db_channel: Option<&str>,
) -> Option<NewEvent> {
    let command = doc
        .get("command")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())?;
    let shell_id = doc
        .get("shellID")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or(message_id);
    let status = doc
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("exited");
    let exit_code = doc.get("exit").and_then(Value::as_i64).map(|n| n as i32);
    let out_text = doc
        .get("output")
        .and_then(|v| {
            v.as_str()
                .or_else(|| v.get("output").and_then(Value::as_str))
        })
        .unwrap_or("");

    let (host_status, tool_error) = match status {
        "running" | "pending" => (HostStatus::Running, None),
        "killed" | "cancelled" | "aborted" => (HostStatus::Cancelled, Some(true)),
        "timeout" => (HostStatus::Timeout, Some(true)),
        "error" | "failed" => (HostStatus::Failed, Some(true)),
        _ => {
            let err = exit_code.is_some_and(|c| c != 0);
            (HostStatus::Completed, Some(err))
        }
    };

    let created = doc
        .get("time")
        .and_then(|t| t.get("created"))
        .and_then(Value::as_i64)
        .unwrap_or(row_time_created);
    let completed = doc
        .get("time")
        .and_then(|t| t.get("completed"))
        .and_then(Value::as_i64);
    let duration_ms = match (created, completed) {
        (s, Some(e)) if s > 0 && e >= s => Some(e - s),
        _ => None,
    };

    let (scope, resolved_cwd) = resolve_opencode_scope(session, &Value::Null);
    let first_line = command.lines().next().unwrap_or(command).trim();
    let mut summary = format!("shell: {first_line}");
    if let Some(code) = exit_code.filter(|&c| c != 0) {
        summary.push_str(&format!(" (exit {code})"));
    }

    let mut meta_obj = serde_json::Map::new();
    meta_obj.insert("transport".into(), Value::String("opencode-sqlite".into()));
    meta_obj.insert("surface".into(), Value::String("opencode-shell".into()));
    meta_obj.insert("message_id".into(), Value::String(message_id.into()));
    if let Some(cwd) = resolved_cwd {
        meta_obj.insert("cwd".into(), Value::String(cwd));
    }
    if let Some(ch) = db_channel {
        meta_obj.insert("db_channel".into(), Value::String(ch.into()));
    }

    Some(NewEvent {
        ts_ms: if created > 0 { created } else { now_ms() },
        project_id: scope.primary_id(),
        source_kind: SourceKind::Agent,
        source_name: "opencode".into(),
        session_id: Some(session.id.clone()),
        call_id: Some(format!("shell:{shell_id}")),
        parent_call_id: None,
        event_kind: EventKind::ToolCall,
        tool_name: Some("shell".into()),
        host_status: Some(host_status),
        tool_error,
        exit_code,
        duration_ms,
        severity: None,
        summary: sanitize_summary(&summary),
        input: Some(RawBlob::new(BlobKind::Command, command)),
        output: if out_text.is_empty() {
            None
        } else {
            Some(RawBlob::new(BlobKind::Output, out_text))
        },
        metadata: Some(Value::Object(meta_obj)),
    })
}

fn resolve_opencode_scope(session: &SessionRow, input: &Value) -> (ProjectScope, Option<String>) {
    let mut resolved_cwd = (!session.directory.is_empty()).then(|| session.directory.clone());
    if resolved_cwd.is_none() {
        resolved_cwd = infer_abs_dir_from_input(input);
    }

    let mut scope = resolved_cwd
        .as_deref()
        .map(|d| ProjectScope::from_cwd(Path::new(d)))
        .unwrap_or_default();

    if let Some(worktree) = session
        .project_worktree
        .as_deref()
        .filter(|w| !w.is_empty() && *w != "/")
    {
        let wt_path = Path::new(worktree);
        if wt_path.is_dir() {
            let same_dir = resolved_cwd.as_deref() == Some(worktree);
            if scope.primary_id().is_none() {
                scope = ProjectScope::from_cwd(wt_path);
                if resolved_cwd.is_none() {
                    resolved_cwd = Some(worktree.to_string());
                }
            } else if !same_dir {
                let wt_name = resolved_cwd
                    .as_deref()
                    .and_then(|p| Path::new(p).file_name())
                    .map(|n| n.to_string_lossy().into_owned());
                scope.merge_origin_repo(wt_path, wt_name);
            }
        }
    }
    (scope, resolved_cwd)
}

fn infer_abs_dir_from_input(input: &Value) -> Option<String> {
    if let Some(wd) = input
        .get("workdir")
        .or_else(|| input.get("cwd"))
        .and_then(Value::as_str)
    {
        let p = Path::new(wd);
        if p.is_absolute() && p.is_dir() {
            return Some(wd.to_string());
        }
    }
    for key in ["path", "filePath", "file_path"] {
        if let Some(s) = input.get(key).and_then(Value::as_str) {
            let p = Path::new(s);
            if p.is_absolute() {
                if p.is_dir() {
                    return Some(s.to_string());
                }
                if let Some(parent) = p.parent().filter(|d| d.is_dir()) {
                    return Some(parent.to_string_lossy().into_owned());
                }
            }
        }
    }
    None
}

fn format_opencode_input(
    tool_name: &str,
    input: &Value,
    metadata: Option<&serde_json::Map<String, Value>>,
    title: Option<&Value>,
) -> (Option<RawBlob>, String) {
    let title_str = title
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());

    match tool_name {
        "shell" | "bash" => {
            if let Some(cmd) = input.get("command").and_then(Value::as_str) {
                let first_line = cmd.lines().next().unwrap_or(cmd).trim();
                let hint = if first_line.is_empty() {
                    title_str.unwrap_or("").to_string()
                } else {
                    first_line.to_string()
                };
                return (Some(RawBlob::new(BlobKind::Command, cmd)), hint);
            }
        }
        "edit" | "multiedit" | "write" | "patch" | "apply_patch" => {
            let file_path = input
                .get("path")
                .or_else(|| input.get("filePath"))
                .or_else(|| input.get("file_path"))
                .and_then(Value::as_str)
                .or_else(|| {
                    metadata
                        .and_then(|m| m.get("files"))
                        .and_then(Value::as_array)
                        .and_then(|arr| arr.first())
                        .and_then(|f| {
                            f.get("file")
                                .or_else(|| f.get("path"))
                                .and_then(Value::as_str)
                        })
                });
            let hint = file_path
                .map(short_path_hint)
                .or_else(|| title_str.map(str::to_string))
                .unwrap_or_default();

            if let Some(diff) = extract_opencode_diff(tool_name, input, metadata, file_path) {
                return (Some(RawBlob::new(BlobKind::Diff, diff)), hint);
            }
            return (json_input_blob(input), hint);
        }
        "read" | "glob" | "grep" | "list" => {
            let hint = input
                .get("path")
                .or_else(|| input.get("filePath"))
                .or_else(|| input.get("pattern"))
                .or_else(|| input.get("query"))
                .and_then(Value::as_str)
                .map(short_path_hint)
                .or_else(|| title_str.map(str::to_string))
                .unwrap_or_default();
            return (json_input_blob(input), hint);
        }
        "subagent" | "task" => {
            let hint = input
                .get("description")
                .or_else(|| input.get("agent"))
                .or_else(|| input.get("subagent_type"))
                .and_then(Value::as_str)
                .or(title_str)
                .unwrap_or("")
                .to_string();
            return (json_input_blob(input), hint);
        }
        "webfetch" | "websearch" => {
            let hint = input
                .get("url")
                .or_else(|| input.get("query"))
                .and_then(Value::as_str)
                .or(title_str)
                .unwrap_or("")
                .to_string();
            return (json_input_blob(input), hint);
        }
        _ => {}
    }

    let hint = title_str
        .map(str::to_string)
        .or_else(|| {
            input
                .get("path")
                .or_else(|| input.get("filePath"))
                .or_else(|| input.get("command"))
                .or_else(|| input.get("query"))
                .or_else(|| input.get("url"))
                .and_then(Value::as_str)
                .map(short_path_hint)
        })
        .unwrap_or_default();
    (json_input_blob(input), hint)
}

fn json_input_blob(input: &Value) -> Option<RawBlob> {
    match input {
        Value::Null => None,
        Value::Object(map) if map.is_empty() => None,
        Value::String(s) if s.is_empty() => None,
        Value::String(s) => Some(RawBlob::new(BlobKind::Json, s.clone())),
        other => serde_json::to_string_pretty(other)
            .ok()
            .map(|s| RawBlob::new(BlobKind::Json, s)),
    }
}

fn short_path_hint(raw: &str) -> String {
    let trimmed = raw.trim();
    let p = Path::new(trimmed);
    let mut comps = p.components().rev();
    match (comps.next(), comps.next()) {
        (Some(last), Some(prev)) => {
            let a = prev.as_os_str().to_string_lossy();
            let b = last.as_os_str().to_string_lossy();
            if a.is_empty() || a == "/" || a == "\\" {
                b.into_owned()
            } else {
                format!("{a}/{b}")
            }
        }
        _ => trimmed.to_string(),
    }
}

fn extract_opencode_diff(
    tool_name: &str,
    input: &Value,
    metadata: Option<&serde_json::Map<String, Value>>,
    file_path: Option<&str>,
) -> Option<String> {
    if let Some(files) = metadata
        .and_then(|m| m.get("files"))
        .and_then(Value::as_array)
    {
        let mut combined = String::new();
        for f in files {
            if let Some(patch) = f.get("patch").and_then(Value::as_str)
                && !patch.trim().is_empty()
            {
                if !combined.is_empty() && !combined.ends_with('\n') {
                    combined.push('\n');
                }
                combined.push_str(patch);
            }
        }
        if !combined.is_empty() {
            return Some(combined);
        }
    }

    if let Some(meta) = metadata {
        if let Some(diff) = meta.get("diff").and_then(Value::as_str)
            && !diff.trim().is_empty()
        {
            return Some(diff.to_string());
        }
        if let Some(fd) = meta.get("filediff") {
            if let Some(s) = fd.as_str()
                && !s.trim().is_empty()
            {
                return Some(s.to_string());
            }
            if let Some(p) = fd.get("patch").and_then(Value::as_str)
                && !p.trim().is_empty()
            {
                return Some(p.to_string());
            }
            if let (Some(before), Some(after)) = (
                fd.get("before").and_then(Value::as_str),
                fd.get("after").and_then(Value::as_str),
            ) {
                let path = fd
                    .get("file")
                    .and_then(Value::as_str)
                    .or(file_path)
                    .unwrap_or("file");
                return Some(synthesize_unified_diff(path, before, after));
            }
        }
    }

    if matches!(tool_name, "patch" | "apply_patch")
        && let Some(pt) = input.get("patchText").and_then(Value::as_str)
        && !pt.trim().is_empty()
    {
        return Some(pt.to_string());
    }

    if matches!(tool_name, "edit" | "multiedit") {
        let old = input
            .get("oldString")
            .or_else(|| input.get("old_string"))
            .and_then(Value::as_str);
        let new = input
            .get("newString")
            .or_else(|| input.get("new_string"))
            .and_then(Value::as_str);
        if let (Some(old), Some(new)) = (old, new) {
            return Some(synthesize_unified_diff(
                file_path.unwrap_or("file"),
                old,
                new,
            ));
        }
    }
    if tool_name == "write"
        && let Some(content) = input.get("content").and_then(Value::as_str)
        && !content.is_empty()
    {
        return Some(synthesize_unified_diff(
            file_path.unwrap_or("file"),
            "",
            content,
        ));
    }

    None
}

fn synthesize_unified_diff(path: &str, old: &str, new: &str) -> String {
    let mut out = format!("--- a/{path}\n+++ b/{path}\n");
    let old_lines: Vec<&str> = if old.is_empty() {
        Vec::new()
    } else {
        old.lines().collect()
    };
    let new_lines: Vec<&str> = if new.is_empty() {
        Vec::new()
    } else {
        new.lines().collect()
    };
    out.push_str(&format!(
        "@@ -{},{} +{},{} @@\n",
        if old_lines.is_empty() { 0 } else { 1 },
        old_lines.len(),
        if new_lines.is_empty() { 0 } else { 1 },
        new_lines.len(),
    ));
    for line in old_lines {
        out.push('-');
        out.push_str(line);
        out.push('\n');
    }
    for line in new_lines {
        out.push('+');
        out.push_str(line);
        out.push('\n');
    }
    out
}

fn extract_opencode_output(
    state: &Value,
    metadata: Option<&serde_json::Map<String, Value>>,
) -> String {
    let mut parts: Vec<String> = Vec::new();

    if let Some(err) = state.get("error") {
        if let Some(s) = err.as_str()
            && !s.trim().is_empty()
        {
            parts.push(s.to_string());
        } else if let Some(obj) = err.as_object() {
            let err_type = obj.get("type").and_then(Value::as_str).unwrap_or("");
            let err_msg = obj.get("message").and_then(Value::as_str).unwrap_or("");
            let body = obj
                .get("response")
                .and_then(|r| r.get("body"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty());
            let mut line = match (err_type, err_msg) {
                ("", m) if !m.is_empty() => m.to_string(),
                (t, m) if !t.is_empty() && !m.is_empty() => format!("[{t}] {m}"),
                (t, _) if !t.is_empty() => t.to_string(),
                _ => String::new(),
            };
            if let Some(b) = body {
                if !line.is_empty() {
                    line.push('\n');
                }
                line.push_str(b);
            }
            if !line.is_empty() {
                parts.push(line);
            }
        }
    }

    if let Some(content) = state.get("content").and_then(Value::as_array) {
        let mut content_buf = Vec::new();
        for item in content {
            match item.get("type").and_then(Value::as_str) {
                Some("text") => {
                    if let Some(t) = item.get("text").and_then(Value::as_str)
                        && !t.is_empty()
                    {
                        content_buf.push(t.to_string());
                    }
                }
                Some("file") => {
                    let label = item
                        .get("name")
                        .or_else(|| item.get("uri"))
                        .and_then(Value::as_str)
                        .unwrap_or("attachment");
                    content_buf.push(format!("[file: {label}]"));
                }
                _ => {}
            }
        }
        if !content_buf.is_empty() {
            parts.push(content_buf.join("\n"));
        }
    } else if let Some(out) = state.get("output").and_then(Value::as_str)
        && !out.is_empty()
    {
        parts.push(out.to_string());
    } else if let Some(out) = metadata
        .and_then(|m| m.get("output"))
        .and_then(Value::as_str)
        && !out.is_empty()
    {
        parts.push(out.to_string());
    }

    parts.join("\n\n")
}

fn extract_opencode_exit_code(
    tool_name: &str,
    metadata: Option<&serde_json::Map<String, Value>>,
    output_text: &str,
) -> Option<i32> {
    if let Some(meta) = metadata
        && let Some(code) = meta
            .get("exit")
            .or_else(|| meta.get("exitCode"))
            .or_else(|| meta.get("exit_code"))
            .and_then(Value::as_i64)
    {
        return Some(code as i32);
    }
    if matches!(tool_name, "shell" | "bash") {
        for line in output_text.lines().rev().take(6) {
            let trimmed = line.trim();
            if let Some(rest) = trimmed
                .strip_prefix("Exit code:")
                .or_else(|| trimmed.strip_prefix("exit code:"))
            {
                let token = rest.split_whitespace().next().unwrap_or("");
                if let Ok(code) = token.parse::<i32>() {
                    return Some(code);
                }
            }
        }
    }
    None
}

fn classify_opencode_status(
    status: &str,
    metadata: Option<&serde_json::Map<String, Value>>,
    error_val: Option<&Value>,
    output_text: &str,
    exit_code: Option<i32>,
    track_bg_shell: bool,
) -> (HostStatus, Option<bool>) {
    match status {
        "streaming" | "pending" | "running" => (HostStatus::Running, None),
        "completed" => {
            let meta_status = metadata
                .and_then(|m| m.get("status"))
                .and_then(Value::as_str);
            if meta_status == Some("running") && track_bg_shell {
                return (HostStatus::Running, None);
            }
            if metadata
                .and_then(|m| m.get("timeout"))
                .and_then(Value::as_bool)
                == Some(true)
            {
                return (HostStatus::Timeout, Some(true));
            }
            if meta_status == Some("killed") {
                return (HostStatus::Cancelled, Some(true));
            }
            let killed = metadata
                .and_then(|m| m.get("killed"))
                .and_then(Value::as_bool)
                == Some(true);
            let has_signal = metadata
                .and_then(|m| m.get("signal"))
                .and_then(Value::as_str)
                .is_some_and(|s| !s.is_empty());
            let nonzero = exit_code.is_some_and(|c| c != 0);
            if nonzero || killed || has_signal {
                (HostStatus::Completed, Some(true))
            } else {
                (HostStatus::Completed, Some(false))
            }
        }
        "error" => {
            let err_type = error_val
                .and_then(|v| v.get("type"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_ascii_lowercase();
            let low = output_text.to_ascii_lowercase();

            if is_opencode_denial(&err_type, &low) {
                (HostStatus::Denied, Some(true))
            } else if matches!(
                err_type.as_str(),
                "aborted" | "cancelled" | "canceled" | "interrupted"
            ) || low.contains("aborted")
                || low.contains("interrupted by the user")
                || low.contains("user cancelled")
                || low.contains("user canceled")
            {
                (HostStatus::Cancelled, Some(true))
            } else if err_type.contains("timeout")
                || low.contains("timed out")
                || low.contains("command timeout")
            {
                (HostStatus::Timeout, Some(true))
            } else {
                (HostStatus::Failed, Some(true))
            }
        }
        _ => (HostStatus::Completed, None),
    }
}

fn is_opencode_denial(err_type_low: &str, text_low: &str) -> bool {
    err_type_low.contains("permission")
        || err_type_low.contains("rejected")
        || err_type_low.contains("denied")
        || text_low.contains("permissionrejected")
        || text_low.contains("rejectederror")
        || text_low.contains("rejected permission")
        || text_low.contains("external_directory")
        || text_low.contains("user rejected")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        event::Verdict,
        store::{QueryFilter, Store},
    };

    fn init_v2_db(path: &Path) -> Connection {
        let conn = Connection::open(path).unwrap();
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             CREATE TABLE project (
               id TEXT PRIMARY KEY,
               worktree TEXT NOT NULL,
               vcs TEXT,
               name TEXT,
               time_created INTEGER NOT NULL,
               time_updated INTEGER NOT NULL
             );
             CREATE TABLE session_v2 (
               id TEXT PRIMARY KEY,
               project_id TEXT NOT NULL,
               parent_id TEXT,
               slug TEXT NOT NULL,
               directory TEXT NOT NULL,
               title TEXT,
               version TEXT NOT NULL,
               agent TEXT,
               model TEXT,
               time_created INTEGER NOT NULL,
               time_updated INTEGER NOT NULL
             );
             CREATE TABLE session_message (
               id TEXT PRIMARY KEY,
               session_id TEXT NOT NULL,
               type TEXT NOT NULL,
               seq INTEGER NOT NULL,
               time_created INTEGER NOT NULL,
               time_updated INTEGER NOT NULL,
               data TEXT NOT NULL
             );
             CREATE INDEX session_message_session_type_seq_idx
               ON session_message (session_id, type, seq);
             CREATE TABLE session_part (
               message_id TEXT NOT NULL,
               session_id TEXT NOT NULL,
               ordinal INTEGER NOT NULL,
               type TEXT NOT NULL,
               call_id TEXT,
               time_created INTEGER NOT NULL,
               time_updated INTEGER NOT NULL,
               data TEXT NOT NULL,
               PRIMARY KEY (message_id, ordinal)
             );
             CREATE INDEX session_part_session_message_idx
               ON session_part (session_id, message_id, ordinal);
             CREATE TABLE job (
               notification_id TEXT PRIMARY KEY,
               id TEXT NOT NULL,
               session_id TEXT NOT NULL,
               child_session_id TEXT,
               kind TEXT NOT NULL,
               title TEXT,
               status TEXT NOT NULL,
               output TEXT,
               error TEXT,
               time_created INTEGER NOT NULL,
               time_updated INTEGER NOT NULL
             );
             CREATE INDEX job_session_idx ON job (session_id);",
        )
        .unwrap();
        conn
    }

    fn init_v1_db(path: &Path) -> Connection {
        let conn = Connection::open(path).unwrap();
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             CREATE TABLE project (
               id TEXT PRIMARY KEY,
               worktree TEXT NOT NULL,
               time_created INTEGER NOT NULL,
               time_updated INTEGER NOT NULL
             );
             CREATE TABLE session (
               id TEXT PRIMARY KEY,
               project_id TEXT NOT NULL,
               parent_id TEXT,
               directory TEXT NOT NULL,
               title TEXT,
               time_created INTEGER NOT NULL,
               time_updated INTEGER NOT NULL
             );
             CREATE TABLE message (
               id TEXT PRIMARY KEY,
               session_id TEXT NOT NULL,
               time_created INTEGER NOT NULL,
               time_updated INTEGER NOT NULL,
               data TEXT NOT NULL
             );
             CREATE TABLE part (
               id TEXT PRIMARY KEY,
               message_id TEXT NOT NULL,
               session_id TEXT NOT NULL,
               time_created INTEGER NOT NULL,
               time_updated INTEGER NOT NULL,
               data TEXT NOT NULL
             );
             CREATE INDEX part_session_idx ON part (session_id);",
        )
        .unwrap();
        conn
    }

    #[test]
    fn v2_in_place_updates_upsert_cleanly_with_diffs_verdicts_subagents_and_worktrees() {
        let tmp = tempfile::tempdir().unwrap();
        let main_repo = tmp.path().join("demo-repo");
        let worktree_dir = tmp.path().join("demo-worktree");
        std::fs::create_dir_all(main_repo.join(".git")).unwrap();
        std::fs::create_dir_all(&worktree_dir).unwrap();

        let db_path = tmp.path().join("opencode.db");
        let conn = init_v2_db(&db_path);
        let t0 = now_ms() - 5_000;

        conn.execute(
            "INSERT INTO project (id, worktree, vcs, name, time_created, time_updated)
             VALUES ('proj_1', ?1, 'git', 'demo', ?2, ?2)",
            params![main_repo.display().to_string(), t0],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO session_v2 (id, project_id, parent_id, slug, directory, title, version, agent, model, time_created, time_updated)
             VALUES ('ses_parent', 'proj_1', NULL, 'demo', ?1, 'Fix checkout', '2.4.0', 'build', '{\"providerID\":\"anthropic\",\"id\":\"claude-sonnet-4\"}', ?2, ?2)",
            params![main_repo.display().to_string(), t0],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO session_message (id, session_id, type, seq, time_created, time_updated, data)
             VALUES ('msg_1', 'ses_parent', 'assistant', 1, ?1, ?1, '{\"model\":{\"providerID\":\"anthropic\",\"id\":\"claude-sonnet-4\"}}')",
            params![t0],
        )
        .unwrap();

        let edit_running = serde_json::json!({
            "type": "tool",
            "id": "call_edit_1",
            "name": "edit",
            "state": {
                "status": "running",
                "input": { "path": "src/lib.rs", "oldString": "let x = 1;", "newString": "let x = 2;" },
                "metadata": {}
            },
            "time": { "created": t0, "ran": t0 + 10 }
        });
        conn.execute(
            "INSERT INTO session_part (message_id, session_id, ordinal, type, call_id, time_created, time_updated, data)
             VALUES ('msg_1', 'ses_parent', 0, 'tool', 'call_edit_1', ?1, ?2, ?3)",
            params![t0, t0 + 10, edit_running.to_string()],
        )
        .unwrap();

        let store = Store::ephemeral().unwrap();
        let mut rt = DbRuntimeState::default();
        let (n1, caught1) = drain_opencode_db_once(&db_path, &mut rt, &store).unwrap();
        assert_eq!(n1, 1);
        assert!(caught1);
        assert_eq!(
            store
                .find_by_call_id("call_edit_1")
                .unwrap()
                .unwrap()
                .event
                .verdict,
            Verdict::Running
        );

        let edit_done = serde_json::json!({
            "type": "tool",
            "id": "call_edit_1",
            "name": "edit",
            "state": {
                "status": "completed",
                "input": { "path": "src/lib.rs", "oldString": "let x = 1;", "newString": "let x = 2;" },
                "content": [{ "type": "text", "text": "Applied edit cleanly" }],
                "metadata": {
                    "files": [{
                        "file": "src/lib.rs",
                        "patch": "--- src/lib.rs\n+++ src/lib.rs\n@@ -1,1 +1,1 @@\n-let x = 1;\n+let x = 2;\n",
                        "status": "modified",
                        "additions": 1,
                        "deletions": 1
                    }]
                }
            },
            "time": { "created": t0, "ran": t0 + 10, "completed": t0 + 95 }
        });
        conn.execute(
            "UPDATE session_part SET time_updated = ?1, data = ?2 WHERE message_id = 'msg_1' AND ordinal = 0",
            params![t0 + 95, edit_done.to_string()],
        )
        .unwrap();
        let (n2, _) = drain_opencode_db_once(&db_path, &mut rt, &store).unwrap();
        assert_eq!(n2, 1);
        let updated = store.find_by_call_id("call_edit_1").unwrap().unwrap();
        assert_eq!(updated.event.verdict, Verdict::Ok);
        assert_eq!(updated.event.duration_ms, Some(85));
        assert_eq!(updated.input.as_ref().unwrap().kind, BlobKind::Diff);
        assert!(
            updated
                .input
                .as_ref()
                .unwrap()
                .content
                .contains("+let x = 2;")
        );
        assert_eq!(store.query(&QueryFilter::default()).unwrap().len(), 1);

        let t1 = t0 + 500;
        let shell_fail = serde_json::json!({
            "type": "tool",
            "id": "call_sh_1",
            "name": "shell",
            "state": {
                "status": "completed",
                "input": { "command": "OPENAI_API_KEY=sk-proj-1234567890abcdef1234567890abcdef cargo test" },
                "content": [{ "type": "text", "text": "test failed\nExit code: 101" }],
                "metadata": { "status": "exited", "exit": 101, "truncated": false }
            },
            "time": { "created": t1, "ran": t1, "completed": t1 + 420 }
        });
        let read_denied = serde_json::json!({
            "type": "tool",
            "id": "call_deny_1",
            "name": "read",
            "state": {
                "status": "error",
                "input": { "path": "/etc/shadow" },
                "error": { "type": "PermissionRejected", "message": "The user rejected permission for external_directory" }
            },
            "time": { "created": t1 + 10, "ran": t1 + 10, "completed": t1 + 15 }
        });
        let subagent_call = serde_json::json!({
            "type": "tool",
            "id": "call_sub_1",
            "name": "subagent",
            "state": {
                "status": "completed",
                "input": { "agent": "explorer", "description": "Audit tests" },
                "content": [{ "type": "text", "text": "Spawned child" }],
                "metadata": { "sessionID": "ses_child" }
            },
            "time": { "created": t1 + 20, "ran": t1 + 20, "completed": t1 + 30 }
        });
        for (ord, cid, ts, doc) in [
            (1, "call_sh_1", t1 + 420, shell_fail),
            (2, "call_deny_1", t1 + 15, read_denied),
            (3, "call_sub_1", t1 + 30, subagent_call),
        ] {
            conn.execute(
                "INSERT INTO session_part (message_id, session_id, ordinal, type, call_id, time_created, time_updated, data)
                 VALUES ('msg_1', 'ses_parent', ?1, 'tool', ?2, ?3, ?3, ?4)",
                params![ord, cid, ts, doc.to_string()],
            )
            .unwrap();
        }
        let user_shell = serde_json::json!({
            "shellID": "sh_user_1",
            "command": "git status",
            "status": "exited",
            "exit": 0,
            "output": { "output": "On branch main" },
            "time": { "created": t1 + 50, "completed": t1 + 90 }
        });
        conn.execute(
            "INSERT INTO session_message (id, session_id, type, seq, time_created, time_updated, data)
             VALUES ('msg_shell_1', 'ses_parent', 'shell', 2, ?1, ?2, ?3)",
            params![t1 + 50, t1 + 90, user_shell.to_string()],
        )
        .unwrap();
        conn.execute(
            "UPDATE session_v2 SET time_updated = ?1 WHERE id = 'ses_parent'",
            params![t1 + 420],
        )
        .unwrap();

        conn.execute(
            "INSERT INTO session_v2 (id, project_id, parent_id, slug, directory, title, version, agent, model, time_created, time_updated)
             VALUES ('ses_child', 'proj_1', 'ses_parent', 'child', ?1, 'Audit tests', '2.4.0', 'explorer', NULL, ?2, ?2)",
            params![worktree_dir.display().to_string(), t1 + 100],
        )
        .unwrap();
        let child_grep = serde_json::json!({
            "type": "tool",
            "id": "call_child_grep",
            "name": "grep",
            "state": {
                "status": "completed",
                "input": { "pattern": "unwrap" },
                "content": [{ "type": "text", "text": "src/main.rs:12" }]
            },
            "time": { "created": t1 + 110, "ran": t1 + 110, "completed": t1 + 125 }
        });
        conn.execute(
            "INSERT INTO session_part (message_id, session_id, ordinal, type, call_id, time_created, time_updated, data)
             VALUES ('msg_c1', 'ses_child', 0, 'tool', 'call_child_grep', ?1, ?2, ?3)",
            params![t1 + 110, t1 + 125, child_grep.to_string()],
        )
        .unwrap();

        let (n3, _) = drain_opencode_db_once(&db_path, &mut rt, &store).unwrap();
        assert_eq!(n3, 5);

        let sh = store.find_by_call_id("call_sh_1").unwrap().unwrap();
        assert_eq!(sh.event.verdict, Verdict::Failed);
        assert_eq!(sh.event.exit_code, Some(101));
        assert_eq!(sh.input.as_ref().unwrap().kind, BlobKind::Command);
        assert!(
            !sh.input
                .as_ref()
                .unwrap()
                .content
                .contains("sk-proj-123456")
        );
        assert!(sh.input.as_ref().unwrap().content.contains("[REDACTED:"));

        let deny = store.find_by_call_id("call_deny_1").unwrap().unwrap();
        assert_eq!(deny.event.verdict, Verdict::Denied);

        let child = store.find_by_call_id("call_child_grep").unwrap().unwrap();
        assert!(child.event.summary.starts_with("[subagent] grep:"));
        assert_eq!(child.event.parent_call_id.as_deref(), Some("call_sub_1"));
        let main_pid = ProjectScope::from_cwd(&main_repo).primary_id().unwrap();
        assert_eq!(child.event.project_id.as_deref(), Some(main_pid.as_str()));

        let ush = store.find_by_call_id("shell:sh_user_1").unwrap().unwrap();
        assert_eq!(ush.event.verdict, Verdict::Ok);

        let mut rt_restarted = DbRuntimeState::default();
        let _ = drain_opencode_db_once(&db_path, &mut rt_restarted, &store).unwrap();
        assert_eq!(store.query(&QueryFilter::default()).unwrap().len(), 6);
    }

    #[test]
    fn first_run_captures_newest_64_and_burst_over_256_loses_zero_events() {
        let tmp = tempfile::tempdir().unwrap();
        let db_path = tmp.path().join("opencode.db");
        let conn = init_v2_db(&db_path);
        let t0 = now_ms() - 600_000;

        conn.execute(
            "INSERT INTO session_v2 (id, project_id, parent_id, slug, directory, title, version, time_created, time_updated)
             VALUES ('s1', 'p1', NULL, 's1', ?1, 'Big', '2.4.0', ?2, ?3)",
            params![tmp.path().display().to_string(), t0, t0 + 120_000],
        )
        .unwrap();
        for i in 1..=120i64 {
            let ts = t0 + i * 1_000;
            let cid = format!("init_{i:03}");
            let doc = serde_json::json!({
                "type": "tool",
                "id": cid,
                "name": "shell",
                "state": { "status": "completed", "input": { "command": format!("echo {i}") }, "content": [{ "type": "text", "text": "ok" }], "metadata": { "exit": 0 } },
                "time": { "created": ts, "ran": ts, "completed": ts + 10 }
            });
            conn.execute(
                "INSERT INTO session_part (message_id, session_id, ordinal, type, call_id, time_created, time_updated, data)
                 VALUES ('m1', 's1', ?1, 'tool', ?2, ?3, ?4, ?5)",
                params![i, cid, ts, ts + 10, doc.to_string()],
            )
            .unwrap();
        }

        let store = Store::ephemeral().unwrap();
        let mut rt = DbRuntimeState::default();
        let (n1, caught1) = drain_opencode_db_once(&db_path, &mut rt, &store).unwrap();
        assert_eq!(n1, INITIAL_MAX_PARTS);
        assert!(caught1);
        let evs = store
            .query(&QueryFilter {
                limit: 200,
                ..Default::default()
            })
            .unwrap();
        let mut cids: Vec<&str> = evs.iter().filter_map(|e| e.call_id.as_deref()).collect();
        cids.sort();
        assert_eq!(cids.first().copied(), Some("init_057"));
        assert_eq!(cids.last().copied(), Some("init_120"));

        // Now burst 300 new parts (> BATCH_PART_LIMIT=256) into the same session!
        let b0 = t0 + 200_000;
        for i in 1..=300i64 {
            let ts = b0 + i * 100;
            let cid = format!("burst_{i:03}");
            let doc = serde_json::json!({
                "type": "tool",
                "id": cid,
                "name": "shell",
                "state": { "status": "completed", "input": { "command": format!("echo b{i}") }, "content": [{ "type": "text", "text": "ok" }], "metadata": { "exit": 0 } },
                "time": { "created": ts, "ran": ts, "completed": ts + 10 }
            });
            conn.execute(
                "INSERT INTO session_part (message_id, session_id, ordinal, type, call_id, time_created, time_updated, data)
                 VALUES ('m2', 's1', ?1, 'tool', ?2, ?3, ?4, ?5)",
                params![i, cid, ts, ts + 10, doc.to_string()],
            )
            .unwrap();
        }
        conn.execute(
            "UPDATE session_v2 SET time_updated = ?1 WHERE id = 's1'",
            params![b0 + 300 * 100 + 10],
        )
        .unwrap();

        let (_, caught2) = drain_opencode_db_once(&db_path, &mut rt, &store).unwrap();
        assert!(caught2);
        let all = store
            .query(&QueryFilter {
                limit: 500,
                ..Default::default()
            })
            .unwrap();
        let burst_count = all
            .iter()
            .filter(|e| {
                e.call_id
                    .as_deref()
                    .is_some_and(|c| c.starts_with("burst_"))
            })
            .count();
        assert_eq!(burst_count, 300, "burst >256 must lose ZERO events");
    }

    #[test]
    fn lingering_running_part_with_260_recent_parts_never_blinds_new_calls() {
        let tmp = tempfile::tempdir().unwrap();
        let db_path = tmp.path().join("opencode.db");
        let conn = init_v2_db(&db_path);
        let t0 = now_ms() - 300_000;

        conn.execute(
            "INSERT INTO session_v2 (id, project_id, parent_id, slug, directory, title, version, time_created, time_updated)
             VALUES ('s1', 'p1', NULL, 's1', ?1, 'Busy', '2.4.0', ?2, ?3)",
            params![tmp.path().display().to_string(), t0, t0 + 260_000],
        )
        .unwrap();
        let stuck = serde_json::json!({
            "type": "tool",
            "id": "stuck_1",
            "name": "shell",
            "state": { "status": "running", "input": { "command": "npm run dev" }, "metadata": {} },
            "time": { "created": t0 + 1_000, "ran": t0 + 1_000 }
        });
        conn.execute(
            "INSERT INTO session_part (message_id, session_id, ordinal, type, call_id, time_created, time_updated, data)
             VALUES ('m1', 's1', 1, 'tool', 'stuck_1', ?1, ?1, ?2)",
            params![t0 + 1_000, stuck.to_string()],
        )
        .unwrap();
        for i in 2..=260i64 {
            let ts = t0 + i * 1_000;
            let cid = format!("h_{i:03}");
            let doc = serde_json::json!({
                "type": "tool",
                "id": cid,
                "name": "read",
                "state": { "status": "completed", "input": { "path": format!("f{i}") }, "content": [{ "type": "text", "text": "ok" }] },
                "time": { "created": ts, "ran": ts, "completed": ts + 5 }
            });
            conn.execute(
                "INSERT INTO session_part (message_id, session_id, ordinal, type, call_id, time_created, time_updated, data)
                 VALUES ('m1', 's1', ?1, 'tool', ?2, ?3, ?4, ?5)",
                params![i, cid, ts, ts + 5, doc.to_string()],
            )
            .unwrap();
        }

        let store = Store::ephemeral().unwrap();
        let mut rt = DbRuntimeState::default();
        let _ = drain_opencode_db_once(&db_path, &mut rt, &store).unwrap();

        // Insert a brand-new failing tool call #261 and complete stuck_1 later.
        let ts_new = t0 + 265_000;
        let new_doc = serde_json::json!({
            "type": "tool",
            "id": "new_261",
            "name": "shell",
            "state": { "status": "completed", "input": { "command": "cargo test" }, "content": [{ "type": "text", "text": "FAIL\nExit code: 101" }], "metadata": { "exit": 101 } },
            "time": { "created": ts_new, "ran": ts_new, "completed": ts_new + 100 }
        });
        conn.execute(
            "INSERT INTO session_part (message_id, session_id, ordinal, type, call_id, time_created, time_updated, data)
             VALUES ('m2', 's1', 0, 'tool', 'new_261', ?1, ?2, ?3)",
            params![ts_new, ts_new + 100, new_doc.to_string()],
        )
        .unwrap();
        conn.execute(
            "UPDATE session_v2 SET time_updated = ?1 WHERE id = 's1'",
            params![ts_new + 100],
        )
        .unwrap();

        let (_, caught) = drain_opencode_db_once(&db_path, &mut rt, &store).unwrap();
        assert!(caught);
        let ev = store.find_by_call_id("new_261").unwrap().unwrap();
        assert_eq!(ev.event.verdict, Verdict::Failed);
        assert_eq!(ev.event.exit_code, Some(101));
    }

    #[test]
    fn mid_turn_restart_recovers_bg_job_and_subagent_parent_and_preserves_metadata() {
        let tmp = tempfile::tempdir().unwrap();
        let db_path = tmp.path().join("opencode.db");
        let conn = init_v2_db(&db_path);
        let t0 = now_ms() - 20_000;

        conn.execute(
            "INSERT INTO session_v2 (id, project_id, parent_id, slug, directory, title, version, agent, model, time_created, time_updated)
             VALUES ('ses_p', 'p1', NULL, 'p', ?1, 'Parent Title', '2.4.0', 'build', '{\"providerID\":\"anthropic\",\"id\":\"claude-sonnet-4\"}', ?2, ?3)",
            params![tmp.path().display().to_string(), t0, t0 + 5_010],
        )
        .unwrap();
        let bg = serde_json::json!({
            "type": "tool",
            "id": "call_bg_restart",
            "name": "shell",
            "state": {
                "status": "completed",
                "input": { "command": "cargo test --all", "background": true },
                "content": [{ "type": "text", "text": "bg" }],
                "metadata": { "status": "running", "shellID": "sh_r1" }
            },
            "time": { "created": t0, "ran": t0, "completed": t0 + 10 }
        });
        let sub = serde_json::json!({
            "type": "tool",
            "id": "call_sub_restart",
            "name": "subagent",
            "state": {
                "status": "completed",
                "input": { "agent": "explorer", "description": "Check" },
                "content": [{ "type": "text", "text": "ok" }],
                "metadata": { "sessionID": "ses_c" }
            },
            "time": { "created": t0 + 15, "ran": t0 + 15, "completed": t0 + 20 }
        });
        let other = serde_json::json!({
            "type": "tool",
            "id": "call_other",
            "name": "read",
            "state": { "status": "completed", "input": { "path": "README.md" }, "content": [{ "type": "text", "text": "hi" }] },
            "time": { "created": t0 + 5_000, "ran": t0 + 5_000, "completed": t0 + 5_010 }
        });
        for (ord, cid, ts, doc) in [
            (0, "call_bg_restart", t0 + 10, bg),
            (1, "call_sub_restart", t0 + 20, sub),
            (2, "call_other", t0 + 5_010, other),
        ] {
            conn.execute(
                "INSERT INTO session_part (message_id, session_id, ordinal, type, call_id, time_created, time_updated, data)
                 VALUES ('m1', 'ses_p', ?1, 'tool', ?2, ?3, ?3, ?4)",
                params![ord, cid, ts, doc.to_string()],
            )
            .unwrap();
        }

        let store = Store::ephemeral().unwrap();
        {
            let mut rt1 = DbRuntimeState::default();
            let _ = drain_opencode_db_once(&db_path, &mut rt1, &store).unwrap();
        }
        assert_eq!(
            store
                .find_by_call_id("call_bg_restart")
                .unwrap()
                .unwrap()
                .event
                .verdict,
            Verdict::Running
        );

        // Offline updates >5s later (> OVERLAP_MS=1000ms) while daemon is restarted.
        conn.execute(
            "INSERT INTO job (notification_id, id, session_id, child_session_id, kind, title, status, output, error, time_created, time_updated)
             VALUES ('n1', 'sh_r1', 'ses_p', NULL, 'shell', 'Build Job', 'completed', 'boom\nExit code: 2', NULL, ?1, ?2)",
            params![t0, t0 + 10_000],
        )
        .unwrap();
        conn.execute(
            "UPDATE session_v2 SET time_updated = ?1 WHERE id = 'ses_p'",
            params![t0 + 10_000],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO session_v2 (id, project_id, parent_id, slug, directory, title, version, agent, model, time_created, time_updated)
             VALUES ('ses_c', 'p1', 'ses_p', 'c', ?1, 'Child', '2.4.0', 'explorer', NULL, ?2, ?3)",
            params![tmp.path().display().to_string(), t0 + 10_100, t0 + 10_200],
        )
        .unwrap();
        let cg = serde_json::json!({
            "type": "tool",
            "id": "call_child_restart",
            "name": "grep",
            "state": { "status": "completed", "input": { "pattern": "TODO" }, "content": [{ "type": "text", "text": "a.rs:1" }] },
            "time": { "created": t0 + 10_150, "ran": t0 + 10_150, "completed": t0 + 10_200 }
        });
        conn.execute(
            "INSERT INTO session_part (message_id, session_id, ordinal, type, call_id, time_created, time_updated, data)
             VALUES ('mc1', 'ses_c', 0, 'tool', 'call_child_restart', ?1, ?2, ?3)",
            params![t0 + 10_150, t0 + 10_200, cg.to_string()],
        )
        .unwrap();

        // Completely fresh runtime state after restart!
        {
            let mut rt2 = DbRuntimeState::default();
            let _ = drain_opencode_db_once(&db_path, &mut rt2, &store).unwrap();
        }

        let bg_done = store.find_by_call_id("call_bg_restart").unwrap().unwrap();
        assert_eq!(bg_done.event.verdict, Verdict::Failed);
        assert_eq!(bg_done.event.exit_code, Some(2));
        assert_eq!(
            bg_done.event.ts_ms, t0,
            "must preserve original start ts_ms"
        );
        assert!(
            bg_done.event.summary.contains("cargo test --all"),
            "must preserve original command summary, got: {}",
            bg_done.event.summary
        );
        let meta = bg_done.event.metadata.as_ref().unwrap();
        assert_eq!(
            meta.get("model").and_then(Value::as_str),
            Some("anthropic/claude-sonnet-4")
        );
        assert_eq!(
            meta.get("agent_mode").and_then(Value::as_str),
            Some("build")
        );
        assert_eq!(
            meta.get("session_title").and_then(Value::as_str),
            Some("Parent Title")
        );

        let child = store
            .find_by_call_id("call_child_restart")
            .unwrap()
            .unwrap();
        assert_eq!(
            child.event.parent_call_id.as_deref(),
            Some("call_sub_restart")
        );
    }

    #[test]
    fn clean_wal_db_read_only_open_creates_zero_sidecars_and_works_in_0500_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let oc_dir = tmp.path().join("oc-ro");
        std::fs::create_dir_all(&oc_dir).unwrap();
        let db_path = oc_dir.join("opencode.db");
        {
            let conn = init_v2_db(&db_path);
            let t0 = now_ms();
            conn.execute(
                "INSERT INTO session_v2 (id, project_id, parent_id, slug, directory, title, version, time_created, time_updated)
                 VALUES ('s_ro', 'p1', NULL, 's', ?1, 'RO', '2.4.0', ?2, ?2)",
                params![tmp.path().display().to_string(), t0],
            )
            .unwrap();
            let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
        }
        for suf in ["-wal", "-shm"] {
            let p = PathBuf::from(format!("{}{}", db_path.display(), suf));
            let _ = std::fs::remove_file(p);
        }

        assert_eq!(count_opencode_sessions(&db_path), 1);
        let entries: Vec<String> = std::fs::read_dir(&oc_dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            entries,
            vec!["opencode.db"],
            "read-only count must never create -wal/-shm sidecars"
        );

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&oc_dir, std::fs::Permissions::from_mode(0o500)).unwrap();
            let count = count_opencode_sessions(&db_path);
            std::fs::set_permissions(&oc_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
            assert_eq!(count, 1, "read-only count must succeed inside 0500 dir");
        }
    }

    #[test]
    fn v1_schema_parses_bash_edit_and_uses_part_session_index() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("v1-repo");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        let db_path = tmp.path().join("opencode.db");
        let conn = init_v1_db(&db_path);
        let t0 = now_ms() - 2_000;

        conn.execute(
            "INSERT INTO project (id, worktree, time_created, time_updated) VALUES ('p1', ?1, ?2, ?2)",
            params![repo.display().to_string(), t0],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO session (id, project_id, parent_id, directory, title, time_created, time_updated)
             VALUES ('ses_v1', 'p1', NULL, ?1, 'Legacy V1', ?2, ?2)",
            params![repo.display().to_string(), t0],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO message (id, session_id, time_created, time_updated, data)
             VALUES ('msg_v1', 'ses_v1', ?1, ?1, '{\"providerID\":\"openai\",\"modelID\":\"gpt-5\"}')",
            params![t0],
        )
        .unwrap();
        let v1_bash = serde_json::json!({
            "type": "tool",
            "callID": "call_v1_bash",
            "tool": "bash",
            "state": {
                "status": "completed",
                "input": { "command": "cargo check" },
                "output": "Finished dev profile",
                "metadata": { "exit": 0 },
                "time": { "start": t0, "end": t0 + 310 }
            }
        });
        conn.execute(
            "INSERT INTO part (id, message_id, session_id, time_created, time_updated, data)
             VALUES ('prt_1', 'msg_v1', 'ses_v1', ?1, ?2, ?3)",
            params![t0, t0 + 310, v1_bash.to_string()],
        )
        .unwrap();

        let plan: String = conn
            .query_row(
                "EXPLAIN QUERY PLAN
                 SELECT id, message_id, time_created, time_updated, data
                 FROM part
                 WHERE session_id = 'ses_v1'
                   AND time_updated >= 0
                   AND json_extract(data, '$.type') = 'tool'
                 ORDER BY time_updated ASC
                 LIMIT 256",
                [],
                |r| r.get::<_, String>(3),
            )
            .unwrap();
        assert!(
            plan.contains("part_session_idx"),
            "V1 query must use part_session_idx, got: {plan}"
        );

        let store = Store::ephemeral().unwrap();
        let mut rt = DbRuntimeState::default();
        let (n, caught) = drain_opencode_db_once(&db_path, &mut rt, &store).unwrap();
        assert_eq!(n, 1);
        assert!(caught);
        let ev = store.find_by_call_id("call_v1_bash").unwrap().unwrap();
        assert_eq!(ev.event.tool_name.as_deref(), Some("bash"));
        assert_eq!(ev.event.verdict, Verdict::Ok);
        assert_eq!(ev.event.duration_ms, Some(310));
        assert_eq!(
            ev.event
                .metadata
                .as_ref()
                .and_then(|m| m.get("model"))
                .and_then(Value::as_str),
            Some("openai/gpt-5")
        );
    }

    #[test]
    fn v2_query_plan_uses_session_part_index_with_zero_full_scan() {
        let tmp = tempfile::tempdir().unwrap();
        let db_path = tmp.path().join("opencode.db");
        let conn = init_v2_db(&db_path);
        let plan: String = conn
            .query_row(
                "EXPLAIN QUERY PLAN
                 SELECT message_id, ordinal, call_id, time_created, time_updated, data
                 FROM session_part
                 WHERE session_id = 'ses_1'
                   AND type = 'tool'
                   AND time_updated >= 0
                 ORDER BY time_updated DESC, ordinal DESC
                 LIMIT 64",
                [],
                |r| r.get::<_, String>(3),
            )
            .unwrap();
        assert!(
            plan.contains("session_part_session_message_idx"),
            "V2 query must use session_part_session_message_idx, got: {plan}"
        );
    }

    #[test]
    fn discovers_channel_dbs_bounded_rejects_symlinks_and_strips_jsonc() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("opencode.db"), b"db").unwrap();
        std::fs::write(tmp.path().join("opencode-local.db"), b"db").unwrap();
        std::fs::write(tmp.path().join("opencode-dev.db"), b"db").unwrap();
        std::fs::write(tmp.path().join("opencode.db-wal"), b"wal").unwrap();
        std::fs::write(tmp.path().join("opencode.db-shm"), b"shm").unwrap();
        std::fs::write(tmp.path().join("random.db"), b"other").unwrap();

        let found = discover_opencode_db_paths_in(tmp.path());
        assert_eq!(found.len(), MAX_WATCHED_DBS);
        assert_eq!(
            found[0].file_name().and_then(|n| n.to_str()),
            Some("opencode.db")
        );

        let cfg = tmp.path().join("opencode.jsonc");
        std::fs::write(
            &cfg,
            r#"{
              // Line comment with "https://example.com"
              "$schema": "https://opencode.ai/config.json",
              /* Block comment */
              "mcp": {
                "github": {
                  "type": "local",
                  "command": ["tt", "mcp-proxy", "--name", "github", "--", "npx", "-y", "gh-mcp"],
                },
                "remote-docs": {
                  "type": "remote",
                  "url": "https://docs.example.com/mcp",
                },
              },
            }"#,
        )
        .unwrap();
        assert_eq!(inspect_opencode_mcp_config(&cfg), Some((2, 1)));
        assert_eq!(
            inspect_opencode_mcp_config_detailed(&cfg),
            Some((2, 1, 1, 1))
        );

        #[cfg(unix)]
        {
            let link = tmp.path().join("link.jsonc");
            std::os::unix::fs::symlink(&cfg, &link).unwrap();
            assert_eq!(
                inspect_opencode_mcp_config(&link),
                None,
                "symlink config must be rejected"
            );
        }
    }

    #[test]
    fn handles_empty_unknown_schema_and_timeout_or_aborted_verdicts() {
        let tmp = tempfile::tempdir().unwrap();
        let empty_db = tmp.path().join("opencode.db");
        let conn = Connection::open(&empty_db).unwrap();
        conn.execute_batch("CREATE TABLE unrelated (id INTEGER PRIMARY KEY);")
            .unwrap();
        drop(conn);

        let store = Store::ephemeral().unwrap();
        let mut rt = DbRuntimeState::default();
        assert_eq!(
            drain_opencode_db_once(&empty_db, &mut rt, &store).unwrap(),
            (0, true)
        );
        assert_eq!(count_opencode_sessions(&empty_db), 0);

        let timeout_meta = serde_json::json!({ "timeout": true, "exit": 124 })
            .as_object()
            .unwrap()
            .clone();
        assert_eq!(
            classify_opencode_status("completed", Some(&timeout_meta), None, "", Some(124), false),
            (HostStatus::Timeout, Some(true))
        );
        let aborted_err = serde_json::json!({ "type": "aborted", "message": "User stopped turn" });
        assert_eq!(
            classify_opencode_status(
                "error",
                None,
                Some(&aborted_err),
                "User stopped turn",
                None,
                false
            ),
            (HostStatus::Cancelled, Some(true))
        );
    }

    #[tokio::test]
    async fn watcher_retries_after_sqlite_busy_and_watches_channel_db_wal_rotation() {
        let tmp = tempfile::tempdir().unwrap();
        let data_dir = tmp.path().join("opencode-data");
        std::fs::create_dir_all(&data_dir).unwrap();
        let db_path = data_dir.join("opencode-local.db");
        let conn = init_v2_db(&db_path);
        let t0 = now_ms() - 1_000;
        conn.execute(
            "INSERT INTO session_v2 (id, project_id, parent_id, slug, directory, title, version, time_created, time_updated)
             VALUES ('s_ch', 'p1', NULL, 'ch', ?1, 'Channel', '2.4.0', ?2, ?2)",
            params![tmp.path().display().to_string(), t0],
        )
        .unwrap();

        let store = Store::ephemeral().unwrap();
        let (stop_tx, stop_rx) = watch::channel(false);
        let handle = spawn_opencode_db_watcher(
            OpenCodeWatchTarget::DataDir(data_dir),
            store.clone(),
            stop_rx,
        )
        .unwrap();

        tokio::time::sleep(Duration::from_millis(200)).await;

        // Hold an exclusive transaction across >150ms busy_timeout, commit a part, then checkpoint WAL.
        conn.execute_batch("BEGIN EXCLUSIVE;").unwrap();
        let doc1 = serde_json::json!({
            "type": "tool",
            "id": "call_busy_ch_1",
            "name": "shell",
            "state": { "status": "completed", "input": { "command": "echo ch1" }, "content": [{ "type": "text", "text": "ch1" }], "metadata": { "exit": 0 } },
            "time": { "created": t0 + 100, "ran": t0 + 100, "completed": t0 + 120 }
        });
        conn.execute(
            "INSERT INTO session_part (message_id, session_id, ordinal, type, call_id, time_created, time_updated, data)
             VALUES ('m_ch', 's_ch', 0, 'tool', 'call_busy_ch_1', ?1, ?2, ?3)",
            params![t0 + 100, t0 + 120, doc1.to_string()],
        )
        .unwrap();
        conn.execute(
            "UPDATE session_v2 SET time_updated = ?1 WHERE id = 's_ch'",
            params![t0 + 120],
        )
        .unwrap();
        tokio::time::sleep(Duration::from_millis(350)).await;
        conn.execute_batch("COMMIT;").unwrap();

        let mut found1 = false;
        for _ in 0..30 {
            if store.find_by_call_id("call_busy_ch_1").unwrap().is_some() {
                found1 = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(80)).await;
        }
        assert!(found1, "channel DB must recover after SQLITE_BUSY");

        // Force WAL truncate checkpoint + post-rotation write.
        let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
        let doc2 = serde_json::json!({
            "type": "tool",
            "id": "call_post_rot_2",
            "name": "shell",
            "state": { "status": "completed", "input": { "command": "echo rot" }, "content": [{ "type": "text", "text": "rot" }], "metadata": { "exit": 0 } },
            "time": { "created": t0 + 500, "ran": t0 + 500, "completed": t0 + 550 }
        });
        conn.execute(
            "INSERT INTO session_part (message_id, session_id, ordinal, type, call_id, time_created, time_updated, data)
             VALUES ('m_ch', 's_ch', 1, 'tool', 'call_post_rot_2', ?1, ?2, ?3)",
            params![t0 + 500, t0 + 550, doc2.to_string()],
        )
        .unwrap();
        conn.execute(
            "UPDATE session_v2 SET time_updated = ?1 WHERE id = 's_ch'",
            params![t0 + 550],
        )
        .unwrap();

        let mut found2 = false;
        for _ in 0..30 {
            if store.find_by_call_id("call_post_rot_2").unwrap().is_some() {
                found2 = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(80)).await;
        }
        assert!(found2, "watcher must survive WAL truncate/rotation");

        let _ = stop_tx.send(true);
        tokio::time::timeout(Duration::from_secs(2), handle)
            .await
            .expect("opencode watcher must exit promptly on shutdown")
            .unwrap();
    }

    #[test]
    fn first_run_prefers_newest_session_over_older_busy_session() {
        let tmp = tempfile::tempdir().unwrap();
        let db_path = tmp.path().join("opencode.db");
        let conn = init_v2_db(&db_path);
        let t_now = now_ms();
        let t_old = t_now - 3_600_000;
        let dir_s = tmp.path().display().to_string();

        conn.execute(
            "INSERT INTO session_v2 (id, project_id, parent_id, slug, directory, title, version, time_created, time_updated)
             VALUES ('ses_old', 'p1', NULL, 'old', ?1, 'Old', '2.4.0', ?2, ?2)",
            params![dir_s, t_old],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO session_v2 (id, project_id, parent_id, slug, directory, title, version, time_created, time_updated)
             VALUES ('ses_now', 'p1', NULL, 'now', ?1, 'Active Now', '2.4.0', ?2, ?2)",
            params![dir_s, t_now],
        )
        .unwrap();
        for i in 1..=70i64 {
            let t = t_old - 10_000 + i * 10;
            let doc = serde_json::json!({
                "type": "tool", "id": format!("old_{i:03}"), "name": "shell",
                "state": { "status": "completed", "input": { "command": format!("echo old {i}") }, "metadata": { "exit": 0 } },
                "time": { "created": t, "ran": t, "completed": t + 1 }
            });
            conn.execute(
                "INSERT INTO session_part (message_id, session_id, ordinal, type, call_id, time_created, time_updated, data)
                 VALUES (?1, 'ses_old', 0, 'tool', ?2, ?3, ?3, ?4)",
                params![format!("m_old_{i:03}"), format!("old_{i:03}"), t, doc.to_string()],
            )
            .unwrap();
        }
        for i in 1..=5i64 {
            let t = t_now - 500 + i * 50;
            let doc = serde_json::json!({
                "type": "tool", "id": format!("now_{i:03}"), "name": "shell",
                "state": { "status": "completed", "input": { "command": format!("cargo test {i}") }, "metadata": { "exit": 101 } },
                "time": { "created": t, "ran": t, "completed": t + 10 }
            });
            conn.execute(
                "INSERT INTO session_part (message_id, session_id, ordinal, type, call_id, time_created, time_updated, data)
                 VALUES (?1, 'ses_now', 0, 'tool', ?2, ?3, ?3, ?4)",
                params![format!("m_now_{i:03}"), format!("now_{i:03}"), t, doc.to_string()],
            )
            .unwrap();
        }

        let store = Store::ephemeral().unwrap();
        let mut rt = DbRuntimeState::default();
        let (ingested, caught_up) = drain_opencode_db_once(&db_path, &mut rt, &store).unwrap();
        assert_eq!(ingested, INITIAL_MAX_PARTS);
        assert!(caught_up);
        for i in 1..=5 {
            let ev = store.find_by_call_id(&format!("now_{i:03}")).unwrap();
            assert!(
                ev.is_some(),
                "active session call now_{i:03} must never be starved by older busy session"
            );
            assert_eq!(ev.unwrap().event.verdict, Verdict::Failed);
        }
    }

    #[test]
    fn same_millisecond_burst_over_256_drops_zero_parts_and_uses_index() {
        let tmp = tempfile::tempdir().unwrap();
        let db_path = tmp.path().join("opencode.db");
        let conn = init_v2_db(&db_path);
        let t0 = now_ms() - 5_000;
        let dir_s = tmp.path().display().to_string();

        conn.execute(
            "INSERT INTO session_v2 (id, project_id, parent_id, slug, directory, title, version, time_created, time_updated)
             VALUES ('ses_ms', 'p1', NULL, 'ms', ?1, 'SameMs', '2.4.0', ?2, ?2)",
            params![dir_s, t0],
        )
        .unwrap();
        let seed = serde_json::json!({
            "type": "tool", "id": "seed_ms", "name": "shell",
            "state": { "status": "completed", "input": { "command": "echo seed" }, "metadata": { "exit": 0 } },
            "time": { "created": t0, "ran": t0, "completed": t0 + 1 }
        });
        conn.execute(
            "INSERT INTO session_part (message_id, session_id, ordinal, type, call_id, time_created, time_updated, data)
             VALUES ('m_seed', 'ses_ms', 0, 'tool', 'seed_ms', ?1, ?1, ?2)",
            params![t0, seed.to_string()],
        )
        .unwrap();

        let store = Store::ephemeral().unwrap();
        let mut rt = DbRuntimeState::default();
        let _ = drain_opencode_db_once(&db_path, &mut rt, &store).unwrap();

        let t_same = now_ms();
        for i in 1..=300i64 {
            let doc = serde_json::json!({
                "type": "tool", "id": format!("same_{i:03}"), "name": "shell",
                "state": { "status": "completed", "input": { "command": format!("echo {i}") }, "metadata": { "exit": 0 } },
                "time": { "created": t_same, "ran": t_same, "completed": t_same }
            });
            conn.execute(
                "INSERT INTO session_part (message_id, session_id, ordinal, type, call_id, time_created, time_updated, data)
                 VALUES (?1, 'ses_ms', 0, 'tool', ?2, ?3, ?3, ?4)",
                params![format!("ms_{i:03}"), format!("same_{i:03}"), t_same, doc.to_string()],
            )
            .unwrap();
        }
        conn.execute(
            "UPDATE session_v2 SET time_updated = ?1 WHERE id = 'ses_ms'",
            params![t_same],
        )
        .unwrap();

        let (ingested, caught_up) = drain_opencode_db_once(&db_path, &mut rt, &store).unwrap();
        assert_eq!(
            ingested, 300,
            "all 300 same-ms parts must drain in one tick"
        );
        assert!(caught_up);
        assert!(rt.pending_cursors.is_empty());
        assert!(store.find_by_call_id("same_300").unwrap().is_some());

        // Verify tuple keyset continuation query still uses `session_part_session_message_idx`.
        let mut stmt = conn
            .prepare(
                "EXPLAIN QUERY PLAN
                 SELECT message_id, ordinal, call_id, time_created, time_updated, data
                 FROM session_part
                 WHERE session_id = 'ses_ms'
                   AND type = 'tool'
                   AND (time_updated > 1 OR (time_updated = 1 AND (message_id > 'm' OR (message_id = 'm' AND ordinal > 0))))
                 ORDER BY time_updated ASC, message_id ASC, ordinal ASC
                 LIMIT 256",
            )
            .unwrap();
        let plans: Vec<String> = stmt
            .query_map([], |r| r.get::<_, String>(3))
            .unwrap()
            .flatten()
            .collect();
        assert!(
            plans
                .iter()
                .any(|p| p.contains("session_part_session_message_idx")),
            "keyset pagination must use session_part_session_message_idx: {plans:?}"
        );
    }

    #[test]
    fn restart_after_non_newest_session_part_never_rewinds_checkpoint_or_drops_events() {
        let tmp = tempfile::tempdir().unwrap();
        let db_path = tmp.path().join("opencode.db");
        let conn = init_v2_db(&db_path);
        let now = now_ms();
        let t_old = now - 3_600_000;
        let t_a = now - 200_000;
        let t_b = now - 190_000;
        let dir_s = tmp.path().display().to_string();

        conn.execute(
            "INSERT INTO session_v2 (id, project_id, parent_id, slug, directory, title, version, time_created, time_updated)
             VALUES ('ses_old', 'p1', NULL, 'old', ?1, 'Old', '2.4.0', ?2, ?2)",
            params![dir_s, t_old],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO session_v2 (id, project_id, parent_id, slug, directory, title, version, time_created, time_updated)
             VALUES ('ses_a', 'p1', NULL, 'a', ?1, 'A', '2.4.0', ?2, ?2)",
            params![dir_s, t_a],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO session_v2 (id, project_id, parent_id, slug, directory, title, version, time_created, time_updated)
             VALUES ('ses_b', 'p1', NULL, 'b', ?1, 'B', '2.4.0', ?2, ?2)",
            params![dir_s, t_b],
        )
        .unwrap();
        for i in 1..=70i64 {
            let doc = serde_json::json!({
                "type": "tool", "id": format!("old_{i:03}"), "name": "shell",
                "state": { "status": "completed", "input": { "command": format!("echo old {i}") }, "metadata": { "exit": 0 } },
                "time": { "created": t_old + i, "ran": t_old + i, "completed": t_old + i + 1 }
            });
            conn.execute(
                "INSERT INTO session_part (message_id, session_id, ordinal, type, call_id, time_created, time_updated, data)
                 VALUES (?1, 'ses_old', 0, 'tool', ?2, ?3, ?3, ?4)",
                params![format!("mo_{i:03}"), format!("old_{i:03}"), t_old + i, doc.to_string()],
            )
            .unwrap();
        }
        let mk = |cid: &str, t: i64| {
            serde_json::json!({
                "type": "tool", "id": cid, "name": "shell",
                "state": { "status": "completed", "input": { "command": format!("echo {cid}") }, "metadata": { "exit": 0 } },
                "time": { "created": t, "ran": t, "completed": t + 1 }
            })
            .to_string()
        };
        conn.execute(
            "INSERT INTO session_part VALUES ('ma0', 'ses_a', 0, 'tool', 'a_0', ?1, ?1, ?2)",
            params![t_a, mk("a_0", t_a)],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO session_part VALUES ('mb0', 'ses_b', 0, 'tool', 'b_0', ?1, ?1, ?2)",
            params![t_b, mk("b_0", t_b)],
        )
        .unwrap();

        let store = Store::ephemeral().unwrap();
        let cp_key = checkpoint_key_path(&db_path);
        {
            let mut rt1 = DbRuntimeState::default();
            let _ = drain_opencode_db_once(&db_path, &mut rt1, &store).unwrap();
            // Secondary session `ses_a` writes a_1 130s later WITHOUT bumping `session_v2.time_updated`.
            let t_a1 = t_b + 130_000;
            conn.execute(
                "INSERT INTO session_part VALUES ('ma1', 'ses_a', 0, 'tool', 'a_1', ?1, ?1, ?2)",
                params![t_a1, mk("a_1", t_a1)],
            )
            .unwrap();
            let _ = drain_opencode_db_once(&db_path, &mut rt1, &store).unwrap();
        }
        let cp1 = store.load_checkpoint(&cp_key).unwrap().unwrap().offset;
        assert_eq!(cp1, (t_b + 130_000) as u64);

        // Cold restart after a_2 lands on `ses_a`: checkpoint MUST NOT rewind and a_2 MUST be captured.
        let t_a2 = t_b + 135_000;
        conn.execute(
            "INSERT INTO session_part VALUES ('ma2', 'ses_a', 0, 'tool', 'a_2', ?1, ?1, ?2)",
            params![t_a2, mk("a_2", t_a2)],
        )
        .unwrap();
        {
            let mut rt2 = DbRuntimeState::default();
            let _ = drain_opencode_db_once(&db_path, &mut rt2, &store).unwrap();
        }
        let cp2 = store.load_checkpoint(&cp_key).unwrap().unwrap().offset;
        assert!(cp2 >= cp1, "checkpoint must never rewind: {cp1} -> {cp2}");
        assert!(store.find_by_call_id("a_2").unwrap().is_some());
    }

    #[test]
    fn same_tick_bg_shell_and_long_running_bg_job_over_1h_settle_cleanly() {
        let tmp = tempfile::tempdir().unwrap();
        let db_path = tmp.path().join("opencode.db");
        let conn = init_v2_db(&db_path);
        let now = now_ms();
        let t_a = now - 7_200_000; // 2 hours ago
        let dir_s = tmp.path().display().to_string();

        // 1) Same-tick backgrounded shell + completed job must preserve command summary & metadata.
        conn.execute(
            "INSERT INTO session_v2 (id, project_id, parent_id, slug, directory, title, version, agent, model, time_created, time_updated)
             VALUES ('ses_same', 'p1', NULL, 'same', ?1, 'Same Tick', '2.4.0', 'build', '{\"providerID\":\"anthropic\",\"id\":\"claude-sonnet-4\"}', ?2, ?3)",
            params![dir_s, now - 2_000, now],
        )
        .unwrap();
        let same_part = serde_json::json!({
            "type": "tool", "id": "call_same_tick", "name": "shell",
            "state": {
                "status": "completed",
                "input": { "command": "cargo test --workspace" },
                "content": [{ "type": "text", "text": "bg started" }],
                "metadata": { "status": "running", "shellID": "sh_same" }
            },
            "time": { "created": now - 2_000, "ran": now - 2_000, "completed": now - 1_500 }
        });
        conn.execute(
            "INSERT INTO session_part VALUES ('m_same', 'ses_same', 0, 'tool', 'call_same_tick', ?1, ?2, ?3)",
            params![now - 2_000, now - 1_500, same_part.to_string()],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO job (notification_id, id, session_id, child_session_id, kind, title, status, output, error, time_created, time_updated)
             VALUES ('n_same', 'sh_same', 'ses_same', NULL, 'shell', 'bg', 'error', 'Exit code: 2', 'boom', ?1, ?2)",
            params![now - 2_000, now],
        )
        .unwrap();

        // 2) Long-running background job in `ses_old_bg` started 2h ago.
        conn.execute(
            "INSERT INTO session_v2 (id, project_id, parent_id, slug, directory, title, version, agent, model, time_created, time_updated)
             VALUES ('ses_old_bg', 'p1', NULL, 'oldbg', ?1, 'LongBg', '2.4.0', 'build', NULL, ?2, ?2)",
            params![dir_s, t_a],
        )
        .unwrap();
        let old_part = serde_json::json!({
            "type": "tool", "id": "call_long_bg", "name": "shell",
            "state": {
                "status": "completed",
                "input": { "command": "long-train.sh" },
                "content": [{ "type": "text", "text": "bg" }],
                "metadata": { "status": "running", "shellID": "sh_long" }
            },
            "time": { "created": t_a, "ran": t_a, "completed": t_a + 100 }
        });
        conn.execute(
            "INSERT INTO session_part VALUES ('m_oldbg', 'ses_old_bg', 0, 'tool', 'call_long_bg', ?1, ?2, ?3)",
            params![t_a, t_a + 100, old_part.to_string()],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO job (notification_id, id, session_id, child_session_id, kind, title, status, output, error, time_created, time_updated)
             VALUES ('n_long', 'sh_long', 'ses_old_bg', NULL, 'shell', 'long', 'running', NULL, NULL, ?1, ?2)",
            params![t_a, t_a + 100],
        )
        .unwrap();

        let store = Store::ephemeral().unwrap();
        let mut rt = DbRuntimeState::default();
        let _ = drain_opencode_db_once(&db_path, &mut rt, &store).unwrap();

        // Verify same-tick bg shell kept original command summary & rich metadata!
        let same_ev = store.find_by_call_id("call_same_tick").unwrap().unwrap();
        assert_eq!(same_ev.event.verdict, Verdict::Failed);
        assert_eq!(same_ev.event.exit_code, Some(2));
        assert!(
            same_ev.event.summary.contains("cargo test --workspace"),
            "same-tick job completion must preserve original command summary: {}",
            same_ev.event.summary
        );
        let meta = same_ev.event.metadata.unwrap();
        assert_eq!(meta["model"], "anthropic/claude-sonnet-4");
        assert_eq!(meta["agent_mode"], "build");
        assert_eq!(meta["session_title"], "Same Tick");

        // Verify `call_long_bg` starts Running, then settles >2h later even without bumping `session_v2.time_updated`!
        assert_eq!(
            store
                .find_by_call_id("call_long_bg")
                .unwrap()
                .unwrap()
                .event
                .verdict,
            Verdict::Running
        );
        conn.execute(
            "UPDATE job SET status = 'error', output = 'OOM\nExit code: 137', time_updated = ?1 WHERE id = 'sh_long'",
            params![now + 5_000],
        )
        .unwrap();
        let _ = drain_opencode_db_once(&db_path, &mut rt, &store).unwrap();
        let settled = store.find_by_call_id("call_long_bg").unwrap().unwrap();
        assert_eq!(settled.event.verdict, Verdict::Failed);
        assert_eq!(settled.event.exit_code, Some(137));
    }

    #[test]
    fn verdict_distinguishes_os_eacces_from_user_denial_and_never_false_greens_interrupted_job() {
        let tmp = tempfile::tempdir().unwrap();
        let db_path = tmp.path().join("opencode.db");
        let conn = init_v2_db(&db_path);
        let now = now_ms();
        let dir_s = tmp.path().display().to_string();

        conn.execute(
            "INSERT INTO session_v2 (id, project_id, parent_id, slug, directory, title, version, time_created, time_updated)
             VALUES ('sv', 'p1', NULL, 'v', ?1, 'Verdicts', '2.4.0', ?2, ?2)",
            params![dir_s, now],
        )
        .unwrap();
        let cases = [
            (
                "m1",
                "call_eacces",
                serde_json::json!({
                    "type": "tool", "id": "call_eacces", "name": "read",
                    "state": { "status": "error", "input": { "filePath": "/etc/shadow" }, "error": "EACCES: permission denied, open '/etc/shadow'" },
                    "time": { "created": now - 400, "ran": now - 400, "completed": now - 390 }
                }),
            ),
            (
                "m2",
                "call_ssh",
                serde_json::json!({
                    "type": "tool", "id": "call_ssh", "name": "shell",
                    "state": { "status": "error", "input": { "command": "git push" }, "error": "Permission denied (publickey)." },
                    "time": { "created": now - 300, "ran": now - 300, "completed": now - 290 }
                }),
            ),
            (
                "m3",
                "call_user_deny",
                serde_json::json!({
                    "type": "tool", "id": "call_user_deny", "name": "shell",
                    "state": { "status": "error", "input": { "command": "rm -rf /" }, "error": "The user rejected permission to use this specific tool call." },
                    "time": { "created": now - 200, "ran": now - 200, "completed": now - 190 }
                }),
            ),
            (
                "m4",
                "call_bg_int",
                serde_json::json!({
                    "type": "tool", "id": "call_bg_int", "name": "shell",
                    "state": { "status": "completed", "input": { "command": "sleep 999" }, "metadata": { "status": "running", "shellID": "sh_int" } },
                    "time": { "created": now - 100, "ran": now - 100, "completed": now - 90 }
                }),
            ),
            (
                "m5",
                "call_bg_unk",
                serde_json::json!({
                    "type": "tool", "id": "call_bg_unk", "name": "shell",
                    "state": { "status": "completed", "input": { "command": "watch" }, "metadata": { "status": "running", "shellID": "sh_unk" } },
                    "time": { "created": now - 80, "ran": now - 80, "completed": now - 70 }
                }),
            ),
        ];
        for (mid, cid, doc) in cases {
            conn.execute(
                "INSERT INTO session_part VALUES (?1, 'sv', 0, 'tool', ?2, ?3, ?3, ?4)",
                params![mid, cid, now - 50, doc.to_string()],
            )
            .unwrap();
        }
        conn.execute(
            "INSERT INTO job (notification_id, id, session_id, child_session_id, kind, title, status, output, error, time_created, time_updated)
             VALUES ('n1', 'sh_int', 'sv', NULL, 'shell', 'bg', 'interrupted', NULL, NULL, ?1, ?2)",
            params![now - 100, now],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO job (notification_id, id, session_id, child_session_id, kind, title, status, output, error, time_created, time_updated)
             VALUES ('n2', 'sh_unk', 'sv', NULL, 'shell', 'bg', 'orphaned', NULL, NULL, ?1, ?2)",
            params![now - 80, now],
        )
        .unwrap();

        let store = Store::ephemeral().unwrap();
        let mut rt = DbRuntimeState::default();
        let _ = drain_opencode_db_once(&db_path, &mut rt, &store).unwrap();

        assert_eq!(
            store
                .find_by_call_id("call_eacces")
                .unwrap()
                .unwrap()
                .event
                .verdict,
            Verdict::Failed
        );
        assert_eq!(
            store
                .find_by_call_id("call_ssh")
                .unwrap()
                .unwrap()
                .event
                .verdict,
            Verdict::Failed
        );
        assert_eq!(
            store
                .find_by_call_id("call_user_deny")
                .unwrap()
                .unwrap()
                .event
                .verdict,
            Verdict::Denied
        );
        assert_eq!(
            store
                .find_by_call_id("call_bg_int")
                .unwrap()
                .unwrap()
                .event
                .verdict,
            Verdict::Cancelled
        );
        assert_eq!(
            store
                .find_by_call_id("call_bg_unk")
                .unwrap()
                .unwrap()
                .event
                .verdict,
            Verdict::Failed
        );
    }

    #[test]
    fn first_run_job_correlation_matches_newest_parts_without_orphan_overflow() {
        let tmp = tempfile::tempdir().unwrap();
        let db_path = tmp.path().join("opencode.db");
        let conn = init_v2_db(&db_path);
        let now = now_ms();
        let dir_s = tmp.path().display().to_string();

        conn.execute(
            "INSERT INTO session_v2 (id, project_id, parent_id, slug, directory, title, version, time_created, time_updated)
             VALUES ('s_jobs', 'p1', NULL, 'j', ?1, 'ManyJobs', '2.4.0', ?2, ?3)",
            params![dir_s, now - 10_000, now],
        )
        .unwrap();
        for i in 1..=100i64 {
            let t = now - 10_000 + i * 50;
            let doc = serde_json::json!({
                "type": "tool", "id": format!("jcall_{i:03}"), "name": "shell",
                "state": { "status": "completed", "input": { "command": format!("job {i}") }, "metadata": { "status": "running", "shellID": format!("sh_{i:03}") } },
                "time": { "created": t, "ran": t, "completed": t + 1 }
            });
            conn.execute(
                "INSERT INTO session_part VALUES (?1, 's_jobs', 0, 'tool', ?2, ?3, ?4, ?5)",
                params![
                    format!("mj_{i:03}"),
                    format!("jcall_{i:03}"),
                    t,
                    t + 1,
                    doc.to_string()
                ],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO job (notification_id, id, session_id, child_session_id, kind, title, status, output, error, time_created, time_updated)
                 VALUES (?1, ?2, 's_jobs', NULL, 'shell', 'bg', 'completed', 'Exit code: 0', NULL, ?3, ?4)",
                params![format!("nj_{i:03}"), format!("sh_{i:03}"), t, t + 5],
            )
            .unwrap();
        }

        let store = Store::ephemeral().unwrap();
        let mut rt = DbRuntimeState::default();
        let _ = drain_opencode_db_once(&db_path, &mut rt, &store).unwrap();

        let all = store
            .query(&QueryFilter {
                source_name: Some("opencode".into()),
                limit: 200,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(
            all.len(),
            INITIAL_MAX_PARTS,
            "first run must not leak excluded historical jobs past INITIAL_MAX_PARTS"
        );
        assert!(store.find_by_call_id("jcall_001").unwrap().is_none());
        let j100 = store.find_by_call_id("jcall_100").unwrap().unwrap();
        assert_eq!(
            j100.event.verdict,
            Verdict::Ok,
            "newest completed background job jcall_100 must settle cleanly on first run"
        );
    }
}
