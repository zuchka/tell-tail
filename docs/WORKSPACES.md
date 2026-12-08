# Add a source

These examples use the [source build](COMMANDS.md#install-and-try-it). Each
launch owns its inputs. Published 0.6.0 builds have a Logs / AI Activity switch.

## Add a worker

Start with `tell-tail app.log`. While live, press `a` and enter the path
to `worker.log`. You can also start both together.

```sh
tell-tail app.log --add-source worker.log
```

In the browser, run `tell-tail app.log --open` and choose **Sources → Add log file**.
Paste the worker’s absolute path and press Enter. Each file now has
its own row. Write a complete line to the worker and check that its count
changes. Select the worker to see its recent activity. Other inputs keep
their place.

In a standalone run, added files last for this session. Press `q` in the
terminal monitor or Ctrl+C in the launching shell for a browser run.
Closing a tab leaves the process running. A managed collector can save file
settings. [File controls, limits and privacy](LOG-SOURCES.md)

## Choose the first input

| Start here | What you see | Where to look next |
| --- | --- | --- |
| `tell-tail app.log` or `my-app 2>&1 \| tell-tail` | One file or pipe fills the terminal | Enter inspects the selected error. Press `a` in live Watch to add a file. |
| `tell-tail app.log --open` | The same minute in the browser | Select a mark or preview and expand **Measurements and parsing**. |
| `tell-tail --demo --output web --open` | A labeled synthetic log stream | Inspect an error and watch the quiet interval. |
| `tell-tail desktop --open` | macOS unified logs or the Linux system journal | Choose **Inspect → Measurements and parsing** for stream metrics. |
| `tell-tail ai --open` or a managed collector | Available tool and MCP evidence, or desktop counts while waiting | Use [Find activity](WEB-DASHBOARD.md#find-activity) for calls, server, connection and desktop events. Check coverage and trace setup in **Sources**. |
| `tell-tail mcp --open` | MCP servers and any supported, enabled tool results | Inspect a failed start for a matching Ready. **MCP diagnostics** opens the longer timeline. |
| Codex side panel | Retained calls for the adjacent chat | **Inspect** stays in that scope. **All desktop activity** explicitly widens it. |
| `tell-tail incident open FILE` | A read-only snapshot of a single exported investigation | Follow a measurement to its evidence. The original collector can stay off. |

## Combine files with agent activity

Start an agent collector first. A standalone file run cannot absorb a separate
collector. For a practice session, run `tell-tail ai --demo --open` and add
the two files above. The tool and server events are synthetic. Files you
select are real. For the terminal equivalent, use
`tell-tail ai --demo --output tui --add-source app.log --add-source worker.log`.
To view an existing compatible collector without starting another reader,
[attach to its dashboard port](MONITORING.md#attach-to-a-running-collector).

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
- `/activity` opens the live timeline on an AI collector. **Find activity →
  Full timeline** opens it separately from your frozen search. On a file or pipe
  server the bookmark opens just the **Sources → How to add agent activity**
  instructions. It requests no log data. Choose **Monitor** to see the live
  input or **Log diagnostics** for charts. From Watch or Inspect, expand the
  same instructions in Sources. Esc keeps the current selection. Opening
  the instructions starts no collector and enables no tracing.
- `/mcp` opens server diagnostics on collectors. An MCP-only collector
  keeps its focused reader at `/activity` too. Existing investigation
  filters and pinned evidence links still work on the serving collector.
- `/activity/reliability` offers per-tool and per-server evidence on AI
  collectors. **Workspace** here means a registered project directory.
  [Project filters and CLI history](DESKTOP-ACTIVITY.md#workspace-context-and-codex-cli-history)

## Input boundaries

**Sources** shows current inputs, even while Inspect is frozen. Add a
[local file](LOG-SOURCES.md) by path. Standalone
file and pipe sessions forget additions on exit. Managed installations save
the configuration locally. The dialog states which applies. Navigating
between pages keeps collection running and never enables tracing, scans
other ports or joins independent monitors.

**Sources → Desktop log counts** uses the existing desktop followers. These
counts include complete record contents, including imported history at
receipt time, and exclude oversized or unfinished records. Mirrored physical
records count separately here. MCP investigations can deduplicate them.
Desktop log bodies are discarded after classification. File and stdin
sessions keep their bounded error previews and physical byte counts.

Browser appearance preferences use `tell-tail-preferences` on the local
origin. The file selection travels in the URL. Neither setting controls
the collector's persistent registry. The [0.6.0 validation record](VALIDATION-WORKSPACES.md)
describes the previous navigation.
