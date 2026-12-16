//! Zero-mutation, strictly read-only, indexed incremental SQLite WAL watcher
//! for Hermes (`NousResearch/hermes-agent`, `~/.hermes/state.db` and active
//! named profiles under `~/.hermes/profiles/<name>/state.db`).
//!
//! Spec: `docs/specs/hermes.md` (instantiated from `docs/specs/AGENT_ADAPTER_SPEC.md`).
//!
//! Key guarantees:
//! - Opens via shared `sqlite_watch::open_sqlite_read_only` (`mode=ro&immutable=1`
//!   when no existing non-empty `-shm` is present, 0-byte `-shm` SIGBUS guard,
//!   symlink rejection on `.db`/`-wal`/`-shm`, 150ms busy timeout, 0 idle FDs,
//!   zero `-wal`/`-shm` creation when idle).
//! - Dynamic schema sniffing via `sqlite_master` + `PRAGMA table_info(...)` works
//!   seamlessly across both `schema_version = 1` and modern `SCHEMA_VERSION = 35+`.
//! - Pure `O(log N)` primary-key seeks (`WHERE id > ?1 ORDER BY id ASC LIMIT 256`)
//!   and bounded first-run seeding (`MAX(0, max_id - 512)`) — zero full-table scans.
//! - Live `Running` -> terminal upsert without hooks thanks to Hermes's
//!   persist-before-execute invariant, plus indexed cold-restart backfill for
//!   mid-turn completions and genuine subagent lineage correlation.

use crate::{
    event::{
        BlobKind, EventKind, HostStatus, NewEvent, RawBlob, SourceKind, now_ms, sanitize_summary,
    },
    ingest::sessions::{
        parse_rfc3339_ms,
        sqlite_watch::{
            StampGate, is_sqlite_busy, map_sqlite_io_err, open_sqlite_read_only,
            spawn_sqlite_wal_watcher, wal_path_for,
        },
    },
    platform,
    scope::ProjectScope,
    store::{SessionCheckpoint, Store},
};
use rusqlite::{Connection, OptionalExtension, params, types::ValueRef};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    io::{self, Read},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, SystemTime},
};
use tokio::sync::watch;

const MAX_WATCHED_DBS: usize = 3;
const INITIAL_TAIL_ID_WINDOW: u64 = 512;
const INITIAL_MAX_EVENTS: usize = 64;
const BATCH_MSG_LIMIT: i64 = 256;
const MAX_PASSES_PER_TICK: usize = 4;
const MAX_PENDING_CALLS: usize = 512;
const MAX_SUBAGENT_LINKS: usize = 256;
const MAX_JSON_BYTES: usize = 4 * 1024 * 1024;
const MAX_CONFIG_BYTES: usize = 1024 * 1024;
const RECENT_DB_WINDOW: Duration = Duration::from_secs(24 * 3600);
const CONTENT_JSON_PREFIX: &str = "\0json:";

/// Explicit single SQLite database override (`HERMES_DB_PATH`).
fn explicit_hermes_db_path() -> Option<PathBuf> {
    std::env::var_os("HERMES_DB_PATH")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// Platform default Hermes root directory (respecting `HERMES_HOME` and
/// `HERMES_DATA_DIR_SUFFIX`, matching upstream `hermes_constants.py`).
pub fn default_hermes_home_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("HERMES_HOME").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(dir));
    }
    let suffix = std::env::var("HERMES_DATA_DIR_SUFFIX").unwrap_or_default();
    #[cfg(unix)]
    {
        platform::home_dir()
            .ok()
            .map(|h| h.join(format!(".hermes{suffix}")))
    }
    #[cfg(windows)]
    {
        let folder = format!("hermes{suffix}");
        if let Some(local) = std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()) {
            return Some(PathBuf::from(local).join(&folder));
        }
        platform::home_dir()
            .ok()
            .map(|h| h.join("AppData\\Local").join(&folder))
    }
}

fn is_regular_non_symlink(path: &Path) -> bool {
    std::fs::symlink_metadata(path)
        .map(|m| !m.file_type().is_symlink() && m.is_file())
        .unwrap_or(false)
}

fn is_dir_non_symlink(path: &Path) -> bool {
    std::fs::symlink_metadata(path)
        .map(|m| !m.file_type().is_symlink() && m.is_dir())
        .unwrap_or(false)
}

fn db_activity_mtime(db_path: &Path) -> SystemTime {
    let db_mtime = std::fs::symlink_metadata(db_path)
        .ok()
        .and_then(|m| m.modified().ok())
        .unwrap_or(SystemTime::UNIX_EPOCH);
    let wal_mtime = std::fs::symlink_metadata(wal_path_for(db_path))
        .ok()
        .filter(|m| !m.file_type().is_symlink() && m.is_file())
        .and_then(|m| m.modified().ok())
        .unwrap_or(SystemTime::UNIX_EPOCH);
    db_mtime.max(wal_mtime)
}

/// Discover active Hermes profile home directories (default + active non-tombstoned
/// named profiles under `<root>/profiles/<name>`). Preserves operator-owned symlinked
/// `HERMES_HOME` roots while still rejecting symlinked `profiles/` entries, DBs, and configs.
fn discover_hermes_profile_homes_in(home: &Path) -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    let root_profile = infer_profile_name_from_home(home);
    if home.is_dir() {
        out.push((root_profile, home.to_path_buf()));
    }
    let profiles_dir = home.join("profiles");
    if !is_dir_non_symlink(&profiles_dir) {
        return out;
    }
    let deleted_dir = profiles_dir.join(".deleted");
    let Ok(entries) = std::fs::read_dir(&profiles_dir) else {
        return out;
    };
    let mut named: Vec<(String, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() || !ft.is_dir() {
            continue;
        }
        let name = entry.file_name();
        let name_s = name.to_string_lossy();
        if name_s.is_empty() || name_s.starts_with('.') {
            continue;
        }
        // Skip tombstoned profiles awaiting deletion (`profiles/.deleted/<name>`).
        if deleted_dir.join(&name).exists() {
            continue;
        }
        named.push((name_s.into_owned(), entry.path()));
    }
    named.sort_by(|a, b| a.0.cmp(&b.0));
    out.extend(named);
    out
}

fn infer_profile_name_from_home(home: &Path) -> String {
    if let Some(parent) = home.parent()
        && parent.file_name().and_then(|n| n.to_str()) == Some("profiles")
        && let Some(name) = home.file_name().and_then(|n| n.to_str())
        && !name.is_empty()
    {
        return name.to_string();
    }
    "default".to_string()
}

fn infer_profile_name_from_db(db_path: &Path) -> String {
    db_path
        .parent()
        .map(infer_profile_name_from_home)
        .unwrap_or_else(|| "default".to_string())
}

/// Discover up to `MAX_WATCHED_DBS` regular non-symlink Hermes `state.db` files
/// across `<home>/state.db` and `<home>/profiles/<name>/state.db`.
pub fn discover_hermes_db_paths() -> Vec<PathBuf> {
    if let Some(explicit) = explicit_hermes_db_path() {
        return if is_regular_non_symlink(&explicit) {
            vec![explicit]
        } else {
            Vec::new()
        };
    }
    let Some(home) = default_hermes_home_dir() else {
        return Vec::new();
    };
    discover_hermes_db_paths_in(&home)
}

fn discover_hermes_db_paths_in(home: &Path) -> Vec<PathBuf> {
    let now = SystemTime::now();
    let default_db = home.join("state.db");
    let primary =
        is_regular_non_symlink(&default_db).then(|| (db_activity_mtime(&default_db), default_db));

    let mut others: Vec<(SystemTime, PathBuf)> = Vec::new();
    for (_, p_home) in discover_hermes_profile_homes_in(home) {
        if p_home == home {
            continue;
        }
        let db = p_home.join("state.db");
        if is_regular_non_symlink(&db) {
            others.push((db_activity_mtime(&db), db));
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

/// Discover active Hermes `config.yaml` files (default + active named profiles)
/// for read-only MCP config discovery in `tt doctor`.
pub fn default_hermes_config_paths() -> Vec<(String, PathBuf)> {
    if let Some(explicit) = explicit_hermes_db_path() {
        if let Some(parent) = explicit.parent() {
            let cfg = parent.join("config.yaml");
            if is_regular_non_symlink(&cfg) {
                let label = format_hermes_mcp_label(&infer_profile_name_from_home(parent));
                return vec![(label, cfg)];
            }
        }
        return Vec::new();
    }
    let Some(home) = default_hermes_home_dir() else {
        return Vec::new();
    };
    default_hermes_config_paths_in(&home)
}

fn default_hermes_config_paths_in(home: &Path) -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    for (profile, p_home) in discover_hermes_profile_homes_in(home) {
        let cfg = p_home.join("config.yaml");
        if is_regular_non_symlink(&cfg) {
            out.push((format_hermes_mcp_label(&profile), cfg));
        }
    }
    out
}

fn format_hermes_mcp_label(profile: &str) -> String {
    if profile == "default" {
        "Hermes".to_string()
    } else {
        format!("Hermes ({profile})")
    }
}

/// Read-only, symlink-safe, size-bounded inspection of Hermes's `mcp_servers:`
/// section in `config.yaml` (zero extra YAML dependencies), returning `(total, wrapped)`.
pub fn inspect_hermes_mcp_config(path: &Path) -> Option<(usize, usize)> {
    inspect_hermes_mcp_config_detailed(path).map(|(total, wrapped, _, _)| (total, wrapped))
}

/// Detailed read-only inspection of Hermes's `mcp_servers:` returning
/// `(total, wrapped, stdio, http)` so `tt doctor` distinguishes stdio vs. HTTP/URL servers.
pub fn inspect_hermes_mcp_config_detailed(path: &Path) -> Option<(usize, usize, usize, usize)> {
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
    parse_hermes_mcp_servers_yaml(&raw)
}

/// Lightweight indentation-aware YAML scanner for top-level `mcp_servers:`.
/// Counts configured server mappings, how many invoke `mcp-proxy` as the first
/// element of direct-child `args` (or second element of a list `command`), and
/// splits stdio vs. HTTP/URL entries.
fn parse_hermes_mcp_servers_yaml(raw: &str) -> Option<(usize, usize, usize, usize)> {
    let text = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let mut in_section = false;
    let mut server_indent: Option<usize> = None;
    let mut field_indent: Option<usize> = None;
    let mut block_scalar_indent: Option<usize> = None;
    let mut in_args_list: Option<(usize, bool)> = None; // (args_key_indent, expecting_first_item)
    let mut total = 0usize;
    let mut wrapped = 0usize;
    let mut stdio = 0usize;
    let mut http = 0usize;
    let mut current_server_wrapped = false;
    let mut current_has_command = false;
    let mut current_has_url = false;
    let mut has_open_server = false;

    let finalize_server = |has_open: bool,
                           is_wrapped: bool,
                           has_cmd: bool,
                           has_url: bool,
                           wrapped_cnt: &mut usize,
                           stdio_cnt: &mut usize,
                           http_cnt: &mut usize| {
        if !has_open {
            return;
        }
        if !has_cmd && has_url {
            *http_cnt += 1;
        } else {
            *stdio_cnt += 1;
            if is_wrapped {
                *wrapped_cnt += 1;
            }
        }
    };

    for raw_line in text.lines() {
        let line_no_cr = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        let indent = line_no_cr
            .bytes()
            .take_while(|&b| b == b' ' || b == b'\t')
            .count();
        let trimmed = line_no_cr[indent..].trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some(bs_indent) = block_scalar_indent {
            if indent > bs_indent {
                continue;
            }
            block_scalar_indent = None;
        }

        let cleaned = strip_yaml_inline_comment(trimmed);
        if cleaned.is_empty() {
            continue;
        }

        if !in_section {
            if let Some((key, val)) = split_yaml_mapping_line(cleaned) {
                let v = val.trim();
                if is_yaml_block_scalar_indicator(v) {
                    block_scalar_indent = Some(indent);
                    continue;
                }
                if indent == 0 && unquote_yaml_scalar(key) == "mcp_servers" {
                    if v.is_empty() {
                        in_section = true;
                    } else if v == "{}" || v == "null" || v == "~" {
                        return Some((0, 0, 0, 0));
                    } else if v.starts_with('{') && v.ends_with('}') {
                        return Some(parse_inline_mcp_flow_map(v));
                    } else {
                        return Some((0, 0, 0, 0));
                    }
                }
            }
            continue;
        }

        // Inside `mcp_servers:` section.
        if indent == 0 || cleaned == "---" || cleaned == "..." {
            break;
        }

        let srv_indent = match server_indent {
            Some(i) => i,
            None => {
                if cleaned.starts_with("- ") {
                    break;
                }
                server_indent = Some(indent);
                indent
            }
        };

        if indent < srv_indent {
            break;
        }

        if indent == srv_indent {
            finalize_server(
                has_open_server,
                current_server_wrapped,
                current_has_command,
                current_has_url,
                &mut wrapped,
                &mut stdio,
                &mut http,
            );
            in_args_list = None;
            field_indent = None;
            current_server_wrapped = false;
            current_has_command = false;
            current_has_url = false;
            has_open_server = false;

            if let Some((_, val)) = split_yaml_mapping_line(cleaned) {
                let v = val.trim();
                if v != "null" && v != "~" {
                    total += 1;
                    has_open_server = true;
                    if v.starts_with('{') && v.ends_with('}') {
                        let (is_wrapped, has_cmd, has_url) = inspect_flow_entry(v);
                        current_server_wrapped = is_wrapped;
                        current_has_command = has_cmd;
                        current_has_url = has_url;
                    }
                }
            }
            continue;
        }

        if !has_open_server {
            continue;
        }

        // Track direct child field indent inside this server entry so nested keys
        // (e.g., `env: { args: ["mcp-proxy"] }`) are never mistaken for server `args`/`command`.
        let direct_field_indent = match field_indent {
            Some(fi) => fi,
            None => {
                field_indent = Some(indent);
                indent
            }
        };

        // Inside a server entry (`indent > srv_indent`).
        if let Some((args_indent, expecting_first)) = in_args_list {
            let is_seq_item = cleaned.starts_with("- ") || cleaned == "-";
            if indent > args_indent || (indent == args_indent && is_seq_item) {
                if is_seq_item && expecting_first {
                    let item = cleaned.strip_prefix('-').unwrap_or("").trim();
                    if unquote_yaml_scalar(item) == "mcp-proxy" {
                        current_server_wrapped = true;
                    }
                    in_args_list = Some((args_indent, false));
                }
                continue;
            } else {
                in_args_list = None;
            }
        }

        if let Some((key, val)) = split_yaml_mapping_line(cleaned) {
            let k = unquote_yaml_scalar(key);
            let v = val.trim();
            if is_yaml_block_scalar_indicator(v) {
                block_scalar_indent = Some(indent);
                continue;
            }
            if indent != direct_field_indent {
                continue;
            }
            if k == "args" {
                if v.is_empty() {
                    in_args_list = Some((indent, true));
                } else if v.starts_with('[') && v.ends_with(']') {
                    let items = split_yaml_flow_items(&v[1..v.len() - 1]);
                    if items
                        .first()
                        .is_some_and(|s| unquote_yaml_scalar(s.trim()) == "mcp-proxy")
                    {
                        current_server_wrapped = true;
                    }
                }
            } else if k == "command" {
                current_has_command = true;
                if v.starts_with('[') && v.ends_with(']') {
                    let items = split_yaml_flow_items(&v[1..v.len() - 1]);
                    if items
                        .get(1)
                        .is_some_and(|s| unquote_yaml_scalar(s.trim()) == "mcp-proxy")
                    {
                        current_server_wrapped = true;
                    }
                }
            } else if matches!(
                k,
                "url" | "server_url" | "serverUrl" | "http_url" | "httpUrl"
            ) && !v.is_empty()
            {
                current_has_url = true;
            }
        }
    }

    finalize_server(
        has_open_server,
        current_server_wrapped,
        current_has_command,
        current_has_url,
        &mut wrapped,
        &mut stdio,
        &mut http,
    );

    if in_section {
        Some((total, wrapped, stdio, http))
    } else {
        None
    }
}

fn strip_yaml_inline_comment(line: &str) -> &str {
    let bytes = line.as_bytes();
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    for (i, &b) in bytes.iter().enumerate() {
        if in_double {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_double = false;
            }
            continue;
        }
        if in_single {
            if b == b'\'' {
                in_single = false;
            }
            continue;
        }
        match b {
            b'"' => in_double = true,
            b'\'' => in_single = true,
            b'#' if i == 0 || bytes[i - 1].is_ascii_whitespace() => {
                return line[..i].trim_end();
            }
            _ => {}
        }
    }
    line.trim_end()
}

fn split_yaml_mapping_line(line: &str) -> Option<(&str, &str)> {
    if line.starts_with("- ") || line == "-" {
        return None;
    }
    let bytes = line.as_bytes();
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    for (i, &b) in bytes.iter().enumerate() {
        if in_double {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_double = false;
            }
            continue;
        }
        if in_single {
            if b == b'\'' {
                in_single = false;
            }
            continue;
        }
        match b {
            b'"' => in_double = true,
            b'\'' => in_single = true,
            b':' if i + 1 == bytes.len() || bytes[i + 1].is_ascii_whitespace() => {
                let key = line[..i].trim();
                if key.is_empty() {
                    return None;
                }
                return Some((key, &line[i + 1..]));
            }
            _ => {}
        }
    }
    None
}

