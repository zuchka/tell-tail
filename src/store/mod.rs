//! Single unified store: SQLite WAL + FTS5 + persistent read-only WAL reader + push broadcast hub.
//! Replaces Tell-Tail v0.7's 9 fragmented stores and 6-hop translation chain.

use crate::{
    event::{
        Blob, BlobKind, Event, EventDetail, EventKind, HostStatus, NewEvent, Severity, SourceKind,
        Verdict, compute_verdict, now_ms, sanitize_summary,
    },
    platform,
    scrub::{scrub_and_hash_blob, scrub_text},
};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::{
    io,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};
use tokio::sync::broadcast;

const SCHEMA_SQL: &str = include_str!("schema.sql");
const BROADCAST_CAPACITY: usize = 1024;
pub const DEFAULT_RETENTION_DAYS: u64 = 7;
pub const DEFAULT_MAX_DB_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct QueryFilter {
    pub project_id: Option<String>,
    /// For non-Git directories (`!scope.has_git_root()`), canonical directory path
    /// prefix so events emitted inside subdirectories still match the watched parent.
    #[serde(default)]
    pub project_path_prefix: Option<String>,
    /// When scoped to a project, also include global/Desktop MCP events (`project_id IS NULL`).
    #[serde(default)]
    pub include_unscoped_mcp: bool,
    #[serde(default)]
    pub source_kinds: Vec<SourceKind>,
    pub source_name: Option<String>,
    #[serde(default)]
    pub exclude_sources: Vec<String>,
    #[serde(default)]
    pub session_id: Option<String>,
    pub tool_name: Option<String>,
    pub failed_only: bool,
    pub exit_nonzero: bool,
    pub since_ms: Option<i64>,
    #[serde(default)]
    pub until_ms: Option<i64>,
    pub after_seq: Option<u64>,
    pub text: Option<String>,
    /// Suppress read-only agent self-inspection calls (`tt query` / `tt inspect` / `tt doctor`)
    /// at query time so recursive FTS5 searches never match prior `tt query --json` outputs.
    #[serde(default)]
    pub exclude_self_inspection: bool,
    pub limit: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoreFreshness {
    pub latest_seq: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_received_ms: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceSummary {
    pub source_kind: SourceKind,
    pub source_name: String,
    pub total_events: u64,
    pub failed_events: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StoreHealth {
    pub ephemeral: bool,
    pub db_path: Option<String>,
    pub db_bytes: u64,
    pub total_events: u64,
    pub total_blobs: u64,
    pub latest_seq: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionCheckpoint {
    pub dev: u64,
    pub ino: u64,
    pub offset: u64,
    pub session_id: Option<String>,
    pub cwd: Option<String>,
}

pub struct Store {
    writer: Mutex<Connection>,
    /// Persistent read-only WAL connection so queries never open fresh file
    /// descriptors on every read (eliminates EMFILE / connection-churn crashes).
    reader: Option<Mutex<Connection>>,
    db_path: Option<PathBuf>,
    has_cwd_col: bool,
    has_self_inspection_col: bool,
    latest_seq: AtomicU64,
    tx: broadcast::Sender<Event>,
}

impl Store {
    /// Open (or create) the persistent scrubbed SQLite WAL + FTS5 database.
    pub fn open(path: impl AsRef<Path>) -> io::Result<Arc<Self>> {
        let path = path.as_ref().to_path_buf();
        if let Some(parent) = path.parent() {
            platform::ensure_private_dir(parent)?;
        }
        let conn = Connection::open_with_flags(
            &path,
            OpenFlags::SQLITE_OPEN_READ_WRITE
                | OpenFlags::SQLITE_OPEN_CREATE
                | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(sqlite_err)?;
        let _ = platform::set_private_file_mode(&path);
        init_connection(&conn, false)?;
        let latest_seq = query_latest_seq(&conn)?;

        let read_conn = Connection::open_with_flags(
            &path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(sqlite_err)?;
        let _ = read_conn.busy_timeout(std::time::Duration::from_millis(5000));
        let _ = read_conn.execute_batch("PRAGMA query_only = ON;");

        let (tx, _) = broadcast::channel(BROADCAST_CAPACITY);
        Ok(Arc::new(Self {
            writer: Mutex::new(conn),
            reader: Some(Mutex::new(read_conn)),
            db_path: Some(path),
            has_cwd_col: true,
            has_self_inspection_col: true,
            latest_seq: AtomicU64::new(latest_seq),
            tx,
        }))
    }

    /// Open a pure RAM-only `:memory:` SQLite database (`--ephemeral`).
    pub fn ephemeral() -> io::Result<Arc<Self>> {
        let conn = Connection::open_in_memory().map_err(sqlite_err)?;
        init_connection(&conn, true)?;
        let (tx, _) = broadcast::channel(BROADCAST_CAPACITY);
        Ok(Arc::new(Self {
            writer: Mutex::new(conn),
            reader: None,
            db_path: None,
            has_cwd_col: true,
            has_self_inspection_col: true,
            latest_seq: AtomicU64::new(0),
            tx,
        }))
    }

    /// Default path under the OS-standard private data directory.
    pub fn open_default(ephemeral: bool) -> io::Result<Arc<Self>> {
        if ephemeral {
            Self::ephemeral()
        } else {
            let dir = platform::data_dir()?;
            Self::open(dir.join("events.sqlite3"))
        }
    }

    /// Strictly read-only open of an existing archive without creating directories,
    /// database files, or `-wal`/`-shm` sidecars on checkpointed or read-only dirs.
    /// Returns `Ok(None)` when `events.sqlite3` does not exist yet or is still
    /// being initialized by a concurrent writer before `CREATE TABLE events` commits.
    pub fn open_default_read_only() -> io::Result<Option<Arc<Self>>> {
        let dir = platform::data_dir()?;
        let path = dir.join("events.sqlite3");
        Self::open_read_only_if_initialized(&path)
    }

    pub fn open_read_only_if_initialized(path: impl AsRef<Path>) -> io::Result<Option<Arc<Self>>> {
        let path = path.as_ref();
        let Ok(meta) = std::fs::metadata(path) else {
            return Ok(None);
        };
        if !meta.is_file() || meta.len() == 0 {
            return Ok(None);
        }
        let conn = open_read_only_connection(path)?;
        let has_events: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'events'",
                [],
                |r| r.get(0),
            )
            .map_err(sqlite_err)?;
        if has_events == 0 {
            return Ok(None);
        }
        Self::from_read_only_conn(path.to_path_buf(), conn).map(Some)
    }

    pub fn open_read_only(path: impl AsRef<Path>) -> io::Result<Arc<Self>> {
        let path = path.as_ref().to_path_buf();
        let conn = open_read_only_connection(&path)?;
        Self::from_read_only_conn(path, conn)
    }

    fn from_read_only_conn(path: PathBuf, conn: Connection) -> io::Result<Arc<Self>> {
        let latest_seq = query_latest_seq(&conn)?;
        let has_cwd_col = table_has_column(&conn, "events", "cwd");
        let has_self_inspection_col = table_has_column(&conn, "events", "self_inspection");
        let (tx, _) = broadcast::channel(BROADCAST_CAPACITY);
        Ok(Arc::new(Self {
            writer: Mutex::new(conn),
            reader: None,
            db_path: Some(path),
            has_cwd_col,
            has_self_inspection_col,
            latest_seq: AtomicU64::new(latest_seq),
            tx,
        }))
    }

    /// Subscribe to real-time push events (zero polling!).
    pub fn is_ephemeral(&self) -> bool {
        self.db_path.is_none()
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.tx.subscribe()
    }

    /// Forward an event already persisted by the primary UDS daemon into this
    /// secondary window's local broadcast subscribers without duplicating writes.
    pub fn notify_external(&self, event: Event) {
        self.latest_seq.fetch_max(event.seq, Ordering::Relaxed);
        let _ = self.tx.send(event);
    }

    fn read_conn<T>(&self, f: impl FnOnce(&Connection) -> rusqlite::Result<T>) -> io::Result<T> {
        if let Some(reader) = &self.reader {
            let guard = reader.lock().unwrap();
            f(&guard).map_err(sqlite_err)
        } else {
            let guard = self.writer.lock().unwrap();
            f(&guard).map_err(sqlite_err)
        }
    }

    /// Load persisted byte-offset & metadata checkpoint for a passive session file.
    pub fn load_checkpoint(&self, path: &Path) -> io::Result<Option<SessionCheckpoint>> {
        let key = path.to_string_lossy();
        self.read_conn(|conn| {
            conn.query_row(
                "SELECT dev, ino, offset, session_id, cwd FROM session_checkpoints WHERE path = ?1",
                params![key.as_ref()],
                |r| {
                    Ok(SessionCheckpoint {
                        dev: r.get::<_, i64>(0)? as u64,
                        ino: r.get::<_, i64>(1)? as u64,
                        offset: r.get::<_, i64>(2)? as u64,
                        session_id: r.get(3)?,
                        cwd: r.get(4)?,
                    })
                },
            )
            .optional()
        })
    }

    /// Persist byte-offset & metadata checkpoint for a passive session file so restarts resume cleanly.
    pub fn save_checkpoint(&self, path: &Path, cp: &SessionCheckpoint) -> io::Result<()> {
        let key = path.to_string_lossy();
        let guard = self.writer.lock().unwrap();
        guard
            .execute(
                "INSERT INTO session_checkpoints (path, dev, ino, offset, session_id, cwd, updated_ms)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT(path) DO UPDATE SET
                    dev = excluded.dev,
                    ino = excluded.ino,
                    offset = excluded.offset,
                    session_id = COALESCE(excluded.session_id, session_checkpoints.session_id),
                    cwd = COALESCE(excluded.cwd, session_checkpoints.cwd),
                    updated_ms = excluded.updated_ms",
                params![
                    key.as_ref(),
                    cp.dev as i64,
                    cp.ino as i64,
                    cp.offset as i64,
                    cp.session_id.as_deref(),
                    cp.cwd.as_deref(),
                    now_ms(),
                ],
            )
            .map_err(sqlite_err)?;
        Ok(())
    }

    /// Scrub, persist (upserting matching in-flight `Running` tool calls), update ring, and push.
    pub fn ingest(&self, raw: NewEvent) -> io::Result<Event> {
        let mut batch = self.ingest_batch(vec![raw])?;
        Ok(batch.pop().expect("single event ingested"))
    }

    pub fn ingest_batch(&self, items: Vec<NewEvent>) -> io::Result<Vec<Event>> {
        if items.is_empty() {
            return Ok(Vec::new());
        }
        // Scrub outside the DB lock so CPU work never stalls SQLite commits.
        let mut cwd_cache: std::collections::HashMap<String, Option<String>> =
            std::collections::HashMap::new();
        let prepared: Vec<_> = items
            .into_iter()
            .map(|item| {
                let received_ms = now_ms();
                let (scrubbed_summary, _) = scrub_text(&item.summary);
                let summary = sanitize_summary(&scrubbed_summary);
                let input_blob = item.input.as_ref().map(|b| scrub_and_hash_blob(b).0);
                let output_blob = item.output.as_ref().map(|b| scrub_and_hash_blob(b).0);
                let verdict = compute_verdict(
                    item.host_status,
                    item.tool_error,
                    item.exit_code,
                    item.severity,
                );
                let metadata_str = item
                    .metadata
                    .as_ref()
                    .and_then(|v| serde_json::to_string(v).ok())
                    .map(|s| scrub_text(&s).0);
                let cwd = extract_event_cwd_cached(&item, &mut cwd_cache);
                let self_inspection = i64::from(is_self_inspection_new_event(&item));
                (
                    item,
                    received_ms,
                    summary,
                    input_blob,
                    output_blob,
                    verdict,
                    metadata_str,
                    cwd,
                    self_inspection,
                )
            })
            .collect();

        let mut committed = Vec::with_capacity(prepared.len());
        let mut to_broadcast = Vec::with_capacity(prepared.len());
        {
            let mut conn = self.writer.lock().unwrap();
            let tx = conn.transaction().map_err(sqlite_err)?;
            for (
                item,
                received_ms,
                summary,
                input_blob,
                output_blob,
                verdict,
                metadata_str,
                cwd,
                self_inspection,
            ) in prepared
            {
                if let Some(blob) = &input_blob {
                    upsert_blob(&tx, blob, received_ms)?;
                }
                if let Some(blob) = &output_blob {
                    upsert_blob(&tx, blob, received_ms)?;
                }

                // Look up any existing call with the same (source_name, session_id, call_id).
                // For the Claude family (`claude-code` <-> `claude-desktop`), match across both
                // surface names on the same `(session_id, call_id)` so a fast hook firing before
                // a Claude Desktop Code manifest flushes never creates a duplicate row.
                let existing_row: Option<Event> = if let Some(call_id) = &item.call_id {
                    let is_claude_family =
                        matches!(item.source_name.as_str(), "claude-code" | "claude-desktop");
                    let seq_opt: Option<i64> = if is_claude_family && item.session_id.is_some() {
                        tx.query_row(
                            "SELECT seq FROM events
                             WHERE source_name IN ('claude-code', 'claude-desktop')
                               AND session_id IS ?1
                               AND call_id = ?2
                             ORDER BY seq DESC LIMIT 1",
                            params![item.session_id, call_id],
                            |row| row.get::<_, i64>(0),
                        )
                        .optional()
                        .map_err(sqlite_err)?
                    } else {
                        tx.query_row(
                            "SELECT seq FROM events
                             WHERE source_name = ?1
                               AND session_id IS ?2
                               AND call_id = ?3
                             ORDER BY seq DESC LIMIT 1",
                            params![item.source_name, item.session_id, call_id],
                            |row| row.get::<_, i64>(0),
                        )
                        .optional()
                        .map_err(sqlite_err)?
                    };
                    match seq_opt {
                        Some(s) => fetch_event_by_seq(&tx, s as u64).map_err(sqlite_err)?,
                        None => None,
                    }
                } else {
                    None
                };

                let input_id = input_blob.as_ref().map(|b| b.id.clone());
                let output_id = output_blob.as_ref().map(|b| b.id.clone());
                let body_for_fts = build_fts_body(input_blob.as_ref(), output_blob.as_ref());

                if let Some(existing) = existing_row {
                    let seq_i64 = existing.seq as i64;
                    let existing_input_kind = match &existing.input_blob_id {
                        Some(id) => fetch_blob_kind(&tx, id).map_err(sqlite_err)?,
                        None => None,
                    };
                    let incoming_input_kind = input_blob.as_ref().map(|b| b.kind);
                    let upgrade_claude_surface = existing.source_name == "claude-code"
                        && item.source_name == "claude-desktop";
                    let upgrade_input_to_diff = incoming_input_kind == Some(BlobKind::Diff)
                        && existing_input_kind == Some(BlobKind::Json);

                    if existing.host_status != Some(HostStatus::Running) {
                        // Existing row is already terminal. Perform strictly monotone enrichment
                        // ONLY when the incoming event adds genuinely missing/stronger evidence
                        // (never downgrade terminal status, diff blobs, or re-broadcast no-ops).
                        let incoming_is_running = item.host_status == Some(HostStatus::Running);
                        let merged_host_status = if incoming_is_running {
                            existing.host_status
                        } else if host_status_rank(item.host_status)
                            > host_status_rank(existing.host_status)
                        {
                            item.host_status
                        } else {
                            existing.host_status
                        };
                        let merged_tool_error = match (existing.tool_error, item.tool_error) {
                            (Some(true), _) | (_, Some(true)) => Some(true),
                            (a, b) => a.or(b),
                        };
                        let merged_exit_code = existing.exit_code.or(item.exit_code);
                        let merged_duration_ms = existing.duration_ms.or(item.duration_ms);
                        let merged_severity = existing.severity.or(item.severity);
                        let merged_verdict = compute_verdict(
                            merged_host_status,
                            merged_tool_error,
                            merged_exit_code,
                            merged_severity,
                        );
                        let merged_project_id = existing
                            .project_id
                            .clone()
                            .or_else(|| item.project_id.clone());
                        let merged_tool_name = existing
                            .tool_name
                            .clone()
                            .or_else(|| item.tool_name.clone());
                        let merged_input_id =
                            if existing.input_blob_id.is_none() || upgrade_input_to_diff {
                                input_id.clone().or_else(|| existing.input_blob_id.clone())
                            } else {
                                existing.input_blob_id.clone()
                            };
                        let merged_output_id = existing
                            .output_blob_id
                            .clone()
                            .or_else(|| output_id.clone());
                        let merged_source_name = if upgrade_claude_surface {
                            item.source_name.clone()
                        } else {
                            existing.source_name.clone()
                        };

                        let added_exit = existing.exit_code.is_none() && merged_exit_code.is_some();
                        let added_output =
                            existing.output_blob_id.is_none() && merged_output_id.is_some();
                        let added_input =
                            existing.input_blob_id.is_none() && merged_input_id.is_some();
                        let added_duration =
                            existing.duration_ms.is_none() && merged_duration_ms.is_some();
                        let added_project =
                            existing.project_id.is_none() && merged_project_id.is_some();
                        let added_tool_name =
                            existing.tool_name.is_none() && merged_tool_name.is_some();
                        let upgraded_verdict =
                            verdict_rank(merged_verdict) > verdict_rank(existing.verdict);
                        let upgraded_host = merged_host_status != existing.host_status;

                        let needs_enrichment = added_exit
                            || added_output
                            || added_input
                            || upgrade_input_to_diff
                            || added_duration
                            || added_project
                            || added_tool_name
                            || upgraded_verdict
                            || upgraded_host
                            || upgrade_claude_surface;

                        if !needs_enrichment {
                            committed.push(existing);
                            continue;
                        }

                        let merged_summary = if existing.summary.is_empty() && !summary.is_empty() {
                            summary.clone()
                        } else if added_exit {
                            if let Some(code) = merged_exit_code.filter(|&c| c != 0) {
                                if existing.summary.contains("(exit ") {
                                    existing.summary.clone()
                                } else {
                                    format!("{} (exit {code})", existing.summary)
                                }
                            } else {
                                existing.summary.clone()
                            }
                        } else {
                            existing.summary.clone()
                        };
                        let merged_meta = if upgrade_claude_surface && metadata_str.is_some() {
                            metadata_str.clone()
                        } else {
                            existing
                                .metadata
                                .as_ref()
                                .and_then(|v| serde_json::to_string(v).ok())
                                .or_else(|| metadata_str.clone())
                        };

                        tx.execute(
                            "UPDATE events SET
                                project_id = ?1,
                                cwd = COALESCE(cwd, ?2),
                                source_name = ?3,
                                tool_name = ?4,
                                host_status = ?5,
                                tool_error = ?6,
                                exit_code = ?7,
                                duration_ms = ?8,
                                severity = ?9,
                                verdict = ?10,
                                summary = ?11,
                                input_blob_id = ?12,
                                output_blob_id = ?13,
                                metadata_json = ?14,
                                self_inspection = MAX(self_inspection, ?15)
                             WHERE seq = ?16",
                            params![
                                merged_project_id,
                                cwd,
                                merged_source_name,
                                merged_tool_name,
                                merged_host_status.map(HostStatus::as_str),
                                merged_tool_error.map(i64::from),
                                merged_exit_code,
                                merged_duration_ms,
                                merged_severity.map(Severity::as_str),
                                merged_verdict.as_str(),
                                merged_summary,
                                merged_input_id,
                                merged_output_id,
                                merged_meta,
                                self_inspection,
                                seq_i64,
                            ],
                        )
                        .map_err(sqlite_err)?;

                        let merged = fetch_event_by_seq(&tx, seq_i64 as u64)
                            .map_err(sqlite_err)?
                            .expect("enriched row must exist");
                        let merged_in = match &merged.input_blob_id {
                            Some(id) => fetch_blob(&tx, id).map_err(sqlite_err)?,
                            None => None,
                        };
                        let merged_out = match &merged.output_blob_id {
                            Some(id) => fetch_blob(&tx, id).map_err(sqlite_err)?,
                            None => None,
                        };
                        let merged_body = build_fts_body(merged_in.as_ref(), merged_out.as_ref());
                        tx.execute("DELETE FROM events_fts WHERE rowid = ?1", params![seq_i64])
                            .map_err(sqlite_err)?;
                        tx.execute(
                            "INSERT INTO events_fts(rowid, summary, tool_name, source_name, body_text)
                             VALUES (?1, ?2, ?3, ?4, ?5)",
                            params![
                                seq_i64,
                                merged.summary,
                                merged.tool_name.as_deref().unwrap_or(""),
                                merged.source_name,
                                merged_body,
                            ],
                        )
                        .map_err(sqlite_err)?;

                        to_broadcast.push(merged.clone());
                        committed.push(merged);
                        continue;
                    }

                    // Completing an in-flight `Running` call: preserve existing `tool_name`,
                    // richer `summary` (e.g. `bash: cargo build` when a deep cold restart
                    // sends only bare `bash (exit 101)`), and `Diff` input blob.
                    let effective_tool =
                        item.tool_name.as_deref().or(existing.tool_name.as_deref());
                    let preserve_richer_existing = existing.summary.contains(": ")
                        && is_bare_tool_summary(&summary, effective_tool);
                    let merged_summary = if !summary.is_empty() && !preserve_richer_existing {
                        summary
                    } else {
                        append_missing_terminal_suffix(
                            &existing.summary,
                            item.exit_code,
                            item.host_status,
                        )
                    };
                    let derived_duration = if item.host_status == Some(HostStatus::Running) {
                        item.duration_ms
                    } else {
                        item.duration_ms.or_else(|| {
                            Some(item.ts_ms.saturating_sub(existing.ts_ms))
                                .filter(|&d| (0..=3_600_000).contains(&d))
                        })
                    };
                    let merged_source_name = if upgrade_claude_surface {
                        item.source_name.clone()
                    } else {
                        existing.source_name.clone()
                    };
                    let effective_input_id = if existing_input_kind == Some(BlobKind::Diff)
                        && incoming_input_kind != Some(BlobKind::Diff)
                    {
                        existing.input_blob_id.clone()
                    } else {
                        input_id.or(existing.input_blob_id)
                    };

                    tx.execute(
                        "UPDATE events SET
                            ts_ms = COALESCE(?1, ts_ms),
                            received_ms = ?2,
                            project_id = COALESCE(?3, project_id),
                            cwd = COALESCE(?4, cwd),
                            source_name = ?5,
                            parent_call_id = COALESCE(?6, parent_call_id),
                            tool_name = COALESCE(?7, tool_name),
                            host_status = COALESCE(?8, host_status),
                            tool_error = COALESCE(?9, tool_error),
                            exit_code = COALESCE(?10, exit_code),
                            duration_ms = COALESCE(?11, duration_ms),
                            severity = COALESCE(?12, severity),
                            verdict = ?13,
                            summary = CASE WHEN ?14 != '' THEN ?14 ELSE summary END,
                            input_blob_id = COALESCE(?15, input_blob_id),
                            output_blob_id = COALESCE(?16, output_blob_id),
                            metadata_json = COALESCE(?17, metadata_json),
                            self_inspection = MAX(self_inspection, ?18)
                         WHERE seq = ?19",
                        params![
                            item.ts_ms,
                            received_ms,
                            item.project_id,
                            cwd,
                            merged_source_name,
                            item.parent_call_id,
                            item.tool_name,
                            item.host_status.map(HostStatus::as_str),
                            item.tool_error.map(i64::from),
                            item.exit_code,
                            derived_duration,
                            item.severity.map(Severity::as_str),
                            verdict.as_str(),
                            merged_summary,
                            effective_input_id,
                            output_id,
                            metadata_str,
                            self_inspection,
                            seq_i64,
                        ],
                    )
                    .map_err(sqlite_err)?;

                    // Reload merged row so FTS5 and broadcast reflect complete merged blobs.
                    let merged = fetch_event_by_seq(&tx, seq_i64 as u64)
                        .map_err(sqlite_err)?
                        .expect("updated row must exist");
                    let merged_in = match &merged.input_blob_id {
                        Some(id) => fetch_blob(&tx, id).map_err(sqlite_err)?,
                        None => None,
                    };
                    let merged_out = match &merged.output_blob_id {
                        Some(id) => fetch_blob(&tx, id).map_err(sqlite_err)?,
                        None => None,
                    };
                    let merged_body = build_fts_body(merged_in.as_ref(), merged_out.as_ref());

                    // Replace FTS5 row cleanly (no stale or duplicate postings).
                    tx.execute("DELETE FROM events_fts WHERE rowid = ?1", params![seq_i64])
                        .map_err(sqlite_err)?;
                    tx.execute(
                        "INSERT INTO events_fts(rowid, summary, tool_name, source_name, body_text)
                         VALUES (?1, ?2, ?3, ?4, ?5)",
                        params![
                            seq_i64,
                            merged.summary,
                            merged.tool_name.as_deref().unwrap_or(""),
                            merged.source_name,
                            merged_body,
                        ],
                    )
                    .map_err(sqlite_err)?;

                    to_broadcast.push(merged.clone());
                    committed.push(merged);
                    continue;
                }

                let seq: u64 = {
                    let insert_summary = if summary.is_empty() {
                        item.tool_name
                            .clone()
                            .unwrap_or_else(|| item.source_name.clone())
                    } else {
                        summary.clone()
                    };
                    tx.execute(
                        "INSERT INTO events (
                            ts_ms, received_ms, project_id, cwd, source_kind, source_name,
                            session_id, call_id, parent_call_id, event_kind, tool_name,
                            host_status, tool_error, exit_code, duration_ms, severity,
                            verdict, summary, input_blob_id, output_blob_id, metadata_json,
                            self_inspection
                         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22)",
                        params![
                            item.ts_ms,
                            received_ms,
                            item.project_id,
                            cwd,
                            item.source_kind.as_str(),
                            item.source_name,
                            item.session_id,
                            item.call_id,
                            item.parent_call_id,
                            item.event_kind.as_str(),
                            item.tool_name,
                            item.host_status.map(HostStatus::as_str),
                            item.tool_error.map(i64::from),
                            item.exit_code,
                            item.duration_ms,
                            item.severity.map(Severity::as_str),
                            verdict.as_str(),
                            insert_summary,
                            input_id,
                            output_id,
                            metadata_str,
                            self_inspection,
                        ],
                    )
                    .map_err(sqlite_err)?;
                    let id = tx.last_insert_rowid();
                    tx.execute(
                        "INSERT INTO events_fts(rowid, summary, tool_name, source_name, body_text)
                         VALUES (?1, ?2, ?3, ?4, ?5)",
                        params![
                            id,
                            insert_summary,
                            item.tool_name.as_deref().unwrap_or(""),
                            item.source_name,
                            body_for_fts,
                        ],
                    )
                    .map_err(sqlite_err)?;
                    id as u64
                };

                let parsed_meta = metadata_str
                    .as_deref()
                    .and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok());
                let final_summary = if summary.is_empty() {
                    item.tool_name
                        .clone()
                        .unwrap_or_else(|| item.source_name.clone())
                } else {
                    summary
                };
                let ev = Event {
                    seq,
                    ts_ms: item.ts_ms,
                    received_ms,
                    project_id: item.project_id,
                    source_kind: item.source_kind,
                    source_name: item.source_name,
                    session_id: item.session_id,
                    call_id: item.call_id,
                    parent_call_id: item.parent_call_id,
                    event_kind: item.event_kind,
                    tool_name: item.tool_name,
                    host_status: item.host_status,
                    tool_error: item.tool_error,
                    exit_code: item.exit_code,
                    duration_ms: item.duration_ms,
                    severity: item.severity,
                    verdict,
                    summary: final_summary,
                    input_blob_id: input_id,
                    output_blob_id: output_id,
                    metadata: parsed_meta,
                };
                to_broadcast.push(ev.clone());
                committed.push(ev);
            }
            tx.commit().map_err(sqlite_err)?;
        }

        // Update latest_seq and push ONLY newly inserted or updated events (never no-op duplicates).
        for ev in &to_broadcast {
            self.latest_seq.fetch_max(ev.seq, Ordering::Relaxed);
            let _ = self.tx.send(ev.clone());
        }
        Ok(committed)
    }

    pub fn query(&self, filter: &QueryFilter) -> io::Result<Vec<Event>> {
        let limit = if filter.limit == 0 {
            100
        } else {
            filter.limit.min(2000)
        };
        let order = if filter.after_seq.is_some() {
            QueryOrder::SeqAsc
        } else {
            QueryOrder::NewestFirst
        };
        self.read_conn(|conn| self.query_ordered(conn, filter, order, None, limit))
    }

    /// Anchor-centered correlation window for `tt query --around <seq> --window <dur>`:
    /// fetches events at-or-before `(anchor_ts, anchor_seq)` (`DESC`) and strictly after
    /// (`ASC`), balancing quota symmetrically with spillover so post-anchor log bursts
    /// never evict the anchor event or pre-anchor causal events.
    pub fn query_around(
        &self,
        anchor_seq: u64,
        anchor_ts: i64,
        window_ms: i64,
        filter: &QueryFilter,
    ) -> io::Result<Vec<Event>> {
        let limit = if filter.limit == 0 {
            100
        } else {
            filter.limit.min(2000)
        };
        let mut before_filter = filter.clone();
        before_filter.since_ms = Some(anchor_ts.saturating_sub(window_ms));
        before_filter.until_ms = Some(anchor_ts);
        before_filter.after_seq = None;

        let mut after_filter = filter.clone();
        after_filter.since_ms = Some(anchor_ts);
        after_filter.until_ms = Some(anchor_ts.saturating_add(window_ms));
        after_filter.after_seq = None;

        let before_target = limit.div_ceil(2);
        let after_target = limit - before_target;

        self.read_conn(|conn| {
            let before_all = self.query_ordered(
                conn,
                &before_filter,
                QueryOrder::NewestFirst,
                Some(AnchorBound::AtOrBefore(anchor_ts, anchor_seq)),
                limit,
            )?;
            let after_all = self.query_ordered(
                conn,
                &after_filter,
                QueryOrder::OldestFirst,
                Some(AnchorBound::StrictlyAfter(anchor_ts, anchor_seq)),
                limit,
            )?;

            let take_before = before_all
                .len()
                .min(before_target + after_target.saturating_sub(after_all.len()));
            let take_after = after_all.len().min(limit.saturating_sub(take_before));

            let mut combined = Vec::with_capacity(take_before + take_after);
            combined.extend(before_all.into_iter().take(take_before));
            combined.extend(after_all.into_iter().take(take_after));
            combined.sort_by(|a, b| (b.ts_ms, b.seq).cmp(&(a.ts_ms, a.seq)));
            Ok(combined)
        })
    }

    fn query_ordered(
        &self,
        conn: &Connection,
        filter: &QueryFilter,
        order: QueryOrder,
        anchor_bound: Option<AnchorBound>,
        limit: usize,
    ) -> rusqlite::Result<Vec<Event>> {
        const SELECT_COLS: &str =
            "e.seq, e.ts_ms, e.received_ms, e.project_id, e.source_kind, e.source_name,
             e.session_id, e.call_id, e.parent_call_id, e.event_kind, e.tool_name,
             e.host_status, e.tool_error, e.exit_code, e.duration_ms, e.severity,
             e.verdict, e.summary, e.input_blob_id, e.output_blob_id, e.metadata_json";

        let (inner_order, outer_order) = match order {
            QueryOrder::NewestFirst => ("e.ts_ms DESC, e.seq DESC", "ts_ms DESC, seq DESC"),
            QueryOrder::OldestFirst => ("e.ts_ms ASC, e.seq ASC", "ts_ms ASC, seq ASC"),
            QueryOrder::SeqAsc => ("e.seq ASC", "seq ASC"),
        };

        let mut shared_clauses: Vec<String> = Vec::new();
        let mut shared_values: Vec<rusqlite::types::Value> = Vec::new();

        if !filter.source_kinds.is_empty() {
            let placeholders = vec!["?"; filter.source_kinds.len()].join(", ");
            shared_clauses.push(format!("e.source_kind IN ({placeholders})"));
            for kind in &filter.source_kinds {
                shared_values.push(rusqlite::types::Value::Text(kind.as_str().into()));
            }
        }
        if let Some(sn) = &filter.source_name {
            shared_clauses.push("e.source_name = ?".into());
            shared_values.push(rusqlite::types::Value::Text(sn.clone()));
        }
        if !filter.exclude_sources.is_empty() {
            let placeholders = vec!["?"; filter.exclude_sources.len()].join(", ");
            shared_clauses.push(format!("e.source_name NOT IN ({placeholders})"));
            for ex in &filter.exclude_sources {
                shared_values.push(rusqlite::types::Value::Text(ex.clone()));
            }
        }
        if let Some(sid) = &filter.session_id {
            shared_clauses.push("e.session_id = ?".into());
            shared_values.push(rusqlite::types::Value::Text(sid.clone()));
        }
        if let Some(tool) = &filter.tool_name {
            shared_clauses.push("e.tool_name = ?".into());
            shared_values.push(rusqlite::types::Value::Text(tool.clone()));
        }
        if filter.failed_only {
            shared_clauses.push("e.verdict IN ('failed', 'denied')".into());
        }
        if filter.exit_nonzero {
            shared_clauses.push("(e.exit_code IS NOT NULL AND e.exit_code != 0)".into());
        }
        if filter.exclude_self_inspection && self.has_self_inspection_col {
            shared_clauses
                .push("(e.self_inspection = 0 OR e.verdict IN ('failed', 'denied'))".into());
        }
        if let Some(since) = filter.since_ms {
            shared_clauses.push("e.ts_ms >= ?".into());
            shared_values.push(rusqlite::types::Value::Integer(since));
        }
        if let Some(until) = filter.until_ms {
            shared_clauses.push("e.ts_ms <= ?".into());
            shared_values.push(rusqlite::types::Value::Integer(until));
        }
        if let Some(after) = filter.after_seq {
            shared_clauses.push("e.seq > ?".into());
            shared_values.push(rusqlite::types::Value::Integer(after as i64));
        }
        if let Some(bound) = anchor_bound {
            match bound {
                AnchorBound::AtOrBefore(ts, seq) => {
                    shared_clauses.push("(e.ts_ms < ? OR (e.ts_ms = ? AND e.seq <= ?))".into());
                    shared_values.push(rusqlite::types::Value::Integer(ts));
                    shared_values.push(rusqlite::types::Value::Integer(ts));
                    shared_values.push(rusqlite::types::Value::Integer(seq as i64));
                }
                AnchorBound::StrictlyAfter(ts, seq) => {
                    shared_clauses.push("(e.ts_ms > ? OR (e.ts_ms = ? AND e.seq > ?))".into());
                    shared_values.push(rusqlite::types::Value::Integer(ts));
                    shared_values.push(rusqlite::types::Value::Integer(ts));
                    shared_values.push(rusqlite::types::Value::Integer(seq as i64));
                }
            }
        }

        let text_query = filter
            .text
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let cwd_bounds = if self.has_cwd_col {
            filter
                .project_path_prefix
                .as_deref()
                .and_then(cwd_prefix_bounds)
        } else {
            None
        };

        // Hot path: Git-scoped + unscoped Desktop MCP without FTS5 or cwd-prefix scan.
        // Use a bounded UNION ALL of two indexed top-N scans (`idx_events_project_ts`
        // and `idx_events_unscoped_mcp`) instead of an OR scan that sorts the entire history!
        if let (Some(p), true, None, None) = (
            &filter.project_id,
            filter.include_unscoped_mcp,
            text_query,
            &cwd_bounds,
        ) {
            let extra = if shared_clauses.is_empty() {
                String::new()
            } else {
                format!(" AND {}", shared_clauses.join(" AND "))
            };
            let sql = format!(
                "SELECT * FROM (
                    SELECT {SELECT_COLS} FROM events e
                    WHERE e.project_id = ?{extra}
                    ORDER BY {inner_order} LIMIT ?
                 )
                 UNION ALL
                 SELECT * FROM (
                    SELECT {SELECT_COLS} FROM events e
                    WHERE e.source_kind = 'mcp' AND e.project_id IS NULL{extra}
                    ORDER BY {inner_order} LIMIT ?
                 )
                 ORDER BY {outer_order} LIMIT ?"
            );
            let mut values = Vec::with_capacity(shared_values.len() * 2 + 4);
            values.push(rusqlite::types::Value::Text(p.clone()));
            values.extend(shared_values.iter().cloned());
            values.push(rusqlite::types::Value::Integer(limit as i64));
            values.extend(shared_values);
            values.push(rusqlite::types::Value::Integer(limit as i64));
            values.push(rusqlite::types::Value::Integer(limit as i64));

            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map(rusqlite::params_from_iter(values), row_to_event)?;
            return rows.collect::<Result<Vec<_>, _>>();
        }

        let mut sql = format!("SELECT {SELECT_COLS} FROM events e");
        let mut clauses: Vec<String> = Vec::new();
        let mut values: Vec<rusqlite::types::Value> = Vec::new();

        if let Some(text) = text_query {
            sql.push_str(" JOIN events_fts f ON f.rowid = e.seq");
            clauses.push("events_fts MATCH ?".into());
            values.push(rusqlite::types::Value::Text(fts_escape(text)));
        }
        if filter.project_id.is_some() || cwd_bounds.is_some() {
            let mut scope_parts: Vec<&str> = Vec::new();
            if let Some(p) = &filter.project_id {
                scope_parts.push("e.project_id = ?");
                values.push(rusqlite::types::Value::Text(p.clone()));
            }
            if let Some((exact, lo, hi)) = cwd_bounds {
                scope_parts.push("e.cwd = ?");
                scope_parts.push("(e.cwd >= ? AND e.cwd < ?)");
                values.push(rusqlite::types::Value::Text(exact));
                values.push(rusqlite::types::Value::Text(lo));
                values.push(rusqlite::types::Value::Text(hi));
            }
            if filter.include_unscoped_mcp {
                scope_parts.push("(e.source_kind = 'mcp' AND e.project_id IS NULL)");
            }
            clauses.push(format!("({})", scope_parts.join(" OR ")));
        }
        clauses.extend(shared_clauses);
        values.extend(shared_values);

        if !clauses.is_empty() {
            sql.push_str(" WHERE ");
            sql.push_str(&clauses.join(" AND "));
        }
        sql.push_str(&format!(" ORDER BY {inner_order} LIMIT ?"));
        values.push(rusqlite::types::Value::Integer(limit as i64));

        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(values), row_to_event)?;
        rows.collect::<Result<Vec<_>, _>>()
    }

    /// Lightweight O(log N) freshness lookup using PK (`seq`) and `idx_events_received`
    /// (`MAX(received_ms)` captures in-place `Running` -> terminal updates on older seqs).
    pub fn freshness(&self) -> io::Result<StoreFreshness> {
        self.read_conn(|conn| {
            let latest_seq: i64 =
                conn.query_row("SELECT COALESCE(MAX(seq), 0) FROM events", [], |r| r.get(0))?;
            let latest_received_ms: Option<i64> =
                conn.query_row("SELECT MAX(received_ms) FROM events", [], |r| r.get(0))?;
            Ok(StoreFreshness {
                latest_seq: latest_seq.max(0) as u64,
                latest_received_ms,
            })
        })
    }

    /// Lock-free, zero-SQL health snapshot for IPC `Ping` responses.
    /// Keeps `Response::Pong { health }` wire-compatible without running `COUNT(*)`
    /// or contending on the daemon's SQLite reader mutex.
    pub fn ping_health(&self) -> StoreHealth {
        let db_bytes = self
            .db_path
            .as_ref()
            .and_then(|p| std::fs::metadata(p).ok())
            .map(|m| m.len())
            .unwrap_or(0);
        StoreHealth {
            ephemeral: self.db_path.is_none(),
            db_path: self.db_path.as_ref().map(|p| p.display().to_string()),
            db_bytes,
            total_events: 0,
            total_blobs: 0,
            latest_seq: self.latest_seq.load(Ordering::Relaxed),
        }
    }

    /// Lightweight O(log N) primary-key lookup of an event's timestamp for `--around <seq>`.
    pub fn event_ts_ms(&self, seq: u64) -> io::Result<Option<i64>> {
        self.read_conn(|conn| {
            conn.query_row(
                "SELECT ts_ms FROM events WHERE seq = ?1",
                params![seq as i64],
                |r| r.get::<_, i64>(0),
            )
            .optional()
        })
    }

    /// Fetch committed events strictly after `after_seq` in ascending sequence order
    /// (O(log N + K) primary-key scan) so `tt tail` catches up cleanly on broadcast lag
    /// without dropping `--from-start` lines.
    pub fn events_after_seq_asc(&self, after_seq: u64, limit: usize) -> io::Result<Vec<Event>> {
        let limit = limit.clamp(1, 2000) as i64;
        self.read_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT seq, ts_ms, received_ms, project_id, source_kind, source_name,
                        session_id, call_id, parent_call_id, event_kind, tool_name,
                        host_status, tool_error, exit_code, duration_ms, severity,
                        verdict, summary, input_blob_id, output_blob_id, metadata_json
                 FROM events
                 WHERE seq > ?1
                 ORDER BY seq ASC
                 LIMIT ?2",
            )?;
            let rows = stmt.query_map(params![after_seq as i64, limit], row_to_event)?;
            rows.collect::<Result<Vec<_>, _>>()
        })
    }

    pub fn detail(&self, seq: u64) -> io::Result<Option<EventDetail>> {
        self.read_conn(|conn| {
            let Some(event) = fetch_event_by_seq(conn, seq)? else {
                return Ok(None);
            };
            let input = match &event.input_blob_id {
                Some(id) => fetch_blob(conn, id)?,
                None => None,
            };
            let output = match &event.output_blob_id {
                Some(id) => fetch_blob(conn, id)?,
                None => None,
            };
            Ok(Some(EventDetail {
                event,
                input,
                output,
            }))
        })
    }

    pub fn find_by_call_id(&self, call_id: &str) -> io::Result<Option<EventDetail>> {
        let seq = self.read_conn(|conn| {
            conn.query_row(
                "SELECT seq FROM events WHERE call_id = ?1 ORDER BY seq DESC LIMIT 1",
                params![call_id],
                |row| row.get::<_, i64>(0),
            )
            .optional()
        })?;
        match seq {
            Some(s) => self.detail(s as u64),
            None => Ok(None),
        }
    }

    pub fn sources(
        &self,
        project_id: Option<&str>,
        project_path_prefix: Option<&str>,
    ) -> io::Result<Vec<SourceSummary>> {
        let cwd_bounds = if self.has_cwd_col {
            project_path_prefix.and_then(cwd_prefix_bounds)
        } else {
            None
        };
        self.read_conn(|conn| {
            let map_row = |r: &rusqlite::Row<'_>| -> rusqlite::Result<SourceSummary> {
                let kind_s: String = r.get(0)?;
                Ok(SourceSummary {
                    source_kind: SourceKind::parse(&kind_s).unwrap_or(SourceKind::Log),
                    source_name: r.get(1)?,
                    total_events: r.get::<_, i64>(2)? as u64,
                    failed_events: r.get::<_, i64>(3)? as u64,
                })
            };
            match (project_id, cwd_bounds) {
                (Some(pid), Some((exact, lo, hi))) => {
                    let mut stmt = conn.prepare(
                        "SELECT source_kind, source_name,
                                COUNT(*) AS total,
                                SUM(CASE WHEN verdict IN ('failed','denied') THEN 1 ELSE 0 END) AS failed
                         FROM events
                         WHERE project_id = ?1
                            OR cwd = ?2
                            OR (cwd >= ?3 AND cwd < ?4)
                            OR (source_kind = 'mcp' AND project_id IS NULL)
                         GROUP BY source_kind, source_name
                         ORDER BY MAX(seq) DESC",
                    )?;
                    stmt.query_map(params![pid, exact, lo, hi], map_row)?
                        .collect::<Result<Vec<_>, _>>()
                }
                (Some(pid), None) => {
                    let mut stmt = conn.prepare(
                        "SELECT source_kind, source_name,
                                COUNT(*) AS total,
                                SUM(CASE WHEN verdict IN ('failed','denied') THEN 1 ELSE 0 END) AS failed
                         FROM events
                         WHERE project_id = ?1 OR (source_kind = 'mcp' AND project_id IS NULL)
                         GROUP BY source_kind, source_name
                         ORDER BY MAX(seq) DESC",
                    )?;
                    stmt.query_map(params![pid], map_row)?
                        .collect::<Result<Vec<_>, _>>()
                }
                (None, _) => {
                    let mut stmt = conn.prepare(
                        "SELECT source_kind, source_name,
                                COUNT(*) AS total,
                                SUM(CASE WHEN verdict IN ('failed','denied') THEN 1 ELSE 0 END) AS failed
                         FROM events
                         GROUP BY source_kind, source_name
                         ORDER BY MAX(seq) DESC",
                    )?;
                    stmt.query_map([], map_row)?.collect::<Result<Vec<_>, _>>()
                }
            }
        })
    }

    pub fn health(&self) -> io::Result<StoreHealth> {
        let (total_events, total_blobs) = self.read_conn(|conn| {
            let ev: i64 = conn.query_row("SELECT COUNT(*) FROM events", [], |r| r.get(0))?;
            let bl: i64 = conn.query_row("SELECT COUNT(*) FROM blobs", [], |r| r.get(0))?;
            Ok((ev as u64, bl as u64))
        })?;
        let db_bytes = self
            .db_path
            .as_ref()
            .and_then(|p| std::fs::metadata(p).ok())
            .map(|m| m.len())
            .unwrap_or(0);
        Ok(StoreHealth {
            ephemeral: self.db_path.is_none(),
            db_path: self.db_path.as_ref().map(|p| p.display().to_string()),
            db_bytes,
            total_events,
            total_blobs,
            latest_seq: self.latest_seq.load(Ordering::Relaxed),
        })
    }

    /// Background-only retention pruning. NEVER invoked from GET/query paths!
    /// Deletes expired and over-ceiling rows from BOTH `events` and `events_fts`,
    /// reclaims space via `incremental_vacuum`, and measures live pages (never
    /// looping on un-shrunk file sizes).
    pub fn prune(&self, retention_days: u64, max_bytes: u64) -> io::Result<usize> {
        let cutoff_ms = now_ms().saturating_sub((retention_days as i64) * 86_400_000);
        let mut conn = self.writer.lock().unwrap();
        let tx = conn.transaction().map_err(sqlite_err)?;

        let mut victim_seqs: Vec<i64> = {
            let mut stmt = tx
                .prepare("SELECT seq FROM events WHERE received_ms < ?1")
                .map_err(sqlite_err)?;
            let rows = stmt
                .query_map(params![cutoff_ms], |r| r.get::<_, i64>(0))
                .map_err(sqlite_err)?;
            rows.collect::<Result<Vec<_>, _>>().map_err(sqlite_err)?
        };

        // Measure ACTUAL live SQLite bytes (page_count - freelist_count) * page_size.
        let live_bytes = query_live_db_bytes(&tx).unwrap_or(0);
        if live_bytes > max_bytes {
            let mut stmt = tx
                .prepare("SELECT seq FROM events ORDER BY seq ASC LIMIT 1000")
                .map_err(sqlite_err)?;
            let rows = stmt
                .query_map([], |r| r.get::<_, i64>(0))
                .map_err(sqlite_err)?;
            for seq in rows.flatten() {
                if !victim_seqs.contains(&seq) {
                    victim_seqs.push(seq);
                }
            }
        }

        let deleted = victim_seqs.len();
        if !victim_seqs.is_empty() {
            let mut del_ev = tx
                .prepare("DELETE FROM events WHERE seq = ?1")
                .map_err(sqlite_err)?;
            let mut del_fts = tx
                .prepare("DELETE FROM events_fts WHERE rowid = ?1")
                .map_err(sqlite_err)?;
            for seq in &victim_seqs {
                del_ev.execute(params![seq]).map_err(sqlite_err)?;
                del_fts.execute(params![seq]).map_err(sqlite_err)?;
            }
        }

        // Only run unreferenced blob GC when events were actually deleted (avoids
        // full-table scans on every idle 60s tick).
        if deleted > 0 {
            tx.execute(
                "DELETE FROM blobs WHERE id NOT IN (
                    SELECT input_blob_id FROM events WHERE input_blob_id IS NOT NULL
                    UNION
                    SELECT output_blob_id FROM events WHERE output_blob_id IS NOT NULL
                 )",
                [],
            )
            .map_err(sqlite_err)?;
        }
        let cp_cutoff = now_ms().saturating_sub(30 * 86_400_000);
        tx.execute(
            "DELETE FROM session_checkpoints WHERE updated_ms < ?1",
            params![cp_cutoff],
        )
        .map_err(sqlite_err)?;
        tx.commit().map_err(sqlite_err)?;

        // Reclaim freelist pages incrementally whenever ANY freelist pages remain
        // (not only when `deleted > 0`, so multi-MiB expirations actually shrink on disk!).
        if self.db_path.is_some() {
            let freelist: i64 = conn
                .query_row("PRAGMA freelist_count", [], |r| r.get(0))
                .unwrap_or(0);
            if deleted > 0 || freelist > 0 {
                let _ = conn.execute_batch(
                    "PRAGMA incremental_vacuum(512); PRAGMA wal_checkpoint(PASSIVE);",
                );
            }
        }
        Ok(deleted)
    }
}

