# Watch AI tool calls { #watch-your-ai-coding-agent-work }

Run `tell-tail .` in the directory you’re working in. If a saved project opens in Watch, press **s**. You can select agent activity alongside your logs or clear the file selection with **c** and choose agents alone.

## Choose a coding agent

| Source | What reaches Watch |
| --- | --- |
| Codex CLI and Desktop | On macOS, [enable tool results](#tracing). Chats that share the exporter can appear together. |
| Claude Code CLI | On macOS, select **Claude Code · All projects**. Confirm the user setting and restart Claude Code. The CLI can report results and durations across projects. Delivery from the Desktop Code tab remains unverified. |
| Pi | Select **Pi · This project** for saved sessions. On macOS, enable the live extension for unsaved work and reload Pi. [Compare the two paths](sources.md#pi-saved-sessions). |
| OpenCode | Choose a running local v2 service. The reader checks the directory and project before showing tool state. It reconnects after a restart. |
| Cursor or Grok Build | Experimental Mac result hooks have [fixture coverage only](troubleshooting.md#cursor-hooks-show-no-results). |

An idle source and a disconnected source can both show zero recent calls.
Check the row for **Offline** or partial coverage. On a Mac, press **s**,
focus the configured observer and press **v** to compare a delivery check
with its last real result. A check contributes no calls.

Press **Enter** on an agent to freeze the minute. Use **←/→** to move
between calls. When a call offers a [private input](commands.md#reveal-one-input-in-the-terminal),
press **i** to show or hide it. **Space** resumes live Watch.

## Inspect a failed call

![Inspect for a completed Codex call with process exit 1](screens/agent-inspect.png "The host completed the call. The test process exited with code 1. This synthetic result has no duration.")

**Esc** returns to the frozen minute. **Space** goes live. The other
sources keep collecting while you inspect the call.

## See live Codex tool results { #tracing }

1. Check **Monitor tool calls and timing**. If **Now** says **On**, capture is already configured.
2. Check **Show Codex tools here** for this project. Leave [command inspection](commands.md) and [saved history](history.md) off if you only want live results and timings.
3. Press **Enter**. If prompted, review the Mac settings and press **y**. Restart Codex once after an exporter change.
4. Run a tool in Codex and check for its name, result and duration in Watch. Parallel calls can have separate rows and timings. [Missing results?](doctor.md)

Codex sends results to a local background service. Calls from other chats can appear too. To hide them in this view, uncheck **Show Codex tools here**. To stop capture across chats, uncheck **Monitor tool calls and timing**, confirm and restart Codex. Closing Watch leaves the service running. [What stays local?](privacy.md)

## Watch your own desktop

For server events, choose **Codex Desktop MCP** or **Claude Desktop MCP** in the [project picker](sources.md). These logs work without tool capture. To explore desktop events in a foreground browser session on macOS, use `tell-tail ai --open`. Stop that reader with Ctrl+C. On Linux, point Tell-Tail at a [supported log directory](mcp.md#supported-sources).

## Practice with a browser demo

Use a sample collector to find a failed tool call. It reads synthetic events and keeps the results in memory. Stop it with Ctrl+C. For the terminal, use `tell-tail ai --demo --output tui` and press Enter on the tool row.

```sh
tell-tail ai --demo --open
```

## Find one run

1. In Watch, choose **Codex** and select the failed **status** result. Inspect freezes the displayed minute while collection continues.
2. Check **Plugin**, **Execution** and **Duration**. The `demo-deploy` call failed after 194 ms. The tool supplied no separate error verdict.
3. Under **Nearby events**, choose **Same execution** to see other calls with a matching execution ID. Choose **Failures only** to narrow the list. **Back** keeps the minute frozen. **Go live** catches up.

## Compare a process exit with a log error

In this [four-source example](sources.md), the host completed `run_tests` and reported success. The command exited with code **1**. Select the **!** on the strip to inspect those two seconds, then choose **All sources** to look for errors from other inputs.

![A completed call with process exit 1 and a nearby HTTP 504 in a 360 pixel panel](screens/inspect-tool.png "The API received request req-608 in the same interval. Timing alone cannot tell you whether it caused the test failure.")

## Search beyond the frozen previews

Choose **Find activity** below Watch or press `/`. The minute freezes while collection continues. Choose **demo-deploy · status** in the results on the left, or type `demo-deploy` to narrow the list. The strip counts matching events across every page by the time Tell-Tail received them.

![A failed status check beside the results for the frozen minute](screens/failed-call.png "The host reported a failure after 194 ms. The tool supplied no separate error verdict.")

If the call is older, choose **All retained** to search this collector’s memory, including records read at startup. The Watch clock stays put. Use the [time selector](history.md) for saved history.

On a desktop collector, try **Connections**. In this separate example, a retry and an open arrived within five seconds of a close. Select a nearby event to compare the records, then choose **Previous** to retrace that step.

![A connection close with a nearby retry and open in a 360 pixel panel](screens/search.png "The close was app-wide. It cannot tell you whether a particular chat failed.")

In a narrow panel, **Results** returns to the selected row. **Back** restores the frozen Watch or Inspect view. **Go live** catches up.

For grouped failures or advanced filters, choose **Full timeline (live, new tab)** and open **Problems**. The live timeline has its own filters and clock. **Source details → All tool calls** still opens the live call list directly.

## Keep the panel beside a chat

Prefer staying in your chat? [Install the Tell-Tail panel](plugin-tracing.md#install-the-desktop-plugin) and choose **Tell-Tail** in the side panel. Check that the selected call belongs to the adjacent chat. **All desktop activity** widens the scope across chats. Closing the panel leaves the collector running. [Manage or remove the collector](plugin-tracing.md#upgrade-roll-back-or-uninstall-the-collector).

[Inspect a failed command →](commands.md) [Missing tool results →](doctor.md)
{ .next }
