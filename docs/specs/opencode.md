# OpenCode Adapter Specification (`opencode`)

Instantiated from [AGENT_ADAPTER_SPEC.md](./AGENT_ADAPTER_SPEC.md).
Schema verified directly against a real local `~/.local/share/opencode/opencode.db` and upstream `anomalyco/opencode` (`packages/core/src/session/sql.ts`, `packages/schema/src/session-message.ts`, `packages/core/src/tool/plugin/*`).

---

## 1. Identity, Surfaces & Scope Boundaries

- **`source_name`:** `"opencode"`
- **`source_kind`:** `SourceKind::Agent`
- **`metadata.surface`:** `"opencode"` (OpenCode CLI, TUI, Desktop app, headless `opencode run`, and local server all share the same SQLite database; per-session `agent` mode such as `build` / `plan` is recorded in `metadata.agent_mode`).
- **In-scope:**
  - **OpenCode SQLite v2 schema** (`session_v2`, `session_message`, `session_part`, `project`, `worktree`) — current OpenCode v2.x (verified on local `opencode.db`).
  - **OpenCode SQLite v1 schema** (`session`, `message`, `part`, `project`) — OpenCode v1.2.0–v1.x, automatically detected via `sqlite_master` using the exact same WAL watcher and unified tool parser.
  - Channel-named databases (`opencode.db` and `opencode-*.db`, e.g. `opencode-local.db`).
- **Explicit honest limits (out of scope):**
  - **Legacy pre-v1.2.0 flat-file storage** (`~/.local/share/opencode/storage/part/...`) is intentionally excluded (no compatibility museum).
  - **`tt mcp-wrap` rewriting for OpenCode's `"mcp"` JSON/JSONC format** is deferred to **Phase 2**; Phase 1 provides read-only MCP config discovery in `tt doctor`.

---

## 2. Zero-Mutation Auto-Discovery & Path Resolution

