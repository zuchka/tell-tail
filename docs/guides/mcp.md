# MCP Proxy & Wrapping

Tell-Tail transparently taps **any** stdio or local Streamable-HTTP MCP server—capturing real JSON-RPC tool names, scrubbed arguments, responses, tool errors (`isError: true` / JSON-RPC errors), stderr diagnostics, and exact round-trip latency.

## Wrap a stdio MCP server in config (recommended)

`tt mcp-wrap` performs a **key-scoped, reversible** edit on a single named server inside `.mcp.json`, `claude_desktop_config.json`, or `~/.codex/config.toml`—leaving every other server and unrelated setting untouched:

```sh
# Wrap one server in Codex TOML
tt mcp-wrap --config ~/.codex/config.toml --server github

# Or in JSON (.mcp.json / claude_desktop_config.json)
tt mcp-wrap --config ~/.mcp.json --server postgres --project /path/to/repo

# Revert cleanly at any time
tt mcp-wrap --config ~/.codex/config.toml --server github --unwrap
```

Restart the host client after wrapping so it launches the server through `tt mcp-proxy`.

## Run the proxy directly

### Stdio MCP server

```sh
tt mcp-proxy --name github -- npx -y @modelcontextprotocol/server-github
```

`tt mcp-proxy` forwards `stdin`/`stdout` bytes verbatim (zero framing distortion) and enqueues scrubbed events asynchronously over the `0600` UDS socket (with lazy SQLite fallback if `tt watch` isn't running) so logging never stalls MCP traffic.

### Local Streamable-HTTP MCP server

```sh
tt mcp-proxy --name local-api --url http://127.0.0.1:8080/mcp --listen 127.0.0.1:8081
```

Point your MCP client at the local proxy URL (`http://127.0.0.1:8081`). `tt mcp-proxy` taps both JSON and SSE MCP responses while stripping `Accept-Encoding` so compressed frames never blind the parser.

> **Honest limit:** `tt mcp-proxy --url` currently proxies local/LAN `http://` endpoints only (no TLS client is bundled in order to keep the stripped binary minimal and dependency graph lean).

## Check wrapped MCP configs

```sh
tt doctor
```

`tt doctor` lists detected MCP config files and reports how many servers are currently wrapped (`wrapped/total`) without modifying any file.