fn unquote_yaml_scalar(s: &str) -> &str {
    let t = s.trim();
    if t.len() >= 2
        && ((t.starts_with('"') && t.ends_with('"')) || (t.starts_with('\'') && t.ends_with('\'')))
    {
        &t[1..t.len() - 1]
    } else {
        t
    }
}

fn is_yaml_block_scalar_indicator(v: &str) -> bool {
    let mut chars = v.chars();
    if !matches!(chars.next(), Some('|' | '>')) {
        return false;
    }
    let rest: &str = chars.as_str();
    if rest.is_empty() {
        return true;
    }
    // YAML 1.2 block scalar headers allow optional chomping (`-`/`+`) and
    // explicit indentation digit (`1`..=`9`) in either order (e.g. `|-`, `|2`, `|-2`, `>2+`).
    let mut seen_chomp = false;
    let mut seen_digit = false;
    for ch in rest.chars() {
        match ch {
            '-' | '+' if !seen_chomp => seen_chomp = true,
            '1'..='9' if !seen_digit => seen_digit = true,
            _ => return false,
        }
    }
    true
}

fn split_yaml_flow_items(inner: &str) -> Vec<&str> {
    let mut items = Vec::new();
    let bytes = inner.as_bytes();
    let mut start = 0usize;
    let mut depth = 0usize;
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    for (i, &b) in bytes.iter().enumerate() {
        if in_double {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_double = false;
            }
            continue;
        }
        if in_single {
            if b == b'\'' {
                in_single = false;
            }
            continue;
        }
        match b {
            b'"' => in_double = true,
            b'\'' => in_single = true,
            b'{' | b'[' => depth += 1,
            b'}' | b']' => depth = depth.saturating_sub(1),
            b',' if depth == 0 => {
                let seg = inner[start..i].trim();
                if !seg.is_empty() {
                    items.push(seg);
                }
                start = i + 1;
            }
            _ => {}
        }
    }
    let tail = inner[start..].trim();
    if !tail.is_empty() {
        items.push(tail);
    }
    items
}

fn parse_inline_mcp_flow_map(flow: &str) -> (usize, usize, usize, usize) {
    let inner = flow
        .strip_prefix('{')
        .and_then(|s| s.strip_suffix('}'))
        .unwrap_or("")
        .trim();
    if inner.is_empty() {
        return (0, 0, 0, 0);
    }
    let mut total = 0usize;
    let mut wrapped = 0usize;
    let mut stdio = 0usize;
    let mut http = 0usize;
    for item in split_yaml_flow_items(inner) {
        if let Some((_, val)) = split_yaml_mapping_line(item) {
            let v = val.trim();
            if v != "null" && v != "~" {
                total += 1;
                let (is_wrapped, has_cmd, has_url) = inspect_flow_entry(v);
                if !has_cmd && has_url {
                    http += 1;
                } else {
                    stdio += 1;
                    if is_wrapped {
                        wrapped += 1;
                    }
                }
            }
        }
    }
    (total, wrapped, stdio, http)
}

fn inspect_flow_entry(entry_flow: &str) -> (bool, bool, bool) {
    let inner = entry_flow
        .strip_prefix('{')
        .and_then(|s| s.strip_suffix('}'))
        .unwrap_or("")
        .trim();
    let mut wrapped = false;
    let mut has_command = false;
    let mut has_url = false;
    for field in split_yaml_flow_items(inner) {
        if let Some((k, v)) = split_yaml_mapping_line(field) {
            let key = unquote_yaml_scalar(k);
            let val = v.trim();
            if key == "args" && val.starts_with('[') && val.ends_with(']') {
                let args = split_yaml_flow_items(&val[1..val.len() - 1]);
                if args
                    .first()
                    .is_some_and(|a| unquote_yaml_scalar(a.trim()) == "mcp-proxy")
                {
                    wrapped = true;
                }
            } else if key == "command" {
                has_command = true;
                if val.starts_with('[') && val.ends_with(']') {
                    let cmd = split_yaml_flow_items(&val[1..val.len() - 1]);
                    if cmd
                        .get(1)
                        .is_some_and(|a| unquote_yaml_scalar(a.trim()) == "mcp-proxy")
                    {
                        wrapped = true;
                    }
                }
            } else if matches!(
                key,
                "url" | "server_url" | "serverUrl" | "http_url" | "httpUrl"
            ) && !val.is_empty()
            {
                has_url = true;
            }
        }
    }
    (wrapped, has_command, has_url)
}

/// Strictly read-only session count for `tt doctor` (0 idle FDs, never creates `-wal`/`-shm`).
pub fn count_hermes_sessions(db_path: &Path) -> usize {
    let Ok(conn) = open_sqlite_read_only(db_path, 100) else {
        return 0;
    };
    if !has_hermes_tables(&conn).unwrap_or(false) {
        return 0;
    }
    conn.query_row("SELECT COUNT(*) FROM sessions", [], |r| r.get::<_, i64>(0))
        .ok()
        .map(|n| n.max(0) as usize)
        .unwrap_or(0)
}

fn has_hermes_tables(conn: &Connection) -> rusqlite::Result<bool> {
    let mut stmt = conn.prepare(
        "SELECT name FROM sqlite_master
         WHERE type = 'table' AND name IN ('sessions', 'messages')",
    )?;
    let mut found = HashSet::new();
    for row in stmt.query_map([], |r| r.get::<_, String>(0))? {
        found.insert(row?);
    }
    Ok(found.contains("sessions") && found.contains("messages"))
}

#[derive(Clone, Copy, Debug, Default)]
struct HermesSchemaCols {
    session_cwd: bool,
    session_git_branch: bool,
    session_git_repo_root: bool,
    session_profile_name: bool,
    session_created_source: bool,
    session_title: bool,
    session_model: bool,
    session_model_config: bool,
    session_parent_id: bool,
    msg_effect_disposition: bool,
}

fn inspect_schema_cols(conn: &Connection) -> rusqlite::Result<HermesSchemaCols> {
    let mut cols = HermesSchemaCols::default();

    let mut s_stmt = conn.prepare("PRAGMA table_info(sessions)")?;
    for row in s_stmt.query_map([], |r| r.get::<_, String>(1))? {
        match row?.as_str() {
            "cwd" => cols.session_cwd = true,
            "git_branch" => cols.session_git_branch = true,
            "git_repo_root" => cols.session_git_repo_root = true,
            "profile_name" => cols.session_profile_name = true,
            "created_source" => cols.session_created_source = true,
            "title" => cols.session_title = true,
            "model" => cols.session_model = true,
            "model_config" => cols.session_model_config = true,
            "parent_session_id" => cols.session_parent_id = true,
            _ => {}
        }
    }

    let mut m_stmt = conn.prepare("PRAGMA table_info(messages)")?;
    for row in m_stmt.query_map([], |r| r.get::<_, String>(1))? {
        if row?.as_str() == "effect_disposition" {
            cols.msg_effect_disposition = true;
        }
    }

    Ok(cols)
}

#[derive(Clone, Debug)]
struct HermesSessionMeta {
    source: String,
    profile_name: Option<String>,
    cwd: Option<String>,
    git_branch: Option<String>,
    git_repo_root: Option<String>,
    title: Option<String>,
    model: Option<String>,
    parent_session_id: Option<String>,
    is_subagent: bool,
    subagent_id: Option<String>,
    worktree_path: Option<String>,
    scope: ProjectScope,
}

#[derive(Clone, Debug)]
struct PendingToolCall {
    tool_name: String,
    args: Value,
    start_ts_ms: i64,
}

#[derive(Default)]
struct DbRuntimeState {
    needs_continuation: bool,
    pending_calls: HashMap<(String, String), PendingToolCall>,
    /// `(parent_session_id, subagent_id) -> delegate_task call_id`
    subagent_to_parent_call: HashMap<(String, String), String>,
    /// `child_session_id -> delegate_task call_id`
    child_session_to_parent_call: HashMap<String, String>,
    /// `parent_session_id -> latest delegate_task call_id` (covers synchronous/joined children
    /// that execute before the parent's `delegate_task` result row lands).
    latest_delegate_call: HashMap<String, String>,
}

impl DbRuntimeState {
    fn remember_pending(&mut self, session_id: String, call_id: String, call: PendingToolCall) {
        if self.pending_calls.len() >= MAX_PENDING_CALLS {
            self.pending_calls.clear();
        }
        self.pending_calls.insert((session_id, call_id), call);
    }

    fn remember_subagent_link(
        &mut self,
        parent_session_id: String,
        subagent_id: String,
        call_id: String,
    ) {
        if self.subagent_to_parent_call.len() >= MAX_SUBAGENT_LINKS {
            self.subagent_to_parent_call.clear();
        }
        self.subagent_to_parent_call
            .insert((parent_session_id, subagent_id), call_id);
    }

    fn remember_child_session_link(&mut self, child_session_id: String, call_id: String) {
        if self.child_session_to_parent_call.len() >= MAX_SUBAGENT_LINKS {
            self.child_session_to_parent_call.clear();
        }
        self.child_session_to_parent_call
            .insert(child_session_id, call_id);
    }

    fn remember_latest_delegate(&mut self, parent_session_id: String, call_id: String) {
        if self.latest_delegate_call.len() >= MAX_SUBAGENT_LINKS {
            self.latest_delegate_call.clear();
        }
        self.latest_delegate_call.insert(parent_session_id, call_id);
    }
}

/// Target mode for the Hermes watcher: either an explicit single DB file
/// (`HERMES_DB_PATH`) or a Hermes home root (`HERMES_HOME` / `~/.hermes`).
#[derive(Clone, Debug)]
pub enum HermesWatchTarget {
    ExplicitDb(PathBuf),
    HomeDir(PathBuf),
}

impl HermesWatchTarget {
    pub fn resolve_default() -> Option<Self> {
        if let Some(db) = explicit_hermes_db_path() {
            return Some(Self::ExplicitDb(db));
        }
        default_hermes_home_dir().map(Self::HomeDir)
    }

    pub fn display_root(&self) -> PathBuf {
        match self {
            Self::ExplicitDb(p) => p.clone(),
            Self::HomeDir(d) => d.join("state.db"),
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
            Self::HomeDir(d) => discover_hermes_db_paths_in(d),
        }
    }

    fn watch_parent_dirs(&self, dbs: &[PathBuf]) -> Vec<PathBuf> {
        let mut dirs = Vec::new();
        let mut push_unique = |p: PathBuf| {
            if !dirs.contains(&p) {
                dirs.push(p);
            }
        };
        match self {
            Self::ExplicitDb(p) => {
                if let Some(parent) = p.parent() {
                    push_unique(parent.to_path_buf());
                }
            }
            Self::HomeDir(home) => {
                // Canonicalize operator-owned symlinked `HERMES_HOME` so `sqlite_watch`
                // can attach non-recursive OS watches on the real root directory.
                let real_home = std::fs::symlink_metadata(home)
                    .ok()
                    .filter(|m| m.file_type().is_symlink())
                    .and_then(|_| home.canonicalize().ok())
                    .unwrap_or_else(|| home.clone());
                push_unique(real_home.clone());
                let profiles = real_home.join("profiles");
                if is_dir_non_symlink(&profiles) {
                    push_unique(profiles);
                }
                for db in dbs {
                    if let Some(parent) = db.parent() {
                        let real_parent = parent
                            .canonicalize()
                            .unwrap_or_else(|_| parent.to_path_buf());
                        push_unique(real_parent);
                    }
                }
            }
        }
        dirs
    }
}