fn query_live_db_bytes(conn: &Connection) -> rusqlite::Result<u64> {
    let page_count: i64 = conn.query_row("PRAGMA page_count", [], |r| r.get(0))?;
    let freelist: i64 = conn.query_row("PRAGMA freelist_count", [], |r| r.get(0))?;
    let page_size: i64 = conn.query_row("PRAGMA page_size", [], |r| r.get(0))?;
    Ok((page_count.saturating_sub(freelist).max(0) as u64).saturating_mul(page_size.max(0) as u64))
}

fn init_connection(conn: &Connection, ephemeral: bool) -> io::Result<()> {
    conn.busy_timeout(std::time::Duration::from_millis(5000))
        .map_err(sqlite_err)?;
    let pragmas = if ephemeral {
        "PRAGMA synchronous = OFF; PRAGMA temp_store = MEMORY;"
    } else {
        "PRAGMA auto_vacuum = INCREMENTAL; PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL; PRAGMA temp_store = MEMORY;"
    };
    conn.execute_batch(pragmas).map_err(sqlite_err)?;
    conn.execute_batch(SCHEMA_SQL).map_err(sqlite_err)?;
    // Graceful migrations for existing v2 DBs created before newer columns/indexes.
    let _ = conn.execute(
        "ALTER TABLE session_checkpoints ADD COLUMN session_id TEXT",
        [],
    );
    let _ = conn.execute("ALTER TABLE session_checkpoints ADD COLUMN cwd TEXT", []);
    let _ = conn.execute("ALTER TABLE events ADD COLUMN cwd TEXT", []);
    let _ = conn.execute(
        "ALTER TABLE events ADD COLUMN self_inspection INTEGER NOT NULL DEFAULT 0",
        [],
    );
    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_events_cwd
         ON events(cwd, ts_ms DESC, seq DESC)
         WHERE cwd IS NOT NULL",
        [],
    )
    .map_err(sqlite_err)?;
    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_events_session_ts
         ON events(session_id, ts_ms DESC, seq DESC)
         WHERE session_id IS NOT NULL",
        [],
    )
    .map_err(sqlite_err)?;
    Ok(())
}

