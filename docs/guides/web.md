# Web UI & Local Security

Tell-Tail opens **zero TCP ports by default**. Multiple `tt` terminals share a single `0600` Unix domain socket (`tt.sock`) with automatic primary promotion when the primary exits.

## Launching the optional browser UI

```sh
tt . --web --open
tt demo --web --open
```

`--web` binds an ephemeral loopback port (`127.0.0.1:0`) serving one embedded vanilla ES-module single-page app (`index.html`, `app.mjs`, `style.css`, `logo.svg`, `favicon.svg`) with zero external dependencies and real-time Server-Sent Events (SSE) push.

## Authentication & hardening model

Every `--web` launch is fail-closed from first byte:

1. **Single-use 256-bit launch token (`30s` TTL):** Generated from OS entropy (`getrandom`).
2. **Private `0600` launcher HTML:** `--open` writes an owner-only temporary meta-refresh file (`tt-open-*.html`) so the secret `?t=...` token is never passed in `open` / `xdg-open` process arguments (`ps aux`). The file is deleted immediately on redemption, TTL expiry, or process exit. If creating the file fails, `tt` fails closed and prints the URL instead of leaking argv.
3. **`HttpOnly; SameSite=Strict` session cookie:** `/auth?t=...` validates the token in constant time, burns it permanently, sets a separate 256-bit `tt_session` cookie, and returns a same-origin `200 OK` meta-refresh to `/`.
4. **DNS rebinding & CSRF protection:** Exact `Host` header verification (`127.0.0.1:<port>`) and exact `Origin` verification on every request.
5. **Strictly `GET`-only:** All non-`GET` methods return `405 Method Not Allowed`. There are zero file-adding, config-editing, or mutating HTTP endpoints.
6. **Strict CSP & `no-store`:** `default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; img-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'` with `Cache-Control: no-store` and `Referrer-Policy: no-referrer`.

## Features in the browser UI

- **Adaptive source rail:** Filter by any agent, MCP server, process, or `.log` file—graphite (`#121713`) with coral error counts in dark mode, or warm sage-stone (`#ECEEE8`) with semantic category dots and Signal Red (`#C72634`) error counts in light mode.
- **Live FTS5 search:** Query across summaries, commands, diffs, MCP payloads, and stack traces.
- **All projects / Failed only / Freeze toggles:** Freeze holds the stream steady while background ingestion continues; **Go live** resyncs seamlessly (SSE supports `Last-Event-ID` replay + 20s keepalive heartbeat).
- **Light / Dark theme toggle** (honors explicit `--theme light` / `--theme dark`, otherwise auto-follows `prefers-color-scheme: light` with zero dark flash, and keeps manual toggles across reloads within the current ephemeral `--web` session) & **Copy scrubbed report** (`Markdown`).
