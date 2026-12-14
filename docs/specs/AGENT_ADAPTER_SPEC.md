# Tell-Tail Agent Harness Adapter Specification

> **Living source of truth** for adding any coding-agent harness (OpenCode, Pi, Hermes, etc.) to Tell-Tail (`tt`).
> Every new agent integration pairs **this general contract** (the non-negotiable engineering bar) with a **per-agent spec** in `docs/specs/<agent>.md` covering that harness's storage engine, schema, tool shapes, and limits.

## Why a Two-Layer Spec System?

Tell-Tail's downstream pipeline is already universal:

`src/ingest/sessions/<agent>.rs` → `src/event.rs` → `src/scrub.rs` → `src/store/` → IPC / CLI / TUI / `--web`.

What differs radically across agent harnesses is **local storage and lifecycle semantics**:

| Harness | Storage Engine | Mutation Model | Core Engineering Trap |
| --- | --- | --- | --- |
| **Codex / Claude / Antigravity** | Append-only JSONL | Append lines | `kqueue` `EMFILE` under `ulimit -n 256`, worktree resolution, FIFO/background correlation |
| **Cursor IDE** | JSONL + multi-GB SQLite (`state.vscdb`) | Mostly append (`rowid`) | Full-table scans on multi-GB DBs, `-wal`/`-shm` races, `SQLITE_BUSY` |
| **OpenCode** | Relational SQLite (`opencode.db`, v2 & v1 schemas) | **In-place `UPDATE`** on tool rows | `rowid` never advances on completion; multi-GB bloat without a `time_updated` index; `"mcp"` JSONC config |
| **Pi** (`pi-coding-agent`) | Tree-structured JSONL (`id`/`parentId`) | Append with `/tree` branching | Path-encoded workspace slugs + branching trees in one file |
| **Hermes** (`hermes-agent`) | Multi-profile SQLite WAL (`state.db`) | Single-writer gateway WAL | Multi-profile roots (`~/.hermes/profiles/<name>/`) + active WAL contention |

---

## Mandatory 10-Section Spec Contract (Instantiate Per Harness)

Every per-agent spec in `docs/specs/<agent>.md` MUST explicitly specify all 10 sections below before implementation and keep them updated as the harness evolves.

### 1. Identity, Surfaces & Scope Boundaries
- **`source_name`:** Single canonical lowercase name (e.g., `opencode`, `pi`, `hermes`) unless sibling products genuinely require separate stream chips (like `claude-code` vs `claude-desktop`).
- **`metadata.surface`:** Sub-surface tag when one harness spans multiple frontends (`cli`, `tui`, `desktop`, `ide`, `web`, `daemon`).
- **In-scope surfaces & versions:** Exact frontends and storage versions supported.
- **Explicit honest limits:** Surfaces or legacy formats deliberately excluded (zero compatibility museums; mirrored verbatim in `docs/guides/agents.md`).

### 2. Zero-Mutation Auto-Discovery & Path Resolution
- **Default OS paths:** Exact locations for **macOS**, **Linux** (XDG), and **Windows** (`%LOCALAPPDATA%` / `%APPDATA%` / `%USERPROFILE%`).
- **Environment overrides:** Support the harness's native env vars **plus** a deterministic override env var for isolated integration tests.
- **Multi-root / multi-profile / channel discovery:** How multiple roots, profiles, or channel DBs are discovered cleanly with bounded cardinality.
- **Zero-mutation guarantee:** Discovery and watching MUST NOT create directories, edit user configs, register login services, or write `-wal`/`-shm` sidecars when the harness is absent or idle.
- **Dormant behavior:** If the harness is not installed, `tt` holds `0` wasted FDs, reports `not found` / `waiting`, and auto-activates if the files appear later.

### 3. Storage Engine & Incremental Read Contract
Verify against a **real local artifact or upstream schema source** before writing code—never guess schemas from memory.

- **Pattern A — Append-only files (JSONL / logs):**
  - Implement `SessionParser` in `src/ingest/sessions/mod.rs` (`is_session_file`, `should_descend`, `select_active_files`, `parse_line`, `prime_line`, `needs_tail_prime` / `prime_tail_line` when cross-line state exists, `restore_meta` / `current_meta`, `evict`).
  - Handle bounded line framing, incomplete trailing lines, rotation, and copytruncate cleanly.
