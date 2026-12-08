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

**Source details → All tool calls** opens the live reader in another tab. To search across all types of activity, choose **More → Activity timeline** from Watch. Choose **Pause display**, search for `demo-deploy` and open **demo-deploy · status**. Search covers every retained page.

![Activity filtered to one failed deployment check](screens/search.png "One result matches demo-deploy. Reset clears the search and filters.")

![Event evidence showing a failed status check and a 194 ms duration](screens/failed-call.png "The host reported a failure. The tool supplied no separate error verdict.")

Select **Show calls in this execution** to follow the whole run. For grouped failures, choose **Problems** in the timeline or **Failures only → Grouped problems** in Inspect.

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
