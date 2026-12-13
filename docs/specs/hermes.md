# Hermes Adapter Specification (`hermes`)

Instantiated from [AGENT_ADAPTER_SPEC.md](./AGENT_ADAPTER_SPEC.md).
Schema, paths, tool shapes, and verdict envelopes verified directly against:
- Real local `~/.hermes/` (`state.db` schema v1, `state.db-wal`, `config.yaml`)
- Upstream `NousResearch/hermes-agent` (`persistence/sqlite/_schema_ddl.py` v35, `persistence/sqlite/authority/subagents.py`, `persistence/sqlite/conversation/_store/messages.py`, `hermes_constants.py`, `hermes_cli/home_layout.py`, `hermes_cli/profiles.py`, `agent/turn_tool_round.py`, `agent/session_persistence.py`, `agent/session_source.py`, `agent/session_worktrees.py`, `agent/tool_executor.py`, `agent/subagents/sessions.py`, `tools/terminal_tool.py`, `tools/terminal_tool_result.py`, `tools/terminal_tool_background.py`, `tools/builtin/files/{tool,models,operations}.py`, `tools/delegate_task_tool.py`, `tools/mcp/schema.py`, `tools/results.py`, `hermes_cli/mcp_config.py`).

---

## 1. Identity, Surfaces & Scope Boundaries

- **`source_name`:** `"hermes"`
- **`source_kind`:** `SourceKind::Agent`
- **`metadata.surface`:** Exact Hermes session surface from `sessions.source` / `sessions.created_source` (`"cli"`, `"oneshot"`, `"tui"`, `"desktop"`, `"acp"`, `"cron"`, `"subagent"`, `"local"`, `"telegram"`, `"discord"`, `"slack"`, `"whatsapp"`, `"api"`, etc.), falling back to `"hermes"` when absent.
- **`metadata.profile`:** Profile name (`"default"` for `<root>/state.db`, or `<name>` for `<root>/profiles/<name>/state.db`).
- **In-scope:**
  - **Hermes SQLite WAL `state.db`** across **both** modern `SCHEMA_VERSION = 35` (with `cwd`, `git_branch`, `git_repo_root`, `profile_name`, `created_source`, `effect_disposition`, `model_config._worktrees`) **and** older `schema_version = 1+` databases (verified on local `~/.hermes/state.db`), detected dynamically via `PRAGMA table_info(sessions)` and `PRAGMA table_info(messages)`.
  - **Multi-profile roots:** default root (`~/.hermes/state.db`) plus active named profiles (`~/.hermes/profiles/<name>/state.db`), skipping tombstoned/deleted profiles.
  - **All Hermes surfaces** writing to `state.db` (CLI, TUI, Desktop app, ACP, one-shot `hermes chat -q`, gateway messaging bots, cron jobs, and delegated subagents).
  - **Read-only MCP config discovery** in `tt doctor` for `config.yaml`'s `mcp_servers:` mapping (zero extra YAML crates).
- **Explicit honest limits (out of scope):**
  - **Rescue/diverted fallback JSONL transcripts** (`~/.hermes/sessions/<id>.jsonl`, only written when `state.db` is quarantined/corrupt) are excluded from Phase 1.
  - **`tt mcp-wrap` / `tt uninstall` YAML rewriting** for Hermes's `config.yaml` `mcp_servers:` is deferred to **Phase 2** (to avoid adding a comment-preserving YAML editor dependency in Phase 1); MCP tool calls (`mcp__<server>__<tool>`) are already captured passively from `state.db`, and `tt doctor` discovers configured servers read-only.
  - **Remote/sandboxed terminal backends** (`docker`, `ssh`, `modal`, `singularity`) emit non-host paths; when no local host repo matches, those events remain visible under `--all-projects` (`a`).

---

## 2. Zero-Mutation Auto-Discovery & Path Resolution

