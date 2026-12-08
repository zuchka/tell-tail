# One monitor for local sources

This guide describes the source build. Published 0.6.0 builds have a
Logs / AI Activity switch. In this checkout, open Tell-Tail beside your
code and choose the source you want to watch. Each launch owns its inputs.

| Start here | What you see | Where to look next |
| --- | --- | --- |
| `tell-tail app.log` or `my-app 2>&1 \| tell-tail` | One file or pipe fills the terminal | Enter inspects the selected error. Press `a` in live Watch to add a file. |
| `tell-tail app.log --output web --open` | The same minute in the browser | Select a mark or preview. **Log diagnostics** opens parsing and charts. |
| `tell-tail --demo --output web --open` | A labeled synthetic log stream | Inspect an error and watch the quiet interval. |
| `tell-tail desktop --open` | macOS unified logs or the Linux system journal | **Log diagnostics** shows the metrics for this stream. |
| `tell-tail ai --open` or a managed collector | Available tool and MCP evidence, or desktop counts while waiting | **More** leads to coverage, trace setup, activity, problems, saved history and export. |
| `tell-tail mcp --open` | MCP servers and any supported, enabled tool results | **More** leads to server diagnostics, desktop counts and trace setup. |
| Codex side panel | Retained calls for the adjacent chat | **Inspect** stays in that scope. **All desktop activity** explicitly widens it. |
| `tell-tail incident open FILE` | A read-only snapshot of a single exported investigation | Follow a measurement to its evidence. The original collector can stay off. |

## Watch and Inspect

The [terminal](MONITORING.md#one-file-or-pipe-at-48--14) uses a bottom dock.
The [browser](WEB-DASHBOARD.md#live-monitor) gives a single input the full
width. With several inputs, select a source on the left or above the detail
at narrow widths. Moving focus keeps the view live. Inspect pins the view
while intake continues. Back or Esc returns to the same frozen view. Choose
**Go live** or press Space to catch up.

## Existing links

- `/` and `/monitor` open Watch on live servers. Explicit trace replay and
  saved investigation queries open the corresponding reader.
- `/logs` opens log diagnostics. `/logs?source=ID` and `/monitor?source=ID`
  select a configured file within that server. A missing file registration
  produces an unavailable state. The link never creates a follower.
- `/activity` opens the timeline on an AI collector. On a file or pipe
  server it explains how to start a separate agent session. Find those
  instructions in **Manage sources → How to add agent activity**.
- `/mcp` opens server diagnostics on collectors. An MCP-only collector
  keeps its focused reader at `/activity` too. Existing investigation
  filters and pinned evidence links still work on the serving collector.
- `/activity/reliability` offers per-tool and per-server evidence on AI
  collectors. **Workspace** here means a registered project directory.
  [Project filters and CLI history](DESKTOP-ACTIVITY.md#workspace-context-and-codex-cli-history)

## Input boundaries

**Manage sources** adds a selected [local file](LOG-SOURCES.md). Standalone
file and pipe sessions forget additions on exit. Managed installations save
the configuration locally. The dialog states which applies. Navigating
between pages keeps collection running and never enables tracing, scans
other ports or joins independent monitors.

**More → Desktop log counts** uses the existing desktop followers. These
counts include complete record contents, including imported history at
receipt time, and exclude oversized or unfinished records. Mirrored physical
records count separately here. MCP investigations can deduplicate them.
Desktop log bodies are discarded after classification. File and stdin
sessions keep their bounded error previews and physical byte counts.

Browser appearance preferences use `tell-tail-preferences` on the local
origin. The file selection travels in the URL. Neither setting controls
the collector's persistent registry. The [0.6.0 validation record](VALIDATION-WORKSPACES.md)
describes the previous navigation.