### Data Directory & Database Discovery
| OS | Default Data Directory | Database Files |
| --- | --- | --- |
| **macOS** | `~/.local/share/opencode/` (or `$XDG_DATA_HOME/opencode/`) | `opencode.db`, `opencode-*.db` |
| **Linux** | `~/.local/share/opencode/` (or `$XDG_DATA_HOME/opencode/`) | `opencode.db`, `opencode-*.db` |
| **Windows** | `%LOCALAPPDATA%\opencode\` (fallback `%USERPROFILE%\.local\share\opencode\`) | `opencode.db`, `opencode-*.db` |

*(OpenCode Desktop on macOS spawns the same OpenCode backend and writes `opencode.db` under `~/.local/share/opencode/`, not `~/Library/Application Support/ai.opencode.desktop/`.)*

### Environment Overrides (Precedence Order)
1. `OPENCODE_DB_PATH` — explicit single `.db` file override (Tell-Tail test & custom-path escape hatch).
2. `OPENCODE_DATA` — OpenCode native data directory override.
3. `XDG_DATA_HOME` (Unix) / `LOCALAPPDATA` (Windows) → `opencode/`.
4. Home fallback (`~/.local/share/opencode/`).

### Channel DB Selection & Zero-Mutation Rules
- Discover regular, non-symlink files directly inside the data dir matching `opencode.db` or `opencode-*.db` (excluding `-wal`, `-shm`, `-journal`, and backups).
- Cap watched databases at **≤ 2** newest `.db` files (always preferring `opencode.db` when modified within 24h) so FD count stays strictly bounded.
- Never create directories, touch DBs, or spawn `-wal`/`-shm` sidecars when absent.

### MCP Config Discovery Paths (Read-Only for `tt doctor`)
1. `$OPENCODE_CONFIG` (if set and regular file)
2. `$OPENCODE_CONFIG_DIR/opencode.json` and `opencode.jsonc`
3. `$XDG_CONFIG_HOME/opencode/opencode.json{,c}` or `~/.config/opencode/opencode.json{,c}`

---

## 3. Storage Engine & Incremental Read Contract

### Two Critical Traps Avoided
1. **In-place `UPDATE` mutations:** Both v2 (`session_part`) and v1 (`part`) insert a tool row as `streaming`/`pending`/`running`, then **`UPDATE` the same row in place** to `completed` or `error` without changing `rowid`. A `rowid > last` tailer would miss every tool completion.
2. **Multi-GB bloat without a global `time_updated` index:** `session_part` is indexed by `session_part_session_message_idx(session_id, message_id, ordinal)` and v1 `part` by `part_session_idx(session_id)`. Neither indexes `time_updated` globally, so scanning `part` globally on a multi-GB DB would stall.

### Two-Stage Indexed Drain (`O(active_sessions × log N)`)
1. **Open strictly read-only via `sqlite_watch::open_sqlite_read_only`:** Rejects symlinks on `.db`, `-wal`, and `-shm`; guards against 0-byte `-shm` SIGBUS; uses `?mode=ro&immutable=1` whenever no non-empty `-shm` already exists (cleanly closed DBs, orphaned `-wal` without `-shm`, and `0500` read-only dirs incur **zero sidecar creation**); sets `PRAGMA query_only = ON` and `busy_timeout(150ms)`; and drops the connection immediately after every drain (`0` idle FDs).
2. **Schema sniff via `sqlite_master`:**
   - `SchemaVersion::V2` when `session_v2` and `session_part` exist (also detects optional `project`, `session_message`, `job`).
   - `SchemaVersion::V1` when `session` and `part` exist (also detects optional `project`, `message`).
   - Otherwise fail soft (`Ok((0, true))`) so empty or mid-migration DBs never error.
3. **Stage 1 (small session table):** Query sessions where `time_updated >= cursor_ms - OVERLAP_MS` (`ORDER BY time_updated DESC LIMIT 24`), joined with `project` (`LEFT JOIN project ON project.id = s.project_id`) for `worktree` fallback, unioned with the top 6 recent active sessions within 1h, any sessions holding tracked in-flight parts or pending burst continuations, and any session IDs with recently completed shell rows in `job` (so >1h background jobs settle even without bumping `session_v2.time_updated`).
4. **In-flight PK polling (zero blind rewind):** Track exact primary keys of active `streaming`/`pending`/`running` parts (`(message_id, ordinal)` in V2, `part.id` in V1, bounded to 64) and poll them directly by primary key on each wake—never rewinding `part_since` by 1 hour.
5. **Stage 2 (indexed per-session tuple keyset drain):**
   - **First run (`is_first_run`):** Visit **newest sessions first** (`ORDER BY time_updated DESC`) and newest parts within each session (`ORDER BY time_updated DESC, message_id DESC, ordinal DESC LIMIT K`), capped at 64 parts across up to 8 recent sessions and re-ordered chronologically before ingest so older busy sessions never starve active work.
   - **Incremental drain:** Loop up to 4 passes × 256 rows per session using exact tuple keyset pagination `(time_updated, message_id, ordinal)` (V2 via `session_part_session_message_idx`) or `(time_updated, id)` (V1 via `part_session_idx`), persisting per-session continuation cursors when a burst exceeds 1,024 rows in a single tick so zero events are lost even within the same millisecond.
   - **V2 inline user shell & background `job` correlation:** Query `session_message` via `session_message_session_type_seq_idx` (`type = 'shell'`) and `job` via `job_session_idx` (`kind = 'shell' AND status != 'running'`). On cold restart (cache miss), recover the originating `shell` `call_id` or parent `subagent`/`task` `call_id` via one indexed lookup on `session_part`/`part`, checking both the in-flight batch and `Store` so same-tick and multi-tick completions preserve original start `ts_ms`, command `summary`, and `metadata`.
6. **Lazy WAL watch, race guards & checkpoints:** Shared `sqlite_watch::spawn_sqlite_wal_watcher` allocates `RecommendedWatcher` lazily only once `data_dir` or a `.db` exists (`0` wasted `kqueue`/`inotify` FDs while dormant), watches `data_dir` + up to 2 `.db` + `-wal` files (`RecursiveMode::NonRecursive`) with WAL inode re-attach, `StampGate` (`80ms` zero-recheck), and `SQLITE_BUSY` exponential backoff (`100ms` → `5s`). Checkpoints persist in `session_checkpoints` under `opencode-db://<canonical_db_path>` validated across the top 6 recent sessions' parts + `MAX(job.time_updated)` and never rewind on active DBs.

