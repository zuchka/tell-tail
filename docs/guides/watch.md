# Watch your AI assistant work

Use a sample collector to find a failed tool call. It reads synthetic events and keeps the results in memory. Stop it with Ctrl+C. For the terminal, use `tell-tail ai --demo --output tui` and press Enter on the tool row.

```sh
tell-tail ai --demo --open
```

## Find one run

Watch opens first. Select a source to see its recent results. To follow a call across a whole execution, choose **More → Activity timeline**.

1. Choose **Pause display**. Collection continues while you look around.
2. Search for `demo-deploy`. Search covers every retained page. Use **More filters** to narrow the results by client, plugin, server or outcome.
3. Open **demo-deploy · status**. Check **Execution** and **Duration**, then choose **Show calls in this execution**.

![Activity filtered to one failed deployment check](screens/search.png "One result matches demo-deploy. Reset clears the search and filters.")

![Event evidence showing a failed status check and a 194 ms duration](screens/failed-call.png "The host reported a failure. The tool supplied no separate error verdict.")

**Linked evidence** connects events from the same execution. **Nearby in time** can include unrelated work. Return to Watch and choose **More → Problems** for grouped failures or **More → Tool calls** for plugin activity.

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
