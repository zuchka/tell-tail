//! Strictly read-only, `O(log N)` incremental enrichment watcher for Cursor IDE's
//! `globalStorage/state.vscdb` (`cursorDiskKV` table).
//!
//! Key guarantees:
//! - Opens `state.vscdb` strictly `SQLITE_OPEN_READ_ONLY` with `PRAGMA query_only = ON`
//!   and a 150ms busy timeout, dropping the connection immediately after every drain
//!   (0 idle FDs, 0 lingering read snapshots blocking Cursor WAL checkpoints, 0 DB mutations).
//! - NEVER full-table-scans multi-GB `state.vscdb` files: seeks strictly via
//!   `WHERE rowid > ?1 ORDER BY rowid ASC LIMIT 256` and seeds first-run checkpoints
//!   at `MAX(rowid).saturating_sub(512)`.
//! - Degrades silently to Layer 1 (`agent-transcripts/*.jsonl`) if `state.vscdb`
//!   is absent, locked (`SQLITE_BUSY`), or switches to `WITHOUT ROWID`.

use crate::{
    event::{
        BlobKind, EventKind, HostStatus, NewEvent, RawBlob, SourceKind, now_ms, sanitize_summary,
    },
    ingest::sessions::{
        cursor::{
            extract_cursor_diff_chunks, extract_cursor_error_text, extract_cursor_exit_code,
            extract_cursor_result_blob, file_uri_to_path, format_cursor_input,
            infer_scope_from_cursor_args, infer_scope_from_cursor_result,
            normalize_cursor_tool_name,
        },
        parse_rfc3339_ms,
    },
    platform,
    scope::ProjectScope,
    store::{SessionCheckpoint, Store},
};
use notify::{EventKind as NotifyEventKind, RecommendedWatcher, RecursiveMode, Watcher};
use rusqlite::{Connection, OpenFlags, params, types::ValueRef};
use serde_json::Value;
use std::{
    collections::HashMap,
    io,
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex},
    time::{Duration, Instant, SystemTime},
};
use tokio::sync::watch;

const INITIAL_TAIL_ROWID_WINDOW: u64 = 512;
const BATCH_ROW_LIMIT: i64 = 256;
const MAX_PASSES_PER_TICK: usize = 4;
const MAX_COMPOSER_CACHE: usize = 256;

#[derive(Default)]
struct WakeState {
    woke: bool,
    stopped: bool,
}

#[derive(Clone, Default)]
struct ComposerHint {
    cwd: Option<String>,
    scope: ProjectScope,
    model: Option<String>,
}

struct StopOnDrop(Arc<(Mutex<WakeState>, Condvar)>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        let (lock, cvar) = &*self.0;
        if let Ok(mut st) = lock.lock() {
            st.stopped = true;
            cvar.notify_all();
        }
    }
}

/// Spawn a strictly read-only, `O(log N)` incremental watcher over Cursor's
/// `globalStorage/state.vscdb` watching `globalStorage/`, `state.vscdb`, and
/// `state.vscdb-wal` (<=3 watch FDs, 0 idle SQLite FDs) for instant macOS `kqueue` wake.
pub fn spawn_cursor_vscdb_watcher(
    vscdb_path: PathBuf,
    store: Arc<Store>,
    mut shutdown: watch::Receiver<bool>,
) -> io::Result<tokio::task::JoinHandle<()>> {
    let signal = Arc::new((Mutex::new(WakeState::default()), Condvar::new()));

    let notify_sig = signal.clone();
    let mut watcher: RecommendedWatcher =
        notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            if let Ok(ev) = res
                && matches!(
                    ev.kind,
                    NotifyEventKind::Create(_) | NotifyEventKind::Modify(_) | NotifyEventKind::Any
                )
            {
                let (lock, cvar) = &*notify_sig;
                if let Ok(mut st) = lock.lock() {
                    st.woke = true;
                    cvar.notify_one();
                }
            }
        })
        .map_err(|e| io::Error::other(format!("cursor vscdb watcher init failed: {e}")))?;

    let stop_guard = StopOnDrop(signal.clone());
    let shutdown_poll = shutdown.clone();
    tokio::spawn(async move {
        let _guard = stop_guard;
        if !*shutdown.borrow() {
            while shutdown.changed().await.is_ok() {
                if *shutdown.borrow() {
                    break;
                }
            }
        }
    });

    let mut watched_targets: HashMap<PathBuf, (u64, u64)> = HashMap::new();
    // Attach initial OS watches synchronously before returning so commits made
    // immediately after `spawn_cursor_vscdb_watcher()` cannot race watch setup.
    sync_vscdb_watches(&mut watcher, &vscdb_path, &mut watched_targets);

    Ok(tokio::task::spawn_blocking(move || {
        let mut last_stamp: Option<DbFileStamp> = None;
        let mut pending_zero_recheck: Option<(DbFileStamp, Instant)> = None;
        let mut composers: HashMap<String, ComposerHint> = HashMap::new();
        let mut retry_ms: u64 = 0;

        sync_vscdb_watches(&mut watcher, &vscdb_path, &mut watched_targets);
        if drain_vscdb_if_changed(
            &vscdb_path,
            &mut last_stamp,
            &mut pending_zero_recheck,
            &mut composers,
            &store,
        ) {
            retry_ms = 100;
        }

        let (lock, cvar) = &*signal;
        loop {
            let wait_dur = if retry_ms > 0 {
                Duration::from_millis(retry_ms)
            } else {
                Duration::from_secs(5)
            };
            let should_stop = {
                let guard = lock.lock().unwrap();
                let (mut st, _) = cvar
                    .wait_timeout_while(guard, wait_dur, |s| {
                        !s.woke
                            && !s.stopped
                            && !*shutdown_poll.borrow()
                            && shutdown_poll.has_changed().is_ok()
                    })
                    .unwrap();
                let stopped =
                    st.stopped || *shutdown_poll.borrow() || shutdown_poll.has_changed().is_err();
                st.woke = false;
                stopped
            };
            if should_stop {
                break;
            }
            sync_vscdb_watches(&mut watcher, &vscdb_path, &mut watched_targets);
            if drain_vscdb_if_changed(
                &vscdb_path,
                &mut last_stamp,
                &mut pending_zero_recheck,
                &mut composers,
                &store,
            ) {
                retry_ms = if retry_ms == 0 {
                    100
                } else {
                    (retry_ms * 2).min(5_000)
                };
            } else {
                retry_ms = 0;
            }
        }
    }))
}

fn wal_path_for(vscdb_path: &Path) -> PathBuf {
    let mut wal_os = vscdb_path.as_os_str().to_os_string();
    wal_os.push("-wal");
    PathBuf::from(wal_os)
}

