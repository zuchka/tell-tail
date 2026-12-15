CREATE TABLE IF NOT EXISTS events (
    seq            INTEGER PRIMARY KEY AUTOINCREMENT,
    ts_ms          INTEGER NOT NULL,
    received_ms    INTEGER NOT NULL,
    project_id     TEXT,
    cwd            TEXT,
    source_kind    TEXT NOT NULL,
    source_name    TEXT NOT NULL,
    session_id     TEXT,
    call_id        TEXT,
    parent_call_id TEXT,
    event_kind     TEXT NOT NULL,
    tool_name      TEXT,
    host_status    TEXT,
    tool_error     INTEGER,
    exit_code      INTEGER,
    duration_ms    INTEGER,
    severity       TEXT,
    verdict        TEXT NOT NULL,
    summary        TEXT NOT NULL,
    input_blob_id  TEXT,
    output_blob_id TEXT,
    metadata_json  TEXT,
    self_inspection INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS blobs (
    id             TEXT PRIMARY KEY,
    kind           TEXT NOT NULL,
    content        TEXT NOT NULL,
    truncated      INTEGER NOT NULL DEFAULT 0,
    bytes_original INTEGER NOT NULL,
    created_ms     INTEGER NOT NULL
);

CREATE VIRTUAL TABLE IF NOT EXISTS events_fts USING fts5(
    summary,
    tool_name,
    source_name,
    body_text,
    tokenize='unicode61'
);

CREATE TABLE IF NOT EXISTS session_checkpoints (
    path       TEXT PRIMARY KEY,
    dev        INTEGER NOT NULL,
    ino        INTEGER NOT NULL,
    offset     INTEGER NOT NULL,
    session_id TEXT,
    cwd        TEXT,
    updated_ms INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_events_ts
    ON events(ts_ms DESC, seq DESC);

CREATE INDEX IF NOT EXISTS idx_events_project_ts
    ON events(project_id, ts_ms DESC, seq DESC);

CREATE INDEX IF NOT EXISTS idx_events_session_ts
    ON events(session_id, ts_ms DESC, seq DESC)
    WHERE session_id IS NOT NULL;

CREATE INDEX IF NOT EXISTS idx_events_call_lookup
    ON events(source_name, session_id, call_id);

CREATE INDEX IF NOT EXISTS idx_events_call_id
    ON events(call_id)
    WHERE call_id IS NOT NULL;

CREATE INDEX IF NOT EXISTS idx_events_received
    ON events(received_ms);

CREATE INDEX IF NOT EXISTS idx_events_failures
    ON events(ts_ms DESC, seq DESC)
    WHERE verdict IN ('failed', 'denied');

CREATE INDEX IF NOT EXISTS idx_events_unscoped_mcp
    ON events(ts_ms DESC, seq DESC)
    WHERE source_kind = 'mcp' AND project_id IS NULL;

CREATE INDEX IF NOT EXISTS idx_blobs_created
    ON blobs(created_ms);
