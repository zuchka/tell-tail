# Tell-Tail documentation

[Install Tell-Tail](../README.md#install-and-try-it) and try it with sample data. It’s free and runs locally. You don’t need an account.

```sh
curl -fsSL https://tell-tail.dev/install.sh | bash
~/.local/bin/tell-tail ai --demo --open
```

In **AI Activity**, select **demo-deploy · status**. Look for **Execution failed** and **194 ms**. The demo reads no client logs. Press **Ctrl+C** in the terminal to stop it.

## Using Tell-Tail

### Understand what your AI assistant is doing

- [Watch tools, plugins and desktop events](DESKTOP-ACTIVITY.md#find-and-inspect-activity).
- [Inspect commands, exit codes and failure output](PLUGIN-TRACING.md#local-call-inspection).
- [Save history](DESKTOP-ACTIVITY.md#saved-reliability-history) or [import a Codex CLI session by workspace](DESKTOP-ACTIVITY.md#workspace-context-and-codex-cli-history).

### Debug your AI infrastructure

- [Diagnose an MCP server and check recovery](MCP.md).
- [Trace a failure rate or p95 to the calls behind it](DESKTOP-ACTIVITY.md#investigate-reliability).
- [Check missing telemetry with doctor](DESKTOP-ACTIVITY.md#diagnose-collection-with-doctor).
- [Save and reopen an investigation offline](DESKTOP-ACTIVITY.md#save-and-reopen-a-frozen-incident).

### Monitor virtually any application log locally

- [Try the log demo](DEMO.md), [follow a file](LOG-SOURCES.md) or [open system logs](WORKSPACES.md).
- [Read live metrics and inspect errors](MONITORING.md) in the [browser dashboard](WEB-DASHBOARD.md).
- [Check parsing coverage and configure a format](LOG-FORMATS.md).
- [Send breach and recovery alerts](../README.md#webhook-alerts).

[Released guides](https://tell-tail.dev/docs/) · [Troubleshooting](OPERATIONS.md) · [Unreleased preview](https://tell-tail.dev/docs/next/)

<a id="integrating-and-developing"></a>
<a id="plans-and-historical-evidence"></a>

[APIs, contributing and historical notes](DEVELOPMENT.md)
