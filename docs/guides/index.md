---
title: Start here
hide: [toc]
---

# You tail your logs. Now tail every agent.

**`tail -f` and local SQLite flight recorder for coding agents, MCP servers, and local app logs.**

Install `tt`, open a terminal in any project directory, and run:

```sh
tt
```

Bare `tt` (or `tt .`) launches the responsive Watch TUI scoped to your current repository—or automatically in **All Projects** mode (with zero home-directory log crawling) when run from `$HOME` or `/`. Run `tt -a` (`--all` / `--all-projects`) from anywhere for the universal all-projects view without scanning cwd for logs. Tell-Tail passively watches **Codex (CLI & Desktop)**, **Claude Code & Claude Desktop (Code)**, **Antigravity (Desktop, IDE & `agy` CLI)**, **Cursor IDE**, **OpenCode (CLI, TUI & Desktop)**, **Hermes (CLI, TUI, Desktop & Gateway)**, **Pi (`pi-coding-agent`)**, wrapped **MCP servers**, and local **`.log`** files—with zero global config mutations and zero open TCP ports.

## Try synthetic data first

Run the built-in `:memory:` demo with zero disk writes:

```sh
tt demo
tt demo --web --open
```

The demo seeds realistic synthetic events from Codex, Claude Code, Claude Desktop, Antigravity, Cursor, a GitHub MCP server, and `api.log`—including multiline shell commands, colored unified diffs, a denied `.env` edit, a `403` MCP tool error, and an HTTP `504` stack trace with secrets automatically redacted.

## Essential keys in Watch

| Key | Action |
| --- | --- |
| `↑` / `↓` or `j` / `k` | Select event (live inspector updates immediately) |
| `J` / `K` | Scroll inspector body |
| `Tab` | Cycle inspector tabs (`All`, `Input/Diff`, `Output/Err`) |
| `/` | Live FTS5 search across summaries, commands, diffs, and errors |
| `f` | Toggle failed & denied events only |
| `s` | Cycle source filter |
| `a` | Toggle **This Project** ↔ **All Projects** live |
| `Space` | Freeze / resume live stream (ingestion continues in background) |
| `t` | Cycle TUI theme live (`dark`, `light`, `catppuccin`, `gruvbox`, `tokyo-night`, `ansi`) |
| `y` | Copy scrubbed Markdown report for the selected event |
| `q` | Quit cleanly |

## Next steps

- [Install `tt`](install.md) (shell installer, Homebrew, Cargo, or source build)
- [Supported agents & honest limits](agents.md)
- [Tap MCP servers with `tt mcp-wrap` and `tt mcp-proxy`](mcp.md)
- [Query, pipe, and wrap CLI workflows (plus the bundled Agent Skill)](cli.md)
- [Secret scrubbing & local security](privacy.md)