- **Pattern B — Read-only SQLite WAL database:**
  - Reuse the shared `src/ingest/sessions/sqlite_watch.rs` primitive (`open_sqlite_read_only`, `StampGate`, `spawn_sqlite_wal_watcher`) rather than copy-pasting watcher boilerplate.
  - Reject symlinks on `.db`, `-wal`, and `-shm` via `symlink_metadata`, avoid mmap'ing orphaned 0-byte `-shm` files (SIGBUS guard), and use SQLite URI `mode=ro&immutable=1` whenever no existing non-empty `-shm` is present so idle/closed DBs, orphaned `-wal` files, and `0500` read-only directories incur **zero sidecar creation** (`0` idle FDs, `PRAGMA query_only = ON`, `150ms` busy timeout, drop connection immediately after drain).
  - Allocate `RecommendedWatcher` lazily only once the watched directory or DB exists (`0` wasted `kqueue`/`inotify` FDs when dormant; note each active macOS `notify` `kqueue` watcher uses `3` `KQUEUE` FDs vs `1` `inotify` FD on Linux), watching parent dir + `.db` + `.db-wal` (`RecursiveMode::NonRecursive`) and re-attaching automatically if WAL inode rotates after checkpoint.
  - Guard against `-wal`-before-`-shm` visibility races (`DbFileStamp` + `80ms` zero-recheck) and `SQLITE_BUSY` / `SQLITE_LOCKED` (exponential backoff without prematurely advancing stamp or checkpoint).
  - **Zero full-table scans:** Prove via `EXPLAIN QUERY PLAN` that incremental drains use existing indexes even on multi-GB databases.
  - **Append-only vs in-place `UPDATE`:** Use `rowid` cursoring only for append-only tables. When rows mutate in place, use bounded multi-pass indexed queries with **tuple keyset pagination** (never scalar `time_updated >=` alone, which drops same-millisecond bursts) and strict burst-floor checkpointing plus direct O(log N) PK lookups for tracked in-flight keys—never brute-force timestamp rewinds.
  - **Restart-safe correlation:** Never depend solely on RAM-only maps for cross-row correlation (background jobs, parent/child subagents); hydrate misses lazily via indexed queries on cold restart, and check both the in-flight batch and `Store` so same-tick completions never clobber command summaries or metadata.
  - **Schema sniff / drift resilience:** Inspect `sqlite_master` on open so missing tables, schema migrations, or older/newer versions degrade silently instead of erroring.
- **First-run seeding & checkpoints:**
  - Persist durable, monotone checkpoints in `session_checkpoints` (`src/store/schema.sql`) validated across all recent active tables/sessions so restarts never falsely reset/rewind cursors, duplicate history, or strand in-flight `Running` rows.
  - Seed first-run cursors visiting **newest sessions first** and newest rows within each session (`ORDER BY ... DESC LIMIT K`, re-ordered chronologically before ingest) so an older busy session never starves the user's live active session.

### 4. FD & Resource Budget
- **Never** use `RecursiveMode::Recursive` on macOS `kqueue`.
- **Hard ceilings:** Declare exact worst-case watch FDs (watcher + dirs + files) and verify **`0` idle read handles**.
- **Directory pruning:** Explicitly list noisy subdirectories to skip.
- **Global `ulimit -n 256` budget:** Total live process FDs across **all** supported agents + project `.log` discovery + SQLite + UDS must stay well below `256` (target `< 180` FDs to preserve headroom for `--web` and IPC bursts).
  - *Scalability rule:* Once Tell-Tail passes ~5–6 file-based passive adapters, multiplex JSONL session watchers onto one shared `kqueue`/`inotify` watcher with a unified active-file budget instead of multiplying per-agent `kqueue` ceilings.

### 5. Canonical Event & Evidence Extraction ("Scrub, Don't Amputate")
Map native tool invocations into `NewEvent` (`src/event.rs`):
- **Correlation:** Stable `session_id`, `call_id` (required for `Running` → terminal upsert and monotone enrichment in `src/store/mod.rs`), and `parent_call_id` when nested.
- **Tool-by-tool blob fidelity:**
  - Shell / exec → `input: BlobKind::Command` (full multiline), `output: BlobKind::Output`, exact `exit_code`, exact `duration_ms`.
  - File edit / patch / write → `input: BlobKind::Diff` (native unified diff when available, else synthesized unified diff), target path in `summary`.
  - Search / read / fetch / MCP / generic tools → `input: BlobKind::Json`, `output: BlobKind::Output` or `BlobKind::Json`.
  - Errors / panics → `BlobKind::Stacktrace` or `BlobKind::Output` with full diagnostic text preserved.
- **Summary discipline:** Single-line, high-signal (`<tool>: <target/cmd>` + `(exit N)` when nonzero), always passed through `sanitize_summary`.
- **Structured `metadata`:** Include `transport`, `surface`, `cwd`, `model`, `provider`, `subagent`, `parent_session_id`, `worktree`, `branch` where available.
- **Deterministic scrubbing:** Never strip commands, diffs, or outputs in the adapter—let `src/scrub.rs` redact secrets and enforce `MAX_BLOB_BYTES` (64 KiB) uniformly at ingest.

