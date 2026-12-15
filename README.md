# Tell-Tail (`tt`)

**You tail your logs. Now tail every agent.**

**Real-time `tail -f` and local SQLite flight recorder for Codex, Claude Code, Claude Desktop (Code), Antigravity (`agy` & Desktop/IDE), Cursor IDE, OpenCode, Hermes, Pi, MCP servers, and local app logs.**

Built in Rust. Single binary (`tt`). Runs locally with zero global config mutations, zero open TCP ports by default, and deterministic 6-pass secret scrubbing before any byte hits disk or your clipboard.

## Install

On Apple Silicon macOS (14+) or Linux (`x86_64` / `ARM64`):

```sh
curl -fsSL https://tell-tail.dev/install.sh | bash
~/.local/bin/tt .
```

Or install with Homebrew or Cargo:

```sh
brew install zuchka/tell-tail/tell-tail
cargo install tell-tail --locked
```

Try synthetic Codex, Claude Code/Desktop, Antigravity, Cursor, MCP, and API stack-trace data in RAM (`:memory:`) with zero disk writes:

```sh
tt demo
tt demo --web --open
```

## Quick Start

```sh
# Watch the current project (Codex, Claude Code/Desktop, Antigravity, Cursor, OpenCode, Hermes, Pi, MCP, and .log files)
# Bare `tt` and `tt .` default to `tt watch .` (automatically All Projects with zero log crawl from $HOME or `/`).
# Use `tt -a` (`--all` / `--all-projects`) from anywhere to watch all agents without scanning cwd for logs.
tt
tt .
tt -a

# Auto-detects light vs. dark terminal (OSC 11); override with --theme, TT_THEME, or press `t` live
tt --theme light
tt demo --theme catppuccin

# Stream failures live to stdout (or pipe NDJSON to jq)
tt tail --failed
my-app 2>&1 | tt tail - --failed --json | jq .

# Query the 7-day scrubbed SQLite WAL + FTS5 archive (human or coding agent)
tt query --since 15m --failed --text "ECONNREFUSED"
tt query --project . --kind log,mcp --failed --since 5m --json
tt query --project . --around 42 --window 15s --json
tt inspect 42 --max-bytes 8192 --json

# Optional: copy/symlink `skills/tell-tail/` into your agent's skills directory
# so coding agents know when (and when not) to query `tt` across context boundaries

# Transparently tap stdio OR local Streamable-HTTP (`http://`) MCP servers
tt mcp-proxy --name github -- npx -y @modelcontextprotocol/server-github
tt mcp-proxy --name local-api --url http://127.0.0.1:8080/mcp
tt mcp-wrap --config ~/.codex/config.toml --server github
tt mcp-wrap --config ~/.codex/config.toml --server github --unwrap

# Wrap any CLI command or dev server transparently (streams live output every 250ms)
tt wrap -- cargo test --lib

# Optional key-scoped Claude Code live hooks (reversible; survives unrelated settings.json edits)
tt setup claude
tt setup claude --disable