/// Spawn a strictly read-only, indexed incremental watcher over Hermes's
/// SQLite WAL database(s) (`0` FDs dormant, <= 14 FDs active on macOS / <= 12
/// on Linux worst-case across 3 active profiles, `0` idle SQLite handles).
pub fn spawn_hermes_db_watcher(
    target: HermesWatchTarget,
    store: Arc<Store>,
    shutdown: watch::Receiver<bool>,
) -> io::Result<tokio::task::JoinHandle<()>> {
    let mut states: HashMap<PathBuf, (StampGate, DbRuntimeState)> = HashMap::new();
    spawn_sqlite_wal_watcher(
        "hermes db",
        move || {
            let dbs = target.resolve_dbs();
            let parents = target.watch_parent_dirs(&dbs);
            (parents, dbs)
        },
        move |dbs| {
            let active_set: HashSet<&PathBuf> = dbs.iter().collect();
            states.retain(|p, _| active_set.contains(p));
            let mut needs_retry = false;
            for db_path in dbs {
                let (gate, state) = states.entry(db_path.clone()).or_default();
                let force = state.needs_continuation;
                let retry = gate.drain_if_changed(db_path, force, || {
                    let res = drain_hermes_db_once(db_path, state, &store);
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

#[derive(Debug)]
struct RawMessageRow {
    id: i64,
    session_id: String,
    role: String,
    content: Option<String>,
    tool_call_id: Option<String>,
    tool_calls: Option<String>,
    tool_name: Option<String>,
    timestamp_ms: i64,
    effect_disposition: Option<String>,
}

/// Strictly read-only, bounded `O(log N)` drain of new rows from one Hermes `state.db`.
/// Returns `(ingested_count, caught_up)` and drops the SQLite connection immediately (0 idle FDs).
fn drain_hermes_db_once(
    db_path: &Path,
    state: &mut DbRuntimeState,
    store: &Store,
) -> io::Result<(usize, bool)> {
    let meta = std::fs::symlink_metadata(db_path)?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Ok((0, true));
    }
    let identity = platform::file_identity(&meta);
    let canon = db_path
        .canonicalize()
        .unwrap_or_else(|_| db_path.to_path_buf());
    let cp_key = PathBuf::from(format!("hermes-db://{}", canon.display()));
    let fallback_profile = infer_profile_name_from_db(db_path);

    let conn = open_sqlite_read_only(db_path, 150)?;

    let has_tables = match has_hermes_tables(&conn) {
        Ok(b) => b,
        Err(e) if is_sqlite_busy(&e) => return Err(map_sqlite_io_err("hermes schema", e)),
        Err(_) => return Ok((0, true)),
    };
    if !has_tables {
        return Ok((0, true));
    }

    let cols = match inspect_schema_cols(&conn) {
        Ok(c) => c,
        Err(e) if is_sqlite_busy(&e) => return Err(map_sqlite_io_err("hermes table_info", e)),
        Err(_) => return Ok((0, true)),
    };

    let max_id: i64 = match conn.query_row("SELECT COALESCE(MAX(id), 0) FROM messages", [], |r| {
        r.get::<_, i64>(0)
    }) {
        Ok(n) => n,
        Err(e) if is_sqlite_busy(&e) => return Err(map_sqlite_io_err("hermes max_id", e)),
        Err(_) => return Ok((0, true)),
    };
    if max_id <= 0 {
        return Ok((0, true));
    }

    let loaded = store
        .load_checkpoint(&cp_key)
        .ok()
        .flatten()
        .filter(|cp| (cp.dev, cp.ino) == identity && cp.offset <= max_id as u64);

    let is_first_run = loaded.is_none();
    let mut cursor_id: u64 = match loaded {
        Some(cp) => cp.offset,
        None => (max_id as u64).saturating_sub(INITIAL_TAIL_ID_WINDOW),
    };

    let mut drain_sessions: HashMap<String, HermesSessionMeta> = HashMap::new();
    let mut ingested_total = 0usize;
    let mut caught_up = false;

    let passes = if is_first_run { 1 } else { MAX_PASSES_PER_TICK };
    let batch_limit = if is_first_run {
        INITIAL_TAIL_ID_WINDOW as i64
    } else {
        BATCH_MSG_LIMIT
    };

    for _ in 0..passes {
        let rows = match fetch_messages_after(&conn, cols, cursor_id as i64, batch_limit) {
            Ok(r) => r,
            Err(e) if is_sqlite_busy(&e) => {
                caught_up = false;
                break;
            }
            Err(_) => {
                caught_up = true;
                break;
            }
        };
        if rows.is_empty() {
            caught_up = true;
            break;
        }
        let fetched = rows.len();
        if let Some(last) = rows.last()
            && last.id as u64 > cursor_id
        {
            cursor_id = last.id as u64;
        }

        let mut events = build_events_for_rows(
            &conn,
            cols,
            &fallback_profile,
            &rows,
            &mut drain_sessions,
            state,
            store,
        );
        if is_first_run && events.len() > INITIAL_MAX_EVENTS {
            let drop_n = events.len() - INITIAL_MAX_EVENTS;
            events.drain(..drop_n);
        }

        if !events.is_empty() {
            ingested_total += events.len();
            let _ = store.ingest_batch(events);
        }

        if (fetched as i64) < batch_limit {
            caught_up = true;
            break;
        }
    }

    // Drop SQLite handle immediately before persisting checkpoint (0 idle FDs!).
    drop(conn);

    let _ = store.save_checkpoint(
        &cp_key,
        &SessionCheckpoint {
            dev: identity.0,
            ino: identity.1,
            offset: cursor_id,
            session_id: None,
            cwd: None,
        },
    );

    Ok((ingested_total, caught_up))
}

fn fetch_messages_after(
    conn: &Connection,
    cols: HermesSchemaCols,
    after_id: i64,
    limit: i64,
) -> rusqlite::Result<Vec<RawMessageRow>> {
    let eff_expr = if cols.msg_effect_disposition {
        "effect_disposition"
    } else {
        "NULL"
    };
    let sql = format!(
        "SELECT id, session_id, role, content, tool_call_id, tool_calls, tool_name, \
                timestamp, {eff_expr} \
         FROM messages \
         WHERE id > ?1 \
         ORDER BY id ASC \
         LIMIT ?2"
    );
    let mut stmt = conn.prepare(&sql)?;
    let iter = stmt.query_map(params![after_id, limit], |r| {
        let id: i64 = r.get(0)?;
        let session_id: String = r.get(1)?;
        let role: String = r.get(2)?;
        let content: Option<String> = r.get(3)?;
        let tool_call_id: Option<String> = r.get(4)?;
        let tool_calls: Option<String> = r.get(5)?;
        let tool_name: Option<String> = r.get(6)?;
        let ts_ms = parse_sqlite_timestamp_ms(r.get_ref(7).ok()).unwrap_or_else(now_ms);
        let effect_disposition: Option<String> = r.get(8)?;
        Ok(RawMessageRow {
            id,
            session_id,
            role,
            content,
            tool_call_id,
            tool_calls,
            tool_name,
            timestamp_ms: ts_ms,
            effect_disposition,
        })
    })?;
    let mut out = Vec::new();
    for row in iter {
        out.push(row?);
    }
    Ok(out)
}

fn parse_sqlite_timestamp_ms(val: Option<ValueRef<'_>>) -> Option<i64> {
    match val? {
        ValueRef::Real(f) => Some(hermes_ts_to_ms(f)),
        ValueRef::Integer(i) => Some(hermes_ts_to_ms(i as f64)),
        ValueRef::Text(b) => {
            let s = std::str::from_utf8(b).ok()?.trim();
            if let Ok(f) = s.parse::<f64>() {
                Some(hermes_ts_to_ms(f))
            } else {
                parse_rfc3339_ms(s)
            }
        }
        _ => None,
    }
}

fn hermes_ts_to_ms(ts: f64) -> i64 {
    if !ts.is_finite() || ts <= 0.0 {
        return now_ms();
    }
    if ts > 1.0e12 {
        ts.round() as i64
    } else {
        (ts * 1000.0).round() as i64
    }
}

fn load_session_meta(
    conn: &Connection,
    cols: HermesSchemaCols,
    session_id: &str,
    drain_sessions: &mut HashMap<String, HermesSessionMeta>,
) -> Option<HermesSessionMeta> {
    if let Some(cached) = drain_sessions.get(session_id) {
        return Some(cached.clone());
    }

    let src_expr = if cols.session_created_source {
        "COALESCE(NULLIF(source, ''), NULLIF(created_source, ''), 'hermes')"
    } else {
        "COALESCE(NULLIF(source, ''), 'hermes')"
    };
    let cwd_expr = if cols.session_cwd { "cwd" } else { "NULL" };
    let branch_expr = if cols.session_git_branch {
        "git_branch"
    } else {
        "NULL"
    };
    let repo_root_expr = if cols.session_git_repo_root {
        "git_repo_root"
    } else {
        "NULL"
    };
    let profile_expr = if cols.session_profile_name {
        "profile_name"
    } else {
        "NULL"
    };
    let title_expr = if cols.session_title { "title" } else { "NULL" };
    let model_expr = if cols.session_model { "model" } else { "NULL" };
    let cfg_expr = if cols.session_model_config {
        "model_config"
    } else {
        "NULL"
    };
    let parent_expr = if cols.session_parent_id {
        "parent_session_id"
    } else {
        "NULL"
    };

    let sql = format!(
        "SELECT {src_expr}, {profile_expr}, {cwd_expr}, {branch_expr}, {repo_root_expr}, \
                {title_expr}, {model_expr}, {cfg_expr}, {parent_expr} \
         FROM sessions WHERE id = ?1"
    );

    let row = conn
        .query_row(&sql, params![session_id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Option<String>>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, Option<String>>(4)?,
                r.get::<_, Option<String>>(5)?,
                r.get::<_, Option<String>>(6)?,
                r.get::<_, Option<String>>(7)?,
                r.get::<_, Option<String>>(8)?,
            ))
        })
        .optional()
        .ok()
        .flatten()?;

    let (
        source,
        profile_name,
        cwd,
        git_branch,
        git_repo_root,
        title,
        model,
        model_config_raw,
        parent_session_id,
    ) = row;

    let model_config: Option<Value> = model_config_raw
        .as_deref()
        .filter(|s| s.len() <= MAX_JSON_BYTES)
        .and_then(|s| serde_json::from_str::<Value>(s).ok());

    let delegate_from = model_config
        .as_ref()
        .and_then(|v| v.get("_delegate_from"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let subagent_id = model_config
        .as_ref()
        .and_then(|v| v.get("_subagent_id"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    // Crucial Hermes distinction: `parent_session_id` is also set for compression
    // continuations, `/branch` forks (`_branched_from`), and resets (`_reset_from`).
    // Tag as subagent ONLY when source == "subagent" or explicit delegate markers exist.
    let is_subagent = source == "subagent" || delegate_from.is_some() || subagent_id.is_some();

    let resolved_parent_id = delegate_from.or(parent_session_id.filter(|s| !s.is_empty()));

    // Upstream Hermes (`agent/session_worktrees.py`) stores `_worktrees` for every lane
    // on the delegation tree's ROOT session row. Check own `model_config` first, then
    // walk `parent_session_id` (bounded <= 8 hops, cycle-safe) to the root session.
    let (mut worktree_path, mut worktree_branch) =
        extract_lane_worktree(model_config.as_ref(), subagent_id.as_deref());
    if worktree_path.is_none()
        && cols.session_model_config
        && let Some(parent_start) = resolved_parent_id.as_deref()
    {
        let (root_wt, root_br) = lookup_ancestor_lane_worktree(
            conn,
            cols,
            session_id,
            parent_start,
            subagent_id.as_deref(),
        );
        worktree_path = root_wt;
        worktree_branch = root_br;
    }

    let effective_cwd = worktree_path
        .as_deref()
        .filter(|p| Path::new(p).is_dir())
        .map(str::to_string)
        .or_else(|| cwd.clone());

    let mut scope = effective_cwd
        .as_deref()
        .filter(|p| is_useful_scope_dir(p))
        .map(|p| ProjectScope::from_cwd(Path::new(p)))
        .unwrap_or_default();

    let wt_name = worktree_path
        .as_deref()
        .and_then(|p| Path::new(p).file_name())
        .map(|n| n.to_string_lossy().into_owned());

    if let Some(repo_root) = git_repo_root
        .as_deref()
        .filter(|r| !r.is_empty() && Some(*r) != effective_cwd.as_deref())
    {
        scope.merge_origin_repo(Path::new(repo_root), wt_name.clone());
    }
    if let Some(orig_cwd) = cwd
        .as_deref()
        .filter(|c| !c.is_empty() && Some(*c) != effective_cwd.as_deref() && is_useful_scope_dir(c))
    {
        if scope.ids.is_empty() {
            scope = ProjectScope::from_cwd(Path::new(orig_cwd));
        } else {
            scope.merge_origin_repo(Path::new(orig_cwd), wt_name);
        }
    }

    let meta = HermesSessionMeta {
        source,
        profile_name: profile_name.filter(|s| !s.is_empty()),
        cwd: effective_cwd,
        git_branch: worktree_branch.or(git_branch),
        git_repo_root,
        title: title.filter(|s| !s.is_empty()),
        model: model.filter(|s| !s.is_empty()),
        parent_session_id: resolved_parent_id,
        is_subagent,
        subagent_id,
        worktree_path,
        scope,
    };
    drain_sessions.insert(session_id.to_string(), meta.clone());
    Some(meta)
}

fn lookup_ancestor_lane_worktree(
    conn: &Connection,
    cols: HermesSchemaCols,
    start_session_id: &str,
    first_parent_id: &str,
    subagent_id: Option<&str>,
) -> (Option<String>, Option<String>) {
    let parent_expr = if cols.session_parent_id {
        "parent_session_id"
    } else {
        "NULL"
    };
    let sql = format!("SELECT model_config, {parent_expr} FROM sessions WHERE id = ?1");
    let Ok(mut stmt) = conn.prepare(&sql) else {
        return (None, None);
    };
    let mut visited: HashSet<String> = HashSet::with_capacity(8);
    visited.insert(start_session_id.to_string());
    let mut current = first_parent_id.to_string();

    for _ in 0..8 {
        if !visited.insert(current.clone()) {
            break;
        }
        let row = stmt
            .query_row(params![current.as_str()], |r| {
                Ok((
                    r.get::<_, Option<String>>(0)?,
                    r.get::<_, Option<String>>(1)?,
                ))
            })
            .optional()
            .ok()
            .flatten();
        let Some((cfg_raw, next_parent)) = row else {
            break;
        };
        let cfg = cfg_raw
            .as_deref()
            .filter(|s| s.len() <= MAX_JSON_BYTES)
            .and_then(|s| serde_json::from_str::<Value>(s).ok());
        let (wt, br) = extract_lane_worktree(cfg.as_ref(), subagent_id);
        if wt.is_some() {
            return (wt, br);
        }
        let delegate_parent = cfg
            .as_ref()
            .and_then(|v| v.get("_delegate_from"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        match delegate_parent.or(next_parent.filter(|s| !s.is_empty())) {
            Some(p) => current = p,
            None => break,
        }
    }
    (None, None)
}

fn extract_lane_worktree(
    model_config: Option<&Value>,
    subagent_id: Option<&str>,
) -> (Option<String>, Option<String>) {
    let Some(entries) = model_config
        .and_then(|v| v.get("_worktrees"))
        .and_then(Value::as_array)
    else {
        return (None, None);
    };
    // Hermes appends or moves the lane's active checkout to the end of `_worktrees`,
    // so the LAST matching entry for `subagent_id` (or `None` for root) is current.
    for entry in entries.iter().rev() {
        let entry_sub = entry.get("subagent_id").and_then(Value::as_str);
        if entry_sub == subagent_id
            && let Some(path) = entry.get("path").and_then(Value::as_str)
            && !path.is_empty()
        {
            let branch = entry
                .get("branch")
                .and_then(Value::as_str)
                .filter(|b| !b.is_empty())
                .map(str::to_string);
            return (Some(path.to_string()), branch);
        }
    }
    (None, None)
}

fn build_events_for_rows(
    conn: &Connection,
    cols: HermesSchemaCols,
    fallback_profile: &str,
    rows: &[RawMessageRow],
    drain_sessions: &mut HashMap<String, HermesSessionMeta>,
    state: &mut DbRuntimeState,
    store: &Store,
) -> Vec<NewEvent> {
    // Identify `(session_id, call_id)` pairs that ALSO have a `role = 'tool'`
    // completion row inside this exact same batch so we don't emit a redundant
    // `Running` event immediately followed by its terminal completion in one tick.
    let completed_in_batch: HashSet<(String, String)> = rows
        .iter()
        .filter(|r| r.role == "tool")
        .filter_map(|r| {
            r.tool_call_id
                .as_deref()
                .filter(|id| !id.is_empty())
                .map(|id| (r.session_id.clone(), id.to_string()))
        })
        .collect();

    let mut events = Vec::new();
    for row in rows {
        match row.role.as_str() {
            "assistant" => {
                let Some(raw_tc) = row.tool_calls.as_deref() else {
                    continue;
                };
                if raw_tc.is_empty() || raw_tc.len() > MAX_JSON_BYTES {
                    continue;
                }
                let parsed = parse_assistant_tool_calls(raw_tc, row.id);
                if parsed.is_empty() {
                    continue;
                }
                let session_meta = load_session_meta(conn, cols, &row.session_id, drain_sessions);
                let parent_call_id = resolve_subagent_parent_call(
                    conn,
                    &row.session_id,
                    session_meta.as_ref(),
                    row.id,
                    state,
                );

                for tc in parsed {
                    if tc.tool_name == "delegate_task" {
                        state.remember_latest_delegate(row.session_id.clone(), tc.call_id.clone());
                    }
                    state.remember_pending(
                        row.session_id.clone(),
                        tc.call_id.clone(),
                        PendingToolCall {
                            tool_name: tc.tool_name.clone(),
                            args: tc.args.clone(),
                            start_ts_ms: row.timestamp_ms,
                        },
                    );
                    if completed_in_batch.contains(&(row.session_id.clone(), tc.call_id.clone())) {
                        continue;
                    }
                    events.push(build_running_event(
                        row,
                        &tc,
                        session_meta.as_ref(),
                        parent_call_id.clone(),
                        fallback_profile,
                    ));
                }
            }
            "tool" => {
                let call_id = row
                    .tool_call_id
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("hermes-res:{}", row.id));

                let pending = state
                    .pending_calls
                    .remove(&(row.session_id.clone(), call_id.clone()))
                    .or_else(|| {
                        row.tool_call_id
                            .as_deref()
                            .filter(|s| !s.is_empty())
                            .and_then(|cid| {
                                backfill_pending_call_from_db(conn, &row.session_id, cid, row.id)
                            })
                    });

                let tool_name = row
                    .tool_name
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .or_else(|| pending.as_ref().map(|p| p.tool_name.clone()))
                    .unwrap_or_else(|| "tool".to_string());

                let decoded_content = decode_hermes_content(row.content.as_deref());
                let parsed_result = parse_result_json(&decoded_content);

                if tool_name == "delegate_task"
                    && let Some(res_val) = parsed_result.as_ref()
                {
                    record_delegate_result_links(&row.session_id, &call_id, res_val, state);
                }

                let session_meta = load_session_meta(conn, cols, &row.session_id, drain_sessions);
                let parent_call_id = resolve_subagent_parent_call(
                    conn,
                    &row.session_id,
                    session_meta.as_ref(),
                    row.id,
                    state,
                );

                events.push(build_terminal_event(
                    row,
                    call_id,
                    tool_name,
                    pending.as_ref(),
                    &decoded_content,
                    parsed_result.as_ref(),
                    session_meta.as_ref(),
                    parent_call_id,
                    fallback_profile,
                    store,
                ));
            }
            _ => {}
        }
    }
    events
}

#[derive(Clone, Debug)]
struct ParsedToolCall {
    call_id: String,
    tool_name: String,
    args: Value,
}

fn parse_assistant_tool_calls(raw: &str, msg_id: i64) -> Vec<ParsedToolCall> {
    let Ok(val) = serde_json::from_str::<Value>(raw) else {
        return Vec::new();
    };
    let Some(arr) = val.as_array() else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(arr.len());
    for (idx, item) in arr.iter().enumerate() {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let call_id = obj
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("hermes:{msg_id}:{idx}"));

        let func = obj.get("function").and_then(Value::as_object);
        let tool_name = func
            .and_then(|f| f.get("name"))
            .and_then(Value::as_str)
            .or_else(|| obj.get("name").and_then(Value::as_str))
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let Some(tool_name) = tool_name else {
            continue;
        };

        let raw_args = func
            .and_then(|f| f.get("arguments"))
            .or_else(|| obj.get("arguments"))
            .or_else(|| obj.get("input"));

        let args = match raw_args {
            Some(Value::String(s)) => {
                if s.len() <= MAX_JSON_BYTES {
                    serde_json::from_str::<Value>(s).unwrap_or_else(|_| Value::String(s.clone()))
                } else {
                    Value::Null
                }
            }
            Some(other) => other.clone(),
            None => Value::Object(serde_json::Map::new()),
        };

        out.push(ParsedToolCall {
            call_id,
            tool_name,
            args,
        });
    }
    out
}

/// Bounded indexed lookup (`idx_messages_session_id` / `idx_messages_session`) to
/// recover original `tool_name`, `arguments`, and `start_ts_ms` on cold restart.
fn backfill_pending_call_from_db(
    conn: &Connection,
    session_id: &str,
    call_id: &str,
    before_msg_id: i64,
) -> Option<PendingToolCall> {
    let mut stmt = conn
        .prepare(
            "SELECT id, tool_calls, timestamp
             FROM messages
             WHERE session_id = ?1
               AND role = 'assistant'
               AND tool_calls IS NOT NULL
               AND id < ?2
             ORDER BY id DESC
             LIMIT 16",
        )
        .ok()?;
    let rows = stmt
        .query_map(params![session_id, before_msg_id], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                parse_sqlite_timestamp_ms(r.get_ref(2).ok()),
            ))
        })
        .ok()?;

    for row in rows.flatten() {
        let (msg_id, raw_tc, ts_ms_opt) = row;
        if raw_tc.len() > MAX_JSON_BYTES {
            continue;
        }
        for tc in parse_assistant_tool_calls(&raw_tc, msg_id) {
            if tc.call_id == call_id {
                return Some(PendingToolCall {
                    tool_name: tc.tool_name,
                    args: tc.args,
                    start_ts_ms: ts_ms_opt.unwrap_or_else(now_ms),
                });
            }
        }
    }
    None
}

fn record_delegate_result_links(
    parent_session_id: &str,
    call_id: &str,
    result: &Value,
    state: &mut DbRuntimeState,
) {
    fn walk(
        val: &Value,
        depth: usize,
        parent_session_id: &str,
        call_id: &str,
        state: &mut DbRuntimeState,
    ) {
        if depth > 4 {
            return;
        }
        match val {
            Value::Object(obj) => {
                if let Some(sub_id) = obj
                    .get("subagent_id")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                {
                    state.remember_subagent_link(
                        parent_session_id.to_string(),
                        sub_id.to_string(),
                        call_id.to_string(),
                    );
                }
                for key in ["child_session_id", "session_id"] {
                    if let Some(child_sid) = obj
                        .get(key)
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty() && *s != parent_session_id)
                    {
                        state.remember_child_session_link(
                            child_sid.to_string(),
                            call_id.to_string(),
                        );
                    }
                }
                for child in obj.values() {
                    if matches!(child, Value::Object(_) | Value::Array(_)) {
                        walk(child, depth + 1, parent_session_id, call_id, state);
                    }
                }
            }
            Value::Array(arr) => {
                for elem in arr.iter().take(64) {
                    walk(elem, depth + 1, parent_session_id, call_id, state);
                }
            }
            _ => {}
        }
    }
    walk(result, 0, parent_session_id, call_id, state);
}

fn resolve_subagent_parent_call(
    conn: &Connection,
    session_id: &str,
    session_meta: Option<&HermesSessionMeta>,
    current_msg_id: i64,
    state: &mut DbRuntimeState,
) -> Option<String> {
    let meta = session_meta?;
    if !meta.is_subagent {
        return None;
    }
    if let Some(cid) = state.child_session_to_parent_call.get(session_id) {
        return Some(cid.clone());
    }
    let parent_sid = meta.parent_session_id.as_deref()?;

    if let Some(sub_id) = meta.subagent_id.as_deref() {
        if let Some(cid) = state
            .subagent_to_parent_call
            .get(&(parent_sid.to_string(), sub_id.to_string()))
        {
            return Some(cid.clone());
        }
        // Prefer an exact `subagent_id` DB match over `latest_delegate_call` so parallel
        // or sequential `delegate_task` calls never misattribute an earlier child.
        if let Some(exact) = backfill_parent_delegate_call_by_subagent(conn, parent_sid, sub_id) {
            state.remember_subagent_link(parent_sid.to_string(), sub_id.to_string(), exact.clone());
            return Some(exact);
        }
    }
    if let Some(cid) = state.latest_delegate_call.get(parent_sid) {
        return Some(cid.clone());
    }

    // Cold-restart indexed fallback to the most recent `delegate_task` call before this row.
    if let Some(found) = backfill_parent_delegate_call_latest(conn, parent_sid, current_msg_id) {
        if let Some(sub_id) = meta.subagent_id.as_deref() {
            state.remember_subagent_link(parent_sid.to_string(), sub_id.to_string(), found.clone());
        } else {
            state.remember_latest_delegate(parent_sid.to_string(), found.clone());
        }
        return Some(found);
    }
    None
}

fn backfill_parent_delegate_call_by_subagent(
    conn: &Connection,
    parent_session_id: &str,
    sub_id: &str,
) -> Option<String> {
    let mut stmt = conn
        .prepare(
            "SELECT tool_call_id, content
             FROM messages
             WHERE session_id = ?1
               AND role = 'tool'
               AND tool_name = 'delegate_task'
             ORDER BY id DESC
             LIMIT 16",
        )
        .ok()?;
    let rows = stmt
        .query_map(params![parent_session_id], |r| {
            Ok((
                r.get::<_, Option<String>>(0)?,
                r.get::<_, Option<String>>(1)?,
            ))
        })
        .ok()?;
    for (cid_opt, content_opt) in rows.flatten() {
        if let Some(cid) = cid_opt.filter(|s| !s.is_empty())
            && let Some(content) = content_opt
            && content.contains(sub_id)
        {
            return Some(cid);
        }
    }
    None
}

fn backfill_parent_delegate_call_latest(
    conn: &Connection,
    parent_session_id: &str,
    before_msg_id: i64,
) -> Option<String> {
    let mut stmt = conn
        .prepare(
            "SELECT id, tool_calls
             FROM messages
             WHERE session_id = ?1
               AND role = 'assistant'
               AND tool_calls IS NOT NULL
               AND id < ?2
             ORDER BY id DESC
             LIMIT 16",
        )
        .ok()?;
    let rows = stmt
        .query_map(params![parent_session_id, before_msg_id], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
        })
        .ok()?;
    for (msg_id, raw_tc) in rows.flatten() {
        if raw_tc.len() > MAX_JSON_BYTES {
            continue;
        }
        for tc in parse_assistant_tool_calls(&raw_tc, msg_id)
            .into_iter()
            .rev()
        {
            if tc.tool_name == "delegate_task" {
                return Some(tc.call_id);
            }
        }
    }
    None
}

fn decode_hermes_content(raw: Option<&str>) -> String {
    let Some(text) = raw else {
        return String::new();
    };
    let Some(encoded) = text.strip_prefix(CONTENT_JSON_PREFIX) else {
        return text.to_string();
    };
    let Ok(val) = serde_json::from_str::<Value>(encoded) else {
        return text.to_string();
    };
    match val {
        Value::String(s) => s,
        Value::Array(parts) => {
            let mut joined = Vec::new();
            for p in &parts {
                if let Some(t) = p.get("text").and_then(Value::as_str) {
                    joined.push(t.to_string());
                } else if let Some(s) = p.as_str() {
                    joined.push(s.to_string());
                }
            }
            if joined.is_empty() {
                encoded.to_string()
            } else {
                joined.join("\n")
            }
        }
        other => other.to_string(),
    }
}

fn parse_result_json(decoded: &str) -> Option<Value> {
    let trimmed = decoded.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_JSON_BYTES {
        return None;
    }
    if !(trimmed.starts_with('{') || trimmed.starts_with('[')) {
        return None;
    }
    serde_json::from_str::<Value>(trimmed).ok()
}

fn build_running_event(
    row: &RawMessageRow,
    tc: &ParsedToolCall,
    session_meta: Option<&HermesSessionMeta>,
    parent_call_id: Option<String>,
    fallback_profile: &str,
) -> NewEvent {
    let input_blob = format_hermes_input(&tc.tool_name, &tc.args, None);
    let (scope, effective_cwd) = resolve_event_scope(session_meta, Some(&tc.args), None);
    let prefix = if session_meta.is_some_and(|m| m.is_subagent) {
        "[subagent] "
    } else {
        ""
    };
    let summary = sanitize_summary(&format!(
        "{prefix}{}",
        build_tool_summary(
            &tc.tool_name,
            Some(&tc.args),
            None,
            None,
            HostStatus::Running
        )
    ));
    let metadata = build_event_metadata(
        session_meta,
        effective_cwd.as_deref(),
        &tc.tool_name,
        None,
        fallback_profile,
    );

    NewEvent {
        ts_ms: row.timestamp_ms,
        project_id: scope.primary_id(),
        source_kind: SourceKind::Agent,
        source_name: "hermes".to_string(),
        event_kind: EventKind::ToolCall,
        session_id: Some(row.session_id.clone()),
        call_id: Some(tc.call_id.clone()),
        parent_call_id,
        tool_name: Some(tc.tool_name.clone()),
        host_status: Some(HostStatus::Running),
        tool_error: None,
        exit_code: None,
        duration_ms: None,
        severity: None,
        summary,
        input: input_blob,
        output: None,
        metadata: Some(metadata),
    }
}

#[allow(clippy::too_many_arguments)]
fn build_terminal_event(
    row: &RawMessageRow,
    call_id: String,
    tool_name: String,
    pending: Option<&PendingToolCall>,
    decoded_content: &str,
    parsed_result: Option<&Value>,
    session_meta: Option<&HermesSessionMeta>,
    parent_call_id: Option<String>,
    fallback_profile: &str,
    store: &Store,
) -> NewEvent {
    let args = pending.map(|p| &p.args);
    let input_blob = match args {
        Some(a) => format_hermes_input(&tool_name, a, parsed_result),
        None => format_patch_result_diff_only(&tool_name, parsed_result),
    };
    let output_blob = format_hermes_output(&tool_name, decoded_content, parsed_result);

    let (host_status, tool_error, exit_code) = classify_hermes_verdict(
        &tool_name,
        decoded_content,
        parsed_result,
        row.effect_disposition.as_deref(),
    );

    let (ts_ms, duration_ms) = match pending {
        Some(p) => {
            let dur = row.timestamp_ms.saturating_sub(p.start_ts_ms);
            let dur_opt = (0..=86_400_000).contains(&dur).then_some(dur);
            (p.start_ts_ms, dur_opt)
        }
        None => (row.timestamp_ms, None),
    };

    let (scope, effective_cwd) = resolve_event_scope(session_meta, args, parsed_result);
    let prefix = if session_meta.is_some_and(|m| m.is_subagent) {
        "[subagent] "
    } else {
        ""
    };
    // If cold-restart backfill missed (>16 intervening assistant rows), preserve any
    // richer summary already recorded on the in-flight `Running` row in SQLite rather
    // than overwriting `"terminal: cargo test"` with bare `"terminal (exit 101)"`.
    let hint = extract_summary_hint(&tool_name, args, parsed_result);
    let summary = if args.is_none()
        && hint.is_none()
        && let Ok(Some(existing)) = store.find_by_call_id(&call_id)
        && existing.event.source_name == "hermes"
        && existing.event.session_id.as_deref() == Some(row.session_id.as_str())
        && !existing.event.summary.is_empty()
    {
        sanitize_summary(&append_verdict_suffix(
            &existing.event.summary,
            exit_code,
            host_status,
        ))
    } else {
        sanitize_summary(&format!(
            "{prefix}{}",
            build_tool_summary(&tool_name, args, parsed_result, exit_code, host_status)
        ))
    };

    let metadata = build_event_metadata(
        session_meta,
        effective_cwd.as_deref(),
        &tool_name,
        parsed_result,
        fallback_profile,
    );

    NewEvent {
        ts_ms,
        project_id: scope.primary_id(),
        source_kind: SourceKind::Agent,
        source_name: "hermes".to_string(),
        event_kind: EventKind::ToolCall,
        session_id: Some(row.session_id.clone()),
        call_id: Some(call_id),
        parent_call_id,
        tool_name: Some(tool_name),
        host_status: Some(host_status),
        tool_error: Some(tool_error),
        exit_code,
        duration_ms,
        severity: None,
        summary,
        input: input_blob,
        output: output_blob,
        metadata: Some(metadata),
    }
}

fn classify_hermes_verdict(
    tool_name: &str,
    decoded_content: &str,
    parsed_result: Option<&Value>,
    effect_disposition: Option<&str>,
) -> (HostStatus, bool, Option<i32>) {
    let obj = parsed_result.and_then(Value::as_object);
    let status = obj
        .and_then(|o| o.get("status"))
        .and_then(Value::as_str)
        .map(str::to_ascii_lowercase);
    let exit_code = obj
        .and_then(|o| o.get("exit_code"))
        .and_then(Value::as_i64)
        .and_then(|c| i32::try_from(c).ok());
    let error_str = obj
        .and_then(|o| o.get("error"))
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty());
    let output_str = obj
        .and_then(|o| o.get("output"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let success_false = obj.and_then(|o| o.get("success")).and_then(Value::as_bool) == Some(false);
    let guardrail_refusal = obj
        .and_then(|o| o.get("guardrail_refusal"))
        .and_then(Value::as_bool)
        == Some(true);

    // 1. Explicit policy / approval denial (NEVER match benign stdout/file content in
    //    `read_file` or `exit_code == 0` commands, and never match bare OS `EACCES`!).
    let denial_by_status = matches!(
        status.as_deref(),
        Some("blocked" | "pending_approval" | "denied")
    );
    let denial_by_error = error_str.is_some_and(is_hermes_policy_denial_text);
    let denial_by_disposition = effect_disposition == Some("none")
        && (denial_by_error
            || is_hermes_policy_denial_text(output_str)
            || is_hermes_policy_denial_text(decoded_content));
    let denial_by_raw_text =
        parsed_result.is_none() && is_hermes_raw_policy_denial(decoded_content);
    if guardrail_refusal
        || denial_by_status
        || denial_by_error
        || denial_by_disposition
        || denial_by_raw_text
    {
        return (HostStatus::Denied, true, None);
    }

    // 2. Explicit user / executor cancellation (`interrupted` or terminal exit 130 with marker).
    let interrupted_by_status = matches!(
        status.as_deref(),
        Some("interrupted" | "cancelled" | "canceled")
    );
    let interrupted_terminal = tool_name == "terminal"
        && exit_code == Some(130)
        && output_str.contains("[Command interrupted]");
    if interrupted_by_status || interrupted_terminal {
        return (HostStatus::Cancelled, true, exit_code);
    }

    // 3. Explicit timeout.
    let timed_out_status = status.as_deref() == Some("timeout");
    let timed_out_text = decoded_content.starts_with("Error executing tool ")
        && decoded_content.contains("timed out after ");
    let timed_out_error = error_str.is_some_and(|e| {
        let low = e.to_ascii_lowercase();
        low.contains("timed out after") || low.starts_with("command timed out")
    });
    if timed_out_status || timed_out_text || timed_out_error {
        return (HostStatus::Timeout, true, exit_code);
    }

    // 4. Backgrounded terminal command: completes cleanly as Ok (never stranded on Running).
    if tool_name == "terminal"
        && (status.as_deref() == Some("yielded_to_background")
            || (output_str.starts_with("Background process started")
                && exit_code.is_none_or(|c| c == 0)
                && error_str.is_none()))
    {
        return (HostStatus::Completed, false, exit_code);
    }

    // 5. Nonzero exit code (incl. negative signal `-9` or shell `128+sig`).
    if let Some(code) = exit_code
        && code != 0
    {
        return (HostStatus::Completed, true, Some(code));
    }

    // 6. Structured tool failure (`success: false`, non-empty `error`, failed status, raw error prefix).
    let failed_status = matches!(
        status.as_deref(),
        Some("error" | "failed" | "failure" | "degraded" | "rejected" | "stalled")
    );
    let raw_exec_error = decoded_content.starts_with("Error executing tool ");
    if success_false || error_str.is_some() || failed_status || raw_exec_error {
        return (HostStatus::Failed, true, exit_code);
    }

    (HostStatus::Completed, false, exit_code)
}

fn is_hermes_policy_denial_text(text: &str) -> bool {
    text.contains("Command denied:")
        || text.contains("Tool blocked by guardrail policy")
        || text.contains("Command blocked by safety")
        || text.contains("Approval denied")
}

fn is_hermes_raw_policy_denial(text: &str) -> bool {
    let t = text.trim_start();
    t.starts_with("Command denied:")
        || t.starts_with("Tool blocked by guardrail policy")
        || t.starts_with("Command blocked by safety")
        || t.starts_with("Approval denied")
        || (t.starts_with("Error executing tool ") && is_hermes_policy_denial_text(t))
}

fn format_hermes_input(
    tool_name: &str,
    args: &Value,
    parsed_result: Option<&Value>,
) -> Option<RawBlob> {
    match tool_name {
        "terminal" => {
            if let Some(cmd) = args.get("command").and_then(Value::as_str)
                && !cmd.is_empty()
            {
                return Some(RawBlob {
                    kind: BlobKind::Command,
                    content: cmd.to_string(),
                });
            }
        }
        "execute_code" => {
            if let Some(code) = args
                .get("code")
                .or_else(|| args.get("script"))
                .and_then(Value::as_str)
                && !code.is_empty()
            {
                return Some(RawBlob {
                    kind: BlobKind::Command,
                    content: code.to_string(),
                });
            }
        }
        "patch" => {
            if let Some(diff_blob) = format_patch_result_diff_only(tool_name, parsed_result) {
                return Some(diff_blob);
            }
            if let Some(v4a) = args.get("patch").and_then(Value::as_str)
                && !v4a.trim().is_empty()
            {
                return Some(RawBlob {
                    kind: BlobKind::Diff,
                    content: v4a.to_string(),
                });
            }
            if let (Some(path), Some(old), Some(new)) = (
                args.get("path").and_then(Value::as_str),
                args.get("old_string").and_then(Value::as_str),
                args.get("new_string").and_then(Value::as_str),
            ) {
                return Some(RawBlob {
                    kind: BlobKind::Diff,
                    content: synthesize_replace_diff(path, old, new),
                });
            }
        }
        "write_file" => {
            if let (Some(path), Some(content)) = (
                args.get("path").and_then(Value::as_str),
                args.get("content").and_then(Value::as_str),
            ) {
                return Some(RawBlob {
                    kind: BlobKind::Diff,
                    content: synthesize_write_diff(path, content),
                });
            }
        }
        _ => {}
    }

    match args {
        Value::Null => None,
        Value::Object(m) if m.is_empty() => None,
        Value::String(s) if s.is_empty() => None,
        Value::String(s) => Some(RawBlob {
            kind: BlobKind::Json,
            content: s.clone(),
        }),
        other => serde_json::to_string_pretty(other)
            .ok()
            .map(|content| RawBlob {
                kind: BlobKind::Json,
                content,
            }),
    }
}

fn format_patch_result_diff_only(
    tool_name: &str,
    parsed_result: Option<&Value>,
) -> Option<RawBlob> {
    if tool_name != "patch" {
        return None;
    }
    let diff = parsed_result
        .and_then(|v| v.get("diff"))
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())?;
    Some(RawBlob {
        kind: BlobKind::Diff,
        content: diff.to_string(),
    })
}

fn format_hermes_output(
    tool_name: &str,
    decoded_content: &str,
    parsed_result: Option<&Value>,
) -> Option<RawBlob> {
    if decoded_content.trim().is_empty() {
        return None;
    }
    if let Some(obj) = parsed_result.and_then(Value::as_object) {
        if tool_name == "terminal" || tool_name == "execute_code" {
            let mut parts: Vec<String> = Vec::new();
            if let Some(out) = obj
                .get("output")
                .or_else(|| obj.get("stdout"))
                .and_then(Value::as_str)
                && !out.is_empty()
            {
                parts.push(out.to_string());
            }
            if let Some(err) = obj
                .get("stderr")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                parts.push(err.to_string());
            }
            if let Some(err) = obj
                .get("error")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                parts.push(format!("error: {err}"));
            }
            if let Some(tb) = obj
                .get("traceback")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                parts.push(tb.to_string());
            }
            if !parts.is_empty() {
                return Some(RawBlob {
                    kind: BlobKind::Output,
                    content: parts.join("\n"),
                });
            }
        }
        if tool_name == "read_file" {
            if let Some(err) = obj
                .get("error")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                return Some(RawBlob {
                    kind: BlobKind::Output,
                    content: err.to_string(),
                });
            }
            if let Some(content) = obj
                .get("content")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                return Some(RawBlob {
                    kind: BlobKind::Output,
                    content: content.to_string(),
                });
            }
        }
        if tool_name == "patch" || tool_name == "write_file" {
            let mut parts: Vec<String> = Vec::new();
            if let Some(err) = obj
                .get("error")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                parts.push(format!("error: {err}"));
            }
            if let Some(note) = obj
                .get("note")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                parts.push(note.to_string());
            }
            if let Some(warn) = obj
                .get("warning")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                parts.push(format!("warning: {warn}"));
            }
            if let Some(lsp) = obj
                .get("lsp_diagnostics")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                parts.push(lsp.to_string());
            }
            if let Some(bytes) = obj.get("bytes_written").and_then(Value::as_u64) {
                parts.push(format!("bytes_written: {bytes}"));
            }
            if !parts.is_empty() {
                return Some(RawBlob {
                    kind: BlobKind::Output,
                    content: parts.join("\n"),
                });
            }
        }
        let kind = if tool_name.starts_with("mcp__") || tool_name == "delegate_task" {
            BlobKind::Json
        } else {
            BlobKind::Output
        };
        if let Ok(pretty) = serde_json::to_string_pretty(parsed_result.unwrap()) {
            return Some(RawBlob {
                kind,
                content: pretty,
            });
        }
    }
    Some(RawBlob {
        kind: BlobKind::Output,
        content: decoded_content.to_string(),
    })
}

