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

## Integrating and developing

| Guide | What it defines |
| --- | --- |
| [Web frame contract](WEB-FRAMES.md) | Exact field types, optional additions, coverage formulas, validation, compatibility, sequence handling, and bounds |
| [Snapshot API](SNAPSHOTS.md) | Owned snapshots, coalescing notifications, presentation fields, and serialization |
| [Web server](WEB-SERVER.md) | Loopback endpoints, stream limits, access checks, and shutdown |
| [Output isolation](OUTPUT.md) | Bounded output, backpressure, cancellation, and failure handling |
| [Dashboard validation](TESTING-DASHBOARDS.md) | Reproducible automated checks, feature coverage, manual acceptance, and evidence expectations |
| [Broader validation commands](TESTING-0.2.md) | Fuzzing, performance comparisons, packaging, and optional background soaks |
| [Distribution and releases](RELEASING.md) | Build/install artifacts, supported platforms, and publishing procedures |
| [Design](DESIGN.md) / [Dependencies](DEPENDENCIES.md) | Visual conventions and dependency choices |

## Plans and historical evidence

The [one-monitor decision](PLAN-ONE-MONITOR.md), [approved layouts](DESIGN.md)
and [implementation plan](PLAN-MONITOR-IMPLEMENTATION.md) describe the next
interface. Source builds include the [48 × 14 terminal monitor](MONITORING.md#one-file-or-pipe-at-48--14)
for one file or pipe and [several sources](MONITORING.md#several-sources-at-48--14).
At 80 × 24, [one input](MONITORING.md#one-file-or-pipe-at-80--24) expands into
a chart and [several sources](MONITORING.md#several-sources-at-80--24) share a
time axis and a fixed evidence dock. The browser layout is unchanged.

The [agento11y release comparison](AGENTO11Y-COMPARISON-2026-12-04.md) records the
tested versions and findings that informed the [five reliability milestones](PLAN-RELIABILITY-ANALYTICS.md).

The [passive MCP watcher plan](PLAN-MCP.md) records the implemented
`tell-tail mcp --open` workflow, supported-source boundaries, implementation
increments, and acceptance checks. Its [local log audit](MCP-LOG-AUDIT-2026-11-12.md)
records the evidence for proceeding. [Implementation validation](VALIDATION-MCP.md)
records measurements and remaining external acceptance work.

[Linux log inputs](PLAN-LINUX-INPUTS.md) defines the proposed journal parser,
native system/user/kernel capture, later kernel-device support, and acceptance
checks. These are planned features, not flags available in 0.3.0.

[HTTP status monitoring](PLAN-HTTP-STATUS.md) defines access-log and structured
status parsing, independent HTTP metrics, severity policy, bounded storage,
output compatibility, and alerting. It is also planned work after 0.3.0.

The [state-machine inventory and implementation plan](PLAN-STATE-MACHINES.md)
maps observable transitions to their owners and tests, starting with dashboard retry behavior.

[Original scope](PLAN.md), [0.2 reliability plan](PLAN-0.2.md), and
[web delivery plan](PLAN-WEB.md) describe milestones and their decisions. Read
them alongside the [changelog](../CHANGELOG.md), not as a list of features that
are necessarily still pending.

The [0.3 release validation](VALIDATION-0.3-RELEASE.md),
[0.2 release validation](VALIDATION-0.2-RELEASE.md),
[0.2 implementation validation](VALIDATION-0.2.md),
[initial validation](VALIDATION.md), and dated records in
[validation/](validation/) apply to the revisions and environments they name.
Later changes need their own appropriate checks. The two 24-hour stdin/NDJSON
and followed-file/metrics soaks are optional background observations, never
release or publication prerequisites; retain results and review actionable
failures separately.
