# Repository Guidelines — Tell-Tail (`tt`)

## Architecture & Scope

Tell-Tail (`tt`) is a single-binary local flight recorder and real-time `tail -f` for coding agents (Codex, Claude Code & Desktop Code, Antigravity, Cursor IDE, OpenCode, Hermes, Pi), MCP servers, and local app logs.

- **Living agent adapter specs:** Every new coding-agent harness follows `docs/specs/AGENT_ADAPTER_SPEC.md` plus a per-agent spec in `docs/specs/<agent>.md` (e.g., `docs/specs/opencode.md`, `docs/specs/hermes.md`, `docs/specs/pi.md`). Keep both in sync as adapters evolve.

- **One canonical model, one store:** `src/event.rs` → `src/scrub.rs` → `src/store/` (SQLite WAL + FTS5, `0600` in `0700` dir, 7d / 256 MiB or `--ephemeral` `:memory:`). Never introduce shadow caches or duplicate state stores.
- **Scrub, don't amputate:** Capture real multiline commands, colored unified diffs, MCP JSON-RPC payloads, exit codes, and stack traces; scrub deterministically via `src/scrub.rs` before writing to SQLite or clipboard.
- **Zero-mutation passive discovery & FD safety:** Never use `RecursiveMode::Recursive` on macOS `kqueue`. Keep total watcher FDs well below stock macOS `ulimit -n 256` and hold `0` idle session/DB file handles.
- **Real local security:** IPC uses a `0600` Unix domain socket (zero open TCP ports by default). Optional `--web` binds ephemeral `127.0.0.1:0`, exchanges a single-use 30s 256-bit `/auth?t=...` token via `0600` launcher HTML into an `HttpOnly; SameSite=Strict` cookie, enforces exact `Host`/`Origin` + strict CSP, and serves strictly `GET`-only routes.
- **Design system:** Keep Tell-Tail's upright-hook cat-tail mark (`web/logo.svg`, `web/favicon.svg`) and Ding's graphite/ivory/green/violet/amber/coral tokens (`site/assets/tokens.css`, `docs/DESIGN.md`, `src/tui/theme.rs`). Never rely on color alone; preserve `NO_COLOR` and keyboard access.

## Verification Commands

```sh
cargo fmt --check
cargo clippy --all-targets --locked -- -D warnings
cargo clippy --all-targets --no-default-features --locked -- -D warnings
cargo test --locked
cargo test --no-default-features --locked
```

Website & docs live in `site/` and `docs/guides/` inside this repository:

```sh
cd site && npm run build && npm test && npm run check:browser
```
