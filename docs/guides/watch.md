# Watch your AI assistant work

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

## Watch your own desktop

On macOS, start with `tell-tail ai --open`. It reads supported Codex Desktop events and MCP logs from Codex and Claude Desktop. Check the last receipt or desktop counts. Stop this foreground reader with Ctrl+C. To bring a file into the same monitor, [add a worker](sources.md). On Linux, point Tell-Tail at a [supported log directory](mcp.md#supported-sources).

## See live Codex tool results { #tracing }

On an Apple Silicon Mac, the following opt-in setup adds an exporter to your Codex configuration and starts a local collector at login. It keeps tool metadata in memory by default. [What stays local?](privacy.md)

```sh
tell-tail tracing enable
tell-tail tracing status
```

Restart Codex once. Open the dashboard address shown by **tracing status**, run a tool in Codex and look for its name and outcome there. Plugins appear as Codex reports them. Parallel calls can have separate rows and timings.

To stop managed capture, run `tell-tail tracing disable` and restart Codex. Closing the viewer leaves the collector running.

## Keep the panel beside a chat

Prefer staying in your chat? [Install the Tell-Tail panel](plugin-tracing.md#install-the-desktop-plugin) and choose **Tell-Tail** in the side panel. Check that the selected call belongs to the adjacent chat. **All desktop activity** widens the scope across chats. Closing the panel leaves the collector running. [Manage or remove the collector](plugin-tracing.md#upgrade-roll-back-or-uninstall-the-collector).

[Inspect a failed command →](commands.md) [Missing tool results →](doctor.md)
{ .next }