# Strictly read-only health check
tt doctor
```

## Key Architectural Principles

- **1 Store, Not 9:** A single SQLite `WAL` + `FTS5` database (`0600` in `0700` `tell-tail-v2` dir, 7-day / 256 MiB freelist-driven incremental-vacuum retention, or `--ephemeral` `:memory:`) with 2 pooled WAL connections (up to 6 FDs total), indexed 3-column call lookups + bounded `UNION ALL` project/MCP queries, persisted session byte-offset checkpoints (safe against mid-line restarts), and one `tokio::sync::broadcast` push hub.
- **Scrub, Don't Amputate:** Captures real multiline shell commands, colored unified diffs (`apply_patch`, Claude `Edit`/`MultiEdit`/`Write`, Antigravity `edit_file`/`write_file`, Cursor `StrReplace`/`Write`, OpenCode `edit`/`write`/`patch`, Hermes `patch`/`write_file`, Pi `edit` native `details.patch`/`write`), MCP JSON-RPC arguments/responses/latency, exit codes, live streaming `tt wrap` output, and multiline stack traces—while running a deterministic 6-pass secret + Base64/Shannon high-entropy scrubber before any byte hits disk or clipboard.
- **Zero-Mutation First & FD-Safe:** Codex (`~/.codex/sessions/`), Claude Code & Claude Desktop Code (`~/.claude/projects/` including `subagents/*.jsonl`, Claude-managed + manifest `originCwd` worktree resolution, and `claude-code-sessions/*/*/local_*.json`), Antigravity Desktop/IDE/`agy` CLI (`~/.gemini/{antigravity,antigravity-cli,antigravity-ide}/brain/`), Cursor IDE (`~/.cursor/projects/*/agent-transcripts/` + strictly read-only `O(log N)` `state.vscdb` enrichment), OpenCode (`~/.local/share/opencode/opencode.db` & channel `opencode-*.db`, strictly read-only two-stage indexed drain across SQLite v2/v1), Hermes (`~/.hermes/state.db` & active named profiles `profiles/<name>/state.db`, strictly read-only PK-indexed drain across SQLite v1–v35+), Pi (`~/.pi/agent/sessions/` tree-structured JSONL, interactive `!`/`!!` shell commands, `codemode` nested calls, and native `mcp.json` wrapping), and unified project `.log` discovery all share strictly bounded non-recursive `kqueue` watches (with all 5 JSONL session parsers multiplexed onto one lazy `RecommendedWatcher`, verified well below stock macOS `ulimit -n 256`, `0` idle session/DB read handles, `0` wasted watcher FDs when dormant, and single-primary watcher ownership across concurrent windows), with instant `a` toggling between This Project and All Projects.
- **Real Local Security:** IPC uses a `0600` Unix domain socket (shared across multiple `tt watch` windows via UDS subscribe with automatic primary promotion; zero open loopback TCP ports by default). `--web` binds ephemeral `127.0.0.1:0`, enforces a 30s single-use `/auth?t=...` token exchanged via same-origin `200` meta-refresh into an `HttpOnly; SameSite=Strict` cookie (launched via a `0600` ephemeral HTML file cleaned up on use, TTL expiry, or exit—and failing closed rather than passing `?t=` in argv), enforces exact `Host`/`Origin` + strict CSP, pushes live updates over SSE (with a 20s keepalive heartbeat), and exposes zero mutating or file-adding HTTP endpoints.
- **Event-Driven Responsive TUI & Adaptive Themes:** True async `select!` event loop (`0` idle PTY redraws), uses 100% of available width (including `160×20` IDE bottom terminals), auto-detects light vs. dark terminal backgrounds via OSC 11 + DA1 (`COLORFGBG` fallback, defaulting to Ding dark), ships curated `--theme` / `TT_THEME` presets (`auto`, `dark`, `light`, `catppuccin`, `gruvbox`, `tokyo-night`, `ansi`) plus live `t` cycling and strict `NO_COLOR` support, matches local browser time on Unix, renders real newlines and colored unified diffs, and copies scrubbed Markdown reports with `y`.

## Known Scope Boundaries (Honest Limits)

- **Claude Desktop scope:** Covers Claude Desktop's **Code** channel (`claude-desktop`) via `~/.claude/projects/`, Claude-managed worktree resolution, and `claude-code-sessions/*/*/local_*.json` manifests. Claude Desktop Chat and Cowork (`local-agent-mode-sessions/`) are deliberately ignored (non-Code stdio MCP servers can still be tapped via `tt mcp-wrap`).
- **Antigravity passive project scoping:** Antigravity's `transcript_full.jsonl` does not emit an explicit `cwd` field on `USER_INPUT`, so workspace scoping is inferred deterministically from absolute workspace file paths in tool arguments (ignoring `~/.gemini/`, `~/.agents/`, `~/.claude/`, `~/.codex/`, OS roots, and non-git `/tmp` scratch paths, while upgrading non-git fallback paths once a real Git repository is touched). Conversations that run only relative shell commands or web searches without touching a workspace path appear under `--all-projects` (press `a` in TUI).
- **Cursor IDE Layer 1 / Layer 2 & CLI scope:** Cursor IDE Layer 2 (`state.vscdb`, strictly read-only `O(log N)` `rowid` tailing) is verified against real multi-hundred-MB Cursor databases (`result.diff.chunks`, `error` JSON, `resultingWorkingDirectory`, `composerData`), while Layer 1 (`agent-transcripts/**/*.jsonl`) is schema-defensive and fixture-verified until exercised on a Cursor install emitting JSONL transcripts. Cursor CLI (`~/.cursor/chats/*/*/store.db`, Layer 3) is intentionally deferred for a future pass.
- **OpenCode scope:** Targets OpenCode v1.2+ SQLite databases (`~/.local/share/opencode/opencode.db` and channel `opencode-*.db`, both v2 `session_v2`/`session_part`/`job` and v1 `session`/`part` schemas); legacy pre-v1.2 flat-file `storage/` is intentionally excluded. `tt doctor` inspects `opencode.json`/`opencode.jsonc` MCP configs read-only; `tt mcp-wrap` rewriting for OpenCode's `"mcp"` schema is planned for Phase 2.
- **Hermes scope:** Targets Hermes SQLite WAL `state.db` (default `~/.hermes/state.db` + up to 2 active named profiles under `profiles/<name>/state.db`, dynamic v1–v35+ schema sniffing, live `Running` → terminal upserts, worktrees, and delegated subagents); rescue/quarantine fallback JSONL transcripts are out of scope. `tt doctor` inspects `config.yaml` `mcp_servers:` read-only; YAML rewriting in `tt mcp-wrap` is planned for Phase 2.
- **Pi scope:** Targets Pi (`@earendil-works/pi-coding-agent` and `@mariozechner/pi-coding-agent` / `pi-mono`) persisted tree JSONL sessions under `~/.pi/agent/sessions/` (honoring `PI_CODING_AGENT_DIR`, `PI_CODING_AGENT_SESSION_DIR`, and `settings.json` `"sessionDir"`), including native `edit` unified patches, `bash`/`powershell` exit codes & timeouts, interactive `!`/`!!` commands, `codemode` nested calls, `/fork` replay guards, and Phase 1 `tt mcp-wrap` / `tt uninstall` on `~/.pi/agent/mcp.json`. Ephemeral `--no-session` runs and ad-hoc `--session <path>` paths outside configured session roots are not auto-discovered.
- `tt mcp-proxy --url` currently proxies local/LAN `http://` Streamable-HTTP MCP servers (no TLS client is bundled in order to keep the stripped binary minimal and dependency graph lean) and strips `Accept-Encoding` so JSON/SSE frames can be tapped cleanly.
- Project log auto-discovery watches the `<= 16` newest `.log` files up to depth 4 (capped at `<= 512` visited directories, stopping at nested `.git` child repos when launched in a non-git parent, plus newly created `.log` files in root/`logs`/`log`/`tmp`/`var/log`), automatically skips broad/user roots (`$HOME`, `/`, `~/Desktop`, `~/Documents`, `~/Downloads`, `~/Music`, `~/Pictures`, `~/Movies`, `~/Library/**`, `/tmp`, `/Users`, `/Volumes`, etc.), Apple bundles (`.musiclibrary`, `.photoslibrary`, `.app`, `.xcodeproj`, etc.), and `-a` / `--all-projects` runs, and deliberately skips `.jsonl`/`.ndjson` repo data fixtures unless explicitly passed via `--add`.

## Documentation & License

- [Website & live workbench](https://tell-tail.dev/) · [Guides](https://tell-tail.dev/docs/) · [Benchmarks](docs/guides/benchmarks.md) · [Privacy & Scrubbing](docs/guides/privacy.md)
- [MIT License](LICENSE) · Created and maintained by [Matt Abrams](https://github.com/zuchka).
