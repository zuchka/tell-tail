# Diagnose MCP servers

When a plugin disappears, check whether its MCP server started. Tell-Tail reads the startup messages your desktop client already wrote. It never calls the server itself.

On macOS, run `tell-tail .` and select **Codex Desktop MCP** or **Claude Desktop MCP** if the client has written a supported log. Press **s** if the project is already live. Press **Enter** to save the list. Server events can appear even when [tool results](watch.md#tracing) are off.

For a browser exercise with synthetic events, start the demo.

```sh
tell-tail mcp --demo --open
```

## Find the failure

Watch shows server events. Select a server to inspect its latest observation. In the terminal use `tell-tail mcp --demo --output tui` and press Enter on a server row. These examples use synthetic data and keep the observations in memory. Stop the foreground collector with Ctrl+C.

1. In Watch, select **demo-calendar MCP** and open a failed startup. The demo repeats every 16 seconds.
2. In Inspect, check the client, run and reason. The calendar server needs a new sign-in. Look for a later **Ready** from the same run.
3. **Back** keeps the snapshot frozen. Choose **Go live** to include new observations, then inspect the failure again.

For the longer timeline, open **Source details → MCP diagnostics**. Choose **Failure groups** to review repeated failures together.

![MCP timeline with a calendar authentication failure and a file server starting](screens/mcp-timeline.png "The calendar server needs a new sign-in. The file server is still starting.")

![Failure group evidence for the demo-calendar OAuth error with sign-in guidance](screens/mcp-issue.png "At this point in the cycle, Tell-Tail has seen the failure and is still waiting for recovery.")

## Check a real server

On macOS run `tell-tail mcp --open`. For a saved Codex Desktop log directory on Linux or macOS, replace the path below. For Claude Desktop use `--source claude-desktop`.

```sh
tell-tail mcp --source codex-desktop --log-dir /path/to/logs --open
```

Select the server in Watch and check the event time in Inspect. A sign-in error, missing executable, timeout and unexpected disconnect each call for a different fix. If the server is missing on an agent collector, choose **Find activity → Full timeline (live, new tab) → Tools & MCP → MCP diagnostics**. Filter by client and server. Recognized copies in Claude’s aggregate and server logs count once. The diagnostic reader keeps both source locations.

## Verify recovery

In this [four-source example](sources.md), run A failed at 10:42:13. Run B reported ready first. Inspect excludes it and pairs the failure with run A’s Ready 18 seconds later. Under **Nearby events**, choose **All retained previews** and **Same execution** to compare observations from that run.

![Server startup failure 9 matched to Ready 11 in run A with run B excluded](screens/inspect-server.png "The plus sign marks recovery. The o belongs to another run.")

In an [agent session](watch.md), inspect a server observation and expand **Reliability and export**. Select **Groups with evidenced recovery**. Open the group to check its failures and the Ready record to verify the match. To keep that evidence, [preview and save the incident](incidents.md).

The full reader also lets you compare servers. Choose **Passive MCP server**, apply the filters and open the recovered count.

![Recovered MCP group with one failure linked to Ready record 3](screens/recovery.png "Ready record 3 belongs to the failed run. An earlier ready event from another run could not close it.")

Silence proves nothing about recovery. If Tell-Tail can’t match the run or order its events, recovery remains indeterminate.

[Find unreliable tools →](reliability.md) [Check missing signals →](doctor.md)
{ .next }

The development picker uses one Codex exporter for CLI and Desktop when
they share a home. Passive server diagnostics are independent of tool
results. A matching tool name alone cannot identify the originating chat.

Claude Code tool results arrive through authenticated telemetry. **Claude
Desktop MCP** reads existing server diagnostics independently. A successful
server startup cannot verify that a tool executed successfully.

A Desktop installation alone does not establish that the local Code tab
is installed or exporting. SSH and cloud sessions may run on another
machine. Local setup never installs a remote relay.
