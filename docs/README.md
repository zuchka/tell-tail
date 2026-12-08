# Tell-Tail documentation

Read the [hosted released guides](https://tell-tail.dev/docs/) or the
[hosted unreleased preview](https://tell-tail.dev/docs/next/) on
[tell-tail.dev](https://tell-tail.dev/). This directory is the source of truth;
hosted builds use pinned revisions and may lag this checkout.

In this checkout, Tell-Tail opens one live monitor for files, pipes, desktop logs and tool results.
Start with the [installation and quick start](../README.md#install-and-try-it).
The built-in demo, expanded parsers, parsing coverage, severity history, and
activity freshness require **0.3.0 or later**. Their guides use the installed
`tell-tail` command. MCP diagnostics require **0.4.0 or later**. AI Activity, managed log sources and local call inspection require **0.5.0 or later**.

In 0.6.0 and later, `tell-tail ai --open` selects agent activity,
`tell-tail desktop --open` monitors operating-system logs, and `tell-tail mcp --open`
opens focused MCP diagnostics. The reliability features below require 0.6.0 or later.

## Using Tell-Tail

| Guide | What it answers |
| --- | --- |
| [Application log sources](LOG-SOURCES.md) | Add and manage local files in the installed dashboard; persistence and API boundaries |
| [One live monitor](WORKSPACES.md) | Choose inputs, open diagnostics and return to the same file |
| [AI Activity](DESKTOP-ACTIVITY.md) | Inspect desktop observations, tool results, MCP failures and source coverage |
| [Reliability analytics](DESKTOP-ACTIVITY.md#investigate-reliability) | Open the calls behind a rate, the sample behind p95, or the ready event behind an MCP recovery |
| [Saved history](DESKTOP-ACTIVITY.md#saved-reliability-history) and [workspace and CLI history](DESKTOP-ACTIVITY.md#workspace-context-and-codex-cli-history) | Keep bounded metadata across restarts, import a selected rollout and reconcile overlapping sources |
| [Collection doctor](DESKTOP-ACTIVITY.md#diagnose-collection-with-doctor) | Diagnose missing signals and check individual capabilities from a script |
| [Offline incidents](DESKTOP-ACTIVITY.md#save-and-reopen-a-frozen-incident) | Export one frozen investigation and reopen its records, ranks and witnesses offline |
| [MCP diagnostics](MCP.md) | Existing desktop MCP logs, grouped failures, live timeline, safe evidence, source coverage, demo, and API |
| [Log format recognition](LOG-FORMATS.md) | Automatic styles, one-flag profiles, nested keys, container wrappers, parser hints, and precise limits |
| [Understanding a live log stream](MONITORING.md) | What coverage, histories, ratios, and activity ages mean; worked examples, parser conventions, time scopes, and controls |
| [Built-in demo](DEMO.md) | One-command browser start, phase-by-phase parsing walkthrough, flag examples, switching to real logs, limits, and shutdown |
| [Web dashboard](WEB-DASHBOARD.md) | Browser display, freeze, exact values, connection states, accessibility, and browser opening |
| [Operations and troubleshooting](OPERATIONS.md) | Empty input, partial lines, unknown severity, stale displays, rotation, diagnostics, and service setup |
| [Apple unified logs](APPLE-UNIFIED.md) | Native macOS capture and saved NDJSON, severity mapping, skipped metadata, and lifecycle |
| [Webhook alerts](../README.md#webhook-alerts) | Thresholds, minimum samples, recovery, cooldown, formats, delivery bounds, and examples |

Coverage measures recognized severity. Activity measures received records.
The live log counters, error previews and Activity timeline use bounded memory.
Saved reliability history is a separate, opt-in local archive of normalized
tool and MCP evidence. Its retention limits apply across collector restarts.

<a id="integrating-and-developing"></a>
<a id="plans-and-historical-evidence"></a>

[APIs, contributing and project history](DEVELOPMENT.md)
