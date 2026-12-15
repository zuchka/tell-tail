# Supported Agents & Discovery

Tell-Tail `{{version}}` discovers coding-agent activity **passively by default** with zero global config mutations, no background login service, `0` idle open session read handles, and a strictly bounded non-recursive `kqueue`/`inotify` watch budget verified well below stock macOS `ulimit -n 256` across all 8 passive sources (Codex, Claude, Antigravity, Cursor, OpenCode, Hermes, Pi, and project `.log` files).

## Compatibility matrix

| Source | Discovery | Default Location | What's Captured | Scope & Honest Limits |
| --- | --- | --- | --- | --- |
| **Codex (CLI & Desktop)** | Passive (zero setup) | `~/.codex/sessions/` | Multiline `exec_command`, `apply_patch` unified diffs, exit codes, durations | Project scoped via rollout `cwd` / `turn_context`. No OTLP exporter or plugin required. |
| **Claude Code CLI** | Passive + optional live hook | `~/.claude/projects/` (incl. `subagents/*.jsonl`) | `Bash`, `Edit`/`MultiEdit`/`Write` diffs, exit codes, subagents | Optional key-scoped `tt setup claude` adds instant pre/post tool hooks (`tt setup claude --disable` reverts cleanly). |
| **Claude Desktop (Code)** | Passive (zero setup) | `~/.claude/projects/` + `claude-code-sessions/*/*/local_*.json` | Code channel tool calls, worktrees (`originCwd` resolution) | **Honest limit:** Claude Desktop Chat & Cowork (`local-agent-mode-sessions/`) are deliberately ignored. |
| **Antigravity (Desktop, IDE, `agy`)** | Passive (zero setup) | `~/.gemini/{antigravity,antigravity-cli,antigravity-ide}/brain/` | `run_command`, `edit_file`/`write_file` diffs, background task `SYSTEM_MESSAGE` completions | Project scope inferred from workspace file paths; relative-only shell/web chats appear under `--all-projects` (`a`). |
| **Cursor IDE** | Passive (strictly read-only) | `~/.cursor/projects/*/agent-transcripts/` + `state.vscdb` | `O(log N)` `rowid` tailing on `state.vscdb`, diffs (`result.diff.chunks`), denials (`globalIgnore`), errors | **Honest limit:** Layer 2 (`state.vscdb`) is verified on real multi-hundred-MB DBs; Cursor CLI (`store.db`) is deferred. |
| **OpenCode (CLI, TUI & Desktop)** | Passive (strictly read-only) | `~/.local/share/opencode/opencode.db` (+ `opencode-*.db`) | Indexed two-stage drain on SQLite v2 (`session_v2`/`session_part`/`job`) & v1 (`session`/`part`), `shell`/`bash` exit codes & timeouts, `edit`/`write`/`patch` diffs, `subagent`/`task` child sessions, worktrees | **Honest limit:** Targets OpenCode v1.2+ SQLite (`opencode.db`); legacy pre-1.2 flat-file `storage/` is out of scope. `tt doctor` discovers `opencode.json{,c}` MCP configs; `tt mcp-wrap` for OpenCode `"mcp"` is Phase 2. |
| **Hermes (CLI, TUI, Desktop, ACP & Gateway)** | Passive (strictly read-only) | `~/.hermes/state.db` (+ active `profiles/<name>/state.db`) | PK-indexed drain across SQLite v1–v35+, live `Running` → terminal upserts, `terminal` exit codes/denials/interrupts, `patch`/`write_file` diffs, `mcp__<server>__<tool>`, worktrees (`_worktrees`), delegated subagents | **Honest limit:** Rescue fallback JSONL (`~/.hermes/sessions/*.jsonl`) is out of scope. `tt doctor` discovers `config.yaml` `mcp_servers:` read-only; YAML rewriting in `tt mcp-wrap` is Phase 2. |
| **Pi (`pi-coding-agent`)** | Passive (zero setup) + `tt mcp-wrap` | `~/.pi/agent/sessions/` (honors `PI_CODING_AGENT_DIR`, `PI_CODING_AGENT_SESSION_DIR`, `settings.json` `sessionDir`) | Live `Running` → terminal upserts, `edit` native `details.patch` unified diffs, `bash`/`powershell` exit codes & timeouts, `!`/`!!` user shell commands, `codemode` nested calls (`parent_call_id`), `/fork` replay guard, `~/.pi/agent/mcp.json` discovery & wrapping | **Honest limit:** Ephemeral `--no-session` runs and ad-hoc `--session <path>` paths outside configured session roots are not auto-discovered; HTTP MCP `url` entries are skipped by stdio `tt mcp-wrap` (captured passively from JSONL). |
| **Project `.log` files** | Passive auto-discovery | Up to 16 newest `*.log` (depth ≤ 4, ≤ 512 dirs) | Auto-classified text, JSON, logfmt, syslog + multiline Python/Node/Rust stack traces | Skips broad/TCC roots (`$HOME`, `/`, `~/Desktop`, `~/Documents`, `~/Downloads`, `~/Music`, `~/Pictures`, `~/Movies`, `~/Library/**`, `/tmp`, etc.), Apple bundles, child `.git` repos from non-git parents, `-a`/`--all-projects` runs, and `.jsonl`/`.ndjson` fixtures unless added via `--add`. |

## Switching project scope live

By default, `tt` scopes the stream to the repository root of your current directory (resolving Git worktrees, Claude Desktop custom worktrees via `originCwd`, and nested subdirectories cleanly—including subdirectories inside non-Git folders), while running `tt` from `$HOME` or `/` automatically opens in **All Projects** mode without crawling your home directory for `.log` files. Press **`a`** in the TUI (or click **All projects** in `--web`, or launch **`tt -a`** / `--all` / `--all-projects` from anywhere) to watch all projects without scanning cwd for logs.

## Optional Claude Code live hooks

Passive watching captures Claude Code as transcripts flush. For sub-second pre/post tool visibility, install key-scoped hooks:

```sh
tt setup claude
```

Hooks are fail-open, skip Tokio startup for `<2 ms` UDS delivery, and never use whole-file hashes—unrelated edits to `~/.claude/settings.json` stay intact. Remove them anytime:

```sh
tt setup claude --disable
```
