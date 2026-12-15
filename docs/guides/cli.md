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
tt query --tool exec_command --limit 25 --json
tt inspect 42
tt inspect call_test_2 --json
```

Supported `--since` units: `s`, `m`, `h`, `d` (e.g., `30s`, `15m`, `2h`, `7d`).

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