fn table_has_column(conn: &Connection, table: &str, column: &str) -> bool {
    let sql = format!("PRAGMA table_info({table})");
    let Ok(mut stmt) = conn.prepare(&sql) else {
        return false;
    };
    let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(1)) else {
        return false;
    };
    rows.flatten().any(|name| name == column)
}

fn normalize_cwd_path(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let p = Path::new(trimmed);
    if !p.is_absolute() {
        return None;
    }
    let resolved = p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    let s = resolved.to_string_lossy();
    let stripped = s.trim_end_matches(std::path::MAIN_SEPARATOR);
    if stripped.is_empty() {
        Some(std::path::MAIN_SEPARATOR.to_string())
    } else {
        Some(scrub_text(stripped).0)
    }
}

fn extract_event_cwd_cached(
    item: &NewEvent,
    cache: &mut std::collections::HashMap<String, Option<String>>,
) -> Option<String> {
    let meta = item.metadata.as_ref()?;
    let raw = if let Some(cwd) = meta.get("cwd").and_then(serde_json::Value::as_str) {
        cwd.to_string()
    } else if item.source_kind == SourceKind::Log
        && let Some(path) = meta.get("path").and_then(serde_json::Value::as_str)
        && let Some(parent) = Path::new(path).parent()
    {
        parent.to_string_lossy().into_owned()
    } else {
        return None;
    };
    if let Some(cached) = cache.get(&raw) {
        return cached.clone();
    }
    let norm = normalize_cwd_path(&raw);
    cache.insert(raw, norm.clone());
    norm
}

