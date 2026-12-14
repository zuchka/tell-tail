# Migrating from Tell-Tail 0.7

Tell-Tail `0.8.0` is a clean-room architectural rewrite that replaces 0.7's 9 fragmented stores, 7 browser apps, interactive setup picker, and unauthenticated loopback listener with a single hardened binary (`tt`).

## What changed

| Area | Tell-Tail 0.7 | Tell-Tail 0.8 (`tt`) |
| --- | --- | --- |
| **Executable** | `tell-tail` | `tt` (single binary, no `tell-tail` symlink) |
| **First run** | Interactive checkbox picker + Mac-wide OTLP setup | Bare `tt` or `tt .` watches passively with zero setup |
| **Codex Desktop** | OTLP exporter edits + login service + Codex Desktop plugin | Passive `~/.codex/sessions/` watcher — no plugin or exporter needed |
| **Supported agents** | Codex, Claude Code CLI, Pi, OpenCode, experimental Cursor | Codex (CLI & Desktop), Claude Code & Desktop Code, Antigravity (`agy`/Desktop/IDE), Cursor IDE, OpenCode (v1.2+ SQLite), Hermes (multi-profile SQLite WAL), Pi (tree JSONL + `codemode` + `mcp.json`), universal MCP proxy |
| **Evidence** | Stripped payloads by default; opt-in un-scrubbed RAM inspection | Full multiline commands, colored diffs, MCP JSON-RPC & stack traces—auto-scrubbed across 6 stages |
| **Web UI** | 7 HTML apps on unauthenticated `127.0.0.1:61193` | 1 SPA on ephemeral `127.0.0.1:0` with single-use `/auth` → `HttpOnly` cookie, `GET`-only |
| **History** | Optional metadata-only archive (`tell-tail history ...`) | Unified 7-day SQLite WAL + FTS5 archive (`tt query`, `tt inspect`, or `--ephemeral`) |

## Command mapping

| 0.7 command | 0.8 equivalent |
| --- | --- |
| `tell-tail .` | `tt` or `tt .` |
| `tell-tail app.log` | `tt ./app.log` or `tt tail ./app.log` |
| `my-app 2>&1 \| tell-tail` | `my-app 2>&1 \| tt tail - --failed` |
| `tell-tail ai --demo --open` | `tt demo --web --open` |
| `tell-tail mcp --open` | `tt mcp-wrap --config ... --server ...` then `tt` |
| `tell-tail doctor` | `tt doctor` |

## Cleaning up old 0.7 background services

If you previously installed Tell-Tail 0.7's managed macOS collector or Codex Desktop plugin, uninstall them cleanly before removing the old `tell-tail` binary (e.g., remove any `tell-tail` LaunchAgent in `~/Library/LaunchAgents/` and the old `~/.local/bin/tell-tail`). Tell-Tail `0.8.0` stores its data in a separate `tell-tail-v2` directory so it never conflicts with legacy 0.7 files.