### Default OS Paths (`hermes_constants.py`)
| OS | Default Root Directory | Profile Databases |
| --- | --- | --- |
| **macOS** | `~/.hermes/` (or `~/.hermes<HERMES_DATA_DIR_SUFFIX>/`) | `state.db`, `profiles/<name>/state.db` |
| **Linux** | `~/.hermes/` (or `~/.hermes<HERMES_DATA_DIR_SUFFIX>/`) | `state.db`, `profiles/<name>/state.db` |
| **Windows** | `%LOCALAPPDATA%\hermes\` (fallback `%USERPROFILE%\AppData\Local\hermes\`, + `HERMES_DATA_DIR_SUFFIX`) | `state.db`, `profiles\<name>\state.db` |

### Environment Overrides (Precedence Order)
1. `HERMES_DB_PATH` — explicit single `state.db` file override (Tell-Tail test & custom-path escape hatch).
2. `HERMES_HOME` — Hermes native active home override (may point directly at a named profile `<root>/profiles/<name>` or a custom root; if `profiles/` exists inside it, discover named profiles there too).
3. Platform default root (`~/.hermes` on Unix, `%LOCALAPPDATA%\hermes` on Windows), respecting `HERMES_DATA_DIR_SUFFIX`.

### Multi-Profile Discovery & Zero-Mutation Rules
- Discover regular, non-symlink `state.db` files at:
  1. `<root>/state.db` (profile `"default"` — preferred when modified within 24h), and
  2. `<root>/profiles/<name>/state.db` for non-symlink subdirectories `<name>` (skipping hidden dirs like `.deleted` and any profile that has a sibling tombstone file under `<root>/profiles/.deleted/<name>`).
- Cap watched databases at **≤ 3** newest active profile DBs (default if recent within 24h + up to 2 newest named profiles) so total FD count stays strictly bounded.
- **Zero-mutation & dormancy:** Never create directories, write files, or spawn `-wal`/`-shm` sidecars. When `~/.hermes` does not exist, hold **`0` OS watcher FDs** via `sqlite_watch::spawn_sqlite_wal_watcher`'s lazy watcher initialization, report `not found` / `waiting`, and auto-activate if Hermes is installed later.

### MCP Config Discovery Paths (Read-Only for `tt doctor`)
- `<active_hermes_home>/config.yaml` for each discovered active profile home (default + active named profiles, regular non-symlink files, capped at `1 MiB` via `platform::open_regular`).

---

## 3. Storage Engine & Incremental Read Contract

### Key Architectural Advantages & Traps Verified Against Source
1. **Append-only `INTEGER PRIMARY KEY AUTOINCREMENT` (`messages.id`):** Unlike OpenCode's in-place `UPDATE` model, Hermes inserts each turn's `role = 'assistant'` (`tool_calls` JSON array) **before** executing tools (`agent/turn_tool_round.py:139-142` persist-before-execute durability invariant) and then appends one `role = 'tool'` result row (`tool_call_id`, `tool_name`, `content`, `effect_disposition`) as each tool completes.
   - **Incremental drain** uses a pure `O(log N)` primary-key range seek:
     ```sql
     SELECT id, session_id, role, content, tool_call_id, tool_calls, tool_name,
            timestamp, <optional effect_disposition>
     FROM messages
     WHERE id > ?1
     ORDER BY id ASC
     LIMIT 256
     ```
   - Verified via `EXPLAIN QUERY PLAN` on real local `~/.hermes/state.db`:
     `SEARCH messages USING INTEGER PRIMARY KEY (rowid>?)` — zero full-table scans, zero temp B-trees, zero same-millisecond tie-breaking bugs!
   - **Spill-rewrite bonus:** When Hermes later rewrites a huge `role = 'tool'` row in place to a spill stub (`agent/session_persistence.py:sync_rewritten_tool_rows`), our `id > last_id` tailer has already captured the full initial output (scrubbed and bounded at 64 KiB by `src/scrub.rs`).
2. **First-run bounded PK window (Trap avoided!):** Running `ORDER BY id DESC LIMIT 128` with a `WHERE role = ...` filter and *no* `id` floor causes SQLite to scan backward across the entire table on chat-heavy DBs (`SCAN messages`). Instead:
   - Probe `max_id = SELECT COALESCE(MAX(id), 0) FROM messages` (`SEARCH messages`, O(log N)).
   - Seed first run with `WHERE id > MAX(0, max_id - 512) ORDER BY id ASC LIMIT 512` (then keep the newest `INITIAL_MAX_CALLS = 64` tool calls chronologically) — guaranteed `SEARCH messages USING INTEGER PRIMARY KEY (rowid>?)` reading ≤ 512 rows even on a 500,000-row database.
3. **Timestamps are `REAL` Unix epoch seconds:** `messages.timestamp` and `sessions.started_at` store Python `time.time()` floats (seconds). Convert with `(ts * 1000.0).round() as i64` (guarding `ts > 1e12` in case a custom writer emits milliseconds).
4. **Schema drift resilience (`v1` through `v35+`):**
   - Sniff `sqlite_master` for `sessions` and `messages` tables; if absent, return `Ok((0, true))`.
   - Inspect `PRAGMA table_info(sessions)` and `PRAGMA table_info(messages)` once per drain to detect optional columns (`sessions`: `cwd`, `git_branch`, `git_repo_root`, `profile_name`, `created_source`, `title`, `model`, `model_config`, `parent_session_id`; `messages`: `effect_disposition`).
5. **Cold-restart mid-turn correlation:**
   - Cache active pending calls in RAM (`pending_calls: HashMap<(session_id, call_id), PendingToolCall>`, bounded to 512) when `role = 'assistant'` `tool_calls` rows arrive, recording `(tool_name, args_json, start_ts_ms, workdir_hint)`.
   - On cold restart when a `role = 'tool'` row arrives with a cache miss, run one bounded indexed lookup:
     ```sql
     SELECT id, tool_calls, timestamp
     FROM messages
     WHERE session_id = ?1
       AND role = 'assistant'
       AND tool_calls IS NOT NULL
       AND id < ?2
     ORDER BY id DESC
     LIMIT 16
     ```
     (hits `idx_messages_session_id` on v35 / `idx_messages_session` on v1) to recover original `tool_name`, `arguments`, and `start_ts_ms` for exact `duration_ms` and diff synthesis.
6. **Multi-pass burst draining & monotone checkpoints:**
   - Incremental drain loops up to `MAX_PASSES_PER_TICK = 4` × `BATCH_MSG_LIMIT = 256` rows (1,024 messages/tick). When `hit_limit == true` after pass 3, return `Ok((ingested, false))` so `StampGate` schedules immediate continuation without losing a single message.
   - Persist `last_id` in `session_checkpoints` under `hermes-db://<canonical_db_path>` (`dev`, `ino`, `offset = last_id`). Validate `(cp.dev, cp.ino) == identity && cp.offset <= max_id`; never rewind `offset` on active DBs.