### 6. Epistemic Verdict & Lifecycle Honesty
Document exact mappings from harness status/error/signal fields to `(host_status, tool_error, exit_code)` → `compute_verdict`:
- **Never emit false green:** A completed call with nonzero `exit_code`, `timeout`, `killed`, `signal`, or `tool_error = true` MUST resolve to `Verdict::Failed` (or `Verdict::Denied` / `Verdict::Cancelled`).
- **Distinct failure classes:** Separate `HostStatus::Denied` (permission/policy rejection), `HostStatus::Cancelled` (user abort/interrupt), `HostStatus::Timeout`, and `HostStatus::Failed`.
- **In-flight upsert:** Emit `HostStatus::Running` while live, then upsert the same `(source_name, session_id, call_id)` to its terminal state without duplicate rows or downgrading `BlobKind::Diff` back to `BlobKind::Json`.

### 7. Project Scoping, Worktrees & Subagents
- **Primary scoping:** Resolve canonical `cwd` via `ProjectScope::from_cwd` (`src/scope.rs`) so Git repos, nested subdirectories, submodules, and non-Git folders match accurately.
- **Worktrees:** If the harness tracks repo root separately from a worktree `cwd`, link both via `ProjectScope::merge_origin_repo` so watching either matches.
- **Fallback scoping:** When `cwd` is absent, infer scope from absolute file paths in tool arguments if safe; otherwise leave `project_id: None` (visible via `--all-projects` / `a`).
- **Subagents & background tasks:** Prefix child-session summaries with `[subagent] `, set `metadata.subagent = true`, and populate `parent_call_id` when the parent dispatch call is known.

### 8. MCP Config & Optional Hook Integration
- **Read-only MCP discovery:** Register the harness's MCP config path(s) in `discover_mcp_configs_read_only` (`src/setup/mod.rs`) so `tt doctor` reports server & wrap counts.
- **MCP wrapping (`tt mcp-wrap` / `tt uninstall`):** Document the exact config schema; if non-standard, explicitly scope wrapping in Phase 1 or Phase 2 (never corrupt comments or unrelated keys).
- **Optional live hooks:** Only introduce `tt setup <agent>` / `tt hook <agent>` if passive disk writes lag behind tool execution enough to hurt live UX; hooks must be key-scoped, fail-open (exit 0, silent), and cleanly reversible.

### 9. End-to-End Wiring Checklist
Every adapter must be wired end-to-end with zero dead modules:
- [ ] `src/ingest/sessions/<agent>.rs` + export in `src/ingest/sessions/mod.rs`
- [ ] `src/main.rs` (`spawn_primary_agent_watchers`, `describe_agent_roots`, `Command::Doctor` output)
- [ ] `src/cli.rs` (top-level `about`, `--no-agents`, `--source` examples)
- [ ] `src/setup/mod.rs` (`DoctorReport`, `run_doctor`, read-only MCP config discovery, `tt setup` hint)
- [ ] `src/tui/theme.rs` (comment update; TUI & Web UI are already data-driven via `SourceKind::Agent`)
- [ ] `tests/e2e.rs` (live ingestion, read-only doctor, and `ulimit -n 256` multi-agent FD ceiling)
- [ ] `README.md`, `docs/guides/agents.md`, `AGENTS.md`, and `site/` copy (`site/home/index.html`, `site/home/privacy.html`)

### 10. Adversarial Verification Matrix (Prove It Against Reality)
An adapter is not complete until every check passes:
1. **Unit parser fidelity:** All core built-in tools + MCP tools, secret scrubbing, ANSI/BiDi stripping, and verdict edge cases (nonzero exit, timeout, denial, cancel, malformed JSON).
2. **Lifecycle & restart durability:** In-flight `Running` → terminal upsert with zero duplicates; daemon restart mid-turn resumes from `session_checkpoints` cleanly.
3. **Hostile storage conditions:** Missing files/DB, empty DB, corrupt rows, schema drift, `SQLITE_BUSY` contention, WAL checkpoint rotation, and large-DB index verification (`EXPLAIN QUERY PLAN`).
4. **Scoping accuracy:** Git repo, submodule, worktree, non-Git subdirectory, and `--all-projects`.
5. **Read-only invariant:** `tt doctor`, `tt query`, and `tt inspect` create zero files and never mutate harness DBs or configs.
6. **OS FD ceiling (`ulimit -n 256`):** Multi-agent `NOFILE=256` test in `tests/e2e.rs` covering all supported agents simultaneously.
7. **Real-machine validation:** Verify against a real local harness DB/transcript (not synthetic fixtures alone).
8. **Full verification suite:**
   ```sh
   cargo fmt --check
   cargo clippy --all-targets --locked -- -D warnings
   cargo clippy --all-targets --no-default-features --locked -- -D warnings
   cargo test --locked
   cargo test --no-default-features --locked
   cd site && npm run build && npm test && npm run check:browser
   ```
