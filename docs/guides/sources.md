# Watch a project

Run this in the directory where your project writes its logs.

```sh
tell-tail .
```

The picker finds `.log`, `.jsonl` and `.ndjson` files in the project. New files and agents start unchecked. Select up to 16 files. Use **↑/↓** to move, **Space** to toggle a row and **c** to clear the project selection. On macOS you can also choose desktop events.

<a id="follow-an-api-a-worker-and-codex"></a>

## Follow two logs, Codex and Pi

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
   files keep collecting. **Esc** returns to the frozen minute and
   **Space** goes live. Quit with **q**. The next `tell-tail .` resumes
   the four sources even with history off.

![First launch with two logs, Codex and Pi selected and just Pi inspection enabled](screens/agent-picker.png)

## Change the list later

The next `tell-tail .` resumes the saved list. Press **s** in live Watch to discover new files and agents or change settings. **Esc** cancels and returns to the same session. **Enter** saves the new list and starts fresh readers at the ends of the files.

Use **w** in the picker to try a source list once. If you changed capture settings, undo those changes first. [Discovery limits and storage](workspaces.md#what-is-discovered)

<a id="add-a-worker"></a>

Already have a single file open? Here's how to add a worker for this run.

An older collector can still serve the original Codex feed. If a selected
agent is offline, the file rows continue updating. Open **s** to check
settings and press **Enter** to retry the connection.

## Follow two files

From live Watch in a terminal, press **a**, enter the worker’s path and press Enter. Or start both files together.

```sh
tell-tail app.log --add-source worker.log
```

In a browser run `tell-tail app.log --open`. Choose **Sources → Add log file**, paste the absolute path to `worker.log` and press Enter. The filename becomes the label. Give it a different name if two files share one. By default Tell-Tail waits for new entries.

![Sources lists the original API log and the worker added by path](screens/file-controls.png "In this example the launch command owns api.log. Pause source stops reading worker.log in every tab. Freeze holds only your display.")

Close **Sources** and wait for the next complete worker line. Check that its count changes. Use ↑/↓ to change focus while the list stays live. Press Enter to inspect the selected source. A standalone run remembers additions until you quit with **q** or stop Tell-Tail with Ctrl+C. A managed collector can save [file settings](log-sources.md#saved-settings-and-limits).

## Read a quiet row

These synthetic examples combine two files with tool results and server events. Each layout shows the same measurements. The terminal places the selected evidence below the sources.

![Four sources in a 48 by 14 terminal with three API errors and a quiet worker](screens/sources.png "The worker last wrote 47 seconds ago. Select it and check that the reader is still following the file.")

![Four aligned strips in an 80 by 24 terminal with the selected API log below](screens/sources-wide.png "The worker is still connected. Compare the strips for timing, then inspect each source for evidence.")

In a wide browser, select a source on the left. In a narrow panel, select one above the details.

![Two files, Codex and an MCP server beside the selected API log](screens/watch-4.png "The API logged three errors. Codex recorded one failed call. The timing suggests where to look next, without establishing a cause.")

![A narrow browser stacks the four sources above the selected file and timeout previews](screens/narrow-4.png "At 360 pixels the order stays fixed. Back keeps this snapshot frozen until you choose Go live.")

Select the failed interval and check the highlighted source before comparing records. Press **Back** to keep the other rows at the same moment. **Go live** resumes updates.

![One selected API timeout beside the frozen source list](screens/inspect-4.png "Inspect keeps the worker, tool and server in view. The selected request belongs to the API log.")

## Combine files and tools

For a saved terminal project, use [the picker](#follow-an-api-a-worker-and-codex) above. For the browser, start from an agent collector and add the files in **Sources**. The browser and terminal save their lists separately.

Already watching a file or pipe in a browser? Expand **Sources → How to add agent activity**. You can read the commands while the file keeps flowing. Press Esc to return to the same view. If you were inspecting an error, it stays selected.

If you already enabled managed capture, open its dashboard and add the two files there. For a practice run with synthetic agent events, use the demo.

```sh
tell-tail ai --demo --open
```

For a terminal, run `tell-tail ai --demo --output tui --add-source app.log --add-source worker.log`. The demo generates agent events. Files you supply are real. The exact events will differ from the illustrations.

To see a running collector in a terminal, use `tell-tail --attach 8765` with its actual dashboard port. This read-only view covers the entire collector. Press **q** to detach.

## Watch the operating system

Run `tell-tail desktop` or `tell-tail desktop --open`. On macOS this reads new unified log events. On Linux it follows the system journal. Check that entries arrive when the system logs an event. This foreground run keeps counters and recent errors in memory. Stop it with Ctrl+C.

## Pi saved sessions

In this checkout, select Pi under **This project** to follow local saved
results. The reader checks each session header against the selected project.
It follows the Pi home, session directory environment override and absolute
or home-relative user session directory. A one-off client flag may point
elsewhere. Unsaved sessions produce no file. Watch checks up to 32 recent
files and 128 KiB per tail and marks incomplete coverage partial.

On macOS, **Pi · live extension and timing** adds a bundled read-only
observer to Pi's user extensions. Reload Pi after confirming. It follows
starts, progress and finalized calls, including unsaved sessions. A tool
can finish preflight with an error before executing. Missing execution
time stays unknown. No package install is needed.

[Watch tool calls →](watch.md) [Check an MCP server →](servers.md)
{ .next }