7. **Shared `sqlite_watch.rs` multi-parent upgrade:**
   - Generalize `spawn_sqlite_wal_watcher`'s watched directories from `Option<PathBuf>` to `Vec<PathBuf>` so **one single lazy `RecommendedWatcher`** watches `<root>`, `<root>/profiles`, active profile subdirectories, and up to 3 `state.db` + `state.db-wal` pairs (`open_sqlite_read_only` guarantees `?mode=ro&immutable=1` when no `-shm` exists, symlink rejection on `.db`/`-wal`/`-shm`, 0-byte `-shm` SIGBUS guard, `StampGate` 80ms zero-recheck, `SQLITE_BUSY` exponential backoff, and `0` idle SQLite FDs).

---

## 4. FD & Resource Budget

| Resource | Dormant (absent) | Active macOS (`kqueue`) | Active Linux (`inotify`) |
| --- | --- | --- | --- |
| Shared `RecommendedWatcher` (`notify` internal kqueues / inotify FD) | **`0`** | `3` | `1` |
| Watched root + `profiles/` directories (`~/.hermes`, `~/.hermes/profiles`) | **`0`** | `2` | `2` |
| Watched named profile subdirectories (up to 3 when default DB absent) | **`0`** | `3` | `3` |
| Watched `state.db` files (up to 3: default + up to 2 named, or 3 named) | **`0`** | `3` | `3` |
| Watched `state.db-wal` files (up to 3) | **`0`** | `3` | `3` |
| Idle SQLite connections | **`0`** | **`0`** | **`0`** |
| **Total worst-case footprint** | **`0` FDs** | **≤ `14` FDs** | **≤ `12` FDs** |

Total multi-agent footprint across all 7 passive sources (Codex, Claude, Antigravity, Cursor, OpenCode, Hermes, project `.log` files) stays well below stock macOS `ulimit -n 256` (target `< 180` FDs).

---

## 5. Canonical Event & Evidence Extraction ("Scrub, Don't Amputate")

