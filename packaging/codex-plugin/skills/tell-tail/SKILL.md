---
name: tell-tail
description: Manage Tell-Tail for ChatGPT and Codex. Open local desktop activity, inspect MCP and plugin tool results, or set up, upgrade, roll back and remove capture. Use for Tell-Tail observability, not for changing provider-side application tracing.
---

The packaged executable is `../../bin/tell-tail` relative to this SKILL.md's
directory. Resolve its absolute path before invoking it. This package is for
macOS and the architecture recorded in `../../build.json`; no Python, Node,
Rust toolchain, or remote account is needed on the user's machine. If the
executable is missing or incompatible, report an incomplete/wrong-platform
package rather than downloading and executing an unverified replacement.

When someone asks for the tool activity panel beside a chat, use the plugin's
`open_tool_activity` tool. Users can also open **Tell-Tail** from the local
chat's side-panel tab picker. Each new panel shows results from the adjacent chat.
Turn on **All desktop activity** to include other local chats. When Codex omits
the chat ID, the panel explains why the chat feed is unavailable. Older collectors
require a tracing upgrade for the chat view. If
this host has not yet loaded the plugin, offer the existing local dashboard in
the in-app browser and identify it as the browser view. If the panel reports
Offline, check tracing status and explain the normal setup below.

When someone asks to open their Codex logs, run `tracing status`. Open the
reported dashboard if the collector is healthy. Otherwise start the packaged
executable with `ai --open` in a background session and keep the session
available while the user views the dashboard. This follows supported local logs
immediately. No persistent setup or app restart is needed for this session.

For one-time setup, explain that Tell-Tail enables a persistent, authenticated loopback
exporter and a per-user login service. When the user requests setup or enabling
tracing, run the packaged executable with `tracing enable`. It refuses to
replace an existing or edited exporter; preserve those settings if it refuses.
Do not print config.toml, otel.toml, credentials, or private backups.

Run `tracing status` to inspect health. When the user requests the dashboard,
open its `dashboard` URL. In 0.7.0, Watch shows live activity. Select a result
to inspect it, use Find activity to search, or choose Sources to check coverage.
Older collectors can still open the Activity timeline. The login service never
opens browser windows automatically. Reuse the healthy managed collector.
A temporary passive session is `ai --open`; `ai --demo --open` reads
only synthetic data. Neither enables the exporter.
The receiver must be healthy and `exporter_configured` and `service_loaded` must
be true. `waiting_for_exporter` after first setup normally requires one Codex
restart. Let the user restart their app; do not terminate active chats. If this
same endpoint and credential were already loaded, another restart is unnecessary.
When setup succeeds, open the monitor if requested and report whether it is
following desktop logs or has already received tool results. Future app
restarts keep tracing enabled. The service also starts at login and
recovers after a collector exit.

For a live check, use a harmless read-only tool already relevant to the user's
task, then verify its named row through `/api/traces/calls` at the dashboard
origin. Do not query every connected account merely to populate the UI. Receipt
of an unrelated telemetry batch is not proof of that plugin's tool capture.

The desktop adapter recognizes an allowlisted subset of local connection,
plugin, browser/runtime and response-routing events. Sources describes the
observed scope and limitations. Do not promise every ChatGPT desktop/cloud event,
infer chat state from an app-wide record, or treat ordinary closure as failure.

The plugin filter discovers hosted provider namespace labels from retained
tool results. These are not verified installed-plugin manifest IDs. Tools from
other namespaces remain visible by their qualified names. Skills alone have no
tool call to trace. Results depend on what the client exports; starts, parent
relationships, cancellations, and complete coverage of all execution paths are
not guaranteed. Default tracing retains result metadata. For requested local
call inspection, use `tracing enable --inspect-calls` on first install or
`tracing upgrade --inspect-calls` on an existing install of a supporting build.
This mode reads the local chat-name index and can display bounded command/script
inputs containing private values. Opening a call can read the matching request and
a failure excerpt from local Codex history. Copied diagnostics omit these details. The live panel and inspection
buffers reset when the collector restarts. On builds that expose `history`,
`history preview` shows the opt-in reliability archive's fields and limits.
For a collection diagnosis, use `doctor` when the installed executable offers
it. Saved history and exported incidents contain normalized evidence, including
registered workspace aliases and recorded checkout fields when available.

When the user requests an update, run this packaged executable's `tracing upgrade`.
It replaces the independent collector, preserves credentials and ports, and checks
health. Upgrade switches older owned launch definitions to `ai`. Verify
`collector_command=ai` and `activity_healthy=true`. The previous executable
and launch command are retained for `tracing rollback`; failed
activation attempts restore it automatically. Report recovery failures without
claiming the collector is healthy. A disabled installation stays disabled. Collector
restart clears in-memory history; it does not require an app restart with unchanged
credentials. Run `tracing status` afterward and verify actual call capture.

When the user requests disabling tracing, run `tracing disable` to retain private
setup files for re-enabling. When they request removal, run `tracing uninstall`
before removing this plugin. Restart Codex afterward to unload its in-memory
exporter. Plugin removal alone does not stop the separately installed login
service. Disable keeps a private credential and backup under
`~/Library/Application Support/Tell-Tail` for re-enabling. Uninstall removes those
owned files; it preserves unrelated config and user-added files. Saved application
log source names and paths can be removed in Sources before
uninstall or by deleting the retained `log-sources.json` afterward. Never
restore the whole backup over newer user edits. No lifecycle hook runs silently.