/// Compute `(exact, lo, hi)` B-tree range bounds for a directory prefix so
/// `cwd = exact OR (cwd >= lo AND cwd < hi)` matches `prefix` and any subdirectory
/// without false-positive sibling matches (`/tmp/app` never matches `/tmp/app2`).
pub fn cwd_prefix_bounds(prefix: &str) -> Option<(String, String, String)> {
    let exact = normalize_cwd_path(prefix)?;
    let sep = std::path::MAIN_SEPARATOR;
    if exact.len() == 1 && exact.starts_with(sep) {
        return None;
    }
    let lo = format!("{exact}{sep}");
    let hi_char = char::from((sep as u8) + 1);
    let hi = format!("{exact}{hi_char}");
    Some((exact, lo, hi))
}

/// Check whether an in-memory `Event` (e.g. from live broadcast SSE) belongs to
/// a non-Git watched directory or one of its subdirectories.
pub fn event_matches_cwd_prefix(ev: &Event, prefix: &str) -> bool {
    let Some((exact, lo, hi)) = cwd_prefix_bounds(prefix) else {
        return false;
    };
    let Some(meta) = ev.metadata.as_ref() else {
        return false;
    };
    let raw = meta
        .get("cwd")
        .and_then(serde_json::Value::as_str)
        .map(str::to_string)
        .or_else(|| {
            (ev.source_kind == SourceKind::Log)
                .then(|| {
                    meta.get("path")
                        .and_then(serde_json::Value::as_str)
                        .and_then(|p| Path::new(p).parent())
                        .map(|p| p.to_string_lossy().into_owned())
                })
                .flatten()
        });
    let Some(cwd) = raw.as_deref().and_then(normalize_cwd_path) else {
        return false;
    };
    cwd == exact || (cwd >= lo && cwd < hi)
}