fn synthesize_replace_diff(path: &str, old_s: &str, new_s: &str) -> String {
    let mut out = format!("--- a/{path}\n+++ b/{path}\n@@\n");
    for line in old_s.lines() {
        out.push('-');
        out.push_str(line);
        out.push('\n');
    }
    for line in new_s.lines() {
        out.push('+');
        out.push_str(line);
        out.push('\n');
    }
    out
}

fn synthesize_write_diff(path: &str, content: &str) -> String {
    let mut out = format!("--- /dev/null\n+++ b/{path}\n@@ -0,0 +1 @@\n");
    for line in content.lines() {
        out.push('+');
        out.push_str(line);
        out.push('\n');
    }
    out
}

fn build_tool_summary(
    tool_name: &str,
    args: Option<&Value>,
    parsed_result: Option<&Value>,
    exit_code: Option<i32>,
    host_status: HostStatus,
) -> String {
    let hint = extract_summary_hint(tool_name, args, parsed_result);
    let base = match hint {
        Some(h) if !h.is_empty() => format!("{tool_name}: {h}"),
        _ => tool_name.to_string(),
    };
    append_verdict_suffix(&base, exit_code, host_status)
}

fn append_verdict_suffix(base: &str, exit_code: Option<i32>, host_status: HostStatus) -> String {
    let mut out = base.to_string();
    match host_status {
        HostStatus::Denied if !out.ends_with(" (denied)") => out.push_str(" (denied)"),
        HostStatus::Cancelled if !out.ends_with(" (cancelled)") => out.push_str(" (cancelled)"),
        HostStatus::Timeout if !out.ends_with(" (timeout)") => out.push_str(" (timeout)"),
        HostStatus::Denied | HostStatus::Cancelled | HostStatus::Timeout => {}
        _ => {
            if let Some(code) = exit_code.filter(|&c| c != 0)
                && !out.contains("(exit ")
            {
                out.push_str(&format!(" (exit {code})"));
            }
        }
    }
    out
}

