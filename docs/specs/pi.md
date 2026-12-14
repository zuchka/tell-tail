# Pi Adapter Specification (`pi`)

Instantiated from [AGENT_ADAPTER_SPEC.md](./AGENT_ADAPTER_SPEC.md).
Schema, paths, tool shapes, MCP config, and verdict envelopes verified directly against:
- Real local `~/.pi/agent/` (`settings.json` and 2 live v3 JSONL sessions under `~/.pi/agent/sessions/`)
- Installed `@earendil-works/pi-coding-agent` v1.5.2 (`dist/config.js`, `dist/main.js`, `dist/core/session-manager.js`, `dist/core/session-manager.d.ts`, `dist/core/session-cwd.js`, `dist/core/agent-session.js`, `dist/core/messages.js`, `dist/core/messages.d.ts`, `dist/core/nested-tool-calls.js`, `dist/core/mcp-servers.js`, `dist/core/settings-manager.js`, `dist/core/tools/{index,bash,powershell,edit,edit-diff,write,read,grep,find,ls}.js`, `dist/extensions/mcp/{config,index,tools,resources,runtime}.js`, `dist/extensions/codemode/{tool,execute}.js`, `dist/extensions/tool-search/tool.js`, and `node_modules/@earendil-works/pi-agent-core/dist/agent-loop.js`)
- Upstream `@mariozechner/pi-coding-agent` (`badlogic/pi-mono`), which shares the exact same `~/.pi/agent/sessions/` layout, `PI_CODING_AGENT_DIR` / `PI_CODING_AGENT_SESSION_DIR` environment variables, and v3 tree JSONL format.

---

## 1. Identity, Surfaces & Scope Boundaries