### Message-to-Event Mapping (`messages` + `sessions`)
| `NewEvent` Field | Assistant `tool_calls` Row (`Running`) | Tool Result Row (`Terminal`) |
| --- | --- | --- |
| `ts_ms` | `(assistant.timestamp * 1000.0) as i64` | Original `start_ts_ms` (from pending cache / indexed backfill), else `(tool.timestamp * 1000.0) as i64` |
| `session_id` | `messages.session_id` | `messages.session_id` |
| `call_id` | `tc.id` (fallback `hermes:<msg_id>:<idx>`) | `messages.tool_call_id` (fallback `hermes-res:<msg_id>`) |
| `parent_call_id` | Parent `delegate_task` `call_id` for genuine subagent children | Preserved via `Store` upsert / indexed lookup |
| `tool_name` | `tc.function.name` | `messages.tool_name` (or recovered from assistant `tool_calls`) |
| `duration_ms` | `None` | `((tool.timestamp - assistant.timestamp) * 1000.0).max(0)` when both valid |
| `metadata` | `transport: "hermes-sqlite"`, `surface`, `profile`, `cwd`, `model`, `branch`, `session_title`, `subagent`, `parent_session_id`, `worktree`, `mcp_server`, `mcp_tool` | Merged / preserved cleanly by `Store::ingest` |

### Tool-by-Tool Payload Mapping
| Hermes Tool | `input` (`RawBlob`) | `output` (`RawBlob`) | Extra Extraction | `summary` |
| --- | --- | --- | --- | --- |
| `terminal` | `BlobKind::Command` (`args.command`) | `BlobKind::Output` (`result.output` + `result.error` + `result.traceback`) | `exit_code` (`result.exit_code`), `changed_cwd` (`result.cwd`), `bg_process_session_id` (`result.session_id` when backgrounded) | `terminal: <first-line cmd>` (+ ` (exit N)` / ` (denied)` / ` (timeout)` / ` (cancelled)`) |
| `patch` | `BlobKind::Diff` (native `result.diff` from `PatchResult` on completion; else V4A `args.patch`; else synthesized diff from `args.old_string`/`args.new_string`) | `BlobKind::Output` (`result.error` / `result.lsp_diagnostics` / `result.note` / JSON summary) | Target path (`args.path` or `result.files_modified[0]` / `files_created[0]` / `files_deleted[0]`) | `patch: <short_path>` |
| `write_file` | `BlobKind::Diff` (synthesized added-file unified diff from `args.path` + `args.content`) | `BlobKind::Output` (`result.error` / `result.lsp_diagnostics` / `bytes_written`) | Target path (`args.path`) | `write_file: <short_path>` |
| `read_file` | `BlobKind::Json` (`args`) | `BlobKind::Output` (`result.content` / `result.error`) | `args.path` hint | `read_file: <short_path>` |
| `search_files` | `BlobKind::Json` (`args`) | `BlobKind::Output` | `args.pattern` (+ `args.path` hint) | `search_files: <pattern>` |
| `execute_code` | `BlobKind::Command` (`args.code`) | `BlobKind::Output` | First non-empty line of script | `execute_code: <first-line>` |
| `delegate_task` | `BlobKind::Json` (`args`) | `BlobKind::Output` / `BlobKind::Json` | Hint from `args.tasks[0].goal` or `args.goal` or `args.action`; record `subagent_id`/`session_id` → `call_id` for child correlation | `delegate_task: <goal-or-action>` |
| `process` | `BlobKind::Json` (`args`) | `BlobKind::Output` | `args.action` + `args.session_id` | `process: <action> <id>` |
| `web_search` / `web_extract` / `browser_*` | `BlobKind::Json` (`args`) | `BlobKind::Output` | `args.query` / `args.url` | `<tool>: <hint>` |
| `mcp__<server>__<tool>` | `BlobKind::Json` (`args`) | `BlobKind::Output` or `BlobKind::Json` | Extract `metadata.mcp_server = <server>`, `metadata.mcp_tool = <tool>` | `mcp__<server>__<tool>: <hint>` |
| `memory` / `skill_manage` / `cronjob` / `todo_list` / other | `BlobKind::Json` (`args`) | `BlobKind::Output` | First informative arg (`action`, `name`, `path`, `query`, `url`, `goal`) | `<tool>: <hint>` |