fn extract_summary_hint(
    tool_name: &str,
    args: Option<&Value>,
    parsed_result: Option<&Value>,
) -> Option<String> {
    let obj = args.and_then(Value::as_object);
    match tool_name {
        "terminal" => obj
            .and_then(|o| o.get("command"))
            .and_then(Value::as_str)
            .and_then(first_non_empty_line)
            .map(str::to_string),
        "execute_code" => obj
            .and_then(|o| o.get("code").or_else(|| o.get("script")))
            .and_then(Value::as_str)
            .and_then(first_non_empty_line)
            .map(str::to_string),
        "patch" => obj
            .and_then(|o| o.get("path"))
            .and_then(Value::as_str)
            .or_else(|| {
                parsed_result.and_then(|r| {
                    ["files_modified", "files_created", "files_deleted"]
                        .iter()
                        .find_map(|k| {
                            r.get(*k)
                                .and_then(Value::as_array)
                                .and_then(|a| a.first())
                                .and_then(Value::as_str)
                        })
                })
            })
            .or_else(|| {
                obj.and_then(|o| o.get("patch"))
                    .and_then(Value::as_str)
                    .and_then(extract_v4a_first_path)
            })
            .map(short_path),
        "write_file" | "read_file" => obj
            .and_then(|o| o.get("path"))
            .and_then(Value::as_str)
            .map(short_path),
        "search_files" => obj
            .and_then(|o| o.get("pattern"))
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .map(|p| {
                if let Some(dir) = obj
                    .and_then(|o| o.get("path"))
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                {
                    format!("{p} in {}", short_path(dir))
                } else {
                    p.to_string()
                }
            }),
        "delegate_task" => obj.and_then(|o| {
            o.get("tasks")
                .and_then(Value::as_array)
                .and_then(|a| a.first())
                .and_then(|t| t.get("goal"))
                .and_then(Value::as_str)
                .or_else(|| o.get("goal").and_then(Value::as_str))
                .or_else(|| o.get("action").and_then(Value::as_str))
                .and_then(first_non_empty_line)
                .map(str::to_string)
        }),
        "process" => obj.and_then(|o| {
            let action = o.get("action").and_then(Value::as_str)?;
            match o.get("session_id").and_then(Value::as_str) {
                Some(sid) if !sid.is_empty() => Some(format!("{action} {sid}")),
                _ => Some(action.to_string()),
            }
        }),
        _ => obj.and_then(|o| {
            for key in [
                "query",
                "url",
                "path",
                "file_path",
                "command",
                "action",
                "name",
                "goal",
                "title",
                "pattern",
            ] {
                if let Some(val) = o.get(key).and_then(Value::as_str)
                    && let Some(line) = first_non_empty_line(val)
                {
                    return Some(if matches!(key, "path" | "file_path") {
                        short_path(line)
                    } else {
                        line.to_string()
                    });
                }
            }
            None
        }),
    }
}

fn first_non_empty_line(s: &str) -> Option<&str> {
    s.lines().map(str::trim).find(|l| !l.is_empty())
}

fn extract_v4a_first_path(v4a: &str) -> Option<&str> {
    for line in v4a.lines() {
        let t = line.trim();
        for prefix in [
            "*** Update File: ",
            "*** Add File: ",
            "*** Delete File: ",
            "+++ b/",
            "--- a/",
        ] {
            if let Some(rest) = t.strip_prefix(prefix) {
                let p = rest.trim();
                if !p.is_empty() {
                    return Some(p);
                }
            }
        }
    }
    None
}

fn short_path(path: &str) -> String {
    let p = Path::new(path);
    let mut comps: Vec<&str> = p
        .components()
        .filter_map(|c| c.as_os_str().to_str())
        .filter(|s| !s.is_empty() && *s != "/" && *s != "\\")
        .collect();
    if comps.len() > 2 {
        comps = comps.split_off(comps.len() - 2);
    }
    if comps.is_empty() {
        path.to_string()
    } else {
        comps.join("/")
    }
}