---

## 4. FD & Resource Budget

| Resource | Dormant (absent) | Active macOS (`kqueue`) | Active Linux (`inotify`) |
| --- | --- | --- | --- |
| `RecommendedWatcher` (`notify` internal kqueues / inotify FD) | **`0`** | `3` | `1` |
| Watched data directory (`~/.local/share/opencode`) | **`0`** | `1` | `1` |
| Watched DB files (up to 2: `opencode.db` + 1 channel DB) | **`0`** | `2` | `2` |
| Watched `-wal` files (up to 2) | **`0`** | `2` | `2` |
| Idle SQLite connections | **`0`** | **`0`** | **`0`** |
| **Total worst-case footprint** | **`0` FDs** | **≤ `8` FDs** | **≤ `6` FDs** |

Total multi-agent footprint across all 6 sources stays well below stock macOS `ulimit -n 256` (verified by `multi_agent_ulimit_256_covers_codex_claude_desktop_antigravity_and_cursor`).

---

## 5. Canonical Event & Evidence Extraction

### V2 (`session_part`) & V1 (`part`) Unified Mapping

| `NewEvent` Field | OpenCode V2 (`session_part`) | OpenCode V1 (`part`) |
| --- | --- | --- |
| `ts_ms` | `data.time.ran` / `data.time.created` / `part.time_created` | `state.time.start` / `part.time_created` |
| `session_id` | `session_part.session_id` | `part.session_id` |
| `call_id` | `session_part.call_id` / `data.id` / `<message_id>:<ordinal>` | `data.callID` / `part.id` |
| `parent_call_id` | Parent `subagent` call_id matching `session_v2.parent_id` | Parent `task` call_id matching `session.parent_id` |
| `tool_name` | `data.name` | `data.tool` |
| `duration_ms` | `data.time.completed - (data.time.ran ?? data.time.created)` | `state.time.end - state.time.start` |
| `metadata.model` | `session_v2.model` (`providerID/id`) or `session_message.data.model` | `message.data` (`providerID/modelID`) |

### Tool-by-Tool Payload Mapping