/// Watch `globalStorage/` (detects DB/WAL creation) plus `state.vscdb` and
/// `state.vscdb-wal` directly so macOS `kqueue` fires immediately on WAL appends
/// instead of waiting for the 5-second fallback timer. Re-attaches automatically
/// if the WAL file is recreated with a new inode after a checkpoint.
fn sync_vscdb_watches(
    watcher: &mut RecommendedWatcher,
    vscdb_path: &Path,
    watched_targets: &mut HashMap<PathBuf, (u64, u64)>,
) {
    let mut desired = Vec::with_capacity(3);
    if let Some(parent) = vscdb_path.parent() {
        desired.push(parent.to_path_buf());
    }
    desired.push(vscdb_path.to_path_buf());
    desired.push(wal_path_for(vscdb_path));

    for target in desired {
        match std::fs::metadata(&target) {
            Ok(meta) => {
                let id = platform::file_identity(&meta);
                if watched_targets.get(&target) != Some(&id) {
                    if watched_targets.remove(&target).is_some() {
                        let _ = watcher.unwatch(&target);
                    }
                    if watcher.watch(&target, RecursiveMode::NonRecursive).is_ok() {
                        watched_targets.insert(target, id);
                    }
                }
            }
            Err(_) => {
                if watched_targets.remove(&target).is_some() {
                    let _ = watcher.unwatch(&target);
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct DbFileStamp {
    db_len: u64,
    db_mtime: Option<SystemTime>,
    wal_len: u64,
    wal_mtime: Option<SystemTime>,
}

fn read_db_stamp(vscdb_path: &Path) -> Option<DbFileStamp> {
    let db_meta = std::fs::metadata(vscdb_path).ok()?;
    if !db_meta.is_file() {
        return None;
    }
    let mut wal_os = vscdb_path.as_os_str().to_os_string();
    wal_os.push("-wal");
    let wal_meta = std::fs::metadata(PathBuf::from(wal_os)).ok();
    Some(DbFileStamp {
        db_len: db_meta.len(),
        db_mtime: db_meta.modified().ok(),
        wal_len: wal_meta.as_ref().map(|m| m.len()).unwrap_or(0),
        wal_mtime: wal_meta.and_then(|m| m.modified().ok()),
    })
}

fn is_sqlite_busy(err: &rusqlite::Error) -> bool {
    matches!(
        err.sqlite_error_code(),
        Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked)
    )
}

const ZERO_RECHECK_MIN_WAIT: Duration = Duration::from_millis(80);

/// Returns `true` if a transient busy lock, a `-wal`-before-`-shm` visibility race,
/// or a >1,024-row burst left more work to retry (so the caller backs off briefly
/// without caching `last_stamp` prematurely).
fn drain_vscdb_if_changed(
    vscdb_path: &Path,
    last_stamp: &mut Option<DbFileStamp>,
    pending_zero_recheck: &mut Option<(DbFileStamp, Instant)>,
    composers: &mut HashMap<String, ComposerHint>,
    store: &Store,
) -> bool {
    let Some(stamp) = read_db_stamp(vscdb_path) else {
        return false;
    };
    if *last_stamp == Some(stamp) {
        return false;
    }
    match drain_vscdb_once(vscdb_path, composers, store) {
        Ok((ingested, true)) => {
            if ingested > 0 || last_stamp.is_none() {
                *last_stamp = Some(stamp);
                *pending_zero_recheck = None;
                false
            } else {
                // On Linux inotify, watching both `globalStorage/` and `state.vscdb-wal`
                // emits back-to-back events before `-shm` publishes the commit. Require at
                // least `ZERO_RECHECK_MIN_WAIT` elapsed before caching `last_stamp` so a
                // duplicate `<1ms` wake never prematurely suppresses the retry.
                match *pending_zero_recheck {
                    Some((prev, started))
                        if prev == stamp && started.elapsed() >= ZERO_RECHECK_MIN_WAIT =>
                    {
                        *last_stamp = Some(stamp);
                        *pending_zero_recheck = None;
                        false
                    }
                    Some((prev, _)) if prev == stamp => true,
                    _ => {
                        *pending_zero_recheck = Some((stamp, Instant::now()));
                        true
                    }
                }
            }
        }
        Ok((_, false)) | Err(_) => {
            *pending_zero_recheck = None;
            true
        }
    }
}

/// Strictly read-only, bounded `O(log N)` drain of new/updated rows from Cursor's `state.vscdb`.
/// Returns `(ingested_count, caught_up)` and drops the SQLite connection immediately (0 idle FDs).
fn drain_vscdb_once(
    vscdb_path: &Path,
    composers: &mut HashMap<String, ComposerHint>,
    store: &Store,
) -> io::Result<(usize, bool)> {
    let meta = std::fs::metadata(vscdb_path)?;
    let identity = platform::file_identity(&meta);

    let conn = Connection::open_with_flags(
        vscdb_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| io::Error::other(format!("cursor vscdb open: {e}")))?;
    let _ = conn.busy_timeout(Duration::from_millis(150));
    let _ = conn.execute_batch("PRAGMA query_only = ON;");

    // Probe integer `rowid` support on `cursorDiskKV`.
    // Propagate `SQLITE_BUSY` / `SQLITE_LOCKED` as `Err` so the caller retries cleanly
    // instead of caching `last_stamp`; degrade silently only on real schema incompatibility
    // (missing table or `WITHOUT ROWID`).
    let max_rowid: i64 = match conn.query_row(
        "SELECT COALESCE(MAX(rowid), 0) FROM cursorDiskKV",
        [],
        |r| r.get::<_, i64>(0),
    ) {
        Ok(n) => n,
        Err(e) if is_sqlite_busy(&e) => {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                format!("cursor vscdb busy: {e}"),
            ));
        }
        Err(_) => return Ok((0, true)),
    };
    if max_rowid <= 0 {
        return Ok((0, true));
    }

    let loaded = store
        .load_checkpoint(vscdb_path)
        .ok()
        .flatten()
        .filter(|cp| (cp.dev, cp.ino) == identity && cp.offset <= max_rowid as u64);

    let mut cursor_rowid: u64 = match loaded {
        Some(cp) => cp.offset,
        None => (max_rowid as u64).saturating_sub(INITIAL_TAIL_ROWID_WINDOW),
    };

    let mut ingested_total = 0usize;
    let mut caught_up = false;
    for _ in 0..MAX_PASSES_PER_TICK {
        let mut hit_busy = false;
        let rows: Vec<(i64, String, Vec<u8>)> = {
            let mut stmt = match conn.prepare(
                "SELECT rowid, key, value
                 FROM cursorDiskKV
                 WHERE rowid > ?1
                 ORDER BY rowid ASC
                 LIMIT ?2",
            ) {
                Ok(s) => s,
                Err(e) => {
                    hit_busy = is_sqlite_busy(&e);
                    if !hit_busy {
                        caught_up = true;
                    }
                    break;
                }
            };
            let mapped = stmt.query_map(params![cursor_rowid as i64, BATCH_ROW_LIMIT], |r| {
                let rowid: i64 = r.get(0)?;
                let key: String = r.get(1)?;
                let val_bytes = match r.get_ref(2)? {
                    ValueRef::Text(b) | ValueRef::Blob(b) => b.to_vec(),
                    _ => Vec::new(),
                };
                Ok((rowid, key, val_bytes))
            });
            match mapped {
                Ok(iter) => {
                    let mut collected = Vec::new();
                    for row_res in iter {
                        match row_res {
                            Ok(row) => collected.push(row),
                            Err(e) if is_sqlite_busy(&e) => {
                                hit_busy = true;
                                break;
                            }
                            Err(_) => {}
                        }
                    }
                    collected
                }
                Err(e) => {
                    hit_busy = is_sqlite_busy(&e);
                    if !hit_busy {
                        caught_up = true;
                    }
                    break;
                }
            }
        };

        if hit_busy {
            caught_up = false;
            break;
        }
        if rows.is_empty() {
            caught_up = true;
            break;
        }
        let fetched = rows.len();
        let mut batch = Vec::new();
        for (rowid, key, val_bytes) in rows {
            if rowid as u64 > cursor_rowid {
                cursor_rowid = rowid as u64;
            }
            if val_bytes.is_empty() || val_bytes.len() > 4 * 1024 * 1024 {
                continue;
            }
            if let Some(composer_id) = key.strip_prefix("composerData:") {
                if let Ok(doc) = serde_json::from_slice::<Value>(&val_bytes) {
                    update_composer_hint(composers, composer_id, &doc);
                }
            } else if let Some(rest) = key.strip_prefix("bubbleId:")
                && let Some((composer_id, bubble_id)) = rest.split_once(':')
                && let Ok(doc) = serde_json::from_slice::<Value>(&val_bytes)
                && doc.get("toolFormerData").is_some_and(Value::is_object)
            {
                // O(log N) unique-key lookup for composer metadata if created before
                // our initial `MAX(rowid) - 512` tail window.
                if !composers.contains_key(composer_id) {
                    load_composer_hint_by_key(&conn, composers, composer_id);
                }
                if let Some(ev) =
                    parse_cursor_bubble(composer_id, bubble_id, &doc, composers.get(composer_id))
                {
                    batch.push(ev);
                }
            }
        }
        if !batch.is_empty() {
            ingested_total += batch.len();
            let _ = store.ingest_batch(batch);
        }
        if (fetched as i64) < BATCH_ROW_LIMIT {
            caught_up = true;
            break;
        }
    }

    // Explicitly close Cursor's DB handle immediately (0 idle FDs!).
    drop(conn);

    let _ = store.save_checkpoint(
        vscdb_path,
        &SessionCheckpoint {
            dev: identity.0,
            ino: identity.1,
            offset: cursor_rowid,
            session_id: None,
            cwd: None,
        },
    );

    Ok((ingested_total, caught_up))
}

fn load_composer_hint_by_key(
    conn: &Connection,
    composers: &mut HashMap<String, ComposerHint>,
    composer_id: &str,
) {
    let key = format!("composerData:{composer_id}");
    let bytes_opt: Option<Vec<u8>> = conn
        .query_row(
            "SELECT value FROM cursorDiskKV WHERE key = ?1 LIMIT 1",
            params![key],
            |r| match r.get_ref(0)? {
                ValueRef::Text(b) | ValueRef::Blob(b) => Ok(b.to_vec()),
                _ => Ok(Vec::new()),
            },
        )
        .ok();
    if let Some(bytes) = bytes_opt.filter(|b| !b.is_empty() && b.len() <= 4 * 1024 * 1024)
        && let Ok(doc) = serde_json::from_slice::<Value>(&bytes)
    {
        update_composer_hint(composers, composer_id, &doc);
        return;
    }
    // Insert empty marker (respecting `MAX_COMPOSER_CACHE`) so we don't repeat
    // the lookup for every bubble in the same composer or leak unboundedly on misses.
    if composers.len() >= MAX_COMPOSER_CACHE
        && !composers.contains_key(composer_id)
        && let Some(first) = composers.keys().next().cloned()
    {
        composers.remove(&first);
    }
    composers.entry(composer_id.to_string()).or_default();
}

fn update_composer_hint(
    composers: &mut HashMap<String, ComposerHint>,
    composer_id: &str,
    doc: &Value,
) {
    if composers.len() >= MAX_COMPOSER_CACHE
        && !composers.contains_key(composer_id)
        && let Some(first) = composers.keys().next().cloned()
    {
        composers.remove(&first);
    }
    let entry = composers.entry(composer_id.to_string()).or_default();
    if let Some(model) = doc
        .get("lastUsedModel")
        .or_else(|| doc.pointer("/modelConfig/modelName"))
        .and_then(Value::as_str)
    {
        entry.model = Some(model.to_string());
    }
    if entry.scope.primary_id().is_none() {
        let mut candidate_paths: Vec<PathBuf> = Vec::new();
        for key in ["workspacePath", "cwd", "projectPath"] {
            if let Some(s) = doc.get(key).and_then(Value::as_str) {
                candidate_paths.push(PathBuf::from(s));
            }
        }
        for uri in [
            doc.get("workspaceUri").and_then(Value::as_str),
            doc.pointer("/context/workspaceUri").and_then(Value::as_str),
        ]
        .into_iter()
        .flatten()
        {
            if let Some(p) = file_uri_to_path(uri) {
                candidate_paths.push(p);
            }
        }
        if let Some(arr) = doc
            .get("allAttachedFileCodeChunksUris")
            .and_then(Value::as_array)
        {
            for v in arr.iter().take(8) {
                if let Some(p) = v.as_str().and_then(file_uri_to_path) {
                    candidate_paths.push(p);
                }
            }
        }
        if let Some(obj) = doc.get("originalFileStates").and_then(Value::as_object) {
            for k in obj.keys().take(8) {
                if let Some(p) = file_uri_to_path(k) {
                    candidate_paths.push(p);
                } else if Path::new(k).is_absolute() {
                    candidate_paths.push(PathBuf::from(k));
                }
            }
        }

        for p in candidate_paths {
            let dir = if p.is_dir() {
                Some(p.as_path())
            } else {
                p.ancestors().find(|a| a.is_dir())
            };
            if let Some(dir) = dir {
                let scope = ProjectScope::from_cwd(dir);
                if scope.primary_id().is_some() {
                    entry.cwd = Some(dir.to_string_lossy().into_owned());
                    entry.scope = scope;
                    break;
                }
            }
        }
    }
}

fn parse_cursor_bubble(
    composer_id: &str,
    bubble_id: &str,
    doc: &Value,
    composer_hint: Option<&ComposerHint>,
) -> Option<NewEvent> {
    let tf = doc.get("toolFormerData").filter(|v| v.is_object())?;
    let raw_name = tf
        .get("name")
        .or_else(|| tf.get("toolCallType"))
        .or_else(|| tf.get("toolName"))
        .or_else(|| tf.get("tool"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())?;

    let call_id = tf
        .get("toolCallId")
        .or_else(|| tf.get("callId"))
        .or_else(|| tf.get("id"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or(bubble_id)
        .to_string();

    let raw_args_val = tf
        .get("rawArgs")
        .or_else(|| tf.get("params"))
        .or_else(|| tf.get("args"))
        .unwrap_or(&Value::Null);
    let parsed_args: Value = match raw_args_val {
        Value::String(s) => {
            serde_json::from_str::<Value>(s).unwrap_or_else(|_| Value::String(s.clone()))
        }
        other => other.clone(),
    };

    let tool_name = normalize_cursor_tool_name(raw_name, &parsed_args);
    let (mut input_blob, hint) = format_cursor_input(&tool_name, &parsed_args);

    let result_val = tf.get("result").or_else(|| tf.get("output"));
    let parsed_result: Value = match result_val {
        Some(Value::String(s)) if s.trim_start().starts_with('{') => {
            serde_json::from_str::<Value>(s).unwrap_or(Value::Null)
        }
        Some(other) => other.clone(),
        None => Value::Null,
    };

    // For `edit_file` calls whose rawArgs only contain `code_edit` (without real `-`/`+`
    // diff markers), prefer Cursor's real unified diff chunks from `result.diff.chunks[]`.
    if matches!(
        tool_name.as_str(),
        "edit_file" | "StrReplace" | "search_replace" | "MultiEdit"
    ) && parsed_args.get("old_string").is_none()
        && parsed_args.get("old_str").is_none()
        && let Some(chunks_diff) = extract_cursor_diff_chunks(&parsed_result)
    {
        let path = parsed_args
            .get("path")
            .or_else(|| parsed_args.get("file_path"))
            .or_else(|| parsed_args.get("target_file"))
            .or_else(|| parsed_args.get("relative_workspace_path"))
            .and_then(Value::as_str)
            .unwrap_or("file");
        let unified = format!("--- a/{path}\n+++ b/{path}\n{chunks_diff}");
        input_blob = Some(RawBlob::new(BlobKind::Diff, unified));
    }

    let result_blob = extract_cursor_result_blob(result_val);
    let result_text = result_blob
        .as_ref()
        .map(|b| b.content.as_str())
        .unwrap_or("");
    let exit_code = extract_cursor_exit_code(result_text, Some(tf));

    let status_raw = tf
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_ascii_lowercase();
    let user_decision = tf
        .pointer("/additionalData/userDecision")
        .or_else(|| tf.get("userDecision"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_ascii_lowercase();

    let host_status = if matches!(user_decision.as_str(), "rejected" | "denied")
        || matches!(status_raw.as_str(), "rejected" | "denied")
    {
        HostStatus::Denied
    } else if matches!(status_raw.as_str(), "cancelled" | "canceled" | "aborted") {
        HostStatus::Cancelled
    } else if matches!(
        status_raw.as_str(),
        "running" | "loading" | "pending" | "in_progress"
    ) {
        HostStatus::Running
    } else if matches!(status_raw.as_str(), "error" | "failed") {
        HostStatus::Failed
    } else {
        HostStatus::Completed
    };

    let explicit_err = matches!(host_status, HostStatus::Failed)
        || tf.get("error").is_some_and(is_truthy_cursor_error)
        || exit_code.is_some_and(|c| c != 0);

    let tool_error = if host_status == HostStatus::Running {
        None
    } else {
        Some(explicit_err)
    };

    let mut summary = if hint.is_empty() {
        tool_name.clone()
    } else {
        format!("{tool_name}: {hint}")
    };
    if let Some(code) = exit_code.filter(|&c| c != 0) {
        summary.push_str(&format!(" (exit {code})"));
    } else if host_status == HostStatus::Denied {
        summary.push_str(" (denied)");
    } else if explicit_err && host_status == HostStatus::Completed {
        summary.push_str(" (error)");
    }

    let (cwd, scope) = infer_scope_from_cursor_args(&parsed_args)
        .or_else(|| infer_scope_from_cursor_result(&parsed_result))
        .map(|(c, s)| (Some(c), s))
        .unwrap_or_else(|| {
            composer_hint
                .map(|h| (h.cwd.clone(), h.scope.clone()))
                .unwrap_or((None, ProjectScope::default()))
        });
    let project_id = scope.primary_id();

    let ts_ms = parse_bubble_ts_ms(doc, tf).unwrap_or_else(now_ms);
    let duration_ms = tf
        .get("durationMs")
        .or_else(|| tf.get("duration_ms"))
        .and_then(Value::as_i64)
        .filter(|&d| (0..=3_600_000).contains(&d));

    let err_text = extract_cursor_error_text(tf.get("error"));
    let output_blob = if !err_text.is_empty()
        && (result_blob.is_none()
            || (matches!(host_status, HostStatus::Failed)
                && result_blob
                    .as_ref()
                    .is_some_and(|b| b.kind == BlobKind::Json)))
    {
        Some(RawBlob::new(BlobKind::Output, err_text))
    } else {
        result_blob
    };

    Some(NewEvent {
        ts_ms,
        project_id,
        source_kind: SourceKind::Agent,
        source_name: "cursor".into(),
        session_id: Some(composer_id.to_string()),
        call_id: Some(call_id),
        parent_call_id: None,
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
        metadata: Some(serde_json::json!({
            "transport": "state-vscdb",
            "surface": "ide",
            "bubble_id": bubble_id,
            "model": composer_hint.and_then(|h| h.model.clone()),
            "cwd": cwd,
        })),
    })
}

fn is_truthy_cursor_error(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::String(s) => !s.trim().is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(m) => !m.is_empty(),
        Value::Number(n) => n.as_i64() != Some(0),
    }
}

fn parse_bubble_ts_ms(doc: &Value, tf: &Value) -> Option<i64> {
    for v in [
        tf.get("completedAt"),
        tf.get("createdAt"),
        doc.get("createdAt"),
        doc.get("timestamp"),
    ]
    .into_iter()
    .flatten()
    {
        if let Some(s) = v.as_str()
            && let Some(ms) = parse_rfc3339_ms(s)
        {
            return Some(ms);
        }
        if let Some(n) = v.as_i64() {
            return Some(if n < 10_000_000_000 { n * 1000 } else { n });
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::Verdict;
    use crate::ingest::sessions::SessionParser;
    use crate::ingest::sessions::cursor::CursorTranscriptParser;
    use crate::scope::ProjectId;
    use crate::store::QueryFilter;

    #[test]
    fn vscdb_rowid_seek_enriches_transcript_without_full_scan_or_db_mutation() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("cursor-proj");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        let canon = repo.canonicalize().unwrap();
        let slug = canon
            .to_string_lossy()
            .trim_start_matches('/')
            .replace('/', "-");

        let vscdb_path = tmp.path().join("state.vscdb");
        {
            let conn = Connection::open(&vscdb_path).unwrap();
            conn.execute_batch(
                "CREATE TABLE cursorDiskKV (key TEXT UNIQUE ON CONFLICT REPLACE, value BLOB);",
            )
            .unwrap();
            // Seed 1500 ancient non-tool chat bubbles (must NOT be full-scanned!)
            let tx = conn.unchecked_transaction().unwrap();
            for i in 0..1500 {
                tx.execute(
                    "INSERT INTO cursorDiskKV (key, value) VALUES (?1, ?2)",
                    params![
                        format!("bubbleId:old-sess:b{i}"),
                        r#"{"type":2,"text":"ancient chat"}"#
                    ],
                )
                .unwrap();
            }
            // Add composer metadata + a failing shell tool bubble + a user-denied edit bubble
            tx.execute(
                "INSERT INTO cursorDiskKV (key, value) VALUES (?1, ?2)",
                params![
                    "composerData:sess-live",
                    serde_json::json!({
                        "composerId": "sess-live",
                        "workspacePath": canon.display().to_string(),
                        "lastUsedModel": "claude-4-sonnet"
                    })
                    .to_string()
                ],
            )
            .unwrap();
            tx.execute(
                "INSERT INTO cursorDiskKV (key, value) VALUES (?1, ?2)",
                params![
                    "bubbleId:sess-live:b_cmd",
                    serde_json::json!({
                        "type": 2,
                        "createdAt": 1_765_200_000_000i64,
                        "toolFormerData": {
                            "toolCallId": "tc_1",
                            "name": "Shell",
                            "status": "completed",
                            "rawArgs": "{\"command\":\"cargo test --lib\"}",
                            "result": "{\"exitCode\":101,\"stderr\":\"FAILED token_check\"}"
                        }
                    })
                    .to_string()
                ],
            )
            .unwrap();
            tx.execute(
                "INSERT INTO cursorDiskKV (key, value) VALUES (?1, ?2)",
                params![
                    "bubbleId:sess-live:b_deny",
                    serde_json::json!({
                        "type": 2,
                        "createdAt": 1_765_200_001_000i64,
                        "toolFormerData": {
                            "toolCallId": "tc_2",
                            "name": "StrReplace",
                            "status": "completed",
                            "userDecision": "rejected",
                            "rawArgs": serde_json::json!({
                                "path": canon.join("src/auth.rs").display().to_string(),
                                "old_string": "allow()",
                                "new_string": "deny()"
                            }).to_string()
                        }
                    })
                    .to_string()
                ],
            )
            .unwrap();
            tx.commit().unwrap();
        }

        let before_bytes = std::fs::read(&vscdb_path).unwrap();
        let store = Store::ephemeral().unwrap();

        // Layer 1 ingests tc_1 input-only from `agent-transcripts/sess-live.jsonl` first
        let transcript = tmp
            .path()
            .join("projects")
            .join(&slug)
            .join("agent-transcripts/sess-live.jsonl");
        let mut t_parser = CursorTranscriptParser::with_workspace_storage(None);
        let l1_line = serde_json::json!({
            "role": "assistant",
            "timestamp": "2026-12-08T14:00:00Z",
            "message": {
                "content": [{
                    "type": "tool_use",
                    "id": "tc_1",
                    "name": "Shell",
                    "input": { "command": "cargo test --lib" }
                }]
            }
        });
        for ev in t_parser.parse_line(&transcript, l1_line.to_string().as_bytes()) {
            store.ingest(ev).unwrap();
        }
        assert_eq!(store.query(&QueryFilter::default()).unwrap().len(), 1);

        // Layer 2 drains state.vscdb read-only -> enriches tc_1 in place + adds tc_2 (Denied)
        let mut composers = HashMap::new();
        let n = drain_vscdb_once(&vscdb_path, &mut composers, &store)
            .unwrap()
            .0;
        assert_eq!(n, 2);

        // Second drain with no DB changes returns 0 (checkpoint persisted!)
        assert_eq!(
            drain_vscdb_once(&vscdb_path, &mut composers, &store)
                .unwrap()
                .0,
            0
        );

        // Verify `state.vscdb` was NOT mutated byte-for-byte!
        assert_eq!(std::fs::read(&vscdb_path).unwrap(), before_bytes);

        let repo_id = ProjectId::at(&repo).unwrap();
        let events = store
            .query(&QueryFilter {
                project_id: Some(repo_id.0),
                source_name: Some("cursor".into()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(
            events.len(),
            2,
            "tc_1 must merge in place (no duplicate!), plus tc_2"
        );

        let cmd = events
            .iter()
            .find(|e| e.call_id.as_deref() == Some("tc_1"))
            .unwrap();
        assert_eq!(cmd.verdict, Verdict::Failed);
        assert_eq!(cmd.exit_code, Some(101));
        let cmd_detail = store.detail(cmd.seq).unwrap().unwrap();
        assert!(
            cmd_detail
                .output
                .unwrap()
                .content
                .contains("FAILED token_check")
        );

        let deny = events
            .iter()
            .find(|e| e.call_id.as_deref() == Some("tc_2"))
            .unwrap();
        assert_eq!(deny.verdict, Verdict::Denied);
        let deny_detail = store.detail(deny.seq).unwrap().unwrap();
        assert_eq!(deny_detail.input.as_ref().unwrap().kind, BlobKind::Diff);

        // Simulate Cursor updating a live bubble via INSERT OR REPLACE (assigns higher rowid!)
        {
            let conn = Connection::open(&vscdb_path).unwrap();
            conn.execute(
                "INSERT INTO cursorDiskKV (key, value) VALUES (?1, ?2)",
                params![
                    "bubbleId:sess-live:b_live",
                    serde_json::json!({
                        "type": 2,
                        "toolFormerData": {
                            "toolCallId": "tc_3",
                            "name": "Shell",
                            "status": "running",
                            "rawArgs": "{\"command\":\"npm test\"}"
                        }
                    })
                    .to_string()
                ],
            )
            .unwrap();
        }
        assert_eq!(
            drain_vscdb_once(&vscdb_path, &mut composers, &store)
                .unwrap()
                .0,
            1
        );
        {
            let conn = Connection::open(&vscdb_path).unwrap();
            conn.execute(
                "INSERT INTO cursorDiskKV (key, value) VALUES (?1, ?2)",
                params![
                    "bubbleId:sess-live:b_live",
                    serde_json::json!({
                        "type": 2,
                        "toolFormerData": {
                            "toolCallId": "tc_3",
                            "name": "Shell",
                            "status": "completed",
                            "rawArgs": "{\"command\":\"npm test\"}",
                            "result": "{\"exitCode\":0,\"stdout\":\"all green\"}"
                        }
                    })
                    .to_string()
                ],
            )
            .unwrap();
        }
        assert_eq!(
            drain_vscdb_once(&vscdb_path, &mut composers, &store)
                .unwrap()
                .0,
            1
        );
        let tc3 = store.find_by_call_id("tc_3").unwrap().unwrap();
        assert_eq!(tc3.event.verdict, Verdict::Ok);
        assert_eq!(tc3.event.exit_code, Some(0));
        assert_eq!(tc3.output.unwrap().content, "all green");
    }

    #[test]
    fn parses_real_cursor_diff_chunks_error_json_list_dir_resulting_cwd_and_bounds_cache() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("ding");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        let canon = repo.canonicalize().unwrap();
        let repo_id = ProjectId::at(&repo).unwrap();

        let vscdb_path = tmp.path().join("state.vscdb");
        {
            let conn = Connection::open(&vscdb_path).unwrap();
            conn.execute_batch(
                "CREATE TABLE cursorDiskKV (key TEXT UNIQUE ON CONFLICT REPLACE, value BLOB);",
            )
            .unwrap();
            // 1. Real `edit_file` bubble with `result.diff.chunks[].diffString` (no `old_string`)
            conn.execute(
                "INSERT INTO cursorDiskKV (key, value) VALUES (?1, ?2)",
                params![
                    "bubbleId:c-real:b1",
                    serde_json::json!({
                        "type": 2,
                        "toolFormerData": {
                            "toolCallId": "tool_edit_1",
                            "name": "edit_file",
                            "status": "completed",
                            "userDecision": "accepted",
                            "rawArgs": serde_json::json!({
                                "target_file": "conf.d/theme.fish",
                                "instructions": "Add nord theme",
                                "code_edit": "set -g theme_color_scheme nord"
                            }).to_string(),
                            "result": serde_json::json!({
                                "diff": {
                                    "chunks": [{
                                        "diffString": "- old\n+ set -g theme_color_scheme nord\n",
                                        "oldStart": 1,
                                        "newStart": 1,
                                        "oldLines": 1,
                                        "newLines": 1
                                    }]
                                },
                                "isApplied": true
                            }).to_string()
                        }
                    })
                    .to_string()
                ],
            )
            .unwrap();
            // 2. Real `run_terminal_cmd` error bubble with JSON-encoded `error` string
            conn.execute(
                "INSERT INTO cursorDiskKV (key, value) VALUES (?1, ?2)",
                params![
                    "bubbleId:c-real:b2",
                    serde_json::json!({
                        "type": 2,
                        "toolFormerData": {
                            "toolCallId": "tool_err_1",
                            "name": "run_terminal_cmd",
                            "status": "error",
                            "rawArgs": serde_json::json!({
                                "command": "mix run -e \"1+1\"",
                                "is_background": false
                            }).to_string(),
                            "error": serde_json::json!({
                                "clientVisibleErrorMessage": "Invalid args",
                                "modelVisibleErrorMessage": "Argument command must not contain newline characters."
                            }).to_string()
                        }
                    })
                    .to_string()
                ],
            )
            .unwrap();
            // 3. Real `run_terminal_cmd` scoped purely via `result.resultingWorkingDirectory`
            conn.execute(
                "INSERT INTO cursorDiskKV (key, value) VALUES (?1, ?2)",
                params![
                    "bubbleId:c-cwd-only:b3",
                    serde_json::json!({
                        "type": 2,
                        "toolFormerData": {
                            "toolCallId": "tool_cwd_1",
                            "name": "run_terminal_cmd",
                            "status": "completed",
                            "rawArgs": serde_json::json!({
                                "command": "git status",
                                "is_background": false
                            }).to_string(),
                            "result": serde_json::json!({
                                "output": "On branch main",
                                "resultingWorkingDirectory": canon.display().to_string()
                            }).to_string()
                        }
                    })
                    .to_string()
                ],
            )
            .unwrap();
            // 4. Real `list_dir` bubble with `relative_workspace_path` and `result.files[]`
            conn.execute(
                "INSERT INTO cursorDiskKV (key, value) VALUES (?1, ?2)",
                params![
                    "bubbleId:c-real:b4",
                    serde_json::json!({
                        "type": 2,
                        "toolFormerData": {
                            "toolCallId": "tool_ls_1",
                            "name": "list_dir",
                            "status": "completed",
                            "rawArgs": serde_json::json!({
                                "relative_workspace_path": "conf.d"
                            }).to_string(),
                            "result": serde_json::json!({
                                "files": [
                                    {"name": "theme.fish", "isDirectory": false},
                                    {"name": "sub", "isDirectory": true}
                                ]
                            }).to_string()
                        }
                    })
                    .to_string()
                ],
            )
            .unwrap();
        }

        let store = Store::ephemeral().unwrap();
        let mut composers = HashMap::new();
        // Pre-fill composers to MAX_COMPOSER_CACHE to verify cache misses stay bounded!
        for i in 0..MAX_COMPOSER_CACHE {
            composers.insert(format!("old-{i}"), ComposerHint::default());
        }

        let n = drain_vscdb_once(&vscdb_path, &mut composers, &store)
            .unwrap()
            .0;
        assert_eq!(n, 4);
        assert!(
            composers.len() <= MAX_COMPOSER_CACHE,
            "composer cache must stay bounded on misses (len={})",
            composers.len()
        );

        let edit = store.find_by_call_id("tool_edit_1").unwrap().unwrap();
        let edit_in = edit.input.unwrap();
        assert_eq!(edit_in.kind, BlobKind::Diff);
        assert!(edit_in.content.contains("+ set -g theme_color_scheme nord"));
        let edit_out = edit.output.unwrap();
        assert!(
            !edit_out.content.starts_with("{\"diff\":"),
            "must unpack diff chunks, not raw JSON"
        );
        assert!(edit_out.content.contains("@@ -1,1 +1,1 @@"));

        let err = store.find_by_call_id("tool_err_1").unwrap().unwrap();
        assert_eq!(err.event.verdict, Verdict::Failed);
        let err_out = err.output.unwrap().content;
        assert!(!err_out.starts_with('{'), "must unwrap error JSON object");
        assert!(err_out.contains("must not contain newline characters"));

        let cwd_ev = store.find_by_call_id("tool_cwd_1").unwrap().unwrap();
        assert_eq!(
            cwd_ev.event.project_id.as_deref(),
            Some(repo_id.0.as_str()),
            "must scope run_terminal_cmd using result.resultingWorkingDirectory"
        );

        let ls = store.find_by_call_id("tool_ls_1").unwrap().unwrap();
        assert_eq!(ls.event.summary, "list_dir: conf.d");
        let ls_out = ls.output.unwrap().content;
        assert_eq!(ls_out, "theme.fish\nsub/");
    }

    #[test]
    fn empty_result_json_never_shadows_cursor_error_and_secondary_tools_format_cleanly() {
        let tmp = tempfile::tempdir().unwrap();
        let vscdb_path = tmp.path().join("state.vscdb");
        {
            let conn = Connection::open(&vscdb_path).unwrap();
            conn.execute_batch(
                "CREATE TABLE cursorDiskKV (key TEXT UNIQUE ON CONFLICT REPLACE, value BLOB);",
            )
            .unwrap();
            // 1. Real failed `delete_file` where `result: "{}"` used to shadow `error`!
            conn.execute(
                "INSERT INTO cursorDiskKV (key, value) VALUES (?1, ?2)",
                params![
                    "bubbleId:c-sec:b1",
                    serde_json::json!({
                        "type": 2,
                        "toolFormerData": {
                            "toolCallId": "tool_del_err",
                            "name": "delete_file",
                            "status": "error",
                            "rawArgs": "{\"target_file\":\"/tmp/test_redis_config.toml\"}",
                            "result": "{}",
                            "error": "{\"clientVisibleErrorMessage\":\"Could not find file /tmp/test_redis_config.toml\"}"
                        }
                    })
                    .to_string()
                ],
            )
            .unwrap();
            // 2. Real `web_search` with `search_term` and `references[]`
            conn.execute(
                "INSERT INTO cursorDiskKV (key, value) VALUES (?1, ?2)",
                params![
                    "bubbleId:c-sec:b2",
                    serde_json::json!({
                        "type": 2,
                        "toolFormerData": {
                            "toolCallId": "tool_web_1",
                            "name": "web_search",
                            "status": "completed",
                            "rawArgs": "{\"search_term\":\"rust sqlite wal\"}",
                            "result": serde_json::json!({
                                "references": [
                                    { "title": "SQLite WAL", "url": "https://sqlite.org/wal.html" }
                                ]
                            }).to_string()
                        }
                    })
                    .to_string()
                ],
            )
            .unwrap();
            // 3. Real `codebase_search` with `codeResults[]`
            conn.execute(
                "INSERT INTO cursorDiskKV (key, value) VALUES (?1, ?2)",
                params![
                    "bubbleId:c-sec:b3",
                    serde_json::json!({
                        "type": 2,
                        "toolFormerData": {
                            "toolCallId": "tool_cs_1",
                            "name": "codebase_search",
                            "status": "completed",
                            "rawArgs": "{\"query\":\"rate calculation\"}",
                            "result": serde_json::json!({
                                "codeResults": [
                                    { "codeBlock": { "relativeWorkspacePath": "src/rates.rs", "range": { "startPosition": { "line": 10 }, "endPosition": { "line": 25 } } } }
                                ]
                            }).to_string()
                        }
                    })
                    .to_string()
                ],
            )
            .unwrap();
            // 4. Real `grep_search` fallback metadata JSON -> typed `BlobKind::Json` (pretty-printed)
            conn.execute(
                "INSERT INTO cursorDiskKV (key, value) VALUES (?1, ?2)",
                params![
                    "bubbleId:c-sec:b4",
                    serde_json::json!({
                        "type": 2,
                        "toolFormerData": {
                            "toolCallId": "tool_grep_1",
                            "name": "grep_search",
                            "status": "completed",
                            "rawArgs": "{\"query\":\"_rate\"}",
                            "result": "{\"internal\":{\"limitHit\":false}}"
                        }
                    })
                    .to_string()
                ],
            )
            .unwrap();
        }

        let store = Store::ephemeral().unwrap();
        let mut composers = HashMap::new();
        assert_eq!(
            drain_vscdb_once(&vscdb_path, &mut composers, &store)
                .unwrap()
                .0,
            4
        );

        let del = store.find_by_call_id("tool_del_err").unwrap().unwrap();
        assert_eq!(del.event.verdict, Verdict::Failed);
        assert_eq!(
            del.output.unwrap().content,
            "Could not find file /tmp/test_redis_config.toml"
        );

        let web = store.find_by_call_id("tool_web_1").unwrap().unwrap();
        assert_eq!(web.event.summary, "web_search: rust sqlite wal");
        assert_eq!(
            web.output.unwrap().content,
            "SQLite WAL — https://sqlite.org/wal.html"
        );

        let cs = store.find_by_call_id("tool_cs_1").unwrap().unwrap();
        assert_eq!(cs.output.unwrap().content, "src/rates.rs (L10-L25)");

        let grep = store.find_by_call_id("tool_grep_1").unwrap().unwrap();
        let grep_out = grep.output.unwrap();
        assert_eq!(grep_out.kind, BlobKind::Json);
        assert!(
            grep_out.content.contains('\n'),
            "fallback JSON should be pretty-printed"
        );
    }

    #[tokio::test]
    async fn vscdb_watcher_wakes_promptly_on_wal_commit() {
        let tmp = tempfile::tempdir().unwrap();
        let gs = tmp.path().join("globalStorage");
        std::fs::create_dir_all(&gs).unwrap();
        let vscdb_path = gs.join("state.vscdb");

        let conn = Connection::open(&vscdb_path).unwrap();
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             CREATE TABLE cursorDiskKV (key TEXT UNIQUE ON CONFLICT REPLACE, value BLOB);",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO cursorDiskKV (key, value) VALUES ('bubbleId:s1:b0', '{\"type\":2}')",
            [],
        )
        .unwrap();

        let store = Store::ephemeral().unwrap();
        let mut rx = store.subscribe();
        let (stop_tx, stop_rx) = watch::channel(false);
        let handle =
            spawn_cursor_vscdb_watcher(vscdb_path.clone(), store.clone(), stop_rx).unwrap();

        // Wait briefly for initial scan + file/WAL watches to attach.
        tokio::time::sleep(Duration::from_millis(250)).await;

        let t0 = std::time::Instant::now();
        conn.execute(
            "INSERT INTO cursorDiskKV (key, value) VALUES (?1, ?2)",
            params![
                "bubbleId:s1:b_fast",
                serde_json::json!({
                    "type": 2,
                    "toolFormerData": {
                        "toolCallId": "tc_wal_fast",
                        "name": "run_terminal_cmd",
                        "status": "completed",
                        "rawArgs": "{\"command\":\"echo fast\"}",
                        "result": "{\"output\":\"fast\"}"
                    }
                })
                .to_string()
            ],
        )
        .unwrap();

        let ev = tokio::time::timeout(Duration::from_millis(1500), rx.recv())
            .await
            .expect("watcher must wake via DB/WAL kqueue well before the 5s fallback timer")
            .unwrap();
        assert_eq!(ev.call_id.as_deref(), Some("tc_wal_fast"));
        assert!(
            t0.elapsed() < Duration::from_millis(1500),
            "WAL wake took {:?}",
            t0.elapsed()
        );

        let _ = stop_tx.send(true);
        let _ = handle.await;
    }

    #[tokio::test]
    async fn vscdb_watcher_retries_after_sqlite_busy_without_requiring_another_write() {
        let tmp = tempfile::tempdir().unwrap();
        let gs = tmp.path().join("globalStorage");
        std::fs::create_dir_all(&gs).unwrap();
        let vscdb_path = gs.join("state.vscdb");

        let conn = Connection::open(&vscdb_path).unwrap();
        conn.execute_batch(
            "PRAGMA journal_mode = DELETE;
             CREATE TABLE cursorDiskKV (key TEXT UNIQUE ON CONFLICT REPLACE, value BLOB);
             INSERT INTO cursorDiskKV (key, value) VALUES ('bubbleId:s1:b0', '{\"type\":2}');",
        )
        .unwrap();

        let store = Store::ephemeral().unwrap();
        let mut rx = store.subscribe();
        let (stop_tx, stop_rx) = watch::channel(false);
        let handle =
            spawn_cursor_vscdb_watcher(vscdb_path.clone(), store.clone(), stop_rx).unwrap();

        tokio::time::sleep(Duration::from_millis(200)).await;

        // Commit a bubble, then immediately hold an EXCLUSIVE lock longer than 150ms
        // so the watcher's kqueue-triggered drain hits SQLITE_BUSY.
        conn.execute(
            "INSERT INTO cursorDiskKV (key, value) VALUES (?1, ?2)",
            params![
                "bubbleId:s1:b_busy",
                serde_json::json!({
                    "type": 2,
                    "toolFormerData": {
                        "toolCallId": "tc_busy_recovered",
                        "name": "run_terminal_cmd",
                        "status": "completed",
                        "rawArgs": "{\"command\":\"echo recovered\"}",
                        "result": "{\"output\":\"recovered\"}"
                    }
                })
                .to_string()
            ],
        )
        .unwrap();
        conn.execute_batch("BEGIN EXCLUSIVE;").unwrap();
        tokio::time::sleep(Duration::from_millis(450)).await;
        // Release the lock with NO subsequent DB writes.
        conn.execute_batch("ROLLBACK;").unwrap();

        let ev = tokio::time::timeout(Duration::from_millis(2000), rx.recv())
            .await
            .expect("watcher must retry after SQLITE_BUSY without requiring another DB write")
            .unwrap();
        assert_eq!(ev.call_id.as_deref(), Some("tc_busy_recovered"));

        let _ = stop_tx.send(true);
        let _ = handle.await;
    }

    #[tokio::test]
    async fn vscdb_watcher_exits_promptly_when_shutdown_sender_drops() {
        let tmp = tempfile::tempdir().unwrap();
        let vscdb_path = tmp.path().join("state.vscdb");
        let store = Store::ephemeral().unwrap();
        let (stop_tx, stop_rx) = watch::channel(false);
        let handle = spawn_cursor_vscdb_watcher(vscdb_path, store, stop_rx).unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;
        drop(stop_tx);
        tokio::time::timeout(Duration::from_secs(1), handle)
            .await
            .expect("watcher must terminate promptly when shutdown sender drops")
            .unwrap();
    }

    #[test]
    fn falsy_cursor_error_fields_never_produce_false_red_verdicts() {
        for falsy in [
            serde_json::json!(false),
            serde_json::json!({}),
            serde_json::json!([]),
            serde_json::json!(""),
            serde_json::json!("   "),
            serde_json::json!(null),
            serde_json::json!(0),
        ] {
            let doc = serde_json::json!({
                "type": 2,
                "toolFormerData": {
                    "toolCallId": "tc_ok",
                    "name": "Shell",
                    "status": "completed",
                    "error": falsy,
                    "rawArgs": "{\"command\":\"echo hi\"}",
                    "result": "{\"exitCode\":0,\"output\":\"hi\"}"
                }
            });
            let ev = parse_cursor_bubble("s1", "b1", &doc, None).unwrap();
            assert_eq!(
                ev.tool_error,
                Some(false),
                "falsy error {falsy} must not trigger tool_error=true"
            );
            assert!(
                !ev.summary.contains("(error)"),
                "falsy error {falsy} must not append (error)"
            );
        }

        // Genuine error object or boolean `true` MUST still mark failed.
        for truthy in [
            serde_json::json!(true),
            serde_json::json!({"message": "permission denied"}),
            serde_json::json!("EACCES"),
        ] {
            let doc = serde_json::json!({
                "type": 2,
                "toolFormerData": {
                    "toolCallId": "tc_err",
                    "name": "Shell",
                    "status": "completed",
                    "error": truthy,
                    "rawArgs": "{\"command\":\"cat /etc/shadow\"}"
                }
            });
            let ev = parse_cursor_bubble("s1", "b2", &doc, None).unwrap();
            assert_eq!(
                ev.tool_error,
                Some(true),
                "truthy error {truthy} must trigger tool_error=true"
            );
        }
    }

    #[test]
    fn rapid_duplicate_inotify_wakes_never_prematurely_suppress_zero_recheck() {
        let tmp = tempfile::tempdir().unwrap();
        let vscdb_path = tmp.path().join("state.vscdb");
        let conn = Connection::open(&vscdb_path).unwrap();
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             CREATE TABLE cursorDiskKV (key TEXT UNIQUE ON CONFLICT REPLACE, value BLOB);
             INSERT INTO cursorDiskKV (key, value) VALUES ('bubbleId:s1:b0', '{\"type\":2}');",
        )
        .unwrap();

        let store = Store::ephemeral().unwrap();
        let mut last_stamp = Some(DbFileStamp {
            db_len: 0,
            db_mtime: None,
            wal_len: 0,
            wal_mtime: None,
        });
        let mut pending = None;
        let mut composers = HashMap::new();

        // Simulate two `<1ms` back-to-back inotify wakes seeing 0 ingestible events.
        assert!(drain_vscdb_if_changed(
            &vscdb_path,
            &mut last_stamp,
            &mut pending,
            &mut composers,
            &store
        ));
        assert!(
            drain_vscdb_if_changed(
                &vscdb_path,
                &mut last_stamp,
                &mut pending,
                &mut composers,
                &store
            ),
            "second rapid wake (<80ms) must keep retry armed instead of caching last_stamp"
        );
        assert!(pending.is_some());

        // Once the 80ms window has elapsed with still 0 rows, last_stamp caches cleanly.
        std::thread::sleep(Duration::from_millis(90));
        assert!(!drain_vscdb_if_changed(
            &vscdb_path,
            &mut last_stamp,
            &mut pending,
            &mut composers,
            &store
        ));
        assert!(pending.is_none());
    }
}
