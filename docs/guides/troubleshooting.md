# Troubleshooting

## My file looks empty or shows no errors

By default Tell-Tail waits for new lines. Check that the reader is connected, the display is live and your program writes complete lines. Try `tell-tail app.log --from start --open`. Choose **Inspect → Measurements and parsing**. Open **Live charts and exact totals** to see new arrivals. If session entries climb but the error count seems low, [check severity recognition](parsing.md).

![Ingestion diagnostics for parse failures, oversized records, pending bytes and backlog](screens/diagnostics.png "Pending bytes can be a partial line. A rising file backlog means the reader is falling behind.")

## My shell can’t find Tell-Tail

For a preview install, try `~/.local/share/tell-tail-preview/bin/tell-tail --version`. If that works, [add the install directory to your PATH](install.md#install-and-try-it). If a command rejects an option, compare `command -v tell-tail` with the location you installed.

## The browser didn’t open

Visit the exact `127.0.0.1` address and port printed by Tell-Tail. Keep the terminal running. Stop a foreground monitor with **Ctrl+C**. For the managed Mac collector, use the URL from `tell-tail tracing status`.

## I see events but no tool calls

```sh
tell-tail doctor
```

Check **Sources → Coverage and trace setup** on the agent collector. Passive desktop logs show connections and server failures. [Live Codex tool results](watch.md#tracing) require an exporter and a Codex restart. [Command inspection](commands.md) is a separate choice. The demo can’t verify live receipt.

## An MCP server still looks broken

Select the failed server event in Watch. Check the client, server and run in Inspect. Another run’s success won’t close this failure. For repeated failures, open **Source details → MCP diagnostics → Failure groups**. [Look for the matching ready event](servers.md#verify-recovery).

## My saved link expired

A restart can invalidate an in-memory selection. Saved bookmarks also expire when records age out or are purged. Refresh for the remaining records. To preserve a specific result independently of retention, [save an incident](incidents.md).

[Diagnose missing telemetry →](doctor.md) [Find less common issues →](operations.md#diagnosing-unexpected-results)
{ .next }
