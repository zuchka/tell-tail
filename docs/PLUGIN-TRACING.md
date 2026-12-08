# Tool-call tracing

Run `tell-tail .` where you work. If a saved list opens, press **s**.
Select the agents and logs you want. Press **Enter**, review changes
to machine settings and confirm with **y**. Reload each client named in
the review. On macOS, **v** checks the selected observer's credential
and reports the age of its last real result separately. For the actual
coverage of each client, see [development checks](#development-client-checks).

## What the picker configures

| Choice | Where the evidence comes from | What you can see |
| --- | --- | --- |
| **Codex Desktop MCP** or **Claude Desktop MCP** | Existing desktop logs | Server startup, connection and failure events where the client records them. No exporter is needed. |
| **Monitor tool calls and timing** | Codex's built-in OpenTelemetry exporter sends OTLP HTTP/protobuf results to the local receiver at `/v1/logs`. | Tool names, reported outcomes and available timings across chats. |
| **Inspect commands and nested calls** | A second signal at `/v1/traces` supplies call relationships. The collector also uses the local chat index and matching session files. | Available command inputs, chat names, nested calls and turn details in the [local inspector](#local-call-inspection). |
| **Claude Code · All projects** | On macOS, the user settings send authenticated tool logs. | Outcomes and durations from local processes. Optional inspection looks up the matching input. |
| **Pi · This project** | The session reader checks the working directory. The optional Mac extension also observes unsaved sessions. | Saved results and live tool updates. Earlier records stay historical. |
| **OpenCode · This project** | Read-only attachment to a registered local v2 service. | Tool state for matching sessions, with optional command previews in terminal Inspect. |
| **Cursor** or **Grok Build** | Experimental Mac user hooks for passive result events. | Fixture coverage only. [Hook limits](WORKSPACES.md#cursor-and-grok-build-candidates) |
| **Remember activity for 7 days** | Tell-Tail writes selected fields to a private SQLite archive. | [Saved tool and MCP summaries](DESKTOP-ACTIVITY.md#saved-reliability-history) across collector restarts. No additional exporter. |

The two Codex signals share one authenticated loopback receiver with
the configured Mac observers. Pi and Claude Code can use it with Codex
disabled. Each has a separate authorization for command inspection. The picker
starts the per-user login service and handles changes to the managed exporter.
You need neither a separate OpenTelemetry Collector nor the chat panel to use
the terminal. A project can hide calls with **Show Codex tools here** while
other projects continue showing them. To stop delivery for all chats, clear
**Monitor tool calls and timing**, confirm and restart Codex. Turn off saved
history separately to stop future writes by any collector using that archive.

**Now** describes saved configuration. To verify receipt, look for a specific
new result in Watch. A running service can still be waiting for Codex.
[Project settings](WORKSPACES.md#what-do-the-three-settings-do) · [Troubleshoot delivery](OPERATIONS.md#missing-ai-activity-or-tool-results)

## Inspect in the browser

Tell-Tail 0.7.0 opens [Watch](WORKSPACES.md) on the managed collector.
Select a call in **Watch** to inspect its reported outcome, duration and
process exit. Compare [nearby events](WEB-DASHBOARD.md#inspect-a-tool-or-server)
or expand **Source details → All tool calls** for the live search.
Choose **Sources → Coverage and trace setup** to check the exporter.
**Sources → Add log file**
adds [application files](LOG-SOURCES.md) to Watch. Their error previews stay
separate from tool telemetry.

The MCP dashboard’s Tool calls tab shows a bounded table with tool identity, outcome, duration,
execution label, filters, pagination, and an inspector. Pause freezes the displayed
call revisions, including details and filtered queries, while intake continues.
Expired snapshots require an explicit refresh. Copy includes diagnostic metadata,
never arguments, outputs, credentials, or raw execution IDs.

## Verified scope

On Codex Desktop 26.1111.21308 (engine 0.169.0-alpha.11.1), Railway documentation
calls made sequentially and in parallel inside `functions.exec` export separate
results. The wrapper is also a separate tool call. A subsequent live check verified
GitHub and Railway calls made together, with separate rows and durations.

There is no provider allowlist. Every hosted namespace matching
`mcp__codex_apps__<provider>` supplies its complete `<provider>` suffix as the
plugin filter label, including internal underscores. Suggestions automatically
populate from retained calls (up to 128 distinct labels). These labels identify
**observed source namespaces**, not installed manifest IDs or friendly names.
Other tools retain their qualified name and transport server and remain searchable.
New hosted providers need no Tell-Tail configuration.

A cached bundle is not evidence of an enabled plugin. The installed-plugin CLI
initially timed out when querying all marketplaces; a later scoped query for
`tell-tail-local` succeeded. Capture does not depend on catalog polling.
Installed-but-unused plugins and skills without tool calls do not produce rows.
This is automatic discovery of observed activity, not an installed-plugin inventory.

The default exporter captures results. Starts, cancellations, subagent coverage, and provider-level errors are unverified. The optional inspector can also link nested calls. A source `success=true`
means reported tool execution success; it is not proof that a business operation
succeeded. A shell command exiting nonzero can still have execution success.
Missing source completion timestamps stay missing; the table labels receipt time
when displaying it instead. Duration is client-reported, with approval/queue scope
unverified. No account or balance access is needed for verification.

See the [capture audit](PLUGIN-TRACE-CAPTURE-AUDIT.md) for evidence and limitations.

## Investigate retained tool results

In 0.7.0, open a result and expand **Reliability and export** in
[Inspect](WEB-DASHBOARD.md#follow-a-count-and-save-the-evidence). In 0.6.0,
open **AI Activity → Tools & MCP → Reliability**
to inspect per-tool or per-server outcomes. Each metric opens the records used
to compute it, including both parts of a failure rate and the ranked timing
sample. [Reliability metric definitions](DESKTOP-ACTIVITY.md#investigate-reliability)

Live inspection reads richer details on demand. **Remember activity for
7 days** independently enables a bounded archive of normalized evidence. A Codex CLI rollout
can add a structured exit code and timing for a matching exported call. The
original commands, chat titles and output excerpts stay outside saved history
and incident files. [Saved history](DESKTOP-ACTIVITY.md#saved-reliability-history) · [CLI imports](DESKTOP-ACTIVITY.md#workspace-context-and-codex-cli-history)

## Local call inspection

In the macOS project picker, check **Inspect commands and nested calls**.
Tool monitoring is selected automatically. Uncheck inspection to keep tool
results without collecting new command inputs. Confirm the change and restart
Codex when prompted. Changing inspection on a running collector clears its
in-memory activity. The terminal shows summaries. For the full inspector,
open **Source details → All tool calls** on the managed dashboard.

For scripted setup, use `tell-tail tracing enable --inspect-calls` for a new installation.
For an existing installation, run the **new executable** with
`tracing upgrade --inspect-calls`. The upgrade restarts the collector, which clears
in-memory history. A subsequent upgrade preserves the setting. Use
`tracing upgrade --inspect-calls=false` to return to metadata-only capture.
For a standalone web receiver, pass `--inspect-chat-index PATH/TO/session_index.jsonl`.

The collector matches the result's conversation ID exactly against the most
recent 512 KiB of the local chat-name index. The displayed title is the name at
capture time. For recognized shell and scripting tools it can retain up to
1,536 UTF-8 bytes of submitted command or script in memory. A command may itself
contain private paths or secrets. The local inspector fetches that text when
expanded. Lists expose the operation label and, when matched, chat title.
Other recognized tools can show a file basename, terminal polling, a browser action
title, web operations or recognized parameter names. The shell working directory
is shown by its basename. **Copy diagnostic summary** omits the inspection fields. Tool output bodies and
complete conversation histories are never stored by this mode. Unsupported
inputs, absent names and unavailable process exit codes remain unknown.

Selecting a captured call reads the matching local chat file on demand. The
inspector shows the user message, tools recorded in that turn, process exit codes
and a bounded excerpt of failure output. It matches the native conversation,
call and turn identifiers. Repeated tool names and timing are insufficient to
establish a relationship. Turn details reflect the local history available when
opened or refreshed. The reader checks the latest 16 MiB and displays up to 128
tools, with a partial-history notice when a limit applies. The request and failure
excerpts stay out of the feed, copied diagnostics and collector storage.

Inspection also configures an authenticated local trace exporter. Restart Codex
after enabling it. A nested dispatch is matched to its owning script by chat,
turn and cell. The child call ID ties the dispatch to its result. Codex may
alternatively supply an executed-tool list in its local history. A script that
appeared before parent links were captured can still show its turn and recorded
failures. The inspector labels missing child evidence. It can only certify a
complete child list when Codex explicitly records completeness.

## Persistent macOS setup

The [project picker](WORKSPACES.md#watch-a-project) handles standard setup.
For automation or an older CLI with managed tracing, the equivalent basic
setup and status check are

```sh
tell-tail tracing enable
tell-tail tracing status
```

The installed management executable can also report the dashboard URL.

```sh
"$HOME/Library/Application Support/Tell-Tail/tell-tail" tracing status
```

Setup copies the executable into that private application-support directory,
creates a private credential, backs up the original user config, and writes only
an owned `[otel]` table. It refuses another exporter or user edits to its table.
`CODEX_HOME` selects the configuration home at installation; otherwise it uses
`~/.codex`. Setup never changes managed/workspace configuration layers, which may
still override user settings; verify actual receipt after setup.

The per-user LaunchAgent `ing.ding.tell-tail.tracing` starts at login, stays
independent of app/chats, and restarts after a collector exit. Default ports are
63701 for authenticated intake and 61193 for the dashboard. Both are loopback
only. `--trace-port` and `--web-port` accept distinct stable nonzero ports; port
conflicts fail without changing Codex settings. No unbounded service logs are
written. `tracing status` reports exporter ownership, service loading and receiver
health without printing credentials. Repeating enable with unchanged settings is
idempotent; disable before changing ports. Use the upgrade command below to
replace the copied executable while retaining the credential and ports.

Restart Codex **once** to load the exporter, unless that exact endpoint and
credential are already active. Later app restarts keep tracing enabled. A collector
restart resets its bounded in-memory history; an app restart alone does not stop
the collector. This does not provide durable audit storage.

For a known temporary receiver migration, stop that receiver and pass
`--import-token-file /absolute/path/to/existing-private-key` to `tracing enable`,
using its existing trace port. Never put the token value in shell arguments.

For scripted shutdown, use the installed executable.

```sh
"$HOME/Library/Application Support/Tell-Tail/tell-tail" tracing disable
```

Then restart Codex to unload the exporter it still holds in memory. Disable removes unchanged Codex exporter settings. Other active observers
keep the LaunchAgent running. Private setup files remain for re-enabling.
Tell-Tail preserves edited settings. Never restore the whole backup over
later changes. Reopen the picker to retry interrupted setup. The current
build can reclaim its own lock after a crash. A concurrent setup or an
unrecognized lock from an older version blocks automatic changes.

## Upgrade, roll back, or uninstall the collector

When a selected Codex source needs a newer collector for the project
monitor, the picker offers to update it during review. To upgrade manually,
run the **new** executable's `tracing upgrade` command after obtaining a newer
build. A plugin update alone does not replace the separately installed collector.
For a source checkout, use `cargo run --locked -- tracing upgrade`. The command
preserves the credential, ports, exporter and unrelated settings, retains one
previous executable and launch command, migrates owned MCP services to the
Activity workspace, restarts an enabled collector, and checks receiver and activity
health. Edited service definitions are preserved and refused.
A disabled installation stays disabled. Failed activation attempts restore the
previous executable and service automatically; failures of that recovery are
reported explicitly. Collector restarts clear in-memory history; Codex does not
need a restart when the endpoint and credential remain unchanged.

`tracing status` reports the managing executable's version, the installed version
when known, the running collector version when reported, and rollback availability.
For an explicit rollback, run `tracing rollback` using a supported executable.
Rollback swaps the current and previous executables while preserving configuration.

`tracing disable` remains the reversible option that retains private setup files.
For complete collector removal, run `tracing uninstall` before removing the plugin
in Desktop. It removes the owned exporter, observer edits, LaunchAgent,
collector executables, credentials, metadata and private setup backup.
To remove just one observer, clear its timing setting in the picker instead. User-added files
in the directory are preserved. Changed exporter settings block removal rather
than being overwritten. Interrupted final cleanup can be retried. Restart Codex
after uninstall to unload its in-memory exporter; removing the plugin alone does
not stop the collector service.

Native lifecycle verification uses an isolated service label and private temporary
installation, leaving an existing collector alone:

```sh
cargo build --locked --bin tell-tail
TELL_TAIL_TEST_BINARY="$PWD/target/debug/tell-tail" cargo test --lib \
  native_lifecycle_preserves_credentials_recovers_and_uninstalls -- --ignored
```

This test requires macOS with an active GUI launchd domain. It covers active and
disabled upgrades, explicit rollback, failed activation recovery, credential/config
preservation, edited-exporter refusal, uninstall and interrupted cleanup recovery.

## Install the desktop plugin

In 0.7.0, the panel shows up to 30 recent calls from the existing
feed. Its minute strip counts calls by **first receipt**. The feed has no
separate result receipt time, so the strip cannot show when a late outcome
arrived. Blank intervals can also mean older evidence fell outside the limit.

Choose a tool or a two-second interval to **Inspect** the retained metadata.
**Host completed** alone leaves the execution verdict unknown. Back or Esc
returns frozen. Go live or Space resumes. Details use the same bounded response
and never request a call from another chat. Switching scope clears the strip,
list and pinned details before the next response arrives.

For the tool activity panel, add `zuchka/tell-tail-plugins` in **Plugins → Add a marketplace** on an Apple Silicon Mac and install **Tell-Tail** 0.5.0 or later. In a local Codex chat, open the side-panel tab picker and choose **Tell-Tail**. The panel reads the existing managed collector and refreshes while visible. If it shows Offline, ask Tell-Tail to check tracing status. First-time persistent tracing requires setup and one Codex restart. Run a read-only tool in the adjacent chat and look for its name, outcome and duration. Turn on **All desktop activity** to include other local chats. Switch it off to return to this chat. Each newly opened panel starts with the switch off. If the panel asks for a collector upgrade, updating the managed collector clears its in-memory history.

For the older skill-based installation, download the [local marketplace ZIP](https://github.com/zuchka/tell-tail/releases/download/v0.5.0/tell-tail-macos-arm64.zip). It includes plugin 0.3.0 and Tell-Tail 0.5.0.

To build the current plugin from source, use Python 3.11+ and the repository's Rust toolchain:

```sh
python3 scripts/package-tracing-plugin.py
```

This produces `dist/tell-tail-macos-<architecture>/` and a ZIP of that local
marketplace, including the executable, onboarding skill, dependency notices and
build provenance. Users of the built bundle do not need Python, Node or Rust.
Extract the ZIP and add its directory as a local marketplace in Codex (or
`codex plugin marketplace add /absolute/path/to/extracted-marketplace`), install
Tell-Tail, then run its setup. The source directory alone lacks the executable;
install the generated bundle. A fresh macOS arm64 desktop install, onboarding
from the cached plugin, clean collector setup, app restart, and live GitHub and
Railway capture were [verified](validation/plugin-trace-desktop-install-2026-11-19.json).
Desktop install/setup clicks were user-assisted because Codex blocks automated
control of its own window; catalog, files, service, calls and dashboard were
independently checked. GitHub Releases distributes the local marketplace ZIP.

The [supported onboarding mechanism](https://developers.openai.com/plugins/build/plugins#add-an-onboarding-skill)
is a skill invoked when users run setup after installation. This package has no
silent lifecycle hooks. Setup installs the service/config described above. Before
removing the plugin, run `tracing uninstall` to clean up the separately installed
service. The published 0.5.0 tracing dashboard keeps a bounded in-memory
history. For the opt-in reliability archive in 0.6.0, see
[saved reliability history](DESKTOP-ACTIVITY.md#saved-reliability-history).

## Build a standalone plugin ZIP

On an Apple Silicon Mac, build from the release commit:

```sh
python3 scripts/package-tracing-plugin.py --submission
```

The command prints the path and SHA-256 of
`dist/tell-tail-plugin-<version>-macos-arm64.zip`. Its root contains the manifest,
onboarding skill, native executable, privacy policy, icons, and license notices.
The default packaging command still builds the local marketplace for desktop tests.

The current MCP-backed panel is distributed through the project's catalog. Public directory submission of a local MCP server requires [OpenAI partner approval](https://developers.openai.com/plugins/deploy/desktop-only).

For an approved organization, in the [OpenAI publishing portal](https://platform.openai.com/plugins), select
the verified publisher, choose a skills-only upload, and upload the plugin-only
ZIP. Check the imported listing, [privacy link](https://tell-tail.dev/privacy),
and Desktop only setting. Resolve automated findings, complete the policy
attestations, submit for review, and select **Publish plugin** after approval.

## Manual foreground exporter setup

Use a private directory and a stable loopback port:

```sh
mkdir -p "$HOME/.config/tell-tail"
chmod 700 "$HOME/.config/tell-tail"
cargo run --locked -- ai --trace-port 4318 \
  --trace-token-file "$HOME/.config/tell-tail/trace.key" \
  --trace-config-out "$HOME/.config/tell-tail/otel.toml" --open
```

The receiver creates a random credential file with mode 0600 if it does not exist.
It writes a new mode-0600 exporter fragment and refuses to overwrite an existing
fragment. Neither option edits your client configuration. Keep both files private;
do not paste their contents into issues, chats, URLs, or command arguments.

1. Back up `~/.codex/config.toml` privately.
2. Review the generated fragment and merge its `[otel]` settings into the user
   configuration. Do not append a second `[otel]` table. Preserve an existing or
   managed exporter; where required, use an approved collector routing setup.
3. Restart the desktop app so the relevant execution engine loads the exporter.
4. Invoke a read-only plugin tool. Open **Tools & MCP** and check for the
   tool’s name, outcome and duration.

The generated fragment disables prompt and agent-response logging. The exporter
may still send tool arguments/output in a batch. The default receiver discards
these fields. Opt-in local call inspection retains the bounded fields described above. Unknown fields are never printed.
The receiver is an in-memory diagnostic tool, not a durable audit system.

On later collector starts, reuse `--trace-port` and `--trace-token-file`, and omit
`--trace-config-out` unless you want a new fragment at a new path. Port `0` chooses
an available port, useful for tests, but the exporter must use that chosen port.
The dashboard runs on a **separate** loopback port printed at startup.

For headless AI Activity, replace `--open` with `--output json`. The stream
emits `activity_item`, `activity_sources` and `activity_gap` envelopes. Scripts
that consume `call_update`, `trace_source` and `trace_gap` can use the `mcp`
command with the same receiver options.

## Disable and restore

Restore the original `[otel]` settings (or remove only the section you added),
then restart the client to unload the exporter. Stop Tell-Tail with Ctrl+C after
that restart. Restoring the file alone does not unload an exporter already held
in memory by the current app process. Delete the private credential/fragment
when you no longer need this configuration. Never leave an active exporter
pointing at a stopped temporary receiver.

## Limits and failure behavior

- Separate authenticated loopback intake; exact Host, no browser Origin, no
  compression/chunked transfer; HTTP/protobuf only at `POST /v1/logs`.
- 1 MiB requests, 1,024 records per batch, 32,768 inspected protobuf fields,
  four simultaneous connections, and a two-second total connection deadline.
- At most four queued batches and 1,024 queued observations, whichever is reached
  first. Saturation returns 503; invalid/oversized requests get explicit rejection.
- 2,000 current calls, 8,000 revisions, bounded deduplication/source indexes, and
  a 16 MiB conservative store charge. Eviction can expire paused snapshots.
- Browser pages contain at most 100 calls / 64 KiB. SSE publishes coalesced source
  status/watermarks at up to five changes per second, with bounded stream slots.
- Source counters expose rejected batches/records and ignored non-tool events.
  `quiet` means no recent telemetry; it does not prove a client disconnect or
  a failed service. Exporter batching and rejection can cause delay or gaps.

No-default-features builds retain passive and finite replay modes and reject
network intake explicitly. Synthetic fixtures use no client logs/settings:

```sh
cargo run --locked -- ai --trace-replay \
  tests/fixtures/tool-trace/lifecycle.ndjson --output json --once
```

For an offline browser demo using that same fixture, use `--open` instead of
`--output json --once`. The page explicitly labels imported synthetic evidence;
no listener or client-log collector is started for this replay.

The [implementation plan](PLAN-PLUGIN-TRACING.md) records the intended contracts.
The two 24-hour soak scenarios remain optional, non-blocking background checks.

<a id="reviewed-client-changes-in-development-builds"></a>

### Reviewed client changes

The picker stages machine settings separately from the current project's
source list. Enter shows the review. Esc cancels without writing and **w**
requires you to undo staged changes. Tell-Tail rechecks the original bytes
and permissions before applying an edit. Existing destinations, ambiguous
settings and files changed during review need a fresh review or a skip.
A client may still need a restart or its own trust confirmation.

The receiver accepts version 1 local observer events over
authenticated HTTP. Each event is limited to 16 KiB and shares the existing
connection, queue and deadline limits. A malformed event is rejected as a
unit. The original Codex protobuf endpoints and credentials remain valid.
Only a real accepted completion advances the agent's last-result time.

<a id="development-client-checks"></a>

### Tested clients and limitations

| Client and host | Verified capture | Remaining checks |
| --- | --- | --- |
| Codex CLI 0.171.0-alpha.13.2 on macOS 27 arm64 | Interactive CLI and `codex exec` against a mock model, real shell call, binary OTLP, timing, inspection off and on, exit 0, alternate home | Concurrent Desktop sessions |
| Claude Code CLI 2.1.220 on macOS 27 arm64 | Parallel Read success and missing file failure, HTTP/protobuf, IDs, durations, optional paths, a denied Write and a real Agent with a child Read | Parent link unavailable in logs. Desktop Code UI unverified. |
| Codex Desktop 26.1111.21308 | Prior [desktop checks](#verified-scope) | Repeat on the development service alongside the CLI |
| Claude Desktop 1.24012.9, local Code runtime 2.1.209 | Bundled executable running in a disposable CLI home, authenticated chunked protobuf | Actual Code tab delivery, policy and remote hosts are unverified. Chat and Cowork are excluded. |
| Pi 1.5.2 on macOS 27 arm64 | Live extension, saved and unsaved sessions, good and failing tools, timing, inspection, reinstall and saved/live deduplication | Explicit parent links and interruption are fixture only |
| Cursor editor and Grok Build terminal on macOS | Fixture only. Separate hook formats, passive responses and offline delivery tested with the installed helper | Neither client was available. Verify versions, trust, tool IDs and subagent evidence independently. Legacy Cursor terminal is unverified. |
| OpenCode 2.4.6 on macOS 27 arm64 | Authenticated service, read success and error, shell command opt-in, reconnect and opt-out | Earlier 1.19.6 lacks this service. Forks and retries are fixture tested. |
| Linux 6.10.14 arm64 | Log plus synthetic saved Pi session in a real terminal, saved resume and scoped reader tests | OpenCode client delivery on Linux and x86_64 runtime unverified. No managed Mac capture. |

Codex CLI and Desktop can use the same exporter. A result without surface
evidence appears once under Codex, across all chats. A separate Desktop
exporter is unnecessary. The [contributor probe](../scripts/check_agent_clients.py)
uses temporary configuration and no model account.

Claude Code CLI uses a logs-specific HTTP/protobuf destination and
authentication header in the user settings environment. The picker enables
telemetry and selects the OTLP log exporter. It leaves metrics and trace
destinations alone. A global or logs-specific destination can block setup.
The receiver requires the Claude Code service resource and matches the
tool-use ID inside its session. It discards prompts, outputs and error
messages. A rejected decision carries no execution verdict or timing.

**Optional Claude Code inspection** checks the exact session and tool-use
ID against the last 1 MiB of a matching local session when a result arrives.
It checks up to 128 project folders and 256 recent lines, with at most 16
lookups per batch. Bash commands and Read, Edit or Write paths may be
sensitive. At most 1,536 bytes are available through the private input
request. Missing files, late writes and unmatched IDs leave the input
unknown. No additional trace destination or prompt logging is enabled.
In a nested CLI run the client reported both Agent and Read. Its logs did
not prove the relationship between them, so Inspect leaves the parent
unknown. Conversation branch IDs do not establish tool parents.

Claude Desktop 1.24012.9 included a local Code runtime 2.1.209 on the
test Mac. Its presence is discoverable. End-to-end delivery from the Code
tab is unverified. A result from shared settings remains labeled Claude
Code because the CLI and Code tab cannot reliably be distinguished.

The bundled runtime passed the same isolated CLI test using chunked
HTTP/protobuf. The authenticated Claude logs route applies the same body
limit and deadline to both HTTP transfer formats. SSH and cloud sessions
may send to a different localhost. Tell-Tail does not relay those events.

### OpenCode local service

OpenCode 2.4.6 on macOS arm64 passed the real-service test with local
mock inference. The volatile event stream signals that state changed.
Tell-Tail reads up to eight matching sessions and twelve recent assistant
messages per session, with a 512 KiB response limit. A fork has its own
session ID. A retry in a new message has its own invocation. Replayed
messages retain their prior call identity. Overflow, disconnection or a
truncated page can leave partial coverage. Short-lived progress may be
coalesced. A session parent alone never proves a tool parent.

An inspected result with an explicit parent tool ID can link to the
retained parent in trace detail. The link uses a local call number at
the selected revision. A different agent, execution, scope, conflicting
identity or missing parent cannot supply that link. Native identifiers
and command previews stay out of ordinary responses.