- **`source_name`:** `"pi"`
- **`source_kind`:** `SourceKind::Agent`
- **`metadata.surface`:** `"pi"` (Pi writes the same tree-structured JSONL format across interactive TUI, print/one-shot `-p`, RPC, and SDK modes; no separate surface field is written into the session header).
- **In-scope:**
  - **Pi tree-structured JSONL sessions** (v3 current baseline, plus v1/v2/v4+ headers accepted seamlessly as long as `type == "session"` or valid `type == "message"` records are present).
  - **Both default workspace-bucketed sessions** (`<agentDir>/sessions/--<encoded-cwd>--/<timestamp>_<uuid>.jsonl`) **and custom flat/configured session dirs** (`PI_CODING_AGENT_SESSION_DIR` or `<agentDir>/settings.json`'s `"sessionDir"`).
  - **All 8 built-in coding tools** (`bash`, `powershell`, `edit`, `write`, `read`, `grep`, `find`, `ls`), **built-in extension tools** (`codemode`, `tool_search`, `list_mcp_resources`, `list_mcp_resource_templates`, `read_mcp_resource`), **MCP server tools** (`mcp__<server>__<tool>`), **arbitrary user extension tools**, **`codemode` nested tool calls** (`message.nestedCalls.calls[]`), and **interactive user shell commands** (`!` / `!!` persisted as `role == "bashExecution"`).
  - **Native Phase 1 MCP config discovery & `tt mcp-wrap` / `tt uninstall`:** Pi's `<agentDir>/mcp.json` (and `<project>/.pi/mcp.json`) uses standard `{"mcpServers": {...}}` JSON—directly compatible with Tell-Tail's existing key-scoped JSON wrapper with zero new crates.
- **Explicit honest limits (out of scope):**
  - **Ephemeral `--no-session` / in-memory SDK runs** (`SessionManager.inMemory`) never write to disk and cannot be observed passively.
  - **Ad-hoc `--session <custom-path>` or `--session-dir <custom-dir>` CLI flags** pointing outside `~/.pi/agent/sessions/`, `PI_CODING_AGENT_SESSION_DIR`, and `<agentDir>/settings.json`'s `"sessionDir"` are only discovered if `PI_CODING_AGENT_SESSION_DIR` (or `settings.json`) points to them.
  - **Live streaming partial tool output (`onUpdate` / `tool_execution_update`)** is in-memory only; Pi persists tool calls at `assistant` `message_end` (`Running`) and final outputs at `toolResult` `message_end` (`Terminal`).
  - **Project-local `<project>/.pi/mcp.json`** is not auto-scanned globally across arbitrary disks by `tt doctor` (though users can pass `--config .pi/mcp.json` directly to `tt mcp-wrap`); `tt doctor` and `tt uninstall` auto-discover global `<agentDir>/mcp.json`.
  - **HTTP/Streamable-HTTP MCP servers (`"url": ...`) and project override-only entries** (entries lacking `"command"`) in `mcp.json` are skipped cleanly by `tt mcp-wrap` (stdio-only), though their calls are still captured passively from Pi session JSONL.
  - **Non-tool conversation text, thinking blocks, `usage`, `label`, `compaction`, `branch_summary`, and `custom` (`codemode-store`) entries** are intentionally not emitted as tool events (metadata like `model_change`, `thinking_level_change`, and `session_info` updates per-session context only).

---

## 2. Zero-Mutation Auto-Discovery & Path Resolution

### Default OS Paths (`dist/config.js`)
Pi uses `join(homedir(), ".pi", "agent")` uniformly across all operating systems:

| OS | Default Agent Directory (`<agentDir>`) | Default Sessions Root | Global MCP Config |
| --- | --- | --- | --- |
| **macOS** | `~/.pi/agent/` | `~/.pi/agent/sessions/` (`--<encoded-cwd>--/*.jsonl`) | `~/.pi/agent/mcp.json` |
| **Linux** | `~/.pi/agent/` | `~/.pi/agent/sessions/` (`--<encoded-cwd>--/*.jsonl`) | `~/.pi/agent/mcp.json` |
| **Windows** | `%USERPROFILE%\.pi\agent\` | `%USERPROFILE%\.pi\agent\sessions\` | `%USERPROFILE%\.pi\agent\mcp.json` |

### Environment Overrides & Precedence (`dist/config.js`, `dist/main.js`)
1. **`PI_CODING_AGENT_SESSION_DIR`** (Pi native session-dir override, tilde-expanded `~` / `~/...`):
   - When set and non-empty, Tell-Tail watches **only** `[expanded_session_dir]` (cleanly isolating both explicit user overrides and automated e2e tests from real `~/.pi/agent/sessions/`).
2. **`PI_CODING_AGENT_DIR`** (Pi native agent-dir override, tilde-expanded):
   - Resolves `<agentDir>` (default `~/.pi/agent/`).
   - Sessions roots = `[<agentDir>/sessions]` **plus** (if `<agentDir>/settings.json` is a regular non-symlink file `<= 256 KiB` with a non-empty string `"sessionDir"`, tilde-expanded and deduplicated) that configured custom `sessionDir`.
   - Global MCP config path = `<agentDir>/mcp.json` (used by `tt doctor` and `tt uninstall`).
3. **Zero-mutation & dormancy:**
   - Never create `~/.pi`, `~/.pi/agent`, `sessions/`, or touch `settings.json` / `mcp.json`.
   - Reject symlinks when reading `settings.json`, `mcp.json`, or session `.jsonl` files (`platform::open_regular` + `symlink_metadata`).
   - When Pi is not installed (none of the resolved session roots exist), hold **`0` OS watcher FDs**, report `waiting` / `not found`, and auto-activate if Pi starts writing sessions later.

---

## 3. Storage Engine & Incremental Read Contract

### Key Architectural Facts Verified Against Source
1. **Append-only tree JSONL with persist-before-execute (`session-manager.js:795-832`, `agent-session.js:814-827`):**
   - Each session file is created lazily on the first `user`/`assistant` message via `openSync(file, "wx")`, then appended strictly line-by-line via `appendFileSync(file, JSON.stringify(entry) + "\n")`.
   - At `message_end` for `role: "assistant"`, Pi appends the `assistant` message containing all `content[].type == "toolCall"` blocks **before** any tool executes.
   - As each tool finishes, `message_end` for `role: "toolResult"` appends the corresponding `toolResult` entry (`toolCallId`, `toolName`, `content`, `details`, `isError`, `durationMs`, optional `nestedCalls`).
   - Result: **zero-hook live `Running` → terminal upserts** using Pattern A (`SessionParser` in `src/ingest/sessions/mod.rs`) with incremental byte-offset checkpoints `(dev, ino, offset, session_id, cwd)` in `session_checkpoints`.
2. **In-file `/tree` branching (`session-manager.js:1168-1211`):**
   - Switching branches moves the in-memory `leafId` pointer and appends new entries with `parentId` pointing to an earlier node—it **never** rewrites or truncates prior lines. Byte-offset tailing works naturally with zero duplicate replays.
3. **Cross-file `/fork` & `--fork` replay trap (`session-manager.js:1250-1301`, `1386-1433`) — Critical!**
   - When Pi creates a forked or extracted-branch session file, it writes a brand-new `header.id`, sets `header.parentSession = "<source-jsonl-path>"`, sets `header.timestamp` to the fork creation time, and **copies all ancestor entries verbatim with their original older `entry.timestamp`s** into the new file.
   - Without guarding for this, opening a fork of a 200-call session would flood Tell-Tail with 200 historical duplicate events under the new `session_id`.
   - **Contract:** Whenever `header.parentSession` is present and `header.timestamp` parses to `header_ts_ms`:
     - Ancestor entries with `entry_ts_ms < header_ts_ms` are **primed only** (updating `model`/`provider`/`session_name` state, never emitted as new events).
     - Entries with `entry_ts_ms >= header_ts_ms` (actually executed in the fork) are emitted normally, carrying `metadata.parent_session = header.parentSession`.
4. **Cold-restart mid-turn recovery (`needs_tail_prime() -> true`):**
   - Implement `prime_line` (reads `type: "session"`, `model_change`, `thinking_level_change`, `session_info` from the file head) AND `prime_tail_line` (replays up to `PRIME_TAIL_BYTES = 2 MiB` before the resumed offset to reconstruct uncompleted `pending_calls`, latest `model`/`provider`, and latest `session_name` without re-emitting historical events).
   - Also validate `type: "session"` header or valid Pi message role before emitting anything, silently ignoring unrelated `.jsonl` files or malformed lines.
5. **Legacy v1/v2 → v3 in-place migration note (`session-manager.js:723-725`):**
   - Pi's `_rewriteFile()` only runs once if a pre-v3 session is reopened; if the file shrinks, `mod.rs`'s `file_len < state.offset` resets cleanly to `0`. Active v3 sessions are strictly append-only.
6. **File & directory filtering:**
   - `is_session_file`: `.jsonl` extension (regular non-symlink files).
   - `should_descend`: `depth <= 2` (covers `<agentDir>/sessions/--<encoded-cwd>--/*.jsonl` at depth 1 and organized custom subdirs up to depth 2) while skipping hidden directories (names starting with `.`).

---

## 4. FD & Resource Budget (Multiplexed JSONL Watcher Upgrade)

Adding Pi brings Tell-Tail to **5 JSONL session parsers** (Codex, Claude, Antigravity, Cursor transcripts, Pi) plus **3 SQLite WAL watchers** (Cursor `state.vscdb`, OpenCode, Hermes) = **8 passive agent sources**. Per [AGENT_ADAPTER_SPEC.md §4](./AGENT_ADAPTER_SPEC.md):

> *"Once Tell-Tail passes ~5–6 file-based passive adapters, multiplex JSONL session watchers onto one shared `kqueue`/`inotify` watcher with a unified active-file budget instead of multiplying per-agent `kqueue` ceilings."*

### Design Upgrade in `src/ingest/sessions/mod.rs`
- Introduce `spawn_multiplexed_session_watcher` sharing **one single lazy `RecommendedWatcher`** across all 5 JSONL parsers (Codex, Claude, Antigravity, Cursor, Pi) in `src/main.rs` (`spawn_primary_agent_watchers`):
  - **Lazy allocation:** Instantiate `RecommendedWatcher` **only** once at least one configured root across the multiplexed sources exists (`0` FDs when dormant—also eliminating the 12 idle `KQUEUE` FDs previously held by dormant Codex/Claude/Antigravity/Cursor watchers!).
  - **Fair per-source ceilings + global cap:**
    - Each source enforces its own per-source `(max_watched_files, max_watched_dirs)` cap (Pi: `8` files / `6` dirs; Cursor: `8` / `8`; Codex, Claude, Antigravity: `12` / `10`) so a burst of 300 files in one agent can never starve another.
    - A global multiplexed cap (`MAX_MULTIPLEXED_FILES = 44`, `MAX_MULTIPLEXED_DIRS = 36`) enforces a hard upper bound across all 5 JSONL sources combined via fair round-robin selection across active sources (guaranteeing every active source keeps its newest sessions even if all 5 are simultaneously maxed out).
  - **Single canonical entry point:** `spawn_multiplexed_session_watcher` replaces the legacy per-agent wrappers (`spawn_session_watcher` / `spawn_multi_root_session_watcher`) so zero unused watcher wrappers remain.

### Exact FD Accounting

| Resource | Dormant (Pi absent) | Pi Standalone Active (macOS / Linux) | All 5 JSONL Multiplexed Combined (macOS / Linux) |
| --- | --- | --- | --- |
| Shared lazy `RecommendedWatcher` (`kqueue` / `inotify`) | **`0`** | shared (`0` incremental; `3` / `1` if only active source) | **`3`** / **`1`** *(down from `15` / `5`!)* |
| Watched session directories (`sessions/` + active `--cwd--` dirs) | **`0`** | ≤ `6` | ≤ `36` |
| Watched active `.jsonl` files (modified within 24h) | **`0`** | ≤ `8` | ≤ `44` |
| Idle open `.jsonl` file handles | **`0`** | **`0`** (open → seek → drain → close) | **`0`** |
| **Subtotal (5 JSONL agents)** | **`0` FDs** | **≤ `14` incremental FDs** | **≤ `83` FDs (macOS) / ≤ `81` FDs (Linux)** |

**Total multi-agent worst-case footprint across ALL 8 passive sources** (5 multiplexed JSONL ≤ 83 + Cursor `state.vscdb` ≤ 6 + OpenCode ≤ 10 + Hermes ≤ 14 + project `.log` watcher + Tell-Tail SQLite/UDS/stdio ~25) = **≤ `138` FDs** on macOS—well below stock `ulimit -n 256` (actually **more headroom** than before adding Pi!).

---

## 5. Canonical Event & Evidence Extraction ("Scrub, Don't Amputate")

### Entry-to-Event Mapping (`type == "message"`)

| `NewEvent` Field | `assistant` `toolCall` (`Running`) | `toolResult` (`Terminal`) | `bashExecution` (`!` / `!!`) |
| --- | --- | --- | --- |
| `ts_ms` | `message.timestamp` (epoch ms) else RFC3339 `entry.timestamp` | Original `start_ts_ms` (from `pending_calls`) else `message.timestamp` | `message.timestamp` else RFC3339 `entry.timestamp` |
| `session_id` | `header.id` (fallback file stem) | Same | Same |
| `call_id` | `toolCall.id` (fallback `pi:<entry.id>:<idx>`) | `message.toolCallId` (fallback `pi-res:<entry.id>`) | `pi-bash:<entry.id>` |
| `parent_call_id` | `None` | `None` (child events from `nestedCalls.calls[]` use `Some(outer_call_id)`) | `None` |
| `tool_name` | `toolCall.name` | `message.toolName` (or recovered from `pending_calls`) | `"bash"` |
| `duration_ms` | `None` | Authoritative `message.durationMs` (from `agent-loop.js:673`), else `result_ts_ms - start_ts_ms` | `None` |
| `metadata` | `transport: "pi-jsonl"`, `surface: "pi"`, `cwd`, `model`, `provider`, `thinking_level`, `session_name`, `parent_session`, `mcp_server`, `mcp_tool` | Merged/preserved via `Store`; updates `mcp_server`/`mcp_tool` from `details.{server,tool}` and `full_output_path` from `details.fullOutputPath` | Same + `user_bash: true`, `exclude_from_context`, `truncated`, `full_output_path` |

### Tool-by-Tool Payload Mapping

| Pi Tool | `input` (`RawBlob`) | `output` (`RawBlob`) | Extra Extraction | `summary` |
| --- | --- | --- | --- | --- |
| `bash` / `powershell` | `BlobKind::Command` (`args.command`) | `BlobKind::Output` (joined `content[].text`, stripped of trailing status sentinel only if needed or preserved verbatim) | `exit_code` (`0` on `!isError`, parsed `N` from trailing `Command exited with code N` or timeout shell-exit clause), `details.fullOutputPath` | `<tool>: <first-line cmd>` (+ ` (exit N)` / ` (timeout)` / ` (cancelled)` / ` (denied)`) |
| `bashExecution` (`!` / `!!`) | `BlobKind::Command` (`message.command`) | `BlobKind::Output` (`message.output`) | `exit_code` (`message.exitCode`), `cancelled` (`message.cancelled`), `excludeFromContext` | `bash (!): <first-line cmd>` or `bash (!!): <first-line cmd>` (+ ` (exit N)` / ` (cancelled)`) |
| `edit` | **Running:** `BlobKind::Diff` synthesized from `args.path` + `args.edits[]` (`{oldText, newText}`, also accepting JSON-string `edits` or single-object/legacy `{oldText, newText}` per `edit.js:48-70`). **Terminal:** upgrades to native `details.patch` (real unified patch from `edit-diff.js:474`, falling back to `details.diff` if `patch` absent, preserving proposed diff on failure!) | `BlobKind::Output` (`content[].text`) | `details.firstChangedLine`, target `args.path` | `edit: <short_path>` |
| `write` | `BlobKind::Diff` (synthesized added-file unified diff from `args.path` + `args.content`) | `BlobKind::Output` (`content[].text`) | Target `args.path` | `write: <short_path>` |
| `read` | `BlobKind::Json` (`args`) | `BlobKind::Output` (`content[].text`, noting image blocks like `[image: image/png]` without dumping base64) | `args.path` (+ `offset`/`limit` hint) | `read: <short_path>` |
| `grep` | `BlobKind::Json` (`args`) | `BlobKind::Output` | `args.pattern` (+ `args.path` hint) | `grep: <pattern>` |
| `find` | `BlobKind::Json` (`args`) | `BlobKind::Output` | `args.pattern` (+ `args.path` hint) | `find: <pattern>` |
| `ls` | `BlobKind::Json` (`args`) | `BlobKind::Output` | `args.path` (default `.`) | `ls: <short_path>` |
| `codemode` | `BlobKind::Command` (`args.code` — raw JS source!) | `BlobKind::Output` (`content[].text`) | **Nested call unpacking:** for each item in `message.nestedCalls.calls[]`, emit a child `NewEvent` with `parent_call_id = Some(outer_call_id)`, `call_id = Some(nested.id)`, `tool_name = Some(nested.name)`, formatted `input` via the same Pi tool formatter (when `arguments` present; else note `argumentsBytes`), `duration_ms = nested.durationMs`, `output = nested.error`, cross-checking `details.calls[]` by `id` for `"cancelled"` status, `metadata.nested = true` | `codemode: <first non-comment line>` (children: `[nested] <tool>: <hint>`) |
| `tool_search` | `BlobKind::Json` (`args`) | `BlobKind::Output` | `args.query`, `details.loaded` | `tool_search: <query>` |
| `mcp__<ns>__<tool>` | `BlobKind::Json` (`args`) | `BlobKind::Output` or `BlobKind::Json` | `metadata.mcp_server` (prefer `details.server`, else `<ns>`), `metadata.mcp_tool` (prefer `details.tool`, else `<tool>`) | `mcp__<ns>__<tool>: <hint>` |
| `list_mcp_resources` / `list_mcp_resource_templates` / `read_mcp_resource` | `BlobKind::Json` (`args`) | `BlobKind::Output` or `BlobKind::Json` | `metadata.mcp_server = args.server`, `args.uri` hint | `<tool>: <server/uri>` |
| Custom extension tools | `BlobKind::Json` (`args`) | `BlobKind::Output` (joining text blocks + noting image blocks) | First informative arg (`path`, `command`, `query`, `url`, `name`, `action`) | `<tool>: <hint>` |

*(All `input`/`output` blobs pass unmodified through `src/scrub.rs`'s 6-stage redactor and 64 KiB cap—zero pre-amputation in the adapter. Image `data` base64 payloads inside `content[].type == "image"` are summarized as `[image: <mimeType>]` rather than dumping megabytes of base64 noise into FTS.)*

---

## 6. Epistemic Verdict & Lifecycle Honesty

Verified directly against `pi-agent-core/dist/agent-loop.js:487-676`, `dist/core/tools/bash.js:291-333`, `dist/core/messages.js:21-39`, and `dist/extensions/codemode/execute.js:487-578`:

| Pi Signal | `host_status` | `tool_error` | `exit_code` | `Verdict` |
| --- | --- | --- | --- | --- |
| `assistant` `toolCall` (before `toolResult`) | `HostStatus::Running` | `None` | `None` | `Verdict::Running` |
| `toolResult` with `isError == true` AND `durationMs` **absent** (`None`, proving `prepareToolCall` returned immediately before execution) AND text matches explicit block/denial (`"Tool execution was blocked"`, `"Extension failed, blocking execution:"`, or user/policy rejection text—never `"Tool ... not found"` or schema validation errors) | `HostStatus::Denied` | `Some(true)` | `None` | **`Verdict::Denied`** |
| `toolResult` with `isError == true` AND (exact text `"Operation aborted"`, OR `bash`/`powershell` trailing line `"Command aborted"`, OR `codemode` containing `"Script error:\nScript aborted:"`); OR `bashExecution` with `cancelled == true` | `HostStatus::Cancelled` | `Some(true)` | `exit_code` | **`Verdict::Cancelled`** |
| `toolResult` with `isError == true` AND (`bash`/`powershell` trailing status starting with `"Command timed out after "` — also extracting `shell exited with code N` when present — OR `codemode` containing `"Script error:\nScript timed out:"`) | `HostStatus::Timeout` | `Some(true)` | `exit_code` | **`Verdict::Failed`** |
| `bash` / `powershell` `toolResult` with `isError == true` AND trailing status `"Command exited with code N"` (`N != 0`); OR `bashExecution` with `cancelled == false` and `exitCode != 0` | `HostStatus::Completed` | `Some(true)` | `Some(N)` | **`Verdict::Failed`** |
| Any other `toolResult` with `isError == true` (including unknown tool, validation error, edit match not found, `codemode` script error, MCP `isError: true`, OS `EACCES`) | `HostStatus::Failed` | `Some(true)` | `None` | **`Verdict::Failed`** |
| `toolResult` with `isError == false` (or `bashExecution` with `!cancelled` and `exitCode == 0`/absent) | `HostStatus::Completed` | `Some(false)` | `Some(0)` (for `bash`/`powershell`) else `None` | `Verdict::Ok` |
| `codemode` `nestedCalls.calls[]` item: `status == "ok"` / `"cancelled"` (from `details.calls`) / `"unfinished"` / `"error"` | `Completed` / `Cancelled` / `Incomplete` / `Failed` | `Some(false)` / `Some(true)` | parsed trailing `Command exited with code N` for nested `bash`/`powershell` | `Ok` / `Cancelled` / `Failed` |

**Structural false-denial guard:** Because `pi-agent-core` sets `durationMs` on **every** call that reaches `executePreparedToolCall` (even `0 ms`) and omits `durationMs` **only** on immediate `prepareToolCall` exits (`agent-loop.js:568-598`), gating `HostStatus::Denied` on `isError == true && durationMs.is_none() && is_pi_blocked_text(text)` makes Tell-Tail structurally immune to false `Denied` verdicts on OS `EACCES: permission denied`, SSH rejections, or `read`/`grep` outputs containing denial words.

---

## 7. Project Scoping, Worktrees & Lineage

- **Primary scoping:** Every Pi session file begins with `{"type":"session","version":3,"id":"...","timestamp":"...","cwd":"/abs/path"}`. Pass `header.cwd` verbatim into `ProjectScope::from_cwd(Path::new(cwd))`—never rely on lossy hyphen-to-slash unmangling of `--<encoded-cwd>--` folder names (which corrupts hyphenated repos like `tell-tail` or `flint-remove-markdown`).
- **Worktrees & subdirectories:** `ProjectScope::from_cwd` anchors agent-managed worktrees (`.worktrees/`, `.claude/worktrees/`, `.claude-worktrees/`) back to the main repository while intentionally keeping manual sibling `git worktree add` checkouts isolated (matching when watching the worktree itself or via `--all-projects`), alongside nested subdirectories and non-Git folders.
- **Fallback scoping (headerless legacy files or `$HOME` sessions):** If `header.cwd` is missing (or resolves to `$HOME` / filesystem root with no Git repo), infer project scope from absolute file `path` arguments on file tools (`edit`, `write`, `read`, `grep`, `find`, `ls`), ignoring `~/.pi/` and OS roots; otherwise leave `project_id: None` (visible under `--all-projects` / `a`).
- **Branching & forks:**
  - `/tree` in-file branching stays in the same session file and emits under the same `session_id` cleanly.
  - `/fork` / `--fork` creates a child file with `header.parentSession`; copied ancestor entries (`entry_ts < header_ts`) are skipped (no duplicate flood) and new fork events carry `metadata.parent_session`.
  - Pi has no built-in subagent session spawner; `codemode` nested calls are attributed to their parent `codemode` invocation via `parent_call_id`, `[nested] ` summary prefix, and `metadata.nested = true`.

---

## 8. MCP Config & Hook Integration

- **Hooks:** None needed—Pi flushes `assistant` `toolCall` to JSONL before tool execution and appends `toolResult` immediately on completion.
- **Native Phase 1 MCP integration (zero extra crates!):**
  - Pi's global `<agentDir>/mcp.json` (default `~/.pi/agent/mcp.json`, honoring `PI_CODING_AGENT_DIR`) uses standard `{"mcpServers": { "<name>": { "command": ..., "args": [...] } }}` JSON (`dist/extensions/mcp/config.js:14-22`).
  - Register `("Pi", default_pi_mcp_config_path())` in `known_json_mcp_config_paths()` (`src/setup/mod.rs`), giving:
    1. Read-only `tt doctor` MCP server & wrap-count discovery for `~/.pi/agent/mcp.json`,
    2. Full key-scoped `tt mcp-wrap --config ~/.pi/agent/mcp.json --server <name>` (preserving `env`, `cwd`, `enabled`, `exposure`, `toolExposure`, `timeout`, `description`, `autoEnableCodemode`), and
    3. Automatic reversible cleanup in `tt uninstall`.
  - Project-local `<project>/.pi/mcp.json` also works directly with `tt mcp-wrap --config .pi/mcp.json --server <name>` (cleanly refusing HTTP `url` and override-only entries lacking `"command"`).
  - Passive capture from Pi JSONL already captures all `mcp__<server>__<tool>` and `*_mcp_resource*` calls (including inside `codemode` scripts via `nestedCalls`) with `metadata.mcp_server` and `metadata.mcp_tool`.

---

## 9. End-to-End Wiring Checklist

- [x] Upgrade `src/ingest/sessions/mod.rs` with lazy `RecommendedWatcher` + `spawn_multiplexed_session_watcher` (fair per-source caps + global cap `44` files / `36` dirs)
- [x] `src/ingest/sessions/pi.rs` + export in `src/ingest/sessions/mod.rs`
- [x] `src/main.rs` (multiplex Codex, Claude, Antigravity, Cursor, Pi in `spawn_primary_agent_watchers`; update `describe_agent_roots`, `Command::Doctor` display, `Command::Setup` hint)
- [x] `src/cli.rs` (top-level `about`, `--no-agents`, `--source` examples, `mcp-wrap` config examples)
- [x] `src/setup/mod.rs` (`DoctorReport` Pi fields `pi_sessions_dir` / `pi_sessions_found`, `run_doctor`, register Pi `mcp.json` in `known_json_mcp_config_paths`)
- [x] `src/tui/theme.rs` (doc comment update)
- [x] `tests/e2e.rs` (Pi live `Running` → terminal upsert, `edit` `details.patch` upgrade, `bashExecution` `!`/`!!`, `codemode` `nestedCalls`, `/fork` replay guard, `tt mcp-wrap` + `tt uninstall` on Pi `mcp.json`, and 8-agent `ulimit -n 256` FD ceiling test)
- [x] `README.md`, `AGENTS.md`, `docs/guides/{agents,cli,index,migrating-from-0.7}.md`, `site/home/{index.html,privacy.html,home.js}`, `site/scripts/build.mjs`

---

## 10. Adversarial Verification Plan

1. **Tool & diff fidelity:** Unit tests covering all 8 built-in tools (`bash`, `powershell`, `edit` multi-edit + legacy single-edit + JSON-string `edits` + `details.patch` upgrade, `write`, `read` with text + image base64 omission, `grep`, `find`, `ls`), `bashExecution` (`!` and `!!`), `codemode` + `nestedCalls` unpacking, `tool_search`, `mcp__<server>__<tool>` with `details.{server,tool}`, `*_mcp_resource*`, secret scrubbing, and ANSI/BiDi summary stripping.
2. **Lifecycle & mid-turn cold restart:** Live `assistant` `toolCall` (`Running`) → `toolResult` (`Completed`) upsert with exact `durationMs`, `edit` `Diff` upgrade from proposed diff to `details.patch`, proposed diff preservation on failed `edit`, zero duplicates, and cold-restart mid-turn recovery via `needs_tail_prime` / `prime_tail_line`.
3. **Epistemic verdict matrix:** Nonzero `bash`/`powershell` exit codes, `Command timed out after N seconds` (with and without background-process shell exit code), `Operation aborted` / `Command aborted` / `Script aborted:` (`Cancelled`), `beforeToolCall` `{ block: true }` (`durationMs` absent → `Denied`) vs OS `EACCES: permission denied` (`durationMs` present → `Failed`, zero false `Denied`), unknown tool / schema validation error (`durationMs` absent → `Failed`, zero false `Denied`), `bashExecution` cancelled & nonzero exit, and `codemode` nested `ok`/`error`/`cancelled`/`unfinished`.
4. **Branching, forks & scoping:** In-file `/tree` branch appending emits cleanly; cross-file `/fork` with `header.parentSession` skips copied ancestor entries (`entry_ts < header_ts`) while emitting new fork calls (`entry_ts >= header_ts`); hyphenated repo names (`tell-tail`) scope cleanly via `header.cwd` (never slug unmangling); linked Git worktrees, non-Git subdirs, and `settings.json` custom `"sessionDir"` all resolve cleanly.
5. **MCP wrap & uninstall round-trip:** `tt mcp-wrap` and `tt uninstall` cleanly wrap and restore stdio servers in Pi's `mcp.json` while preserving `env`, `cwd`, `exposure`, `toolExposure`, `autoEnableCodemode`, and HTTP servers; `tt doctor` discovers `~/.pi/agent/mcp.json` strictly read-only.
6. **Multiplexed watcher & `ulimit -n 256`:** Verify `0` dormant watcher FDs when all JSONL roots are absent; verify fair multi-agent ingestion when Codex has 300 files alongside active Pi sessions; extend the `ulimit -n 256` multi-agent e2e test in `tests/e2e.rs` to cover **all 8** passive agent suites simultaneously.
7. **Real-machine validation:** Verify `tt doctor` zero-mutation and real-session parsing against local `~/.pi/agent/sessions/` (never modifying `~/.pi/`).
8. **Full verification suite:**
   ```sh
   cargo fmt --check
   cargo clippy --all-targets --locked -- -D warnings
   cargo clippy --all-targets --no-default-features --locked -- -D warnings
   cargo test --locked
   cargo test --no-default-features --locked
   cd site && npm run build && npm test && npm run check:browser
   ```
