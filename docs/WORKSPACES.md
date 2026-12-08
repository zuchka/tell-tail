# Add a source

These examples use the [0.7.0 monitor](COMMANDS.md#install-and-try-it). Each
launch owns its inputs. Older 0.6.0 builds have a Logs / AI Activity switch.

## Watch a project

Run `tell-tail .` in a project directory with the CLI built from this checkout.
The picker opens in your terminal. You can also pass a directory such as
`tell-tail ~/code/api`.

| Key | What happens |
| --- | --- |
| ↑/↓ and Space | Move and toggle individual sources. Desktop sources start unchecked. |
| c | Clear the selection. |
| a | Type a project-relative path, including a file that will be created later. |
| Enter | Remember these sources for this directory and open Watch. |
| w | Watch once without changing the saved list. |
| q or Esc | Leave the picker without saving. |

The next `tell-tail .` starts Watch with the saved list. Use
`tell-tail . --choose` to discover new files, add agents or change the list.
Watch starts at the end of existing files. A missing file waits for its first
line. Changes made inside live Watch last until you quit.

### What is discovered?

The picker looks for regular `.log`, `.jsonl` and `.ndjson` files down to five
subdirectory levels. It skips hidden entries, symlinks and common dependency
and build directories. It checks at most 8,192 entries and lists up to 256
candidates. **Partial scan** means a limit or a read error affected coverage.
Use **a** to enter a missed file. Up to 16 files start checked. Numbered and
compressed rotations are outside the default search. Selected paths follow
replacement and truncation. New filenames need another scan.

Tell-Tail saves only the relative file paths and the desktop sources you
choose. Each canonical project path gets a separate private settings file in
`~/Library/Application Support/Tell-Tail/projects` on macOS or
`$XDG_CONFIG_HOME/tell-tail/projects` on Linux (default
`~/.config/tell-tail/projects`). Nothing goes in the checkout. The saved list
contains no log lines, chat text, credentials, read offsets or metrics.

### What do I need to install?

| What you want | What you need |
| --- | --- |
| Project logs or piped output | The Tell-Tail CLI alone. No account, plugin or background service. |
| Codex Desktop and Claude Desktop MCP events | On macOS, choose each client's existing logs. Tell-Tail follows supported server events as they arrive. No exporter or server wrapper. |
| Codex tool names, reported outcomes and durations | Select **Codex tools**. On first setup, review the prompt and press **y** to enable capture, then restart Codex once. This runs `tell-tail tracing enable`. |
| Linked calls, chat names and local command inspection | Optional `tell-tail tracing upgrade --inspect-calls` on an existing installation. This adds a trace exporter and can expose private command inputs. Restart Codex when changing exporter settings. [Inspection limits](PLUGIN-TRACING.md#local-call-inspection) |
| A panel beside a chat | The optional [desktop plugin](PLUGIN-TRACING.md#install-the-desktop-plugin). The terminal works independently. |
| Investigations across restarts | Optional `tell-tail history enable` stores bounded local evidence. Saved source choices work without history. |

Codex already includes the OpenTelemetry exporter. Tell-Tail configures
authenticated local delivery to its own receiver and runs it as a macOS
login service. There is no separate OpenTelemetry Collector, cloud backend
or per-plugin installation. Existing third-party exporter settings are
preserved. Closing Watch, choosing **w** or deselecting tools leaves capture
running. To stop it, use `tell-tail tracing disable` and restart Codex.

**Desktop activity covers all local chats.** Choosing a project limits the
files. It cannot establish which project caused a tool call or a server
failure. The tool feed depends on exported results. Starts, cancellations,
subagents and every provider error are not guaranteed. Claude Desktop MCP
events do not include Claude Code sessions. [Coverage](PLUGIN-TRACING.md#verified-scope)

If tools are missing, check `tell-tail tracing status`. A collector from
before the shared monitor needs `tell-tail tracing upgrade` using the new
binary. This restarts collection and clears the in-memory view. An offline
collector leaves selected files running. Run `tell-tail .` again after the
collector is available. [Troubleshoot collection](OPERATIONS.md)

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

In the terminal, [choose logs and agents together](#watch-a-project).
For a browser session, start the agent collector first and add the files
in **Sources**. For a practice session, run `tell-tail ai --demo --open` and add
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
