# Add a source

[Install the build with directory support](COMMANDS.md#install-and-try-it)
to choose logs and agents together. For a single file or a running browser
session, skip to [Add a worker](#add-a-worker).

## Watch a project

Run `tell-tail .` in a project directory with the CLI built from this checkout.
The picker uses the directory you pass, even inside a larger Git repository.
You can also run `tell-tail ~/code/api`. Allow at least 48 columns and 14 rows.

<a id="follow-an-api-a-worker-and-codex"></a>

### Follow two logs, Codex and Pi

1. Use **↑/↓** and **Space** to check `logs/api.log` and `logs/worker.log`.
   If the worker hasn't started yet, press **a**, enter its relative path
   and press **Enter**.
2. On a Mac, check **Monitor tool calls and timing** for Codex. Under
   **This project**, check **Show Codex tools here**. Those calls can
   come from all chats using the same exporter.
3. Check **Pi · This project** for matching saved sessions. To include
   unsaved sessions and inspect Pi commands, check **Pi · inspect commands**.
   This also enables **Pi · live extension and timing**. Leave Codex
   inspection and **Remember activity** off for this example.
4. Check the four selected sources. **Now** shows what's configured.
   The checkboxes show your choices. Press **Enter**, review the changes
   across projects and press **y** to apply. **Esc** backs out of review.
   Restart Codex and reload Pi when prompted.
5. Run a tool and have your application write a line. Move between rows
   with **↑/↓**. Press **Enter** on a failure to inspect it while both
   files keep collecting. Use **←/→** to select a call. When **Private
   input available** appears, press **i** to reveal or hide the command.
   **Esc** returns to the frozen minute and **Space** goes live. Quit with **q**. The next `tell-tail .` resumes
   the four sources even with history off.

![First launch with two logs, Codex and Pi selected and just Pi inspection enabled](guides/screens/agent-picker.png)

### Picker keys

| Key | What happens |
| --- | --- |
| ↑/↓ and Space | Move and toggle a setting or source. New sources start unchecked. |
| Home / End, PgUp / PgDn | Jump to the top or bottom, or move a page at a time. |
| v | On a configured Mac exporter or observer, check delivery and the age of the most recent real result. |
| r | Stage a restart and repair of the owned Mac collector. Press again to undo the proposal. |
| i | On the OpenCode row, allow or hide private command previews in this project. |
| c | Clear this project's sources. Capture settings stay as they are. |
| a | Type a project-relative path, including a file that will be created later. |
| Enter | Save the project and watch. If you changed Mac settings, review them first and press **y** to apply. |
| w | Watch once without saving. Undo pending Mac settings first. |
| Esc | Back out of a review or leave the picker without saving. |
| s in live Watch | Reopen settings and scan for new files and agents. Press **Esc** to return to the same live view. |
| q | Quit. |

The next `tell-tail .` starts Watch with the saved list. Press **s** to
change it. You can also go straight to the picker with `tell-tail . --choose`.
Watch starts at the end of existing files. A missing file waits for its first
line. **a** in the picker adds to the list you can save. **a** directly
in Watch adds a file for this run. Saving from the picker starts fresh
readers. **Esc** returns to the existing readers without restarting them.

<a id="what-do-the-three-settings-do"></a>

### Which settings apply across projects?

On macOS, the standard build shows the current settings under **Now**.
The checkboxes show your proposed choices. A checked row with **Off**
under **Now** means the change is waiting for your confirmation. These
settings apply across projects and persist when Watch closes. The picker
reads them again each time it opens. The first two rows control Codex.
Other detected clients have named rows for their own timing and inspection.
History is shared across all sources reaching the collector.

| Setting | What changes |
| --- | --- |
| **Monitor tool calls and timing** | Codex sends tool names, reported results and durations to a local background service. Turning this off stops Codex inspection. Other observers keep the service running. |
| **Inspect commands and nested calls** | Adds a trace exporter for linked calls and allows local inspection of available command inputs and chat names. Selecting this also selects tool monitoring. Inputs may be sensitive. [Inspection limits](PLUGIN-TRACING.md#local-call-inspection) |
| **Remember activity for 7 days** | A running collector saves tool and MCP summaries on this Mac, up to 100 MiB by default. Prompts, commands, outputs and chat titles are excluded. Custom limits are preserved. Turning this off stops new writes and leaves existing history in place. |

Under **This project**, select **Show Codex tools here** to include calls
in this view. First-time setup selects it for you. You can hide calls in a
project while keeping capture on for other projects. Saving your source
list works with history off.

Restart Codex once when the picker asks you to reload exporter changes.
Changing inspection restarts the collector and clears its live view.
Changing history alone takes effect without restarting Codex or the collector.
A running desktop collector writes history. Selecting history by itself
doesn't start one or archive project log lines. The terminal shows live
activity. Use [Saved history](DESKTOP-ACTIVITY.md#saved-reliability-history)
in the collector's browser view to revisit older evidence.

### What is discovered?

The picker looks for regular `.log`, `.jsonl` and `.ndjson` files down to five
subdirectory levels. It checks names and file identities without reading
the log bodies. It skips hidden names, symlinks, `node_modules`, `target`,
`vendor`, `dist`, `build`, `__pycache__` and `venv`. Paths to the same file
appear once. It checks at most 8,192 entries and lists up to 256
candidates. **Partial** means a limit or a read error affected coverage.
Use **a** to enter a missed path, including a different extension such as
`run/server.out`. Use a path below the project root without symlinks or
`..`. Choose up to 16 files. New candidates always start unchecked. Numbered and compressed rotations are outside the default
search. Selected paths follow replacement and truncation. Press **s** to
discover new filenames.

On macOS Tell-Tail checks for [supported desktop logs](MCP.md#supported-sources)
under `~/Library/Logs/com.openai.codex` and `~/Library/Logs/Claude`.
The default Mac build can configure tool capture before a desktop log
appears. Linux and reduced builds support project files, saved Pi sessions
and the OpenCode v2 reader. They do not manage a macOS login service.
Use a supported log directory with the [MCP reader](MCP.md) for server
diagnostics on Linux.

### Where are the choices saved?

Tell-Tail saves relative file paths, selected clients, scope and the
OpenCode inspection choice. Each canonical project path gets a separate private settings file in
`~/Library/Application Support/Tell-Tail/projects` on macOS or
`$XDG_CONFIG_HOME/tell-tail/projects` on Linux (default
`~/.config/tell-tail/projects`). Nothing goes in the checkout. The saved list
contains no log lines, chat text, credentials, read offsets or metrics.
Two worktrees have separate lists. Moving a directory gives it a new list.
Changing the list leaves the [browser's saved files](LOG-SOURCES.md#saved-settings-and-limits)
alone. Opening a project doesn't register it for [history attribution](DESKTOP-ACTIVITY.md#workspace-context-and-codex-cli-history)
or import Codex CLI sessions.

### What do I need to install?

| What you want | What you need |
| --- | --- |
| Project logs or piped output | The Tell-Tail CLI alone. No account, plugin or background service. |
| Codex Desktop and Claude Desktop MCP events | On macOS, choose each client's existing logs. Tell-Tail follows supported server events as they arrive. No exporter or server wrapper. |
| Codex, Claude Code or live Pi results, command inspection or history | Choose the settings above in the macOS picker. No additional installation or setup commands are needed. |
| A panel beside a chat | The optional [desktop plugin](PLUGIN-TRACING.md#install-the-desktop-plugin). The terminal works independently. |

Codex includes the OpenTelemetry exporter. Tell-Tail configures authenticated
local delivery to its own receiver and runs it as a macOS login service.
There is no separate OpenTelemetry Collector, cloud backend or per-plugin
installation. A **?** means Tell-Tail couldn't verify that setting.
Tell-Tail leaves third-party and edited exporters untouched.

**Codex and desktop MCP logs cover all local chats.** Claude Code results
can span projects. A saved list controls visibility. Rows labeled **This
project** require independent evidence such as a matching session directory.
A nearby failure alone cannot establish a link. The tool feed depends on exported results. Starts, cancellations,
subagents and every provider error are not guaranteed. Claude Desktop MCP
events do not include Claude Code sessions. [Coverage](PLUGIN-TRACING.md#verified-scope)

If an older collector needs an update, the picker asks you to review it
before restarting collection and clearing the live view. An offline collector
leaves selected files running. Once it is available, press **s** followed by
**Enter** to reconnect. [Troubleshoot collection](OPERATIONS.md)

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
| `tell-tail .` | Saved project files and selected desktop activity in a terminal | Press **s** while live to reopen [project settings](#watch-a-project). |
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

### Agent discovery in the development build

The picker checks familiar application bundles, executable file metadata
and settings locations. It limits the search to 48 binary directories and
waits up to 350 ms. A stale settings file or Pi session directory can outlive
the executable. Neither proves activity. Discovery runs no agent commands,
reads no transcripts and makes no network requests. A direct file or pipe
skips this inventory. The [validation record](VALIDATION-AGENTS.md) tracks
which capture paths have been tested with a real client.

The development picker reads v1 lists and writes v2 on save. New agent
entries include their scope. A missing installation can stay selected while
you reconnect it. Cancel and Watch once leave the original bytes intact.
Conflicting edits, duplicate selections and newer formats are preserved
and reported instead of being overwritten.

Press **v** on a configured agent to test local delivery. The result also
shows whether that agent has sent a tool result since the collector started.

Codex CLI and Desktop can share one exporter in the same configuration
home. Choosing Codex keeps its all-chats scope. A custom `CODEX_HOME`
selects the client configuration to review.

### Claude Code

Select **Claude Code · All projects** to stage local tool monitoring.
Review the machine-wide change with Enter and confirm with **y**. Restart
Claude Code so a fresh process reads the user settings. The logs contain
no verified local project root on the tested CLI. Hiding the project row
keeps delivery active. Clear the Claude Code timing setting to remove it.
Existing telemetry destinations and managed setups are left alone.

A local Claude Desktop **Code** runtime and the CLI share one Claude Code
row. Code tab delivery remains unverified. A remote SSH or cloud session
can resolve loopback on another host. Tell-Tail provides no relay.
Chat and Cowork are outside this integration.

### Pi

Select **Pi · This project** for bounded reads of the latest saved sessions.
Only matching session headers qualify. Older results stay historical.
On macOS the optional live extension covers unsaved sessions as well.
It uses the shared collector even if Codex is off. Reload Pi after adding
or removing the extension. Pi's install telemetry setting is unrelated.

### Cursor and Grok Build candidates

This checkout distinguishes the editor or Agents Window from the Grok
Build terminal UI. Both adapters are **fixture only**. Neither client was
installed on the validation Mac. A legacy Cursor terminal by itself does
not establish support for a Grok configuration. The terminal also reads
compatible Cursor and Claude hook files. Tell-Tail checks the event
surface to avoid forwarding an editor event a second time.

The [editor hook reference](https://cursor.com/docs/agent/hooks) describes
camelCase events in a versioned user file. The
[terminal reference](https://docs.grok.com/build/features/hooks) describes
PascalCase events in user hook files and trust for project hooks. No project
hook, trust grant, enterprise export or public endpoint is required here.

### OpenCode

Choose **OpenCode · This project** in the same picker. Watch attaches
read-only to an existing authenticated local v2 service. Discovery never
launches OpenCode. A missing or incompatible service leaves the row offline
and the file readers running. The reader retries and reconciles recent
assistant tool states after a restart. Earlier messages stay historical.
The selected canonical directory and service project ID must both match.

On the OpenCode project row, **i** selects local command inspection.
**Enter** remembers that choice with the project. **w** uses it once.
**i** again turns previews off. They are bounded, visible in terminal
Inspect and never written to the shared history. Deselect the source to
stop the reader. There is no service configuration to undo.

For a long review on a compact terminal, scroll with **↑** and **↓** or
jump with **Home** and **End**. The confirmation keys stay visible.
**Esc** returns to the staged choices without writing settings.