fn resolve_event_scope(
    session_meta: Option<&HermesSessionMeta>,
    args: Option<&Value>,
    parsed_result: Option<&Value>,
) -> (ProjectScope, Option<String>) {
    // 1. Call-level workdir / result.cwd takes precedence when pointing at a real directory
    //    (handles linked worktrees & explicit `workdir` overrides).
    let call_dir = parsed_result
        .and_then(|r| r.get("cwd"))
        .and_then(Value::as_str)
        .or_else(|| args.and_then(|a| a.get("workdir")).and_then(Value::as_str))
        .filter(|d| is_useful_scope_dir(d));

    let mut scope = ProjectScope::default();
    let mut effective_cwd: Option<String> = None;

    if let Some(dir) = call_dir {
        scope = ProjectScope::from_cwd(Path::new(dir));
        effective_cwd = Some(dir.to_string());
    }

    if let Some(meta) = session_meta {
        if scope.ids.is_empty() && !meta.scope.ids.is_empty() {
            scope = meta.scope.clone();
        } else if let Some(repo_root) = meta
            .git_repo_root
            .as_deref()
            .filter(|r| !r.is_empty() && Some(*r) != effective_cwd.as_deref())
        {
            let wt_name = effective_cwd
                .as_deref()
                .and_then(|p| Path::new(p).file_name())
                .map(|n| n.to_string_lossy().into_owned());
            scope.merge_origin_repo(Path::new(repo_root), wt_name);
        }
        if effective_cwd.is_none() {
            effective_cwd = meta.cwd.clone();
        }
    }

    // 2. Fallback scoping (v1 DBs without `sessions.cwd` or sessions launched from `$HOME`):
    //    infer from absolute file paths in tool args or `PatchResult.files_*`.
    if scope.ids.is_empty()
        && let Some(path_str) = infer_abs_file_path(args, parsed_result)
    {
        let p = Path::new(&path_str);
        let dir = if p.is_dir() {
            Some(p)
        } else {
            p.parent().filter(|parent| parent.exists())
        };
        if let Some(d) = dir
            && is_useful_scope_dir(&d.to_string_lossy())
        {
            scope = ProjectScope::from_cwd(d);
            if effective_cwd.is_none() {
                effective_cwd = Some(d.display().to_string());
            }
        }
    }

    (scope, effective_cwd)
}

fn infer_abs_file_path(args: Option<&Value>, parsed_result: Option<&Value>) -> Option<String> {
    if let Some(obj) = args.and_then(Value::as_object) {
        for key in ["path", "file_path", "target"] {
            if let Some(p) = obj.get(key).and_then(Value::as_str)
                && Path::new(p).is_absolute()
            {
                return Some(p.to_string());
            }
        }
    }
    if let Some(r) = parsed_result {
        for key in ["files_modified", "files_created", "files_deleted"] {
            if let Some(p) = r
                .get(key)
                .and_then(Value::as_array)
                .and_then(|a| a.first())
                .and_then(Value::as_str)
                && Path::new(p).is_absolute()
            {
                return Some(p.to_string());
            }
        }
    }
    None
}

fn is_useful_scope_dir(dir: &str) -> bool {
    let trimmed = dir.trim();
    if trimmed.is_empty() {
        return false;
    }
    let p = Path::new(trimmed);
    if !p.is_absolute() || !p.is_dir() {
        return false;
    }
    if p.parent().is_none() {
        return false;
    }
    let canon = p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    if let Ok(home) = platform::home_dir() {
        let home_canon = home.canonicalize().unwrap_or(home);
        if canon == home_canon {
            return false;
        }
        let hermes_dir = home_canon.join(".hermes");
        if canon.starts_with(&hermes_dir) {
            return false;
        }
    }
    if let Some(hermes_home) = default_hermes_home_dir() {
        let hh_canon = hermes_home.canonicalize().unwrap_or(hermes_home);
        if canon.starts_with(&hh_canon) {
            return false;
        }
    }
    // Reject bare `/tmp` / `/private/tmp` unless it is a git checkout.
    if (canon == Path::new("/tmp") || canon == Path::new("/private/tmp"))
        && !canon.join(".git").exists()
    {
        return false;
    }
    true
}

fn split_mcp_tool_name(tool_name: &str) -> Option<(&str, &str)> {
    let rest = tool_name.strip_prefix("mcp__")?;
    let (server, tool) = rest.split_once("__")?;
    if server.is_empty() || tool.is_empty() {
        return None;
    }
    Some((server, tool))
}