*(All `input`/`output` blobs pass unmodified through `src/scrub.rs`'s 6-stage redactor and 64 KiB cap — zero pre-amputation in the adapter.)*

---

## 6. Epistemic Verdict & Lifecycle Honesty

| Hermes Signal (`role = 'tool'` row + JSON result) | `host_status` | `tool_error` | `exit_code` | `Verdict` |
| --- | --- | --- | --- | --- |
| `role = 'assistant'` `tool_calls` entry (before result arrives) | `HostStatus::Running` | `None` | `None` | `Verdict::Running` |
| `result.guardrail_refusal == true` OR `result.status == "blocked"` OR `result.status == "pending_approval"` OR (`effect_disposition == "none"` with approval/guardrail denial text: `"Command denied:"`, `"Tool blocked by guardrail policy"`) | `HostStatus::Denied` | `Some(true)` | `result.exit_code` | **`Verdict::Denied`** |
| `result.status == "interrupted"` OR (`tool_name == "terminal"` && `exit_code == 130` && `output.contains("[Command interrupted]")`) | `HostStatus::Cancelled` | `Some(true)` | `exit_code` | **`Verdict::Cancelled`** |
| `result.status == "timeout"` OR `content.starts_with("Error executing tool ") && content.contains("timed out after ")` | `HostStatus::Timeout` | `Some(true)` | `exit_code` | **`Verdict::Failed`** |
| `result.exit_code != 0` (when `exit_code` is a non-null integer, incl. negative signal `-9` or shell `128+sig`) | `HostStatus::Completed` | `Some(true)` | `Some(code)` | **`Verdict::Failed`** |
| `result.success == false` (e.g., `PatchResult`) OR non-empty `result.error` string OR `result.status` in `{"error", "failed", "failure", "degraded", "rejected", "stalled"}` OR raw string starting with `"Error executing tool "` | `HostStatus::Failed` | `Some(true)` | `exit_code` | **`Verdict::Failed`** |
| `terminal` background start (`result.status == "yielded_to_background"` OR `result.output == "Background process started"` with `exit_code == 0`/`null`) | `HostStatus::Completed` | `Some(false)` | `result.exit_code` | `Verdict::Ok` *(never stranded on `Running`; follow-ups arrive as `process` calls)* |
| Clean completion (`exit_code == 0` or absent, `error == null`/absent, `success != false`, non-error `status`) | `HostStatus::Completed` | `Some(false)` | `result.exit_code` | `Verdict::Ok` |

**False-denial guard:** Never classify bare OS `EACCES: permission denied` or SSH `Permission denied (publickey)` inside `result.output`/`result.error` as `HostStatus::Denied` — those remain `HostStatus::Failed` (`Verdict::Failed`).

---

## 7. Project Scoping, Worktrees & Subagents

- **Primary scoping (v35+):** Use `sessions.cwd` → `ProjectScope::from_cwd`.
- **Worktree resolution:**
  - If `sessions.git_repo_root` is a valid directory distinct from `sessions.cwd`, call `scope.merge_origin_repo` so watching either the main repository or a linked worktree matches.
  - Also inspect per-call `args.workdir`, `result.cwd`, and `sessions.model_config._worktrees` entries (checking own `model_config` first, then walking `parent_session_id` ≤ 8 hops to the root session where upstream `agent/session_worktrees.py` stores `_worktrees` for every subagent lane).
- **Fallback scoping (v1 DBs or sessions started in `$HOME`):** Infer from `args.workdir`, `result.cwd`, or absolute file paths (`args.path`, `result.files_modified[0]`), ignoring `~/.hermes/`, OS roots, and non-git `/tmp` roots; otherwise leave `project_id: None` (visible via `--all-projects` / `a`).
- **Subagent vs. compression/branch lineage (Critical Hermes distinction!):**
  - Hermes sets `sessions.parent_session_id` for **four** distinct relationships: delegated subagents, compression continuations (`parent.end_reason == 'compression'`), `/branch` forks (`model_config._branched_from`), and resets (`model_config._reset_from`).
  - Mark a session as a subagent **ONLY** when `sessions.source == "subagent"` OR `model_config._delegate_from` is present OR `model_config._subagent_id` is present (never mislabel compressed or branched user chats!).
  - Genuine subagent rows receive the `[subagent] ` summary prefix, `metadata.subagent = true`, `metadata.parent_session_id`, `metadata.subagent_id` (when present), and `parent_call_id` correlated from the parent session's `delegate_task` call.

---

## 8. MCP Config & Hook Integration

- **Hooks:** None needed — `agent/turn_tool_round.py` flushes `role = 'assistant'` `tool_calls` to `state.db` *before* tool execution and appends `role = 'tool'` immediately on completion.
- **Phase 1 (shipped now):**
  - Read-only discovery of `mcp_servers:` entries in each active profile's `config.yaml` inside `tt doctor` (bounded 1 MiB, symlink-rejected, zero-dependency indentation-aware YAML section parser counting configured server keys and detecting any command/args already routed through `tt mcp-proxy`).
  - Passive capture of all `mcp__<server>__<tool>` calls directly from `state.db` with `metadata.mcp_server` / `metadata.mcp_tool`.
- **Phase 2 (deferred):** `tt mcp-wrap` / `tt uninstall` comment-preserving YAML rewriting for Hermes's `config.yaml` `mcp_servers:`.

---

## 9. End-to-End Wiring Checklist

- [x] Upgrade `src/ingest/sessions/sqlite_watch.rs` to support `parent_dirs: Vec<PathBuf>` (keeping `cursor_vscdb.rs` and `opencode.rs` clean and warning-free)
- [x] `src/ingest/sessions/hermes.rs` + export in `src/ingest/sessions/mod.rs`
- [x] `src/main.rs` (`spawn_primary_agent_watchers`, `describe_agent_roots`, `Command::Doctor` display, `Command::Setup` hint)
- [x] `src/cli.rs` (top-level `about`, `--no-agents`, `--source` examples)
- [x] `src/setup/mod.rs` (`DoctorReport` Hermes fields, `run_doctor`, read-only `config.yaml` `mcp_servers:` discovery)
- [x] `src/tui/theme.rs` (doc comment update)
- [x] `tests/e2e.rs` (Hermes live WAL + `Running` → terminal + `ulimit -n 256` 7-source FD ceiling test)
- [x] `README.md`, `AGENTS.md`, `docs/guides/{agents,cli,index,migrating-from-0.7}.md`, `site/home/{index.html,privacy.html,home.js}`, `site/scripts/build.mjs`

---

## 10. Adversarial Verification Plan

1. **V35 & V1 schema fidelity:** Test both full v35 (`cwd`, `git_repo_root`, `profile_name`, `effect_disposition`, `model_config._worktrees`) and minimal v1 (`~/.hermes/state.db` shape without `cwd`/`effect_disposition`).
2. **Live `Running` → terminal lifecycle & cold-restart backfill:** Assistant `tool_calls` lands as `Running`, then `role = 'tool'` upserts the exact same row with `duration_ms`, `Diff` upgrade (`Json` → `Diff` for `patch`), and zero duplicates — including when `tt` restarts *between* the assistant row and the tool result row.
3. **Epistemic verdict matrix:** Nonzero `exit_code` (incl. negative `-9` and `137`), `status = "blocked"` / `"pending_approval"` (`Denied`), `exit_code = 130` with `[Command interrupted]` (`Cancelled`) vs plain `exit 130` (`Failed`), `status = "timeout"` / `"timed out after"` (`Failed`), `PatchResult.success = false` (`Failed`), `terminal` `yielded_to_background` (`Ok`, never stranded on `Running`), and OS `EACCES: permission denied` (`Failed`, never false `Denied`).
4. **Lineage & scoping matrix:** Genuine delegated subagent (`_delegate_from`) gets `[subagent] ` + `parent_call_id`; compression continuation and `/branch` child do **NOT** get `[subagent] `; linked worktrees (`git_repo_root` + `_worktrees`) match both main repo and worktree; non-Git subdir and v1 fallback path inference work cleanly.
5. **Multi-profile & hostile storage:** Default + multiple named profiles (`profiles/<name>/state.db`, skipping `.deleted` tombstones & symlinks), bounded ≤ 3 DBs, 1,500-row burst multi-pass drain (0 drops), `SQLITE_BUSY` retry, WAL truncate rotation, orphaned `-wal` zero-mutation, `0500` read-only dir, and `0` dormant `KQUEUE` FDs.
6. **Index / query-plan verification:** `EXPLAIN QUERY PLAN` asserts `SEARCH messages USING INTEGER PRIMARY KEY (rowid>?)` for both bounded first-run seeding and incremental drains, plus `idx_messages_session*` for cold-restart backfill — zero full-table scans.
7. **Read-only `config.yaml` MCP discovery:** Parses `mcp_servers:` entries with comments, nested `env`/`headers`, and wrapped `mcp-proxy` detection; rejects symlinks and >1 MiB files without touching `config.yaml`.
8. **Real-machine validation & OS FD ceiling:** Verify `tt doctor` zero-mutation against real local `~/.hermes/state.db` + `config.yaml`, and extend the `ulimit -n 256` multi-agent e2e test to all **7** passive sources simultaneously.
9. **Full verification suite:**
   ```sh
   cargo fmt --check
   cargo clippy --all-targets --locked -- -D warnings
   cargo clippy --all-targets --no-default-features --locked -- -D warnings
   cargo test --locked
   cargo test --no-default-features --locked
   cd site && npm run build && npm test && npm run check:browser
   ```