| Tool (`v2` / `v1`) | `input` (`RawBlob`) | `output` (`RawBlob`) | Extra Extraction | `summary` |
| --- | --- | --- | --- | --- |
| `shell` / `bash` | `BlobKind::Command` (`input.command`) | `BlobKind::Output` (joined `state.content[].text` or `state.output` / `metadata.output` / `state.error`) | `exit_code` from `metadata.exit` / `metadata.exitCode`; `timeout`/`killed`/`signal` from `metadata` | `<tool>: <first-line cmd>` (+ ` (exit N)`) |
| `edit` / `multiedit` | `BlobKind::Diff` (joined `metadata.files[].patch`, else `metadata.diff`/`filediff`, else synthesized diff from `oldString`/`newString`) | `BlobKind::Output` | Target path (`input.path` / `input.filePath`) | `edit: <short_path>` |
| `write` | `BlobKind::Diff` (joined `metadata.files[].patch`, else `metadata.diff`, else synthesized added-file diff from `input.content`) | `BlobKind::Output` | Target path (`input.path` / `input.filePath`) | `write: <short_path>` |
| `patch` / `apply_patch` | `BlobKind::Diff` (joined `metadata.files[].patch`, else `metadata.diff` / `input.patchText`) | `BlobKind::Output` | First file path from `metadata.files[0].file` or patch header | `patch: <file-or-title>` |
| `read` / `glob` / `grep` / `list` | `BlobKind::Json` (`state.input`) | `BlobKind::Output` | Path / pattern hint | `<tool>: <hint>` |
| `subagent` / `task` | `BlobKind::Json` (`state.input`) | `BlobKind::Output` | Record `child_session_id = metadata.sessionID ?? metadata.sessionId` for parent correlation | `<tool>: <description or agent>` |
| `webfetch` / `websearch` | `BlobKind::Json` | `BlobKind::Output` | URL / query hint | `<tool>: <hint>` |
| Inline user `shell` (`session_message.type='shell'`) | `BlobKind::Command` (`data.command`) | `BlobKind::Output` (`data.output.output` or string) | `exit_code` (`data.exit`), `duration_ms`, `call_id = "shell:<shellID>"` | `shell: <first-line cmd>` (+ ` (exit N)`) |
| MCP & custom tools | `BlobKind::Json` (`state.input`; raw string wrapped cleanly if `streaming`) | `BlobKind::Output` or `BlobKind::Json` | Use `state.title` / arg hint | `<tool>: <hint>` |

---

## 6. Epistemic Verdict & Lifecycle Honesty

| OpenCode State & Signals | `host_status` | `tool_error` | `exit_code` | `Verdict` |
| --- | --- | --- | --- | --- |
| `"streaming"` / `"pending"` / `"running"` | `HostStatus::Running` | `None` | `None` | `Verdict::Running` |
| `"completed"` + `metadata.timeout == true` | `HostStatus::Timeout` | `Some(true)` | `metadata.exit` | **`Verdict::Failed`** |
| `"completed"` + `metadata.status == "killed"` (user cancel) | `HostStatus::Cancelled` | `Some(true)` | `metadata.exit` | **`Verdict::Cancelled`** |
| `"completed"` + (`metadata.exit != 0` or `metadata.killed == true` or `metadata.signal` set) | `HostStatus::Completed` | `Some(true)` | `metadata.exit` | **`Verdict::Failed`** |
| `"completed"` + `metadata.status == "running"` (backgrounded shell, when V2 `job` table exists) | `HostStatus::Running` | `None` | `None` | `Verdict::Running` (settled via `job` table correlation) |
| `"completed"` (clean exit 0 / no error) | `HostStatus::Completed` | `Some(false)` | `metadata.exit` | `Verdict::Ok` |
| `"error"` + permission denial (`PermissionRejected`, `RejectedError`, `"rejected permission"`, `"user rejected"`, `"external_directory"`; never bare OS `"permission denied"`) | `HostStatus::Denied` | `Some(true)` | optional | **`Verdict::Denied`** |
| `"error"` + abort/cancel (`error.type == "aborted"` or `"aborted"` / `"cancelled"` / `"interrupted"`) | `HostStatus::Cancelled` | `Some(true)` | optional | **`Verdict::Cancelled`** |
| `"error"` + timeout (`"timed out"` / `"timeout"`) | `HostStatus::Timeout` | `Some(true)` | optional | **`Verdict::Failed`** |
| `"error"` (all other errors) | `HostStatus::Failed` | `Some(true)` | optional | **`Verdict::Failed`** |

---

## 7. Project Scoping, Worktrees & Subagents

- Primary `cwd` comes from `session_v2.directory` (v2) / `session.directory` (v1) → `ProjectScope::from_cwd`.
- If `project.worktree` is a valid directory distinct from `session.directory`, call `scope.merge_origin_repo` so watching either the main repository or an OpenCode worktree matches.
- Fallback to absolute paths in tool input (`workdir`, `path`, `filePath`) when `session.directory` is empty.
- Child sessions (`parent_id IS NOT NULL`) get `[subagent] ` summary prefix, `metadata.subagent = true`, `metadata.parent_session_id = parent_id`, and `parent_call_id` linked from the parent `subagent`/`task` call's `metadata.sessionID`/`sessionId`.

