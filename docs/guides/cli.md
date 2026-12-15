# CLI & Composable Workflows

Tell-Tail ships one binary (`tt`) with composable Unix subcommands backed by a single SQLite WAL + FTS5 archive.

## `tt watch` (default shorthand: `tt`, `tt .`, or `tt -a`)

```sh
tt                                  # Watch current project (or all projects from $HOME without crawling logs)
tt -a                               # Universal all-projects TUI from anywhere (aliases: --all, --all-projects; skips cwd log scan)
tt ./api.log --from-start           # Follow a specific log file from byte 0
tt . --add ./worker.log             # Watch project + extra file (also works with `tt -a --add`)
tt . --failed                       # Start filtered to failures & denials
tt . --web --open                   # Also launch authenticated ephemeral browser UI
tt . --ephemeral                    # RAM-only (:memory:), zero SQLite disk writes
tt . --no-logs                      # Agents & MCP only
tt . --no-agents                    # Project .log files only
tt --theme light                    # Override TUI theme (or set TT_THEME; press `t` live in TUI)
```

### Themes & light/dark auto-detection

By default (`--theme auto`), `tt watch` and `tt demo` probe the terminal background once at startup using OSC 11 + a DA1 sentinel (typically `1–3 ms` locally, with a `150 ms` hard cap and `COLORFGBG` fallback, defaulting safely to `dark` on non-responsive terminals).

- **Precedence:** non-empty `NO_COLOR` > `--theme <THEME>` > `TT_THEME=<THEME>` > `auto`.
- **Available themes:**
  - `auto` *(default)* — picks `dark` or `light` from your terminal background.
  - `dark` — Ding graphite/ivory/Bell Green palette (transparent terminal body).
  - `light` — Ding Alabaster (`#F7F6F2`) canvas, warm sage-stone rail (`#ECEEE8`), Bell Green LIVE pill, and WCAG AA Signal Red errors (`#C72634`).
  - `catppuccin` — Catppuccin Mocha (`#1E1E2E` base, Mauve `#CBA6F7` accent).
  - `gruvbox` — Gruvbox Dark (`#282828` base, Orange `#FE8019` accent).
  - `tokyo-night` — Tokyo Night (`#1A1B26` base, Electric Blue `#7AA2F7` accent).
  - `ansi` — Standard 16-color terminal ANSI palette (follows any terminal color scheme or non-truecolor `tmux`/SSH setup).
- Press `t` inside the TUI to cycle themes live without restarting. Explicit `--theme light` / `--theme dark` also sets the initial theme when launching with `--web`.

## `tt tail` — Live filtered stdout & pipes

Stream live events to stdout (ANSI-colored on TTY, `NO_COLOR`-aware, or pipeable NDJSON with `--json`):

```sh
tt tail --failed
tt tail --source codex --grep "cargo test"
tt tail ./api.log --from-start --failed
my-app 2>&1 | tt tail - --failed --json | jq .
```

Piping `-` runs synchronously with zero broadcast lag on high-volume bursts and groups multiline Python/Node/Rust stack traces under their parent error record.

## `tt query` & `tt inspect` — Instant 7-day FTS5 search

Search the local SQLite WAL + FTS5 archive across summaries, tool names, multiline commands, diffs, MCP JSON arguments, and stack traces:

```sh
tt query --since 15m --failed --text "ECONNREFUSED"
tt query --project . --source codex --exit-nonzero
tt query --project . --kind log,mcp --failed --since 5m --json
tt query --project . --around 42 --window 15s --json
tt query --project . --exclude-source claude-code --session sess_1 --after-seq 10 --json
tt query --tool exec_command --limit 25 --json
tt inspect 42
tt inspect 42 --max-bytes 8192 --json
tt inspect call_test_2 --json
```

Supported `--since` and `--window` units: `s`, `m`, `h`, `d` (e.g., `15s`, `15m`, `2h`, `7d`).

- **Cross-layer correlation & filtering:**
  - `--kind <agent|mcp|log|process>` (comma-separated or repeatable) isolates external server/MCP telemetry without echoing agent tool calls.
  - `--around <seq>` (with optional `--window`, default `30s`) fetches a **symmetric anchor-centered window** around `#seq` so post-failure log bursts never evict the anchor or pre-failure causal edits.
  - `--after-seq <seq>` returns events strictly in **ascending `seq` order** so incremental cursor pollers never skip intermediate sequence numbers when hitting `--limit`.
  - `--project <dir>` validates that the path exists and is a directory, and includes global/unscoped Desktop MCP events (`project_id IS NULL`) when MCP is in scope (matching `tt watch` and `--web`).
  - `--exclude-source`, `--session` (indexed via `idx_events_session_ts`), and `--include-self` refine slices; pure read-only `tt query`/`tt inspect`/`tt doctor` agent shell commands (`BlobKind::Command`) are tagged at ingest (`self_inspection = 1`) and excluded by default in `tt query` when successful—while failed/denied self-queries, side-effecting pipes/redirects (`| xargs`, `> file`), non-shell tools (`Grep: tt query`), and all raw SQLite rows remain intact.
- **Token-safe JSON & freshness metadata:** `Event` / `EventDetail` JSON omits unset (`null`) optional fields across `query --json`, `inspect --json`, `tail --json`, and `--web`. `tt query --json` and `tt inspect --json` emit compact single-line JSON when piped (pretty-printed on a TTY), and `tt query --json` includes a strictly read-only `store` block (`db_exists`, `daemon_running`, `latest_seq`, plus `latest_received_ms` and `latest_age_ms` computed via `MAX(received_ms)` when events exist) so scripts and coding agents never confuse a stopped `tt watch` daemon with "zero errors." `tt inspect --max-bytes <N>` preserves head (~35%) and tail (~65%) so stack traces stay intact inside tight context windows.

### Using Tell-Tail with Coding Agents

Copy or symlink [`skills/tell-tail/`](https://github.com/zuchka/tell-tail/tree/v0.10.0/skills/tell-tail) from this repository into your agent's skills directory (for example `~/.agents/skills/tell-tail` or `~/.claude/skills/tell-tail`) so coding agents know *when* to query Tell-Tail (opaque local server 500s, hidden MCP `stderr` tracebacks, post-compaction or cross-agent handoffs, subagent verification, and 24h failure audits) and *when not to* (never re-reading output already in the current turn).

## `tt wrap` — Live command & dev-server tap

Run any CLI command, build, or dev server transparently while passing stdout/stderr untouched to your terminal, streaming rolling output chunks every 250 ms, and recording duration, multiline errors, and exact exit code:

```sh
tt wrap -- cargo test --lib
tt wrap -- npm run dev
```

`tt wrap` propagates the wrapped child's exact exit code.

## `tt doctor` — Strictly read-only diagnostics

```sh
tt doctor
tt doctor --json
```

Inspects data directory, SQLite WAL status, UDS socket state, discovered agent session roots (including Pi `~/.pi/agent/sessions/`), Claude hook binary health, Cursor `state.vscdb`, OpenCode `opencode.db`, and Hermes `state.db` sizes (strictly read-only), and discovered/wrapped MCP configs—without mutating database contents, editing configs, or creating new files.