fn query_latest_seq(conn: &Connection) -> io::Result<u64> {
    let max: Option<i64> = conn
        .query_row("SELECT MAX(seq) FROM events", [], |r| r.get(0))
        .map_err(sqlite_err)?;
    Ok(max.unwrap_or(0) as u64)
}

fn upsert_blob(tx: &rusqlite::Transaction<'_>, blob: &Blob, created_ms: i64) -> io::Result<()> {
    tx.execute(
        "INSERT OR IGNORE INTO blobs (id, kind, content, truncated, bytes_original, created_ms)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            blob.id,
            blob.kind.as_str(),
            blob.content,
            i64::from(blob.truncated),
            blob.bytes_original as i64,
            created_ms,
        ],
    )
    .map_err(sqlite_err)?;
    Ok(())
}

fn fetch_event_by_seq(conn: &Connection, seq: u64) -> rusqlite::Result<Option<Event>> {
    conn.query_row(
        "SELECT seq, ts_ms, received_ms, project_id, source_kind, source_name,
                session_id, call_id, parent_call_id, event_kind, tool_name,
                host_status, tool_error, exit_code, duration_ms, severity,
                verdict, summary, input_blob_id, output_blob_id, metadata_json
         FROM events WHERE seq = ?1",
        params![seq as i64],
        row_to_event,
    )
    .optional()
}

fn fetch_blob_kind(conn: &Connection, id: &str) -> rusqlite::Result<Option<BlobKind>> {
    conn.query_row("SELECT kind FROM blobs WHERE id = ?1", params![id], |row| {
        let kind_s: String = row.get(0)?;
        Ok(BlobKind::parse(&kind_s).unwrap_or(BlobKind::Output))
    })
    .optional()
}

fn verdict_rank(v: Verdict) -> u8 {
    match v {
        Verdict::Running | Verdict::Unknown => 0,
        Verdict::Ok | Verdict::Warn => 1,
        Verdict::Cancelled => 2,
        Verdict::Failed | Verdict::Denied => 3,
    }
}

fn host_status_rank(s: Option<HostStatus>) -> u8 {
    match s {
        None | Some(HostStatus::Running) => 0,
        Some(HostStatus::Completed) => 1,
        Some(HostStatus::Cancelled | HostStatus::Incomplete) => 2,
        Some(HostStatus::Failed | HostStatus::Denied | HostStatus::Timeout) => 3,
    }
}

fn is_bare_tool_summary(summary: &str, tool_name: Option<&str>) -> bool {
    let trimmed = summary.trim();
    if trimmed.is_empty() {
        return true;
    }
    let Some(tn) = tool_name.filter(|s| !s.is_empty()) else {
        return false;
    };
    if trimmed == tn {
        return true;
    }
    trimmed
        .strip_prefix(tn)
        .is_some_and(|rest| rest.starts_with(" (") && rest.ends_with(')'))
}

fn append_missing_terminal_suffix(
    base: &str,
    exit_code: Option<i32>,
    host_status: Option<HostStatus>,
) -> String {
    if let Some(code) = exit_code.filter(|&c| c != 0) {
        if base.contains("(exit ") {
            return base.to_string();
        }
        return format!("{base} (exit {code})");
    }
    let tag = match host_status {
        Some(HostStatus::Denied) => Some("(denied)"),
        Some(HostStatus::Timeout) => Some("(timeout)"),
        Some(HostStatus::Cancelled) => Some("(cancelled)"),
        _ => None,
    };
    if let Some(t) = tag
        && !base.contains(t)
    {
        return format!("{base} {t}");
    }
    base.to_string()
}

fn fetch_blob(conn: &Connection, id: &str) -> rusqlite::Result<Option<Blob>> {
    conn.query_row(
        "SELECT id, kind, content, truncated, bytes_original FROM blobs WHERE id = ?1",
        params![id],
        |row| {
            let kind_s: String = row.get(1)?;
            Ok(Blob {
                id: row.get(0)?,
                kind: BlobKind::parse(&kind_s).unwrap_or(BlobKind::Output),
                content: row.get(2)?,
                truncated: row.get::<_, i64>(3)? != 0,
                bytes_original: row.get::<_, i64>(4)? as usize,
            })
        },
    )
    .optional()
}

fn row_to_event(row: &rusqlite::Row<'_>) -> rusqlite::Result<Event> {
    let source_kind_s: String = row.get(4)?;
    let event_kind_s: String = row.get(9)?;
    let host_status_s: Option<String> = row.get(11)?;
    let tool_error_i: Option<i64> = row.get(12)?;
    let severity_s: Option<String> = row.get(15)?;
    let verdict_s: String = row.get(16)?;
    let meta_s: Option<String> = row.get(20)?;

    Ok(Event {
        seq: row.get::<_, i64>(0)? as u64,
        ts_ms: row.get(1)?,
        received_ms: row.get(2)?,
        project_id: row.get(3)?,
        source_kind: SourceKind::parse(&source_kind_s).unwrap_or(SourceKind::Log),
        source_name: row.get(5)?,
        session_id: row.get(6)?,
        call_id: row.get(7)?,
        parent_call_id: row.get(8)?,
        event_kind: EventKind::parse(&event_kind_s).unwrap_or(EventKind::LogRecord),
        tool_name: row.get(10)?,
        host_status: host_status_s.as_deref().and_then(HostStatus::parse),
        tool_error: tool_error_i.map(|v| v != 0),
        exit_code: row.get(13)?,
        duration_ms: row.get(14)?,
        severity: severity_s.as_deref().and_then(Severity::parse),
        verdict: parse_verdict(&verdict_s),
        summary: row.get(17)?,
        input_blob_id: row.get(18)?,
        output_blob_id: row.get(19)?,
        metadata: meta_s.and_then(|s| serde_json::from_str(&s).ok()),
    })
}

fn parse_verdict(s: &str) -> Verdict {
    match s {
        "ok" => Verdict::Ok,
        "failed" => Verdict::Failed,
        "denied" => Verdict::Denied,
        "cancelled" => Verdict::Cancelled,
        "running" => Verdict::Running,
        "warn" => Verdict::Warn,
        _ => Verdict::Unknown,
    }
}