fn build_event_metadata(
    session_meta: Option<&HermesSessionMeta>,
    effective_cwd: Option<&str>,
    tool_name: &str,
    parsed_result: Option<&Value>,
    fallback_profile: &str,
) -> Value {
    let mut map = serde_json::Map::new();
    map.insert(
        "transport".to_string(),
        Value::String("hermes-sqlite".to_string()),
    );
    let surface = session_meta
        .map(|m| m.source.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("hermes");
    map.insert("surface".to_string(), Value::String(surface.to_string()));

    let profile = session_meta
        .and_then(|m| m.profile_name.as_deref())
        .unwrap_or(fallback_profile);
    map.insert("profile".to_string(), Value::String(profile.to_string()));

    if let Some(cwd) = effective_cwd.filter(|s| !s.is_empty()) {
        map.insert("cwd".to_string(), Value::String(cwd.to_string()));
    }
    if let Some(meta) = session_meta {
        if let Some(model) = meta.model.as_deref() {
            map.insert("model".to_string(), Value::String(model.to_string()));
        }
        if let Some(branch) = meta.git_branch.as_deref() {
            map.insert("branch".to_string(), Value::String(branch.to_string()));
        }
        if let Some(title) = meta.title.as_deref() {
            map.insert(
                "session_title".to_string(),
                Value::String(title.to_string()),
            );
        }
        if meta.is_subagent {
            map.insert("subagent".to_string(), Value::Bool(true));
            if let Some(psid) = meta.parent_session_id.as_deref() {
                map.insert(
                    "parent_session_id".to_string(),
                    Value::String(psid.to_string()),
                );
            }
            if let Some(sub_id) = meta.subagent_id.as_deref() {
                map.insert("subagent_id".to_string(), Value::String(sub_id.to_string()));
            }
        }
        if let Some(wt) = meta.worktree_path.as_deref() {
            map.insert("worktree".to_string(), Value::String(wt.to_string()));
        }
    }

    if let Some((server, mcp_tool)) = split_mcp_tool_name(tool_name) {
        map.insert("mcp_server".to_string(), Value::String(server.to_string()));
        map.insert("mcp_tool".to_string(), Value::String(mcp_tool.to_string()));
    }

    if tool_name == "terminal"
        && let Some(bg_sid) = parsed_result
            .and_then(|r| r.get("session_id"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
    {
        map.insert(
            "bg_process_session_id".to_string(),
            Value::String(bg_sid.to_string()),
        );
    }

    Value::Object(map)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{event::Verdict, store::QueryFilter};

    fn create_v35_db(path: &Path) -> Connection {
        let conn = Connection::open(path).unwrap();
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             CREATE TABLE sessions (
               id TEXT PRIMARY KEY,
               source TEXT NOT NULL,
               created_source TEXT,
               user_id TEXT,
               model TEXT,
               model_config TEXT,
               system_prompt TEXT,
               parent_session_id TEXT,
               started_at REAL NOT NULL,
               ended_at REAL,
               end_reason TEXT,
               message_count INTEGER DEFAULT 0,
               tool_call_count INTEGER DEFAULT 0,
               input_tokens INTEGER DEFAULT 0,
               output_tokens INTEGER DEFAULT 0,
               title TEXT,
               cwd TEXT,
               git_branch TEXT,
               git_repo_root TEXT,
               profile_name TEXT
             );
             CREATE TABLE messages (
               id INTEGER PRIMARY KEY AUTOINCREMENT,
               session_id TEXT NOT NULL REFERENCES sessions(id),
               role TEXT NOT NULL,
               content TEXT,
               tool_call_id TEXT,
               tool_calls TEXT,
               tool_name TEXT,
               timestamp REAL NOT NULL,
               token_count INTEGER,
               finish_reason TEXT,
               effect_disposition TEXT,
               active INTEGER DEFAULT 1,
               compacted INTEGER DEFAULT 0
             );
             CREATE INDEX idx_messages_session_id ON messages(session_id, id);",
        )
        .unwrap();
        conn
    }

    fn create_v1_db(path: &Path) -> Connection {
        let conn = Connection::open(path).unwrap();
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             CREATE TABLE sessions (
               id TEXT PRIMARY KEY,
               source TEXT NOT NULL,
               user_id TEXT,
               model TEXT,
               model_config TEXT,
               system_prompt TEXT,
               parent_session_id TEXT,
               started_at REAL NOT NULL,
               ended_at REAL,
               end_reason TEXT,
               message_count INTEGER DEFAULT 0,
               tool_call_count INTEGER DEFAULT 0,
               input_tokens INTEGER DEFAULT 0,
               output_tokens INTEGER DEFAULT 0,
               title TEXT
             );
             CREATE TABLE messages (
               id INTEGER PRIMARY KEY AUTOINCREMENT,
               session_id TEXT NOT NULL REFERENCES sessions(id),
               role TEXT NOT NULL,
               content TEXT,
               tool_call_id TEXT,
               tool_calls TEXT,
               tool_name TEXT,
               timestamp REAL NOT NULL,
               token_count INTEGER,
               finish_reason TEXT
             );
             CREATE INDEX idx_messages_session ON messages(session_id, timestamp);",
        )
        .unwrap();
        conn
    }

    #[test]
    fn v35_lifecycle_running_to_terminal_and_cold_restart_backfill() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("my-repo");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        let db = tmp.path().join("state.db");
        let conn = create_v35_db(&db);

        conn.execute(
            "INSERT INTO sessions (id, source, model, started_at, title, cwd, git_branch, profile_name)
             VALUES ('s1', 'cli', 'claude-sonnet-4-6', 1775000000.0, 'Fix tests', ?1, 'main', 'default')",
            params![repo.display().to_string()],
        )
        .unwrap();

        let tc_json = serde_json::json!([
            {
                "id": "call_term_1",
                "type": "function",
                "function": {
                    "name": "terminal",
                    "arguments": serde_json::json!({"command": "GH_TOKEN=ghp_1234567890abcdef1234567890abcdef1234 cargo test"}).to_string()
                }
            },
            {
                "id": "call_patch_1",
                "type": "function",
                "function": {
                    "name": "patch",
                    "arguments": serde_json::json!({
                        "path": repo.join("src/lib.rs").display().to_string(),
                        "old_string": "fn old() {}",
                        "new_string": "fn new() {}"
                    }).to_string()
                }
            }
        ]);
        conn.execute(
            "INSERT INTO messages (session_id, role, tool_calls, timestamp)
             VALUES ('s1', 'assistant', ?1, 1775000001.250)",
            params![tc_json.to_string()],
        )
        .unwrap();

        let store = Store::ephemeral().unwrap();
        let mut st1 = DbRuntimeState::default();
        let (ingested1, caught1) = drain_hermes_db_once(&db, &mut st1, &store).unwrap();
        assert_eq!(ingested1, 2);
        assert!(caught1);

        let before = store.query(&QueryFilter::default()).unwrap();
        assert_eq!(before.len(), 2);
        assert!(before.iter().all(|e| e.verdict == Verdict::Running));

        // Append terminal tool results while simulating a COLD RESTART (brand-new `DbRuntimeState`!).
        let term_res = serde_json::json!({
            "output": "test failed\nassertion failed",
            "exit_code": 101
        });
        conn.execute(
            "INSERT INTO messages (session_id, role, content, tool_call_id, tool_name, timestamp)
             VALUES ('s1', 'tool', ?1, 'call_term_1', 'terminal', 1775000003.750)",
            params![term_res.to_string()],
        )
        .unwrap();
        let patch_res = serde_json::json!({
            "success": true,
            "diff": "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1 @@\n-fn old() {}\n+fn new() {}\n",
            "files_modified": [repo.join("src/lib.rs").display().to_string()]
        });
        conn.execute(
            "INSERT INTO messages (session_id, role, content, tool_call_id, tool_name, timestamp)
             VALUES ('s1', 'tool', ?1, 'call_patch_1', 'patch', 1775000004.000)",
            params![patch_res.to_string()],
        )
        .unwrap();

        // Brand-new empty runtime state forces indexed DB backfill on `call_term_1` and `call_patch_1`.
        let mut st_cold = DbRuntimeState::default();
        let (ingested2, caught2) = drain_hermes_db_once(&db, &mut st_cold, &store).unwrap();
        assert_eq!(ingested2, 2);
        assert!(caught2);

        let after = store.query(&QueryFilter::default()).unwrap();
        assert_eq!(after.len(), 2, "must upsert in place with zero duplicates");

        let term = store.find_by_call_id("call_term_1").unwrap().unwrap();
        assert_eq!(term.event.verdict, Verdict::Failed);
        assert_eq!(term.event.exit_code, Some(101));
        assert_eq!(term.event.duration_ms, Some(2500));
        assert!(term.event.summary.contains("(exit 101)"));
        let cmd_in = term.input.unwrap();
        assert_eq!(cmd_in.kind, BlobKind::Command);
        assert!(!cmd_in.content.contains("ghp_1234567890"));
        assert!(cmd_in.content.contains("[REDACTED:"));

        let patch = store.find_by_call_id("call_patch_1").unwrap().unwrap();
        assert_eq!(patch.event.verdict, Verdict::Ok);
        assert_eq!(patch.event.duration_ms, Some(2750));
        let diff_in = patch.input.unwrap();
        assert_eq!(diff_in.kind, BlobKind::Diff);
        assert!(diff_in.content.contains("@@ -1 +1 @@"));
    }

    #[test]
    fn v1_schema_compatibility_and_path_fallback_scoping() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("legacy-proj");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        let target_file = repo.join("app.py");
        std::fs::write(&target_file, "print(1)\n").unwrap();

        let db = tmp.path().join("state.db");
        let conn = create_v1_db(&db);
        conn.execute(
            "INSERT INTO sessions (id, source, model, started_at, title)
             VALUES ('s_v1', 'cli', 'gpt-5', 1775000010.0, 'V1 Session')",
            [],
        )
        .unwrap();
        let tc = serde_json::json!([{
            "id": "call_v1_write",
            "type": "function",
            "function": {
                "name": "write_file",
                "arguments": serde_json::json!({"path": target_file.display().to_string(), "content": "print(2)\n"}).to_string()
            }
        }]);
        conn.execute(
            "INSERT INTO messages (session_id, role, tool_calls, timestamp)
             VALUES ('s_v1', 'assistant', ?1, 1775000011.0)",
            params![tc.to_string()],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO messages (session_id, role, content, tool_call_id, tool_name, timestamp)
             VALUES ('s_v1', 'tool', '{\"bytes_written\": 9}', 'call_v1_write', 'write_file', 1775000011.5)",
            [],
        )
        .unwrap();

        let store = Store::ephemeral().unwrap();
        let mut state = DbRuntimeState::default();
        let (ingested, caught) = drain_hermes_db_once(&db, &mut state, &store).unwrap();
        assert_eq!(
            ingested, 1,
            "same-batch assistant+tool collapses to 1 terminal event"
        );
        assert!(caught);

        let expected_pid = ProjectScope::from_cwd(&repo).primary_id();
        let ev = store.find_by_call_id("call_v1_write").unwrap().unwrap();
        assert_eq!(ev.event.project_id, expected_pid);
        assert_eq!(ev.event.verdict, Verdict::Ok);
        assert_eq!(ev.event.duration_ms, Some(500));
        assert_eq!(ev.input.unwrap().kind, BlobKind::Diff);
    }

    #[test]
    fn epistemic_verdict_matrix_covers_denials_cancels_timeouts_signals_bg_and_eacces() {
        // 1. Blocked / pending approval / guardrail_refusal / effect_disposition="none" -> Denied
        assert_eq!(
            classify_hermes_verdict(
                "terminal",
                r#"{"status":"blocked","error":"Command denied: rm -rf"}"#,
                Some(&serde_json::json!({"status": "blocked", "error": "Command denied: rm -rf"})),
                Some("none"),
            ),
            (HostStatus::Denied, true, None)
        );
        assert_eq!(
            classify_hermes_verdict(
                "terminal",
                r#"{"status":"pending_approval"}"#,
                Some(&serde_json::json!({"status": "pending_approval"})),
                Some("none"),
            ),
            (HostStatus::Denied, true, None)
        );
        assert_eq!(
            classify_hermes_verdict(
                "write_file",
                r#"{"guardrail_refusal":true,"error":"Blocked write"}"#,
                Some(&serde_json::json!({"guardrail_refusal": true, "error": "Blocked write"})),
                None,
            ),
            (HostStatus::Denied, true, None)
        );

        // 2. False-denial guard: bare OS EACCES / SSH permission denied MUST stay Failed, NOT Denied!
        //    AND clean `read_file` / `exit_code == 0` `terminal` whose output mentions policy
        //    denial text MUST stay Ok, NEVER Denied!
        assert_eq!(
            classify_hermes_verdict(
                "terminal",
                r#"{"output":"open /root/secret: permission denied (EACCES)","exit_code":1}"#,
                Some(
                    &serde_json::json!({"output": "open /root/secret: permission denied (EACCES)", "exit_code": 1})
                ),
                None,
            ),
            (HostStatus::Completed, true, Some(1))
        );
        assert_eq!(
            classify_hermes_verdict(
                "read_file",
                r#"{"error":"Permission denied: /etc/shadow"}"#,
                Some(&serde_json::json!({"error": "Permission denied: /etc/shadow"})),
                None,
            ),
            (HostStatus::Failed, true, None)
        );
        assert_eq!(
            classify_hermes_verdict(
                "read_file",
                r#"{"content":"fn check(s: &str) { s.contains(\"Command denied:\") }","total_lines":1}"#,
                Some(&serde_json::json!({
                    "content": "fn check(s: &str) { s.contains(\"Command denied:\") }",
                    "total_lines": 1
                })),
                None,
            ),
            (HostStatus::Completed, false, None)
        );
        assert_eq!(
            classify_hermes_verdict(
                "terminal",
                r#"{"output":"src/hermes.rs:1975: Approval denied","exit_code":0}"#,
                Some(&serde_json::json!({
                    "output": "src/hermes.rs:1975: Approval denied",
                    "exit_code": 0
                })),
                None,
            ),
            (HostStatus::Completed, false, Some(0))
        );
        assert_eq!(
            classify_hermes_verdict(
                "mcp__docs__get",
                "Documentation snippet:\nSee how Command denied: works.",
                None,
                None,
            ),
            (HostStatus::Completed, false, None)
        );
        assert_eq!(
            classify_hermes_verdict(
                "terminal",
                "Tool blocked by guardrail policy: destructive rm",
                None,
                Some("none"),
            ),
            (HostStatus::Denied, true, None)
        );

        // 3. Interrupted terminal (130 + marker) -> Cancelled; plain exit 130 -> Failed!
        assert_eq!(
            classify_hermes_verdict(
                "terminal",
                r#"{"output":"[Command interrupted]","exit_code":130}"#,
                Some(&serde_json::json!({"output": "[Command interrupted]", "exit_code": 130})),
                None,
            ),
            (HostStatus::Cancelled, true, Some(130))
        );
        assert_eq!(
            classify_hermes_verdict(
                "terminal",
                r#"{"output":"script exited","exit_code":130}"#,
                Some(&serde_json::json!({"output": "script exited", "exit_code": 130})),
                None,
            ),
            (HostStatus::Completed, true, Some(130))
        );

        // 4. Timeout
        assert_eq!(
            classify_hermes_verdict(
                "terminal",
                "Error executing tool terminal: timed out after 30s",
                None,
                Some("unknown"),
            ),
            (HostStatus::Timeout, true, None)
        );

        // 5. Negative signal exit (-9) and shell 137 -> Failed
        assert_eq!(
            classify_hermes_verdict(
                "terminal",
                r#"{"output":"killed","exit_code":-9}"#,
                Some(&serde_json::json!({"output": "killed", "exit_code": -9})),
                None,
            ),
            (HostStatus::Completed, true, Some(-9))
        );
        assert_eq!(
            classify_hermes_verdict(
                "terminal",
                r#"{"output":"OOM","exit_code":137}"#,
                Some(&serde_json::json!({"output": "OOM", "exit_code": 137})),
                None,
            ),
            (HostStatus::Completed, true, Some(137))
        );

        // 6. PatchResult success=false -> Failed
        assert_eq!(
            classify_hermes_verdict(
                "patch",
                r#"{"success":false,"error":"old_string not found"}"#,
                Some(&serde_json::json!({"success": false, "error": "old_string not found"})),
                None,
            ),
            (HostStatus::Failed, true, None)
        );

        // 7. Backgrounded terminal -> Completed / Ok (never stranded on Running)
        assert_eq!(
            classify_hermes_verdict(
                "terminal",
                r#"{"output":"Background process started","session_id":"proc_9","status":"yielded_to_background"}"#,
                Some(&serde_json::json!({
                    "output": "Background process started",
                    "session_id": "proc_9",
                    "status": "yielded_to_background"
                })),
                None,
            ),
            (HostStatus::Completed, false, None)
        );
    }

    #[test]
    fn subagent_lineage_distinguishes_delegate_from_compression_and_branch_and_links_worktrees() {
        let tmp = tempfile::tempdir().unwrap();
        let main_repo = tmp.path().join("main-repo");
        let git_wt_dir = main_repo.join(".git/worktrees/lane-a");
        std::fs::create_dir_all(&git_wt_dir).unwrap();
        let wt_dir = tmp.path().join("wt-lane-a");
        std::fs::create_dir_all(&wt_dir).unwrap();
        std::fs::write(
            wt_dir.join(".git"),
            format!("gitdir: {}\n", git_wt_dir.display()),
        )
        .unwrap();

        let db = tmp.path().join("state.db");
        let conn = create_v35_db(&db);

        // Parent root session stores `_worktrees` for ALL subagent lanes (matching real Hermes
        // `agent/session_worktrees.py:11-13` — child sessions do NOT store `_worktrees`!).
        let root_cfg = serde_json::json!({
            "_worktrees": [{ "path": wt_dir.display().to_string(), "subagent_id": "sub_abc", "branch": "feat/lane-a" }]
        });
        conn.execute(
            "INSERT INTO sessions (id, source, model_config, started_at, cwd, git_repo_root, end_reason)
             VALUES ('s_root', 'cli', ?1, 1775000100.0, ?2, ?2, 'compression')",
            params![root_cfg.to_string(), main_repo.display().to_string()],
        )
        .unwrap();
        // Parent calls delegate_task #1 (spawns `sub_abc`), gets result, then calls delegate_task #2 (`sub_other`).
        let del_tc1 = serde_json::json!([{
            "id": "call_del_42",
            "type": "function",
            "function": {
                "name": "delegate_task",
                "arguments": serde_json::json!({"tasks": [{"goal": "Run cargo test"}]}).to_string()
            }
        }]);
        conn.execute(
            "INSERT INTO messages (session_id, role, tool_calls, timestamp)
             VALUES ('s_root', 'assistant', ?1, 1775000101.0)",
            params![del_tc1.to_string()],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO messages (session_id, role, content, tool_call_id, tool_name, timestamp)
             VALUES ('s_root', 'tool', '{\"dispatched\":[{\"subagent_id\":\"sub_abc\"}]}', 'call_del_42', 'delegate_task', 1775000101.1)",
            [],
        )
        .unwrap();
        let del_tc2 = serde_json::json!([{
            "id": "call_del_99",
            "type": "function",
            "function": {
                "name": "delegate_task",
                "arguments": serde_json::json!({"tasks": [{"goal": "Second unrelated child"}]}).to_string()
            }
        }]);
        conn.execute(
            "INSERT INTO messages (session_id, role, tool_calls, timestamp)
             VALUES ('s_root', 'assistant', ?1, 1775000101.5)",
            params![del_tc2.to_string()],
        )
        .unwrap();

        // 1. Genuine delegated subagent: child `model_config` has ONLY `_delegate_from` + `_subagent_id`.
        //    Worktree MUST be resolved by walking up to `s_root.model_config._worktrees`!
        let child_cfg = serde_json::json!({
            "_delegate_from": "s_root",
            "_subagent_id": "sub_abc"
        });
        conn.execute(
            "INSERT INTO sessions (id, source, model_config, parent_session_id, started_at, cwd, git_repo_root)
             VALUES ('s_child', 'subagent', ?1, 's_root', 1775000102.0, ?2, ?3)",
            params![
                child_cfg.to_string(),
                main_repo.display().to_string(),
                main_repo.display().to_string(),
            ],
        )
        .unwrap();
        let child_tc = serde_json::json!([{
            "id": "call_child_1",
            "type": "function",
            "function": {
                "name": "mcp__github__list_issues",
                "arguments": serde_json::json!({"repo": "zuchka/tell-tail"}).to_string()
            }
        }]);
        conn.execute(
            "INSERT INTO messages (session_id, role, tool_calls, timestamp)
             VALUES ('s_child', 'assistant', ?1, 1775000103.0)",
            params![child_tc.to_string()],
        )
        .unwrap();

        // 2. Compression continuation (has parent_session_id = 's_root', MUST NOT be tagged subagent!)
        conn.execute(
            "INSERT INTO sessions (id, source, parent_session_id, started_at, cwd)
             VALUES ('s_comp', 'cli', 's_root', 1775000104.0, ?1)",
            params![main_repo.display().to_string()],
        )
        .unwrap();
        let comp_tc = serde_json::json!([{
            "id": "call_comp_1",
            "type": "function",
            "function": { "name": "read_file", "arguments": "{\"path\":\"README.md\"}" }
        }]);
        conn.execute(
            "INSERT INTO messages (session_id, role, tool_calls, timestamp)
             VALUES ('s_comp', 'assistant', ?1, 1775000105.0)",
            params![comp_tc.to_string()],
        )
        .unwrap();

        // 3. `/branch` fork (has parent_session_id + `_branched_from`, MUST NOT be tagged subagent!)
        conn.execute(
            "INSERT INTO sessions (id, source, model_config, parent_session_id, started_at, cwd)
             VALUES ('s_branch', 'cli', '{\"_branched_from\":\"s_root\"}', 's_root', 1775000106.0, ?1)",
            params![main_repo.display().to_string()],
        )
        .unwrap();
        let br_tc = serde_json::json!([{
            "id": "call_branch_1",
            "type": "function",
            "function": { "name": "read_file", "arguments": "{\"path\":\"Cargo.toml\"}" }
        }]);
        conn.execute(
            "INSERT INTO messages (session_id, role, tool_calls, timestamp)
             VALUES ('s_branch', 'assistant', ?1, 1775000107.0)",
            params![br_tc.to_string()],
        )
        .unwrap();

        let store = Store::ephemeral().unwrap();
        let mut state = DbRuntimeState::default();
        drain_hermes_db_once(&db, &mut state, &store).unwrap();

        let child_ev = store
            .find_by_call_id("call_child_1")
            .unwrap()
            .unwrap()
            .event;
        assert!(
            child_ev
                .summary
                .starts_with("[subagent] mcp__github__list_issues")
        );
        assert_eq!(child_ev.parent_call_id.as_deref(), Some("call_del_42"));
        let meta = child_ev.metadata.unwrap();
        assert_eq!(meta["subagent"], Value::Bool(true));
        assert_eq!(meta["mcp_server"], "github");
        assert_eq!(meta["mcp_tool"], "list_issues");
        assert_eq!(meta["branch"], "feat/lane-a");
        assert_eq!(meta["worktree"], wt_dir.display().to_string());
        // Worktree scoping matches main repo scope!
        assert_eq!(
            child_ev.project_id,
            ProjectScope::from_cwd(&main_repo).primary_id()
        );

        let comp_ev = store.find_by_call_id("call_comp_1").unwrap().unwrap().event;
        assert!(!comp_ev.summary.starts_with("[subagent]"));
        assert!(comp_ev.parent_call_id.is_none());

        let br_ev = store
            .find_by_call_id("call_branch_1")
            .unwrap()
            .unwrap()
            .event;
        assert!(!br_ev.summary.starts_with("[subagent]"));
        assert!(br_ev.parent_call_id.is_none());
    }

    #[test]
    fn query_plans_use_primary_key_and_session_index_with_zero_table_scans() {
        let tmp = tempfile::tempdir().unwrap();
        let db = tmp.path().join("state.db");
        let conn = create_v35_db(&db);
        conn.execute(
            "INSERT INTO sessions (id, source, started_at) VALUES ('s1', 'cli', 1775000000.0)",
            [],
        )
        .unwrap();
        for i in 1..=20 {
            conn.execute(
                "INSERT INTO messages (session_id, role, content, timestamp) VALUES ('s1', 'user', ?1, ?2)",
                params![format!("msg {i}"), 1775000000.0 + i as f64],
            )
            .unwrap();
        }

        let plan_inc: String = conn
            .query_row(
                "EXPLAIN QUERY PLAN SELECT id, session_id, role FROM messages WHERE id > 5 ORDER BY id ASC LIMIT 256",
                [],
                |r| r.get(3),
            )
            .unwrap();
        assert!(
            plan_inc.contains("SEARCH messages USING INTEGER PRIMARY KEY"),
            "incremental drain must use PK search, got: {plan_inc}"
        );

        let plan_backfill: String = conn
            .query_row(
                "EXPLAIN QUERY PLAN SELECT id, tool_calls, timestamp FROM messages \
                 WHERE session_id = 's1' AND role = 'assistant' AND tool_calls IS NOT NULL AND id < 20 \
                 ORDER BY id DESC LIMIT 16",
                [],
                |r| r.get(3),
            )
            .unwrap();
        assert!(
            plan_backfill.contains("SEARCH messages USING INDEX idx_messages_session_id"),
            "cold-restart backfill must use session index, got: {plan_backfill}"
        );
    }

    #[test]
    fn burst_1500_rows_drains_completely_across_ticks_with_zero_drops() {
        let tmp = tempfile::tempdir().unwrap();
        let db = tmp.path().join("state.db");
        let conn = create_v35_db(&db);
        conn.execute(
            "INSERT INTO sessions (id, source, started_at) VALUES ('s_burst', 'cli', 1775000000.0)",
            [],
        )
        .unwrap();

        // Seed 1 initial message so checkpoint exists, then insert 1,500 tool rows (> 4 * 256 = 1,024).
        let seed_tc = serde_json::json!([{
            "id": "call_seed",
            "type": "function",
            "function": { "name": "terminal", "arguments": "{\"command\":\"echo seed\"}" }
        }]);
        conn.execute(
            "INSERT INTO messages (session_id, role, tool_calls, timestamp) VALUES ('s_burst', 'assistant', ?1, 1775000001.0)",
            params![seed_tc.to_string()],
        )
        .unwrap();

        let store = Store::ephemeral().unwrap();
        let mut state = DbRuntimeState::default();
        drain_hermes_db_once(&db, &mut state, &store).unwrap();

        conn.execute_batch("BEGIN").unwrap();
        for i in 0..1500 {
            let tc = serde_json::json!([{
                "id": format!("call_b_{i}"),
                "type": "function",
                "function": { "name": "terminal", "arguments": format!("{{\"command\":\"echo {i}\"}}") }
            }]);
            conn.execute(
                "INSERT INTO messages (session_id, role, tool_calls, timestamp) VALUES ('s_burst', 'assistant', ?1, ?2)",
                params![tc.to_string(), 1775000010.0 + i as f64],
            )
            .unwrap();
        }
        conn.execute_batch("COMMIT").unwrap();

        // Pass 1 drains 1,024 rows and signals `caught_up == false`.
        let (n1, caught1) = drain_hermes_db_once(&db, &mut state, &store).unwrap();
        assert_eq!(n1, 1024);
        assert!(!caught1);

        // Pass 2 drains the remaining 476 rows and signals `caught_up == true`.
        let (n2, caught2) = drain_hermes_db_once(&db, &mut state, &store).unwrap();
        assert_eq!(n2, 476);
        assert!(caught2);
        assert_eq!(store.health().unwrap().total_events, 1501);
    }

    #[test]
    fn multi_profile_discovery_caps_at_three_and_skips_deleted_and_symlinks() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("hermes-home");
        std::fs::create_dir_all(home.join("profiles/.deleted")).unwrap();

        // Default DB + 4 named profiles + 1 tombstoned profile
        let default_db = home.join("state.db");
        create_v35_db(&default_db);
        for name in ["alpha", "beta", "gamma", "tombstoned"] {
            let pdir = home.join("profiles").join(name);
            std::fs::create_dir_all(&pdir).unwrap();
            create_v35_db(&pdir.join("state.db"));
        }
        std::fs::write(home.join("profiles/.deleted/tombstoned"), "deleted").unwrap();

        #[cfg(unix)]
        {
            let outside = tmp.path().join("outside.db");
            create_v35_db(&outside);
            let sym_prof = home.join("profiles/symlinked");
            std::fs::create_dir_all(&sym_prof).unwrap();
            std::os::unix::fs::symlink(&outside, sym_prof.join("state.db")).unwrap();
        }

        let found = discover_hermes_db_paths_in(&home);
        assert_eq!(found.len(), MAX_WATCHED_DBS);
        assert!(found.contains(&default_db));
        assert!(
            !found
                .iter()
                .any(|p| p.to_string_lossy().contains("tombstoned")),
            "must skip tombstoned profiles: {found:?}"
        );
        assert!(
            !found
                .iter()
                .any(|p| p.to_string_lossy().contains("symlinked")),
            "must skip symlinked state.db files: {found:?}"
        );
    }

    #[test]
    fn read_only_yaml_mcp_inspector_handles_comments_block_and_flow_lists_and_rejects_symlinks() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = tmp.path().join("config.yaml");
        std::fs::write(
            &cfg,
            r#"
# Hermes configuration
model: claude-sonnet-4-6
mcp_servers:
  # GitHub MCP (unwrapped)
  github:
    command: npx
    args:
      - "-y"
      - "@modelcontextprotocol/server-github"
    env:
      NOTES: |
        mcp-proxy mentioned inside a block scalar must not count
  postgres:
    command: /usr/local/bin/tt
    args: ["mcp-proxy", "--name", "postgres", "--", "npx", "pg-mcp"]
  linear:
    command: tt
    args:
      - mcp-proxy # wrapped block sequence
      - --name
      - linear
      - --
      - npx
      - linear-mcp
  remote_docs:
    url: https://docs.example.com/mcp
    headers:
      Authorization: Bearer fake
terminal:
  backend: local
"#,
        )
        .unwrap();

        assert_eq!(inspect_hermes_mcp_config(&cfg), Some((4, 2)));
        assert_eq!(inspect_hermes_mcp_config_detailed(&cfg), Some((4, 2, 3, 1)));

        // Empty / null mcp_servers
        let empty_cfg = tmp.path().join("empty.yaml");
        std::fs::write(&empty_cfg, "mcp_servers: {}\n").unwrap();
        assert_eq!(inspect_hermes_mcp_config(&empty_cfg), Some((0, 0)));

        // Inline flow map
        let flow_cfg = tmp.path().join("flow.yaml");
        std::fs::write(
            &flow_cfg,
            "mcp_servers: { a: { command: tt, args: [mcp-proxy, --, node] }, b: { url: 'http://127.0.0.1:8000' } }\n",
        )
        .unwrap();
        assert_eq!(inspect_hermes_mcp_config(&flow_cfg), Some((2, 1)));
        assert_eq!(
            inspect_hermes_mcp_config_detailed(&flow_cfg),
            Some((2, 1, 1, 1))
        );

        // Symlink must be rejected!
        #[cfg(unix)]
        {
            let sym = tmp.path().join("sym.yaml");
            std::os::unix::fs::symlink(&cfg, &sym).unwrap();
            assert_eq!(inspect_hermes_mcp_config(&sym), None);
        }
    }

    #[test]
    fn multimodal_sentinel_content_decodes_cleanly() {
        let raw = format!(
            "{CONTENT_JSON_PREFIX}{}",
            serde_json::json!([
                {"type": "text", "text": "line one"},
                {"type": "text", "text": "line two"}
            ])
        );
        assert_eq!(decode_hermes_content(Some(&raw)), "line one\nline two");
    }

    #[cfg(unix)]
    #[test]
    fn read_only_0500_dir_and_wal_truncate_rotation_create_zero_sidecars_and_keep_tailing() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::tempdir().unwrap();
        let ro_dir = tmp.path().join("ro-hermes");
        std::fs::create_dir_all(&ro_dir).unwrap();
        let db = ro_dir.join("state.db");
        {
            let conn = create_v35_db(&db);
            conn.execute(
                "INSERT INTO sessions (id, source, started_at) VALUES ('s_ro', 'cli', 1775000200.0)",
                [],
            )
            .unwrap();
            let tc = serde_json::json!([{
                "id": "call_ro_1",
                "type": "function",
                "function": { "name": "terminal", "arguments": "{\"command\":\"echo ro\"}" }
            }]);
            conn.execute(
                "INSERT INTO messages (session_id, role, tool_calls, timestamp)
                 VALUES ('s_ro', 'assistant', ?1, 1775000201.0)",
                params![tc.to_string()],
            )
            .unwrap();
            conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
                .unwrap();
        }
        let _ = std::fs::remove_file(wal_path_for(&db));
        let _ = std::fs::remove_file(crate::ingest::sessions::sqlite_watch::shm_path_for(&db));

        // Lock dir to 0500: strictly read-only drain & count MUST succeed and create zero sidecars!
        std::fs::set_permissions(&ro_dir, std::fs::Permissions::from_mode(0o500)).unwrap();
        let store = Store::ephemeral().unwrap();
        let mut state = DbRuntimeState::default();
        let count = count_hermes_sessions(&db);
        let res = drain_hermes_db_once(&db, &mut state, &store);
        std::fs::set_permissions(&ro_dir, std::fs::Permissions::from_mode(0o700)).unwrap();

        assert_eq!(count, 1);
        let (ingested, caught) = res.unwrap();
        assert_eq!(ingested, 1);
        assert!(caught);
        assert!(!wal_path_for(&db).exists());
        assert!(!crate::ingest::sessions::sqlite_watch::shm_path_for(&db).exists());

        // Now reopen DB in WAL mode, checkpoint truncate, append another message -> must tail smoothly!
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
            .unwrap();
        let tc2 = serde_json::json!([{
            "id": "call_ro_2",
            "type": "function",
            "function": { "name": "terminal", "arguments": "{\"command\":\"echo after-rotate\"}" }
        }]);
        conn.execute(
            "INSERT INTO messages (session_id, role, tool_calls, timestamp)
             VALUES ('s_ro', 'assistant', ?1, 1775000205.0)",
            params![tc2.to_string()],
        )
        .unwrap();
        let (ingested2, caught2) = drain_hermes_db_once(&db, &mut state, &store).unwrap();
        assert_eq!(ingested2, 1);
        assert!(caught2);
        assert!(store.find_by_call_id("call_ro_2").unwrap().is_some());
    }

    #[test]
    fn sqlite_busy_returns_retry_without_advancing_checkpoint_and_recovers_after_unlock() {
        let tmp = tempfile::tempdir().unwrap();
        let db = tmp.path().join("state.db");
        let writer = create_v35_db(&db);
        writer
            .execute(
                "INSERT INTO sessions (id, source, started_at) VALUES ('s_lock', 'cli', 1775000300.0)",
                [],
            )
            .unwrap();
        let tc = serde_json::json!([{
            "id": "call_lock_1",
            "type": "function",
            "function": { "name": "terminal", "arguments": "{\"command\":\"echo locked\"}" }
        }]);
        writer
            .execute(
                "INSERT INTO messages (session_id, role, tool_calls, timestamp)
                 VALUES ('s_lock', 'assistant', ?1, 1775000301.0)",
                params![tc.to_string()],
            )
            .unwrap();

        // Hold a real exclusive lock (`locking_mode = EXCLUSIVE` + write) so any
        // concurrent reader receives genuine `SQLITE_BUSY` even in WAL mode.
        writer
            .execute_batch("PRAGMA locking_mode = EXCLUSIVE; BEGIN EXCLUSIVE; UPDATE sessions SET title = 'busy' WHERE id = 's_lock'; COMMIT;")
            .unwrap();
        let store = Store::ephemeral().unwrap();
        let mut gate = StampGate::default();
        let mut state = DbRuntimeState::default();
        let retry =
            gate.drain_if_changed(&db, false, || drain_hermes_db_once(&db, &mut state, &store));
        assert!(retry, "SQLITE_BUSY must signal retry without caching stamp");
        assert!(gate.last_stamp.is_none());

        writer
            .execute_batch("PRAGMA locking_mode = NORMAL; SELECT COUNT(*) FROM sessions;")
            .unwrap();
        let retry_after =
            gate.drain_if_changed(&db, false, || drain_hermes_db_once(&db, &mut state, &store));
        assert!(!retry_after);
        assert!(store.find_by_call_id("call_lock_1").unwrap().is_some());
    }

    #[test]
    fn teardown_regressions_symlink_home_nested_yaml_first_run_cap_and_deep_cold_restart_summary() {
        let tmp = tempfile::tempdir().unwrap();

        // 1. Symlinked HERMES_HOME must discover ALL active named profiles (never drop profile #1!).
        #[cfg(unix)]
        {
            let real_home = tmp.path().join("real-hermes");
            for name in ["alpha", "beta"] {
                let pdir = real_home.join("profiles").join(name);
                std::fs::create_dir_all(&pdir).unwrap();
                create_v35_db(&pdir.join("state.db"));
            }
            std::fs::write(
                real_home.join("config.yaml"),
                "mcp_servers:\n  gh:\n    command: npx\n",
            )
            .unwrap();
            let sym_home = tmp.path().join("sym-hermes");
            std::os::unix::fs::symlink(&real_home, &sym_home).unwrap();

            let dbs = discover_hermes_db_paths_in(&sym_home);
            assert_eq!(
                dbs.len(),
                2,
                "symlinked HERMES_HOME must find both profiles: {dbs:?}"
            );
            let cfgs = default_hermes_config_paths_in(&sym_home);
            assert_eq!(
                cfgs.len(),
                1,
                "symlinked HERMES_HOME must discover config.yaml: {cfgs:?}"
            );
        }

        // 2. Hostile YAML: nested `env.args: ["mcp-proxy"]`, `|2` / `>-2` block scalars,
        //    and top-level block scalar containing `mcp_servers:` text.
        let yaml_cfg = tmp.path().join("hostile.yaml");
        std::fs::write(
            &yaml_cfg,
            r#"
system_prompt: |2
  Example:
  mcp_servers:
    fake_prompt_srv:
      command: foo
mcp_servers:
  github:
    command: npx
    args: ["-y", "server-github"]
    env:
      args: ["mcp-proxy"]
      command: ["tt", "mcp-proxy"]
  notes_srv:
    command: node
    args: ["srv.js"]
    description: >-2
      mcp-proxy
      fake_inside_block:
        args: ["mcp-proxy"]
"#,
        )
        .unwrap();
        assert_eq!(
            inspect_hermes_mcp_config(&yaml_cfg),
            Some((2, 0)),
            "nested env.args and block scalars must not cause false wrapped/total counts"
        );

        // 3. First-run hitting full 512-row window returns `caught_up == false` so concurrent writes
        //    never get stranded behind a cached StampGate stamp.
        let big_db = tmp.path().join("big.db");
        let conn = create_v35_db(&big_db);
        conn.execute(
            "INSERT INTO sessions (id, source, started_at) VALUES ('s_big', 'cli', 1775000400.0)",
            [],
        )
        .unwrap();
        conn.execute_batch("BEGIN").unwrap();
        for i in 0..600 {
            conn.execute(
                "INSERT INTO messages (session_id, role, content, timestamp) VALUES ('s_big', 'user', ?1, ?2)",
                params![format!("chat {i}"), 1775000400.0 + i as f64],
            )
            .unwrap();
        }
        conn.execute_batch("COMMIT").unwrap();
        let store_big = Store::ephemeral().unwrap();
        let mut st_big = DbRuntimeState::default();
        let (_, caught_first) = drain_hermes_db_once(&big_db, &mut st_big, &store_big).unwrap();
        assert!(
            !caught_first,
            "full 512-row first-run window must schedule continuation instead of claiming caught_up"
        );
        let (_, caught_second) = drain_hermes_db_once(&big_db, &mut st_big, &store_big).unwrap();
        assert!(caught_second);

        // 4. Cold-restart summary preservation when >16 assistant messages separate call and result.
        let deep_db = tmp.path().join("deep.db");
        let dconn = create_v35_db(&deep_db);
        dconn
            .execute(
                "INSERT INTO sessions (id, source, started_at) VALUES ('s_deep', 'cli', 1775000500.0)",
                [],
            )
            .unwrap();
        let orig_tc = serde_json::json!([{
            "id": "call_deep_1",
            "type": "function",
            "function": { "name": "terminal", "arguments": "{\"command\":\"cargo test --workspace\"}" }
        }]);
        dconn
            .execute(
                "INSERT INTO messages (session_id, role, tool_calls, timestamp)
                 VALUES ('s_deep', 'assistant', ?1, 1775000501.0)",
                params![orig_tc.to_string()],
            )
            .unwrap();
        let store_deep = Store::ephemeral().unwrap();
        let mut st_d1 = DbRuntimeState::default();
        drain_hermes_db_once(&deep_db, &mut st_d1, &store_deep).unwrap();
        assert_eq!(
            store_deep
                .find_by_call_id("call_deep_1")
                .unwrap()
                .unwrap()
                .event
                .summary,
            "terminal: cargo test --workspace"
        );

        // Insert 20 intervening assistant tool-call rows (> LIMIT 16 backfill window!), then result.
        for i in 0..20 {
            let filler = serde_json::json!([{
                "id": format!("call_filler_{i}"),
                "type": "function",
                "function": { "name": "read_file", "arguments": "{\"path\":\"a.rs\"}" }
            }]);
            dconn
                .execute(
                    "INSERT INTO messages (session_id, role, tool_calls, timestamp)
                     VALUES ('s_deep', 'assistant', ?1, ?2)",
                    params![filler.to_string(), 1775000502.0 + i as f64],
                )
                .unwrap();
        }
        dconn
            .execute(
                "INSERT INTO messages (session_id, role, content, tool_call_id, tool_name, timestamp)
                 VALUES ('s_deep', 'tool', '{\"output\":\"failed\",\"exit_code\":101}', 'call_deep_1', 'terminal', 1775000530.0)",
                [],
            )
            .unwrap();

        // Brand-new cold runtime state misses SQL backfill LIMIT 16 -> MUST preserve command summary!
        let mut st_d_cold = DbRuntimeState::default();
        drain_hermes_db_once(&deep_db, &mut st_d_cold, &store_deep).unwrap();
        let done = store_deep.find_by_call_id("call_deep_1").unwrap().unwrap();
        assert_eq!(done.event.verdict, Verdict::Failed);
        assert_eq!(done.event.exit_code, Some(101));
        assert_eq!(
            done.event.summary,
            "terminal: cargo test --workspace (exit 101)"
        );
    }
}