---

## 8. MCP Config & Hook Integration

- **Hooks:** None needed—SQLite WAL writes happen synchronously as tool calls start (`streaming`/`running`) and settle (`completed`/`error`).
- **Phase 1 (shipped now):** Read-only inspection of OpenCode's `"mcp"` object in `~/.config/opencode/opencode.json{,c}` (plus `$OPENCODE_CONFIG` / `$OPENCODE_CONFIG_DIR`) inside `tt doctor`, stripping JSONC `//` and `/* */` comments and trailing commas safely in memory without touching user files.
- **Phase 2 (deferred):** `tt mcp-wrap` / `tt uninstall` support for rewriting OpenCode `"mcp"` `"type": "local"` `"command": [...]` arrays cleanly.

---

## 9. Wiring Checklist

- [x] `src/ingest/sessions/sqlite_watch.rs` (shared read-only WAL watcher with `immutable=1` + 0-byte `-shm` guard) + `src/ingest/sessions/opencode.rs` + exports in `src/ingest/sessions/mod.rs`
- [x] `src/main.rs` (`spawn_primary_agent_watchers`, `describe_agent_roots`, `Command::Doctor` display)
- [x] `src/cli.rs` (top-level help, `--no-agents`, `--source` examples)
- [x] `src/setup/mod.rs` (`DoctorReport` OpenCode fields, `run_doctor`, read-only OpenCode MCP JSON/JSONC discovery, `tt setup` hint)
- [x] `src/tui/theme.rs` doc comment
- [x] `tests/e2e.rs` (OpenCode e2e + `ulimit -n 256` 6-source FD ceiling test)
- [x] `README.md`, `docs/guides/agents.md`, `AGENTS.md`, `site/home/index.html`, `site/home/privacy.html`

---

## 10. Adversarial Verification Plan

1. **V2 & V1 in-place lifecycle tests:** `streaming`/`pending` → `running` → `completed` updates one single event row with zero duplicates and upgrades `Json` → `Diff` cleanly.
2. **Epistemic verdict matrix:** nonzero `metadata.exit`, `metadata.timeout`, `metadata.signal`, `PermissionRejected`, `error.type = "aborted"`, and backgrounded shell `metadata.status = "running"`.
3. **Inline user shell (`session_message.type = 'shell'`) test:** captures user `!cmd` with exit code and output.
4. **Secret scrubbing & diff tests:** secrets inside `shell` commands, `edit`/`patch` diffs, and outputs are redacted; `metadata.files[].patch` renders as `BlobKind::Diff`.
5. **Subagent & worktree tests:** `session_v2.parent_id` links to parent `subagent` `call_id`, prefixes `[subagent] `, and resolves `project.worktree` via `merge_origin_repo`.
6. **Index / query-plan verification:** `EXPLAIN QUERY PLAN` asserts `SEARCH session_part USING INDEX session_part_session_message_idx` (v2) and `SEARCH part USING INDEX part_session_idx` (v1) — zero full-table scans on large populated tables.
7. **Restart & overlap idempotency:** daemon stop/restart mid-turn resumes from `session_checkpoints`, completes in-flight calls in place, and creates zero duplicates.
8. **Hostile DB conditions:** missing DB, empty DB, real local `~/.local/share/opencode/opencode.db` schema check, `SQLITE_BUSY` retry, WAL rotation, channel DB (`opencode-local.db`), and JSONC comments in `opencode.jsonc`.
9. **Read-only `tt doctor` & `ulimit -n 256` multi-agent test:** zero file creation by `tt doctor`, and all 6 sources running concurrently under `NOFILE=256`.
10. **Full verification suite:** `cargo fmt --check`, `cargo clippy` (default & `--no-default-features`), `cargo test` (default & `--no-default-features`), and `site` build/test/browser-check.