fn floor_utf8_boundary(s: &str, max: usize) -> usize {
    if max >= s.len() {
        return s.len();
    }
    let mut i = max;
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

fn build_fts_body(input: Option<&Blob>, output: Option<&Blob>) -> String {
    let mut s = String::new();
    if let Some(i) = input {
        let end = floor_utf8_boundary(&i.content, 4096);
        s.push_str(&i.content[..end]);
    }
    if let Some(o) = output {
        if !s.is_empty() {
            s.push('\n');
        }
        let end = floor_utf8_boundary(&o.content, 4096);
        s.push_str(&o.content[..end]);
    }
    s
}

/// Escape arbitrary user search text into safe FTS5 quoted tokens so punctuation
/// like `/`, `-`, `:`, or `"` never causes FTS5 syntax errors.
fn fts_escape(input: &str) -> String {
    input
        .split_whitespace()
        .filter(|tok| !tok.is_empty())
        .map(|tok| format!("\"{}\"", tok.replace('"', "\"\"")))
        .collect::<Vec<_>>()
        .join(" ")
}

fn sqlite_err(err: rusqlite::Error) -> io::Error {
    io::Error::other(format!("sqlite error: {err}"))
}

fn open_read_only_connection(path: &Path) -> io::Result<Connection> {
    let mut wal_os = path.as_os_str().to_os_string();
    wal_os.push("-wal");
    let has_active_wal = std::fs::metadata(PathBuf::from(wal_os))
        .map(|m| m.is_file() && m.len() > 0)
        .unwrap_or(false);

    let mut shm_os = path.as_os_str().to_os_string();
    shm_os.push("-shm");
    let has_empty_shm = std::fs::metadata(PathBuf::from(shm_os))
        .map(|m| m.is_file() && m.len() == 0)
        .unwrap_or(false);

    if has_active_wal {
        // Avoid mmap'ing a 0-byte `-shm` read-only (which triggers SIGBUS if a previous
        // writer died mid-SHM creation).
        if !has_empty_shm
            && let Ok(conn) = Connection::open_with_flags(
                path,
                OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
            )
        {
            let _ = conn.busy_timeout(std::time::Duration::from_millis(5000));
            let _ = conn.execute_batch("PRAGMA query_only = ON;");
            if query_latest_seq(&conn).is_ok() {
                return Ok(conn);
            }
        }
        // If a previous writer exited uncleanly (e.g. SIGKILL/crash), recover an
        // orphaned `-wal` / 0-byte `-shm` on an existing-file handle with
        // `PRAGMA query_only = ON` (never creates DB files and blocks SQL writes;
        // falls through to `immutable=1` on 0500 read-only directories).
        if let Ok(conn) = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        ) {
            let _ = conn.busy_timeout(std::time::Duration::from_millis(5000));
            let _ = conn.execute_batch("PRAGMA query_only = ON;");
            if query_latest_seq(&conn).is_ok() {
                return Ok(conn);
            }
        }
    }

    // Checkpointed WAL (no active `-wal`) or read-only directory (`0500`):
    // open with SQLite URI `immutable=1` so SQLite never creates `-wal`/`-shm` sidecars!
    let uri = sqlite_immutable_uri(path);
    let conn = Connection::open_with_flags(
        &uri,
        OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_URI
            | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(sqlite_err)?;
    let _ = conn.execute_batch("PRAGMA query_only = ON;");
    Ok(conn)
}

fn sqlite_immutable_uri(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let normalized = if cfg!(windows) {
        let slash = raw.replace('\\', "/");
        if slash.starts_with('/') {
            slash
        } else {
            format!("/{slash}")
        }
    } else {
        raw.into_owned()
    };
    let mut encoded = String::with_capacity(normalized.len() + 32);
    encoded.push_str("file:");
    for ch in normalized.chars() {
        match ch {
            '%' => encoded.push_str("%25"),
            '?' => encoded.push_str("%3F"),
            '#' => encoded.push_str("%23"),
            c => encoded.push(c),
        }
    }
    encoded.push_str("?mode=ro&immutable=1");
    encoded
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum QueryOrder {
    NewestFirst,
    OldestFirst,
    SeqAsc,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AnchorBound {
    AtOrBefore(i64, u64),
    StrictlyAfter(i64, u64),
}

/// Returns `true` when an incoming agent tool call is purely a read-only Tell-Tail
/// self-inspection invocation (`tt query`, `tt inspect`, or `tt doctor`).
///
/// Strictly gated on `SourceKind::Agent`, `EventKind::ToolCall`, and `BlobKind::Command`
/// so non-shell tools like `Grep: tt query` are never misclassified, while inspecting the
/// full multiline command blob (including `cd`, comments, env vars, quoted `sh/bash/zsh -c`,
/// and Codex space-joined `bash -lc tt query ...`).
pub fn is_self_inspection_new_event(item: &NewEvent) -> bool {
    if item.source_kind != SourceKind::Agent || item.event_kind != EventKind::ToolCall {
        return false;
    }
    let Some(inp) = item.input.as_ref() else {
        return false;
    };
    if inp.kind != BlobKind::Command {
        return false;
    }
    is_self_inspection_script(&inp.content, 0)
}

#[derive(Clone, Debug)]
struct ShellTok {
    text: String,
    is_op: bool,
    was_quoted: bool,
    has_unquoted_redir: bool,
}

fn is_self_inspection_script(script: &str, depth: u8) -> bool {
    if depth > 2 {
        return false;
    }
    let joined = join_backslash_continuations(script);
    let mut self_cmd_count = 0usize;

    for raw_line in joined.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let tokens = split_shell_tokens(line);
        if tokens.is_empty() {
            continue;
        }
        // Unwrap a leading Codex space-joined shell wrapper (`bash -lc cd /repo && tt query ...`)
        // when the payload was NOT quoted as a single argument. Quoted `bash -lc '...' | jq .`
        // flows straight through `check_statement_list` so downstream pipes and redirects are verified.
        let mut i = 0usize;
        while i < tokens.len()
            && !tokens[i].is_op
            && (tokens[i].text == "env" || is_env_assignment(&tokens[i].text))
        {
            i += 1;
        }
        if i + 2 < tokens.len()
            && !tokens[i].is_op
            && matches!(exe_basename(&tokens[i].text), "sh" | "bash" | "zsh")
            && !tokens[i + 1].is_op
            && matches!(tokens[i + 1].text.as_str(), "-c" | "-lc" | "-cl")
            && tokens.len() > i + 3
            && !tokens[i + 2].was_quoted
            && !(tokens[i + 3].is_op && tokens[i + 3].text == "|")
        {
            if !check_statement_list(&tokens[i + 2..], depth + 1, &mut self_cmd_count) {
                return false;
            }
            continue;
        }
        if !check_statement_list(&tokens, depth, &mut self_cmd_count) {
            return false;
        }
    }
    self_cmd_count > 0
}

fn check_statement_list(tokens: &[ShellTok], depth: u8, self_cmd_count: &mut usize) -> bool {
    for stmt in tokens.split(|t| t.is_op && matches!(t.text.as_str(), ";" | "&&" | "||")) {
        if stmt.is_empty() || is_harmless_setup_statement(stmt) {
            continue;
        }
        if is_self_inspection_pipeline(stmt, depth) {
            *self_cmd_count += 1;
        } else {
            return false;
        }
    }
    true
}

fn join_backslash_continuations(script: &str) -> String {
    let mut out = String::with_capacity(script.len());
    let mut lines = script.lines().peekable();
    while let Some(line) = lines.next() {
        let trimmed_end = line.trim_end_matches('\r');
        if let Some(prefix) = trimmed_end.strip_suffix('\\')
            && lines.peek().is_some()
        {
            out.push_str(prefix);
            out.push(' ');
        } else {
            out.push_str(trimmed_end);
            out.push('\n');
        }
    }
    out
}

fn is_harmless_setup_statement(stmt: &[ShellTok]) -> bool {
    // Reject setup statements that pipe into another command or write files via redirection.
    if stmt.iter().any(|t| t.is_op && t.text == "|") || has_disallowed_redirect(stmt) {
        return false;
    }
    let mut i = 0usize;
    while i < stmt.len() && is_env_assignment(&stmt[i].text) {
        i += 1;
    }
    if i == stmt.len() {
        // Pure `KEY=VALUE` assignment statement.
        return true;
    }
    let cmd = exe_basename(&stmt[i].text);
    match cmd {
        "cd" => stmt.len() <= i + 2,
        "export" => {
            stmt.len() > i + 1
                && stmt[i + 1..]
                    .iter()
                    .all(|t| is_env_assignment(&t.text) || is_ident(&t.text))
        }
        "set" => is_harmless_set_args(&stmt[i + 1..]),
        "pwd" => stmt.len() == i + 1,
        _ => false,
    }
}

fn is_harmless_set_args(args: &[ShellTok]) -> bool {
    if args.is_empty() {
        return false;
    }
    let mut j = 0usize;
    while j < args.len() {
        let tok = args[j].text.as_str();
        if tok == "-o" || tok == "+o" {
            // Allow option-name argument right after `-o`/`+o` (e.g. `set -e -o pipefail`).
            if j + 1 >= args.len() || !is_ident(&args[j + 1].text) {
                return false;
            }
            j += 2;
        } else if tok.starts_with('-') || tok.starts_with('+') {
            j += 1;
        } else {
            return false;
        }
    }
    true
}

fn has_disallowed_redirect(stage: &[ShellTok]) -> bool {
    let mut i = 0usize;
    while i < stage.len() {
        let tok = &stage[i];
        if !tok.has_unquoted_redir {
            i += 1;
            continue;
        }
        let s = tok.text.as_str();
        // Harmless stderr/stdout duplication or direct `/dev/null` discard in one token.
        if matches!(
            s,
            "2>&1"
                | "1>&2"
                | ">&2"
                | ">/dev/null"
                | "1>/dev/null"
                | "2>/dev/null"
                | "&>/dev/null"
                | ">>/dev/null"
                | "1>>/dev/null"
                | "2>>/dev/null"
                | "&>>/dev/null"
        ) {
            i += 1;
            continue;
        }
        // Harmless two-token `/dev/null` discard (`2> /dev/null`, `> /dev/null`).
        if matches!(s, ">" | ">>" | "1>" | "2>" | "&>" | "1>>" | "2>>" | "&>>")
            && stage
                .get(i + 1)
                .is_some_and(|next| next.text == "/dev/null")
        {
            i += 2;
            continue;
        }
        return true;
    }
    false
}

fn is_self_inspection_pipeline(stmt: &[ShellTok], depth: u8) -> bool {
    let mut stages = stmt.split(|t| t.is_op && t.text == "|");
    let Some(first_stage) = stages.next() else {
        return false;
    };
    if !is_self_inspection_stage(first_stage, depth) {
        return false;
    }
    // Downstream pipe stages are allowed ONLY for strictly read-only viewers/filters
    // with zero file-writing redirects (never `xargs`, `tee`, `python3`, `sh`, etc.).
    for downstream in stages {
        if !is_readonly_pipe_stage(downstream) {
            return false;
        }
    }
    true
}

fn is_readonly_pipe_stage(stage: &[ShellTok]) -> bool {
    if stage.is_empty() || has_disallowed_redirect(stage) {
        return false;
    }
    let mut i = 0usize;
    while i < stage.len() && (stage[i].text == "env" || is_env_assignment(&stage[i].text)) {
        i += 1;
    }
    let Some(cmd_tok) = stage.get(i) else {
        return false;
    };
    matches!(
        exe_basename(&cmd_tok.text),
        "jq" | "head"
            | "tail"
            | "grep"
            | "rg"
            | "wc"
            | "less"
            | "more"
            | "cat"
            | "cut"
            | "sort"
            | "uniq"
            | "tr"
    )
}

fn is_self_inspection_stage(stage: &[ShellTok], depth: u8) -> bool {
    if depth > 2 || has_disallowed_redirect(stage) {
        return false;
    }
    let mut i = 0usize;
    while i < stage.len() {
        let tok = stage[i].text.as_str();
        if tok == "env" || is_env_assignment(tok) {
            i += 1;
            continue;
        }
        break;
    }
    if i >= stage.len() {
        return false;
    }
    let exe_base = exe_basename(&stage[i].text);
    if matches!(exe_base, "sh" | "bash" | "zsh")
        && i + 2 < stage.len()
        && matches!(stage[i + 1].text.as_str(), "-c" | "-lc" | "-cl")
    {
        if stage.len() == i + 3 {
            // Quoted single command string: `/bin/zsh -lc 'cd /repo && tt query --json'`
            return is_self_inspection_script(&stage[i + 2].text, depth + 1);
        }
        // Space-joined argv array (e.g. Codex `["bash", "-lc", "tt query --json"]` ->
        // `"bash -lc tt query --json"`): inspect the remaining tokens directly.
        if !stage[i + 2].was_quoted {
            return is_self_inspection_stage(&stage[i + 2..], depth + 1);
        }
        return false;
    }
    if !matches!(exe_base, "tt" | "tt.exe") {
        return false;
    }
    matches!(
        stage.get(i + 1).map(|t| t.text.as_str()),
        Some("query" | "inspect" | "doctor")
    )
}

fn exe_basename(token: &str) -> &str {
    token.rsplit(['/', '\\']).next().unwrap_or(token)
}

fn is_ident(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn is_env_assignment(token: &str) -> bool {
    token.split_once('=').is_some_and(|(key, _)| is_ident(key))
}

fn split_shell_tokens(input: &str) -> Vec<ShellTok> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let mut cur_quoted = false;
    let mut cur_redir = false;
    let mut chars = input.chars().peekable();
    let mut quote: Option<char> = None;

    let flush = |tokens: &mut Vec<ShellTok>,
                 cur: &mut String,
                 cur_quoted: &mut bool,
                 cur_redir: &mut bool| {
        if !cur.is_empty() {
            tokens.push(ShellTok {
                text: std::mem::take(cur),
                is_op: false,
                was_quoted: *cur_quoted,
                has_unquoted_redir: *cur_redir,
            });
            *cur_quoted = false;
            *cur_redir = false;
        }
    };

    while let Some(ch) = chars.next() {
        if let Some(q) = quote {
            if ch == q {
                quote = None;
            } else if q == '"' && ch == '\\' {
                if let Some(escaped) = chars.next() {
                    cur.push(escaped);
                }
            } else {
                cur.push(ch);
            }
            continue;
        }
        match ch {
            '\'' | '"' => {
                quote = Some(ch);
                cur_quoted = true;
            }
            c if c.is_whitespace() => {
                flush(&mut tokens, &mut cur, &mut cur_quoted, &mut cur_redir);
            }
            ';' => {
                flush(&mut tokens, &mut cur, &mut cur_quoted, &mut cur_redir);
                tokens.push(ShellTok {
                    text: ";".into(),
                    is_op: true,
                    was_quoted: false,
                    has_unquoted_redir: false,
                });
            }
            '&' if chars.peek() == Some(&'&') => {
                chars.next();
                flush(&mut tokens, &mut cur, &mut cur_quoted, &mut cur_redir);
                tokens.push(ShellTok {
                    text: "&&".into(),
                    is_op: true,
                    was_quoted: false,
                    has_unquoted_redir: false,
                });
            }
            '|' => {
                flush(&mut tokens, &mut cur, &mut cur_quoted, &mut cur_redir);
                if chars.peek() == Some(&'|') {
                    chars.next();
                    tokens.push(ShellTok {
                        text: "||".into(),
                        is_op: true,
                        was_quoted: false,
                        has_unquoted_redir: false,
                    });
                } else {
                    tokens.push(ShellTok {
                        text: "|".into(),
                        is_op: true,
                        was_quoted: false,
                        has_unquoted_redir: false,
                    });
                }
            }
            '>' => {
                cur_redir = true;
                cur.push(ch);
            }
            _ => cur.push(ch),
        }
    }
    flush(&mut tokens, &mut cur, &mut cur_quoted, &mut cur_redir);
    tokens
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::RawBlob;

    fn sample_call(
        call_id: &str,
        status: HostStatus,
        exit: Option<i32>,
        cmd: &str,
        out: &str,
    ) -> NewEvent {
        NewEvent {
            ts_ms: now_ms(),
            project_id: Some("proj_1".into()),
            source_kind: SourceKind::Agent,
            source_name: "codex".into(),
            session_id: Some("sess_1".into()),
            call_id: Some(call_id.into()),
            parent_call_id: None,
            event_kind: EventKind::ToolCall,
            tool_name: Some("exec_command".into()),
            host_status: Some(status),
            tool_error: None,
            exit_code: exit,
            duration_ms: Some(120),
            severity: None,
            summary: format!("exec_command: {cmd}"),
            input: Some(RawBlob::new(BlobKind::Command, cmd)),
            output: (!out.is_empty()).then(|| RawBlob::new(BlobKind::Output, out)),
            metadata: None,
        }
    }

    #[test]
    fn wal_store_scrubs_replaces_fts_dedupes_restarts_prunes_fts_and_persists_checkpoints() {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::open(tmp.path().join("events.sqlite3")).unwrap();

        // 1. Running -> Failed upsert on same call_id leaves 1 row, not 2 ghosts
        let start = store
            .ingest(sample_call(
                "c1",
                HostStatus::Running,
                None,
                "OPENAI_API_KEY=sk-proj-secret1234567890abcdef cargo test",
                "",
            ))
            .unwrap();
        assert_eq!(start.verdict, Verdict::Running);

        let done = store
            .ingest(sample_call(
                "c1",
                HostStatus::Completed,
                Some(101),
                "OPENAI_API_KEY=sk-proj-secret1234567890abcdef cargo test",
                "FAILED parse_request: ECONNREFUSED 127.0.0.1:5432",
            ))
            .unwrap();
        assert_eq!(done.seq, start.seq);
        assert_eq!(done.verdict, Verdict::Failed);

        // 1b. Re-ingesting the same terminal call_id (e.g. after restart) MUST deduplicate!
        let dup = store
            .ingest(sample_call(
                "c1",
                HostStatus::Completed,
                Some(101),
                "OPENAI_API_KEY=sk-proj-secret1234567890abcdef cargo test",
                "FAILED parse_request: ECONNREFUSED 127.0.0.1:5432",
            ))
            .unwrap();
        assert_eq!(dup.seq, done.seq);
        assert_eq!(store.query(&QueryFilter::default()).unwrap().len(), 1);

        // 2. Verify secret never hit SQLite or FTS5
        let detail = store.detail(done.seq).unwrap().unwrap();
        assert!(
            !detail
                .input
                .as_ref()
                .unwrap()
                .content
                .contains("sk-proj-secret1234567890abcdef")
        );
        assert!(
            detail
                .input
                .as_ref()
                .unwrap()
                .content
                .contains("cargo test")
        );
        assert!(
            detail
                .output
                .as_ref()
                .unwrap()
                .content
                .contains("ECONNREFUSED")
        );

        // 3. FTS5 search finds error body AND punctuation like 127.0.0.1:5432 safely
        let found = store
            .query(&QueryFilter {
                text: Some("ECONNREFUSED 127.0.0.1:5432".into()),
                failed_only: true,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].seq, done.seq);

        // 4. Session checkpoints roundtrip cleanly (including session_id & cwd!)
        let sess_path = tmp.path().join("rollout-1.jsonl");
        let cp = SessionCheckpoint {
            dev: 7,
            ino: 42,
            offset: 8192,
            session_id: Some("sess_99".into()),
            cwd: Some("/Users/dev/repo".into()),
        };
        store.save_checkpoint(&sess_path, &cp).unwrap();
        assert_eq!(store.load_checkpoint(&sess_path).unwrap(), Some(cp));

        // 4b. Query orders by ts_ms DESC (newer event first even if ingested earlier!)
        let mut rx = store.subscribe();
        let mut old_ev = sample_call("c_old", HostStatus::Completed, Some(0), "echo old", "");
        old_ev.ts_ms = done.ts_ms - 60_000;
        store.ingest(old_ev).unwrap();
        let ordered = store.query(&QueryFilter::default()).unwrap();
        assert_eq!(
            ordered[0].call_id.as_deref(),
            Some("c1"),
            "newer ts_ms must sort ahead of older seq"
        );
        assert_eq!(ordered[1].call_id.as_deref(), Some("c_old"));

        // 4c. Re-ingesting already-terminal duplicate MUST NOT re-broadcast on rx!
        while rx.try_recv().is_ok() {}
        store
            .ingest(sample_call(
                "c1",
                HostStatus::Completed,
                Some(101),
                "cargo test",
                "FAILED",
            ))
            .unwrap();
        assert!(
            rx.try_recv().is_err(),
            "duplicate terminal call must not re-broadcast"
        );

        // 4d. Completing an in-flight call with tool_name=None, summary="" preserves original metadata!
        let mut run_ev = sample_call("c_mid", HostStatus::Running, None, "cargo clippy", "");
        run_ev.ts_ms = done.ts_ms + 1_000;
        store.ingest(run_ev).unwrap();
        let mut fin_ev = sample_call("c_mid", HostStatus::Completed, Some(0), "", "ok");
        fin_ev.ts_ms = done.ts_ms + 1_450;
        fin_ev.tool_name = None;
        fin_ev.summary = String::new();
        fin_ev.duration_ms = None;
        let merged = store.ingest(fin_ev).unwrap();
        assert_eq!(merged.tool_name.as_deref(), Some("exec_command"));
        assert_eq!(merged.summary, "exec_command: cargo clippy");
        assert_eq!(merged.duration_ms, Some(450));

        // 5. Pruning removes rows from BOTH events AND events_fts (no ghost FTS5 hits!)
        let deleted = store.prune(0, 0).unwrap();
        assert_eq!(deleted, 3);
        assert!(store.query(&QueryFilter::default()).unwrap().is_empty());
        let ghost = store
            .query(&QueryFilter {
                text: Some("ECONNREFUSED".into()),
                ..Default::default()
            })
            .unwrap();
        assert!(ghost.is_empty(), "prune must remove FTS5 entries too");

        // 6. Project-scoped query with include_unscoped_mcp includes global Desktop MCP
        //    events (`project_id = None`) while still hiding unrelated project events.
        let mut desktop_mcp = sample_call("m1", HostStatus::Completed, None, "{}", "ok");
        desktop_mcp.project_id = None;
        desktop_mcp.source_kind = SourceKind::Mcp;
        desktop_mcp.source_name = "github".into();
        let mut other_proj = sample_call("o1", HostStatus::Completed, Some(0), "ls", "ok");
        other_proj.project_id = Some("proj_other".into());
        store.ingest(desktop_mcp).unwrap();
        store.ingest(other_proj).unwrap();

        let scoped = store
            .query(&QueryFilter {
                project_id: Some("proj_1".into()),
                include_unscoped_mcp: true,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(scoped.len(), 1);
        assert_eq!(scoped[0].source_name, "github");
    }

    #[test]
    fn monotone_terminal_enrichment_upgrades_diff_exit_output_and_claude_desktop_surface() {
        let store = Store::ephemeral().unwrap();
        let mut rx = store.subscribe();

        // 1. Hook lands terminally first with Json input, no exit_code, no output, as `claude-code`
        let hook_ev = NewEvent {
            ts_ms: now_ms(),
            project_id: Some("proj_repo".into()),
            source_kind: SourceKind::Agent,
            source_name: "claude-code".into(),
            session_id: Some("sess_desk_1".into()),
            call_id: Some("toolu_abc".into()),
            parent_call_id: None,
            event_kind: EventKind::ToolCall,
            tool_name: Some("Edit".into()),
            host_status: Some(HostStatus::Completed),
            tool_error: Some(false),
            exit_code: None,
            duration_ms: None,
            severity: None,
            summary: "Edit: server.rs".into(),
            input: Some(RawBlob::new(BlobKind::Json, r#"{"file_path":"server.rs"}"#)),
            output: None,
            metadata: Some(serde_json::json!({ "transport": "claude-hook" })),
        };
        let first = store.ingest(hook_ev).unwrap();
        assert_eq!(first.verdict, Verdict::Ok);
        assert_eq!(first.source_name, "claude-code");
        while rx.try_recv().is_ok() {}

        // 2. Passive JSONL arrives milliseconds later with synthesized Diff, exit_code=1, output,
        //    and `claude-desktop` attribution from `claude-code-sessions/local_*.json`!
        let passive_ev = NewEvent {
            ts_ms: first.ts_ms + 250,
            project_id: Some("proj_repo".into()),
            source_kind: SourceKind::Agent,
            source_name: "claude-desktop".into(),
            session_id: Some("sess_desk_1".into()),
            call_id: Some("toolu_abc".into()),
            parent_call_id: None,
            event_kind: EventKind::ToolCall,
            tool_name: Some("Edit".into()),
            host_status: Some(HostStatus::Completed),
            tool_error: Some(true),
            exit_code: Some(1),
            duration_ms: Some(250),
            severity: None,
            summary: "Edit: server.rs (exit 1)".into(),
            input: Some(RawBlob::new(
                BlobKind::Diff,
                "--- a/server.rs\n+++ b/server.rs\n-old\n+new\n",
            )),
            output: Some(RawBlob::new(
                BlobKind::Output,
                "patch rejected: hunk failed",
            )),
            metadata: Some(serde_json::json!({ "surface": "claude-desktop-code" })),
        };
        let enriched = store.ingest(passive_ev).unwrap();
        assert_eq!(
            enriched.seq, first.seq,
            "must enrich single row, not duplicate"
        );
        assert_eq!(enriched.source_name, "claude-desktop");
        assert_eq!(enriched.verdict, Verdict::Failed);
        assert_eq!(enriched.exit_code, Some(1));
        assert_eq!(enriched.duration_ms, Some(250));
        assert!(rx.try_recv().is_ok(), "enrichment must broadcast once");

        let detail = store.detail(enriched.seq).unwrap().unwrap();
        assert_eq!(detail.input.as_ref().unwrap().kind, BlobKind::Diff);
        assert!(
            detail
                .output
                .as_ref()
                .unwrap()
                .content
                .contains("hunk failed")
        );

        // 3. FTS5 search finds newly enriched output and source name
        let hits = store
            .query(&QueryFilter {
                text: Some("hunk failed".into()),
                source_name: Some("claude-desktop".into()),
                failed_only: true,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].seq, enriched.seq);

        // 4. Re-ingesting a weaker/duplicate event MUST NOT downgrade Diff->Json, claude-desktop->claude-code, or re-broadcast
        let dup = store
            .ingest(NewEvent {
                ts_ms: first.ts_ms,
                project_id: Some("proj_repo".into()),
                source_kind: SourceKind::Agent,
                source_name: "claude-code".into(),
                session_id: Some("sess_desk_1".into()),
                call_id: Some("toolu_abc".into()),
                parent_call_id: None,
                event_kind: EventKind::ToolCall,
                tool_name: Some("Edit".into()),
                host_status: Some(HostStatus::Completed),
                tool_error: Some(false),
                exit_code: None,
                duration_ms: None,
                severity: None,
                summary: "Edit: server.rs".into(),
                input: Some(RawBlob::new(BlobKind::Json, r#"{"file_path":"server.rs"}"#)),
                output: None,
                metadata: None,
            })
            .unwrap();
        assert_eq!(dup.seq, enriched.seq);
        assert_eq!(dup.source_name, "claude-desktop");
        assert_eq!(dup.verdict, Verdict::Failed);
        assert!(
            rx.try_recv().is_err(),
            "no-op duplicate must never re-broadcast"
        );
    }

    #[test]
    fn query_plans_use_indexes_for_call_id_prune_and_cwd_prefix() {
        let store = Store::ephemeral().unwrap();
        let explain = |sql: &str| -> String {
            store
                .read_conn(|conn| {
                    let mut stmt = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?;
                    let rows = stmt.query_map([], |r| r.get::<_, String>(3))?;
                    let parts: Vec<String> = rows.collect::<Result<_, _>>()?;
                    Ok(parts.join(" | "))
                })
                .unwrap()
        };

        let call_plan =
            explain("SELECT seq FROM events WHERE call_id = 'c1' ORDER BY seq DESC LIMIT 1");
        assert!(
            call_plan.contains("idx_events_call_id") && !call_plan.contains("SCAN events"),
            "find_by_call_id must use idx_events_call_id, got: {call_plan}"
        );

        let prune_plan = explain("SELECT seq FROM events WHERE received_ms < 1000");
        assert!(
            prune_plan.contains("idx_events_received") && !prune_plan.contains("SCAN events"),
            "prune must use idx_events_received, got: {prune_plan}"
        );

        let cwd_plan = explain(
            "SELECT seq FROM events WHERE cwd = '/tmp/proj' OR (cwd >= '/tmp/proj/' AND cwd < '/tmp/proj0')",
        );
        assert!(
            cwd_plan.contains("idx_events_cwd") && !cwd_plan.contains("SCAN events"),
            "non-git cwd prefix query must use idx_events_cwd, got: {cwd_plan}"
        );

        let session_plan = explain(
            "SELECT seq FROM events WHERE session_id = 'sess_1' ORDER BY ts_ms DESC, seq DESC LIMIT 50",
        );
        assert!(
            session_plan.contains("idx_events_session_ts") && !session_plan.contains("SCAN events"),
            "--session query must use idx_events_session_ts, got: {session_plan}"
        );

        let max_rec_plan = explain("SELECT MAX(received_ms) FROM events");
        assert!(
            max_rec_plan.contains("idx_events_received") && !max_rec_plan.contains("SCAN events"),
            "freshness MAX(received_ms) must use idx_events_received, got: {max_rec_plan}"
        );
    }

    #[test]
    fn read_only_open_recovers_uncheckpointed_crashed_wal() {
        let dir = tempfile::tempdir().unwrap();
        let live_db = dir.path().join("live.sqlite3");
        let live_store = Store::open(&live_db).unwrap();
        live_store
            .ingest(NewEvent {
                ts_ms: 1_700_000_000_000,
                project_id: Some("proj_crash".into()),
                source_kind: SourceKind::Agent,
                source_name: "codex".into(),
                session_id: Some("s1".into()),
                call_id: Some("c1".into()),
                parent_call_id: None,
                event_kind: EventKind::ToolCall,
                tool_name: Some("exec_command".into()),
                host_status: Some(HostStatus::Completed),
                tool_error: Some(false),
                exit_code: Some(0),
                duration_ms: Some(12),
                severity: None,
                summary: "uncheckpointed wal event".into(),
                input: None,
                output: None,
                metadata: None,
            })
            .unwrap();

        // Snapshot main DB + uncheckpointed `-wal` WITHOUT `-shm` (exact state left after SIGKILL).
        let crashed_dir = dir.path().join("crashed");
        std::fs::create_dir_all(&crashed_dir).unwrap();
        let crashed_db = crashed_dir.join("events.sqlite3");
        std::fs::copy(&live_db, &crashed_db).unwrap();
        let mut live_wal = live_db.as_os_str().to_os_string();
        live_wal.push("-wal");
        let mut crashed_wal = crashed_db.as_os_str().to_os_string();
        crashed_wal.push("-wal");
        std::fs::copy(&live_wal, &crashed_wal).unwrap();
        drop(live_store);

        // Verify the main DB file alone has NO checkpointed `events` table (it lives ONLY in `-wal`).
        let imm_uri = sqlite_immutable_uri(&crashed_db);
        let imm = Connection::open_with_flags(
            &imm_uri,
            OpenFlags::SQLITE_OPEN_READ_ONLY
                | OpenFlags::SQLITE_OPEN_URI
                | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .unwrap();
        assert!(
            query_latest_seq(&imm).is_err(),
            "test setup: main DB should not have checkpointed events table yet"
        );
        drop(imm);

        // Also verify recovery when a 0-byte `-shm` exists (which would SIGBUS on pure RO open).
        let mut crashed_shm = crashed_db.as_os_str().to_os_string();
        crashed_shm.push("-shm");
        std::fs::write(&crashed_shm, b"").unwrap();

        let ro = Store::open_read_only(&crashed_db)
            .expect("open_read_only must recover an orphaned uncheckpointed WAL with 0-byte shm");
        let rows = ro.query(&QueryFilter::default()).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].summary, "uncheckpointed wal event");

        // Handle must still reject SQL writes (`PRAGMA query_only = ON`).
        let write_attempt = ro.writer.lock().unwrap().execute("DELETE FROM events", []);
        assert!(
            write_attempt.is_err(),
            "read-only recovered handle must refuse SQL mutations"
        );
    }

    #[test]
    fn query_supports_kinds_exclusions_session_time_window_freshness_and_self_noise_overscan() {
        let store = Store::ephemeral().unwrap();
        assert_eq!(store.freshness().unwrap(), StoreFreshness::default());

        let t0 = 1_700_000_000_000_i64;
        // 1. Real failing log event (within window)
        let mut log_ev = NewEvent {
            ts_ms: t0 + 2_000,
            project_id: Some("proj_1".into()),
            source_kind: SourceKind::Log,
            source_name: "api.log".into(),
            session_id: None,
            call_id: None,
            parent_call_id: None,
            event_kind: EventKind::LogRecord,
            tool_name: None,
            host_status: None,
            tool_error: None,
            exit_code: None,
            duration_ms: None,
            severity: Some(Severity::Error),
            summary: "ERROR ECONNREFUSED upstream db".into(),
            input: None,
            output: Some(RawBlob::new(
                BlobKind::Stacktrace,
                "ECONNREFUSED 127.0.0.1:5432\n  at connect()",
            )),
            metadata: None,
        };
        let log_row = store.ingest(log_ev.clone()).unwrap();

        // 2. Real agent test failure (anchor) + unrelated agent in another session + MCP failure
        let mut codex_ev = sample_call(
            "c_anchor",
            HostStatus::Completed,
            Some(1),
            "cargo test",
            "FAILED",
        );
        codex_ev.ts_ms = t0;
        codex_ev.session_id = Some("sess_alpha".into());
        let anchor = store.ingest(codex_ev).unwrap();

        let mut claude_ev = sample_call(
            "c_claude",
            HostStatus::Completed,
            Some(0),
            "git status",
            "clean",
        );
        claude_ev.ts_ms = t0 + 1_000;
        claude_ev.source_name = "claude-code".into();
        claude_ev.session_id = Some("sess_beta".into());
        let claude_row = store.ingest(claude_ev).unwrap();

        let mut mcp_ev = sample_call(
            "m_err",
            HostStatus::Completed,
            None,
            "{}",
            "503 unavailable",
        );
        mcp_ev.ts_ms = t0 + 4_000;
        mcp_ev.project_id = None;
        mcp_ev.source_kind = SourceKind::Mcp;
        mcp_ev.source_name = "github".into();
        mcp_ev.event_kind = EventKind::McpRpc;
        mcp_ev.tool_error = Some(true);
        mcp_ev.session_id = Some("mcp_1".into());
        let mcp_row = store.ingest(mcp_ev).unwrap();

        // Out-of-window log event
        log_ev.ts_ms = t0 + 120_000;
        log_ev.summary = "ERROR far later".into();
        log_ev.output = Some(RawBlob::new(BlobKind::Stacktrace, "ETIMEDOUT far later"));
        let late_log = store.ingest(log_ev.clone()).unwrap();

        // Check O(1) freshness & event_ts_ms
        let fresh = store.freshness().unwrap();
        assert_eq!(fresh.latest_seq, late_log.seq);
        assert!(fresh.latest_received_ms.is_some());
        assert_eq!(store.event_ts_ms(anchor.seq).unwrap(), Some(t0));
        assert_eq!(store.event_ts_ms(999_999).unwrap(), None);

        // Filter by source_kinds = [Log, Mcp] with include_unscoped_mcp
        let external = store
            .query(&QueryFilter {
                project_id: Some("proj_1".into()),
                include_unscoped_mcp: true,
                source_kinds: vec![SourceKind::Log, SourceKind::Mcp],
                since_ms: Some(t0 - 10_000),
                until_ms: Some(t0 + 10_000),
                ..Default::default()
            })
            .unwrap();
        let ext_seqs: Vec<u64> = external.iter().map(|e| e.seq).collect();
        assert_eq!(ext_seqs, vec![mcp_row.seq, log_row.seq]);

        // Filter by exclude_sources
        let no_claude = store
            .query(&QueryFilter {
                project_id: Some("proj_1".into()),
                exclude_sources: vec!["claude-code".into()],
                since_ms: Some(t0 - 5_000),
                until_ms: Some(t0 + 5_000),
                ..Default::default()
            })
            .unwrap();
        assert!(no_claude.iter().all(|e| e.source_name != "claude-code"));
        assert!(no_claude.iter().any(|e| e.seq == anchor.seq));
        assert!(no_claude.iter().any(|e| e.seq == log_row.seq));

        // Filter by session_id
        let beta = store
            .query(&QueryFilter {
                session_id: Some("sess_beta".into()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(beta.len(), 1);
        assert_eq!(beta[0].seq, claude_row.seq);

        // Recursive self-noise guard (Repro D): ingest 200 consecutive `tt query --text ECONNREFUSED`
        // agent calls (including multiline and Codex array-joined forms), then query with limit=1!
        for idx in 0..200 {
            let cmd = match idx % 3 {
                0 => "tt query --text ECONNREFUSED --json",
                1 => "cd /tmp/repo\ntt query --text ECONNREFUSED --json",
                _ => "bash -lc tt query --text ECONNREFUSED --json",
            };
            let mut self_ev = sample_call(
                &format!("c_self_{idx}"),
                HostStatus::Completed,
                Some(0),
                cmd,
                "{\"events\":[{\"summary\":\"ERROR ECONNREFUSED upstream db\"}]}",
            );
            self_ev.ts_ms = t0 + 200_000 + idx;
            self_ev.source_name = "claude-code".into();
            self_ev.summary = format!("Bash: {}", cmd.lines().next().unwrap());
            store.ingest(self_ev).unwrap();
        }

        // Exact SQL filtering (`self_inspection = 0`) finds the real api.log error even with limit=1!
        let clean_hits = store
            .query(&QueryFilter {
                text: Some("ECONNREFUSED".into()),
                exclude_self_inspection: true,
                limit: 1,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(clean_hits.len(), 1);
        assert_eq!(clean_hits[0].seq, log_row.seq);

        // With exclude_self_inspection=false (`--include-self`), all rows are still intact in SQLite.
        let raw_hits = store
            .query(&QueryFilter {
                text: Some("ECONNREFUSED".into()),
                exclude_self_inspection: false,
                limit: 5,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(raw_hits.len(), 5);
        assert!(raw_hits.iter().all(|e| e.seq != log_row.seq));

        // Repro A: `after_seq` returns events strictly in ascending `seq` order so a cursor poller
        // never skips intermediate events when hitting `--limit`.
        let asc_page = store
            .query(&QueryFilter {
                after_seq: Some(log_row.seq),
                exclude_self_inspection: true,
                limit: 2,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(
            asc_page.iter().map(|e| e.seq).collect::<Vec<_>>(),
            vec![anchor.seq, claude_row.seq]
        );

        // Probe 1: Symmetric `query_around` survives a 35-event burst right after the anchor!
        let mut patch_ev = sample_call(
            "c_patch",
            HostStatus::Completed,
            Some(0),
            "git apply fix.patch",
            "ok",
        );
        patch_ev.ts_ms = t0 - 2_000;
        let patch_row = store.ingest(patch_ev).unwrap();
        for i in 0..35 {
            let mut burst = log_ev.clone();
            burst.ts_ms = t0 + 200 + i * 100;
            burst.summary = format!("INFO burst line {i}");
            burst.severity = Some(Severity::Info);
            burst.output = None;
            store.ingest(burst).unwrap();
        }
        let around = store
            .query_around(
                anchor.seq,
                t0,
                15_000,
                &QueryFilter {
                    project_id: Some("proj_1".into()),
                    include_unscoped_mcp: true,
                    exclude_self_inspection: true,
                    limit: 20,
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(around.len(), 20);
        assert!(
            around.iter().any(|e| e.seq == anchor.seq),
            "anchor must survive post-anchor burst"
        );
        assert!(
            around.iter().any(|e| e.seq == patch_row.seq),
            "pre-anchor patch must survive post-anchor burst"
        );

        // Freshness `MAX(received_ms)` tracks in-place `Running` -> Completed updates on older seqs.
        let mut running = sample_call("c_long", HostStatus::Running, None, "cargo bench", "");
        running.ts_ms = t0 - 50_000;
        let running_row = store.ingest(running).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(5));
        let mut newer = sample_call("c_newer", HostStatus::Completed, Some(0), "echo hi", "hi");
        newer.ts_ms = t0 + 300_000;
        let newer_row = store.ingest(newer).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(5));
        let mut finished = sample_call("c_long", HostStatus::Completed, Some(0), "", "done");
        finished.ts_ms = t0 - 49_000;
        let finished_row = store.ingest(finished).unwrap();
        assert_eq!(finished_row.seq, running_row.seq);
        assert!(finished_row.received_ms > newer_row.received_ms);
        let fresh2 = store.freshness().unwrap();
        assert_eq!(fresh2.latest_seq, newer_row.seq);
        assert_eq!(fresh2.latest_received_ms, Some(finished_row.received_ms));

        // R1: Failed/denied self-inspection calls MUST remain visible in default queries and `--failed`.
        let mut failed_self = sample_call(
            "c_self_fail",
            HostStatus::Completed,
            Some(1),
            "tt query --project ./nope --json",
            "tt: project path './nope' does not exist",
        );
        failed_self.ts_ms = t0 + 350_000;
        failed_self.source_name = "claude-code".into();
        let failed_self_row = store.ingest(failed_self).unwrap();
        let failed_hits = store
            .query(&QueryFilter {
                failed_only: true,
                exclude_self_inspection: true,
                limit: 10,
                ..Default::default()
            })
            .unwrap();
        assert!(
            failed_hits.iter().any(|e| e.seq == failed_self_row.seq),
            "failed self-inspection calls must remain visible under --failed"
        );
    }

    #[test]
    fn self_inspection_classifier_handles_multiline_codex_arrays_and_preserves_grep() {
        let make_cmd =
            |kind: SourceKind, ev_kind: EventKind, blob_kind: BlobKind, cmd: &str| NewEvent {
                ts_ms: 0,
                project_id: None,
                source_kind: kind,
                source_name: "claude-code".into(),
                session_id: None,
                call_id: None,
                parent_call_id: None,
                event_kind: ev_kind,
                tool_name: Some("Bash".into()),
                host_status: Some(HostStatus::Completed),
                tool_error: Some(false),
                exit_code: Some(0),
                duration_ms: None,
                severity: None,
                summary: format!("Bash: {}", cmd.lines().next().unwrap_or("")),
                input: Some(RawBlob::new(blob_kind, cmd)),
                output: None,
                metadata: None,
            };

        for yes in [
            "tt query --failed --json",
            "/opt/homebrew/bin/tt inspect 42 --max-bytes 8192 --json",
            "cd \"/my repo\" && TT_DATA_DIR=/tmp tt doctor --json",
            "/bin/zsh -lc 'tt query --project . --json | jq .'",
            "env NO_COLOR=1 tt inspect #7",
            // Repro C: multiline shell script with comment and `cd`
            "# check recent errors\ncd /tmp/repo\ntt query --text ECONNREFUSED --json",
            // Backslash continuation
            "tt query \\\n  --failed \\\n  --json",
            // Repro E: Codex array-joined `bash -lc tt query ...`
            "bash -lc tt query --text OTTERCANARY --json",
            "bash -lc cd /tmp/repo && tt query --text OTTERCANARY --json",
            // Round-3 shell wrappers, read-only pipes, and harmless redirects
            "bash -lc 'tt query --project . --json' | jq .",
            "set -e -o pipefail\ntt query --failed --json | head -n 5",
            "tt query --failed --json 2>&1",
            "tt query --failed --json 2>/dev/null",
            "tt query --failed --json 2> /dev/null",
            "tt query --text \"a > b\" --json | jq .",
        ] {
            assert!(
                is_self_inspection_new_event(&make_cmd(
                    SourceKind::Agent,
                    EventKind::ToolCall,
                    BlobKind::Command,
                    yes
                )),
                "expected self-inspection match for: {yes}"
            );
        }

        for no in [
            "tt watch .",
            "tt wrap -- cargo test",
            "tt mcp-wrap --config .mcp.json --server github",
            "cargo test tt_query",
            "grep \"tt query\" src/main.rs",
            "tt query --json && cargo test",
            "cd /repo && cargo test && tt query --failed",
            "cd /repo\ncargo test\ntt query --failed",
            "bash -lc cd /repo && cargo test && tt query --failed",
            // Round-3 R2 & R3: side-effecting pipes and file-writing redirects MUST NOT be hidden!
            "tt query --json | xargs rm",
            "tt query --json | tee report.json",
            "tt query --json | python3 mutate.py",
            "bash -lc 'tt query --json' | xargs rm",
            "tt query --json > out.json",
            "tt query --json >out.json",
            "tt query --json >> out.log",
            "tt query --json 2>err.txt",
            "tt query --json | jq . > out.json",
            "bash -lc 'tt query --json' > out.json",
        ] {
            assert!(
                !is_self_inspection_new_event(&make_cmd(
                    SourceKind::Agent,
                    EventKind::ToolCall,
                    BlobKind::Command,
                    no
                )),
                "must NOT hide real command: {no}"
            );
        }

        // Repro B: Non-Command tool blobs (like Claude `Grep: tt query` with BlobKind::Json) MUST NOT match!
        let mut grep_ev = make_cmd(
            SourceKind::Agent,
            EventKind::ToolCall,
            BlobKind::Json,
            r#"{"pattern":"tt query"}"#,
        );
        grep_ev.tool_name = Some("Grep".into());
        grep_ev.summary = "Grep: tt query".into();
        assert!(!is_self_inspection_new_event(&grep_ev));

        // Non-agent / non-tool events must never match.
        assert!(!is_self_inspection_new_event(&make_cmd(
            SourceKind::Log,
            EventKind::LogRecord,
            BlobKind::Command,
            "tt query --failed"
        )));
        assert!(!is_self_inspection_new_event(&make_cmd(
            SourceKind::Process,
            EventKind::ProcessOutput,
            BlobKind::Command,
            "tt query --failed"
        )));
    }

    #[test]
    fn open_read_only_handles_unmigrated_db_without_self_inspection_column() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("legacy.sqlite3");
        let conn = Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "CREATE TABLE events (
                seq INTEGER PRIMARY KEY AUTOINCREMENT,
                ts_ms INTEGER NOT NULL,
                received_ms INTEGER NOT NULL,
                project_id TEXT,
                source_kind TEXT NOT NULL,
                source_name TEXT NOT NULL,
                session_id TEXT,
                call_id TEXT,
                parent_call_id TEXT,
                event_kind TEXT NOT NULL,
                tool_name TEXT,
                host_status TEXT,
                tool_error INTEGER,
                exit_code INTEGER,
                duration_ms INTEGER,
                severity TEXT,
                verdict TEXT NOT NULL,
                summary TEXT NOT NULL,
                input_blob_id TEXT,
                output_blob_id TEXT,
                metadata_json TEXT
            );
            INSERT INTO events (ts_ms, received_ms, source_kind, source_name, event_kind, verdict, summary)
            VALUES (1700000000000, 1700000000000, 'log', 'api.log', 'log_record', 'failed', 'ERROR old db');",
        )
        .unwrap();
        drop(conn);

        let ro = Store::open_read_only(&db_path).unwrap();
        let rows = ro
            .query(&QueryFilter {
                exclude_self_inspection: true,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].summary, "ERROR old db");
    }

    #[test]
    fn open_read_only_if_initialized_treats_initializing_empty_db_as_absent() {
        let dir = tempfile::tempdir().unwrap();

        // Missing file -> Ok(None)
        let missing = dir.path().join("missing.sqlite3");
        assert!(
            Store::open_read_only_if_initialized(&missing)
                .unwrap()
                .is_none()
        );

        // 0-byte freshly created file before SQLite commits page 1 -> Ok(None)
        let zero = dir.path().join("zero.sqlite3");
        std::fs::write(&zero, b"").unwrap();
        assert!(
            Store::open_read_only_if_initialized(&zero)
                .unwrap()
                .is_none()
        );

        // Valid SQLite file with schema not yet initialized -> Ok(None)
        let pre_schema = dir.path().join("pre_schema.sqlite3");
        let conn = Connection::open(&pre_schema).unwrap();
        conn.execute_batch("PRAGMA user_version = 1;").unwrap();
        drop(conn);
        assert!(
            Store::open_read_only_if_initialized(&pre_schema)
                .unwrap()
                .is_none()
        );

        // Corrupt non-SQLite bytes must still surface an error instead of masking corruption.
        let corrupt = dir.path().join("corrupt.sqlite3");
        std::fs::write(&corrupt, b"not a sqlite database header at all!").unwrap();
        assert!(Store::open_read_only_if_initialized(&corrupt).is_err());
    }
}
