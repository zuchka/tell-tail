# Tell-Tail documentation

[Build this checkout or install the release](../README.md#install-and-try-it).
These controls apply to Tell-Tail 0.7.0. [Released guides](https://tell-tail.dev/docs/)

<a id="monitor-virtually-any-application-log-locally"></a>

## Start here

```sh
tell-tail app.log
```

Replace `app.log` with your file. Watch counts new lines. Add `--from start`
to include existing ones, or pipe a command with `my-app 2>&1 | tell-tail`.

Try `tell-tail --demo` or `tell-tail --demo --output web --open`. Synthetic
timeouts appear around 16 seconds. Output pauses at 24 seconds and resumes at 30.

| Try it | Terminal | Browser (`tell-tail app.log --open`) |
| --- | --- | --- |
| Read the timeout | Enter on `ERROR` | Select the preview |
| Return while still frozen | Esc | **Back** |
| See what arrived | Space | **Go live** |
| Stop this run | q | Ctrl+C in the launching terminal |

<a id="understand-what-your-ai-assistant-is-doing"></a>
<a id="debug-your-ai-infrastructure"></a>

## Using Tell-Tail

- [Read the monitor](MONITORING.md) or [explore the demo](DEMO.md).
- [Add a source](WORKSPACES.md), starting with a worker.
- [Investigate a change](OPERATIONS.md#investigate-a-change) in a file, tool or MCP server.
- [Reference](COMMANDS.md) for commands and alerts. [Parsing](LOG-FORMATS.md) · [Browser](WEB-DASHBOARD.md)

<a id="integrating-and-developing"></a>
<a id="plans-and-historical-evidence"></a>

[Privacy](LOG-SOURCES.md#local-api-and-privacy) · [Troubleshooting](OPERATIONS.md) · [Development and history](DEVELOPMENT.md)
