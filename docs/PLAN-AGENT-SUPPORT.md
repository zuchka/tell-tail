# One-command monitoring for coding agents

Implementation record · December 8, 2026 · `codex/agent-support`

See the [integration result](VALIDATION-AGENTS.md#integration-result) for
the tested versions, setup and recovery paths, and outstanding checks.
Steps 4.5, 6.2 and 6.3 remain open for native client verification.

## Start here in a new chat

Implement this plan in the Tell-Tail repository. Start from the latest
`origin/main`. Read `AGENTS.md` and this entire plan, inspect the current
checkout, then start with Step 1. Work through the steps in order. Keep going
through independent work if a particular client is unavailable. Record the
exact gap and the next verification needed. Do not claim live support based
only on a fixture.

The user wants to run **`tell-tail .` once in a project**, select several logs
and coding agents together, approve any capture changes in plain English, and
return to the same monitor next time. Tell-Tail must discover the installed
clients and handle the necessary exporter, hook, extension, service or reader
setup itself. No second setup command, shell profile edit, hand-edited config,
separate telemetry stack, account with Tell-Tail or manual plugin installation.

**Scope** includes Codex Desktop and CLI compatibility, Claude Code CLI,
the Claude Desktop **Code tab**, Pi coding agent, Cursor editor and terminal,
and OpenCode. **Exclude Claude Chat and Cowork.** Preserve existing passive
Claude Desktop MCP diagnostics as an independent source.

**No release.** Keep developing from main. Do not bump versions, tag, publish,
deploy, update a package registry or change the user's live agent settings
while implementing this plan. Test setup with disposable homes and isolated
services. Leave PR creation and merging for a separate request.

### Prepare the implementation branch

1. Inspect `git status -sb`, `git worktree list` and the active branch. Fetch
   `origin/main`. The starting reference was [merge #40](https://github.com/zuchka/tell-tail/pull/40)
   at `0410d4d`, including [project picker #39](https://github.com/zuchka/tell-tail/pull/39).
   Both merged before all CI finished. Check the latest main runs for baseline
   failures and record any that affect this work. Use newer main commits if present.
2. Keep this plan available. If it's only on the handoff branch, read it with
   `git show codex/plan-agent-support:docs/PLAN-AGENT-SUPPORT.md` before changing
   branches. Create a fresh `codex/agent-support` branch or worktree from
   `origin/main`. Bring the documentation commit onto it if absent. Preserve
   existing worktrees and uncommitted work. No need to revive the release branch.
3. Read [One Tell-Tail](PLAN-ONE-MONITOR.md), [Design](DESIGN.md),
   [monitor implementation](PLAN-MONITOR-IMPLEMENTATION.md),
   [project setup](WORKSPACES.md), [tracing](PLUGIN-TRACING.md) and
   [development checks](DEVELOPMENT.md). Build the default executable and
   exercise the existing picker before editing.
4. Treat each numbered substep below as one **small, verified commit**, or
   split it further at a natural boundary. Include its regression tests and
   directly related docs in that commit. Commit before starting the next
   independent change. Preserve history without squashing. The short titles on
   the checklist describe the intended commit boundaries.
5. Track progress by checking off completed items here or in a linked
   validation record. For each interval record client and host versions,
   test commands, actual results, evidence type, open gaps and the next step.
   Keep real prompts, paths, identifiers, credentials and config contents out
   of the record. The next chat should be able to resume without this chat.

## What the user should experience

A developer has an API log, a worker log, Codex and Pi. On the first launch
they see available sources and what is already configured. They choose both
files and both agents, enable tool timing, allow inspection for Pi only, and
leave saved activity off. The review explains what changes on this machine.
After one confirmation, all four sources share the same Watch pane. A failed
call opens in Inspect while both files continue collecting. The next launch
resumes those four selections. Pressing **s** discovers a newly installed
agent without selecting it or resetting the other choices.

| Picker choice | Scope and effect |
| --- | --- |
| **Show this agent here** | This project's saved source list. Hiding a row leaves capture in other projects alone. |
| **Monitor tool calls and timing** | Per agent or shared client configuration. Install or connect the minimum supported local capture path. Show when other projects or sessions are affected. |
| **Inspect commands and nested calls** | Per supported agent. Explain what sensitive details become accessible. Requires basic monitoring. Enable only supported details. |
| **Remember activity for 7 days** | One existing, explicit machine-wide history preference. Explain which sources it covers, preserve custom limits and show the actual retention. The default cap is 100 MiB. |

- Keep **Now** separate from proposed changes. Distinguish detected, off,
  configured, awaiting restart, waiting for first result, receiving, quiet,
  disconnected, partial, managed elsewhere and unsupported. A healthy service
  alone never proves a client sent a tool result.
- First launch and **s** show new candidates unchecked. Keep **Space** to
  toggle, **a** to add a file, **c** to clear project selections, **Enter**
  to save, **y** to confirm machine changes, **w** for watch once and **Esc**
  to cancel. Watch once cannot silently apply staged machine changes. Preserve
  `--choose`. Saving a project works even when activity history is off.
- Show only relevant rows, with short labels and an on-focus explanation.
  If a client needs a restart or native trust prompt, say which client and
  why. Never silently restart a working agent, approve trust on the user's
  behalf or ask them to paste a setup command. Offer retry, repair or skip
  in the picker. A policy lock must leave other choices usable.
- A project selection controls visibility. It does not prove that a call
  belongs to that directory. Show **This project** only with matching
  evidence. Keep **All chats** or **All projects** explicit and opt-in for
  new sources. Preserve existing Codex selections and their visible scope.
- Keep Watch and Inspect, their 60-second default, stable source order, fixed
  terminal dock, bounded frozen evidence, Back and explicit return to live.
  Preserve one-file and stdin use without any agent probing or service startup.
  No new top-level dashboard, health score or billing product.

## Starting point and research evidence

The default macOS build already manages a local authenticated receiver and a
login service. Codex sends tool results as binary OTLP/HTTP logs and optional
link information as traces. On-demand inspection also uses local session
records. SQLite history is separate. Linux currently has project file selection.
The [current scope guide](WORKSPACES.md#what-do-the-three-settings-do)
documents these boundaries.

| Client | First capture path to implement | Additional evidence worth preserving |
| --- | --- | --- |
| Codex CLI and Desktop | Reuse the working exporter and receiver. | Command inspection and proven child links. Identity and project attribution can be incomplete. |
| Claude Code CLI | Built-in OpenTelemetry logs sent directly to Tell-Tail. | Decisions, optional trace parents, hook working directory and subagent IDs. |
| Claude Desktop Code tab | Reuse Claude Code parsing. Verify settings and delivery separately for the actual host. | Session context, linked tools and task details where available. |
| Pi | Read selected saved session records. Use a bundled extension for live lifecycle events, including unsaved sessions. | Tool progress, parent call IDs, branches, usage and compaction. |
| Cursor | Install a small local observer through supported hooks. Detect editor and terminal capabilities separately. | Shell, MCP, file changes, failure types and subagent relationships. |
| OpenCode | Attach to the authenticated local service and reconcile events with retained session messages. | First token, retries, project and parent session IDs, structured errors and usage. |

**What was actually tested before this plan**

- Codex CLI `0.171.0-alpha.13.2` ran `codex exec` against a mock model and an
  isolated Tell-Tail receiver. A harmless shell call produced a tool name,
  success, 76 ms, exit code 0 and the exact input on request. Interactive
  sessions, other homes and every nested case still need coverage.
- Claude Code CLI `2.1.220` sent OTLP/HTTP **JSON** to an isolated probe.
  A successful read took 5 ms and a missing-file failure took 8 ms. Logs
  contained tool decisions, results, call IDs and request usage. A separate
  run produced interaction, request and tool spans. This tested Claude's
  output. The production Tell-Tail binary protobuf path still needs a test.
- Pi `1.5.2` ran a synthetic tool in a disposable home. A test extension saw
  matching start and end IDs, command, output, success and 12 ms. The saved
  session also contained the working directory and result duration.
- Claude Code in Desktop, Cursor and OpenCode were researched from first-party
  documentation. Verify real installations before declaring support. Recreate
  the probes as sanitized fixtures and repeatable tests. Do not depend on
  ignored scratch scripts from the prior chat. Timings above are examples.
  Assert the presence and meaning of duration without hard-coding the values.

### Acceptance check for every added agent

Do this as part of each provider's implementation, before moving on. Split
the work into smaller commits if any checklist item spans unrelated concerns.

1. Use a clean disposable home. Start with a project containing one log.
   Confirm discovery makes no changes. Cancel and compare files byte for byte.
2. Launch `tell-tail .` again, choose the log and agent, and approve the
   proposed setup. Verify the installed path works independently of the repo.
   If the client needs to reload, confirm that the picker explains it.
3. Generate one successful action, one failed action and, where supported,
   one denied action. Compare the source IDs, actual outcomes, counts and
   timing to the monitor. Check the metadata-only view for private canaries.
4. Enable inspection separately. Check a pair of simultaneous calls and a
   nested call where supported. Missing links must stay unknown. Turn it off
   and verify previously captured sensitive details are no longer accessible.
5. Quit, resume and reopen settings. Verify the saved list and **Now**.
   Repeat in a second project with a different selection. Simulate an
   offline agent, then recover without interrupting the file follower.
6. Enable and disable history, check the saved summary after a restart, and
   verify that hiding a source does not disable it for the other project.
   Remove the integration and compare unrelated settings with the original.
7. Update that interval's docs and validation record. Mark each capability
   **verified with a client**, **fixture only**, **unavailable** or **unverified**
   by version and platform. A developer without the client must still be able
   to run the deterministic suite offline.

## Step 1 · Establish a baseline and a common agent identity

- [x] **1.1 — Pin today's behavior.** Add regression fixtures for a version 1
  project with files, `Desktop(Host)` and `CodexTools`. Exercise existing
  Codex results, passive MCP, inspection off, history off and a collector
  outage. Record baseline tests in a new `docs/VALIDATION-AGENTS.md`.
- [x] **1.2 — Carry provider identity through a tool call.** Start with
  [Observation](../src/tool_trace/model.rs), correlation and storage. Separate
  provider, client surface when proven, capture method, source epoch, session,
  invocation and parent. Preserve old serialized inputs. Raw IDs stay internal.
  Test two clients reusing identical IDs, duplicate delivery, missing IDs,
  out-of-order completion, cancellation, denial, failure and unknown success.
- [x] **1.3 — Remove hard-coded Codex attribution.** Inspect
  [activity projection](../src/activity/project.rs),
  [monitor rows](../src/monitor/activity.rs), [scope filters](../src/monitor/scope.rs)
  and [history facts](../src/history/fact.rs). Preserve the existing Codex row
  key, legacy filters, replay identity, CLI imports and archive compatibility.
  Give each newly supported agent a stable key. Test that non-Codex fixtures
  never appear in Codex rows, exports, history, reliability groups or the
  chat-scoped panel.
- [x] **1.4 — Establish project scope.** Match explicit project identifiers or
  verified canonical working directories against the selected root. Handle
  symlinks, nested directories, sibling worktrees, multiple workspace roots,
  renamed directories and remote paths without guessing. Use opaque scoped
  identifiers outside the reader. Filter before exposing snapshots, counts,
  details or retained evidence. Test identical tool names in two projects and
  calls with no project evidence.

**Docs at this interval** — Update [desktop activity](DESKTOP-ACTIVITY.md),
[frame contracts](WEB-FRAMES.md) and the validation record with provenance,
duration and scope semantics. Keep future providers marked planned. Preserve
source-reported versus derived duration, first receipt versus completion,
host completion versus tool failure, and unknown versus zero.

## Step 2 · Make discovery, selection and resume provider-aware

- [x] **2.1 — Discover capabilities without reading user content.** Extend
  [project discovery](../src/project/mod.rs) with a bounded, read-only agent
  inventory. Use supported installation locations, trusted executable paths,
  configuration ownership indicators, service availability and session
  directory metadata. Distinguish installed, configured and actually active.
  Honor custom client homes and supported overrides. Don't run binaries from
  the checkout, evaluate repository configuration, contact cloud APIs, scan
  arbitrary ports or open chat bodies during discovery. Test broken links,
  inaccessible files, stale directories, multiple installations and timeouts.
- [x] **2.2 — Remember project sources safely.** Extend
  [private project settings](../src/project/settings.rs). Read version 1
  unchanged. Introduce a versioned representation for provider selections
  and explicit scope. Migrate on successful save with atomic replacement and
  restrictive permissions. Preserve missing agents for reconnection and
  refuse destructive rewrites of unknown newer versions. Never store raw
  content, credentials or instructions from the checkout. Test corrupt files,
  duplicate sources, concurrent edits, cancellation and separate worktrees.
- [x] **2.3 — Replace the fixed three-option array.** Refactor
  [picker options](../src/tui/project/options.rs) and
  [picker navigation](../src/tui/project.rs) into capability-driven rows
  with stable IDs. Keep the existing Codex behavior as the first implementation.
  Separate actual state, proposed changes and per-project visibility. Test
  keyboard navigation, scrolling, dependency toggles, changed settings on
  reopen, watch once, cancellation and rescan at 48 × 14, then 80 × 24.
- [x] **2.4 — Generalize attachment.** Replace Codex-only assumptions in
  [desktop attachment](../src/tui/project/desktop.rs) and the collector
  subset request. Negotiate capabilities with older collectors. A legacy
  `tools` request must not suddenly expose every agent. Do not start duplicate
  readers. A missing agent, stale service or unsupported build keeps file
  followers running and offers a visible retry from **s**.

**Docs at this interval** — Update [project setup](WORKSPACES.md),
[commands](COMMANDS.md), [source guide](guides/sources.md) and picker help
alongside each changed behavior. Show the distinction between configuring
capture on a machine and showing it in one project.

## Step 3 · Make setup reversible and share the collector

- [x] **3.1 — Stage changes before applying them.** Generalize the existing
  [capture preferences](../src/tool_trace/service/preferences.rs) and
  [service lifecycle](../src/tool_trace/service/lifecycle.rs). Each provider
  should report current ownership, supported choices, planned changes,
  affected scope, restart needs and verification status. Re-read before
  applying. Preserve existing exporters, plugin lists, hooks, formatting,
  permissions and unrelated settings. Detect policy locks and concurrent
  edits. Never overwrite another destination or force a global redirect.
- [x] **3.2 — Share one receiver safely.** A non-Codex agent must work with
  Codex absent or disabled. Decouple service health and credential management
  from Codex's config and adapter name. Keep existing Codex routes working.
  Use authenticated local delivery, bounded requests and queues, per-source
  validation, and a small versioned local event format for bundled bridges.
  Prefer the packaged Tell-Tail executable for hooks and embed required client
  extensions in the distribution. Use absolute, safely quoted executable paths.
  Test spaces in paths. Do not leak secrets in process arguments or debug logs.
  Keep inspection permission per provider. A submitted label alone cannot
  grant another provider's inspection privileges. Test wrong credentials,
  oversized payloads, malformed batches, saturation and a stopped receiver.
- [x] **3.3 — Own only Tell-Tail changes.** Apply reviewed changes using
  locking, private backups and atomic writes. Track exact owned entries and
  installed helper versions. Verify the service and read back each change.
  On partial failure restore prior owned state without clobbering newer edits,
  keep the previous project list and explain any unresolved change. Test failed
  activation, interrupted upgrade, retry, repair, disable and uninstall. Turning
  off one agent must leave the others running. Stop a shared service only when
  no remaining consumer needs it. Preserve the existing Codex management CLI.
- [x] **3.4 — Verify the full path.** Provide an in-picker check for local
  delivery, separately showing the last real result from that client.
  Synthetic checks must never enter real history or count as client activity.
  Review first-time consent, restart effects, credential reuse and history
  changes. On resume re-read real settings and report drift without silently
  reinstalling anything. Keep local readers usable where no daemon is needed.

**Docs at this interval** — Update [tracing](PLUGIN-TRACING.md),
[operations](OPERATIONS.md), [privacy](guides/privacy.md) and
[troubleshooting](guides/troubleshooting.md). Document recovery from within
the picker, which configuration belongs to whom, what persists, what a
restart clears, and what a managed policy prevents.

## Step 4 · Prove Codex compatibility, then add Claude Code

- [x] **4.1 — Cover Codex CLI alongside Desktop.** Turn the mock-model
  `codex exec` test into a reproducible isolated check. Exercise a shared
  config, alternate `CODEX_HOME`, tools with and without inspection, and
  existing exporters. Verify a real interactive session when available.
  Avoid two copies of a call when the clients share a configuration. Preserve
  the existing all-chats label unless stronger evidence is available.
- [x] **4.2 — Decode Claude Code results.** Add sanitized log fixtures and
  an adapter alongside [Codex OTLP parsing](../src/tool_trace/otlp.rs).
  Confirm the binary OTLP representation before enabling it. The JSON probe
  used `claude_code.tool_result` in the body and `tool_result` as the event
  attribute. Check both with trusted source identification. Handle string
  booleans and numeric strings, `session.id`, `prompt.id`, `tool_use_id`,
  MCP identity, reported duration and safe error categories. Rejected requests
  may have only a decision event. Never count a denial as an executed failure.
- [x] **4.3 — Configure Claude Code CLI from the picker.** Use the supported
  user settings environment block. Confirm `CLAUDE_CODE_ENABLE_TELEMETRY`,
  `OTEL_LOGS_EXPORTER`, a signal-specific local OTLP endpoint, protocol and
  auth headers on the target version. Prefer HTTP/protobuf. Keep unrelated
  metrics and traces untouched. Project settings cannot reliably set the
  destination. Respect managed settings, inherited overrides and existing
  collectors. Verify a fresh process produces one successful and one failed
  call. Repeat setup twice and disable without changing unrelated config.
- [x] **4.4 — Add optional Claude inspection.** Evaluate the version's native
  trace exporter, including `CLAUDE_CODE_ENHANCED_TELEMETRY_BETA` where
  required. Add only the hooks needed for missing data, such as `PreToolUse`,
  `PostToolUse`, `PostToolUseFailure` and subagent start/stop. Match on session
  and tool-use IDs. Join trace parents and agent IDs only when supported.
  Test parallel tools, nested agents, missing parents and duplicate log/hook
  events. Keep prompt and tool-content logging off by default. Prefer bounded
  local lookups to broad content export.
- [ ] **4.5 — Verify the Desktop Code tab separately.** Detect the local
  Code runtime and verify which user or managed settings and hooks it honors.
  Reuse a shared configuration once. Label the CLI and Desktop separately
  only with reliable evidence. For SSH or cloud execution, localhost can
  refer to the remote host. Show an accurate limitation when local delivery
  is unavailable. Do not create an external relay or promise a policy override.

**Docs at this interval** — Add a tested client/version table to
[tracing](PLUGIN-TRACING.md). Update [README](../README.md),
[project setup](WORKSPACES.md), [server guide](guides/servers.md) and
[operations](OPERATIONS.md) for each verified client. Make it clear that
Claude Code tool results and passive Claude MCP diagnostics are separate.

## Step 5 · Add Pi without making extensions mandatory for saved sessions

- [x] **5.1 — Read selected sessions.** Discover the effective Pi home,
  session directory and overrides. After consent, validate a session header's
  working directory and ID before processing its bounded JSONL tail. Track
  offsets privately in memory. Handle partial lines, rotation, forks, disabled
  saving and large files. Show previous records as historical. Store only
  permitted summaries. Never display old data as new live traffic.
- [x] **5.2 — Install a bundled live observer.** Use Pi's supported extension
  loading mechanism, with no package-manager step for the user. Subscribe to
  `tool_execution_start`, `tool_execution_update` and `tool_execution_end`.
  Correlate `toolCallId`, `isError` and optional `durationMs`. A finalized
  call may never have executed. Missing duration stays unknown. Support
  unsaved sessions, reload, shutdown and an unavailable receiver. Keep the
  observer read-only and avoid delaying the tool loop.
- [x] **5.3 — Join live and retained evidence.** Deduplicate both paths.
  Use explicit `parentToolCallId` for nested tools when available. A session
  entry's `parentId` can describe a conversation branch. Never infer a
  subagent from it. Test true concurrent siblings, interrupted calls, branch
  changes, session switches, the user's choice to disable inspection, and
  removal of only Tell-Tail's extension. Verify the packaged build in an
  isolated Pi home with a mock model.

**Docs at this interval** — Show saved-session versus live-extension coverage
in [sources](guides/sources.md), [history](guides/history.md) and
[privacy](guides/privacy.md). Explain why Pi's install/update telemetry
switch is unrelated. Update the README and validation record when verified.

## Step 6 · Add Cursor editor and terminal hooks

- [x] **6.1 — Identify supported clients.** Check installed editor and terminal
  versions independently, including current Grok Build naming and legacy
  Cursor config compatibility. Verify hook schemas and trust behavior. Use
  disposable fixtures for both. Avoid installing the same observer twice
  where a client reads more than one config location.
- [ ] **6.2 — Add local editor hooks.** Merge owned entries into the supported
  hook configuration. Prefer generic pre-tool, post-tool and failure events
  with tool-use IDs. Map duration, working directory, session, conversation,
  model and workspace roots. Separate timeout, permission denial, interrupt
  and tool error. Use shell and MCP hooks only for gaps. Test duplicate events,
  a multi-root workspace and a completely offline collector.
- [ ] **6.3 — Add terminal support and optional inspection.** Validate the
  terminal's own event casing, payloads, trust requirements and support for
  older files. Test subagent start/stop, command inspection and optional
  transcript references. Avoid reading arbitrary paths supplied by hooks.
  Preserve existing permissions and hook responses. The observer must never
  grant, deny or modify an action. Test its neutral response on timeout,
  broken input and failed delivery. Verify both clients independently.

**Docs at this interval** — Update the README, setup and troubleshooting
guides with tested client names, versions, trust prompts and data limits.
Document the local hook method. Enterprise server-side export is optional
and outside the local setup. No public endpoint is necessary for local hooks.

## Step 7 · Add OpenCode using its local service

- [x] **7.1 — Connect without reconfiguring a working installation.** Use
  supported service discovery and authentication. Identify the server version
  and project location. Subscribe to the public event stream for supported
  versions. Verify current `/api/event` semantics and version differences.
  Filter by project and session before retaining anything. Avoid exposure
  over the network. Never take over someone else's server.
- [x] **7.2 — Project tool messages and recover from gaps.** Map tool calls,
  progress, success, errors, interruptions and timing from native events and
  message state. Handle project IDs, session parents, forks and retries.
  After disconnect or overflow, reconcile by stable identifiers against
  bounded retained session messages. Mark unrecoverable intervals partial.
  Test stale snapshots, replayed events and a server restart.
- [x] **7.3 — Fill verified gaps only.** Where a supported installation
  cannot expose the necessary local stream, evaluate a bundled server plugin
  or built-in OTLP logs and traces. Verify the protocol and emitted fields.
  The background service has its own environment. Configure the correct
  process through the picker, preserve existing destinations and avoid
  double counting. Offer the best working path automatically. Verify command
  inspection only when opted in and removal without disrupting other clients.

**Docs at this interval** — Document the supported service versions,
authentication, fallback behavior and reconnect limitations in the README,
project guide, tracing guide and operations guide. Include a real-service
smoke result or label exactly what is still fixture-only.

## Step 8 · Finish the shared experience and verify it

- [x] **8.1 — Inspect mixed sources.** Run two files and two different agents
  in one monitor. Confirm stable ordering, units, timestamps, independent
  quiet/offline states and selected evidence. Test one file and four mixed
  sources at 48 × 14, then 80 × 24, then wide browser and 360 px. Exercise
  keyboard navigation, focus changes, frozen Inspect, Back, resume, setup
  cancellation and a narrow-screen click while updates arrive. Verify that
  the chat panel stays scoped to the proven chat.
- [x] **8.2 — Audit history and privacy across agents.** Read old archives
  and new records together. Verify deduplication across sessions and restarts,
  retention limits, downtime gaps, purge and disable. Preserve custom limits.
  With retention off, save no new summaries. With it on, keep raw paths,
  credentials, prompts, commands, outputs, chat titles and native IDs out of
  archives, exported incidents, diagnostics and default browser responses.
  Include hostile payloads and unique private canaries. Test every reader,
  including Find, linked calls, history and offline replay. Avoid expanding
  capture for existing users without explicit review.
- [x] **8.3 — Prove the installed experience.** Test a clean install and
  upgrade from existing Codex-only setup, two simultaneous projects, a moved
  worktree, shared collector restart, agent removal and reinstallation,
  rollback and uninstall. Verify bundled observers work outside the checkout
  without requiring development tools. Exercise supported Linux readers and
  feature-reduced builds. Record actual platform support per capability.
  Do not silently assume macOS service management exists on Linux.
- [x] **8.4 — Finish the documentation audit.** Test every supported client
  from a clean home using only `tell-tail .` for setup. Refresh GitHub README,
  [docs landing page](README.md), [hosted introduction](guides/index.md),
  [install](guides/install.md), [Watch](guides/watch.md), sources, commands,
  history, privacy, troubleshooting, screenshots and relevant bundled
  [plugin guidance](../packaging/codex-plugin/skills/tell-tail/SKILL.md).
  Use synthetic data in screenshots. Verify links, anchors, labels, keys and
  platform claims. Keep checkout instructions distinct from published releases.
- [x] **8.5 — Record the integration result.** Summarize checks, outstanding
  version gaps, setup paths and recovery behavior in the validation record.
  Keep a small commit for each remaining correction. Report the branch and
  commits, what works in real clients and what remains unverified. Leave
  release, publication and live installation for a separate request.

## Verification recipe for the implementing chat

These are contributor checks. None are steps for a Tell-Tail user. Run focused
tests before each commit, then the relevant full suites at integration points.
Use the repository's [dashboard prerequisites](TESTING-DASHBOARDS.md). Run
feature builds sequentially and rebuild the default binary after asset changes.

```sh
cargo fmt --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
cargo clippy --all-targets --locked --no-default-features -- -D warnings
cargo test --locked --no-default-features
cargo clippy --all-targets --locked --no-default-features --features snapshot-notifications -- -D warnings
cargo test --locked --no-default-features --features snapshot-notifications
cargo build --locked
python3 scripts/check_terminal.py --monitor --alerts
python3 scripts/check_multi_terminal.py
python3 scripts/check_attached_terminal.py
python3 scripts/check_project_terminal.py
python3 scripts/check_backpressure.py
npm --prefix browser-tests ci --ignore-scripts
npm --prefix browser-tests exec -- playwright install chromium
npm --prefix browser-tests test
```

Run the two headed visibility tests using the platform instructions in
[dashboard testing](TESTING-DASHBOARDS.md). On macOS with a GUI launchd
domain, run the existing isolated lifecycle test and extend it to cover
shared ownership. Use the built executable, a temporary label and private
test home. Do not touch the real service.

```sh
TELL_TAIL_TEST_BINARY="$PWD/target/debug/tell-tail" cargo test --lib \
  native_lifecycle_preserves_credentials_recovers_and_uninstalls -- --ignored
```

Build and check the release-mode executable and packaging locally as relevant.
This never authorizes publishing. Keep the two 24-hour stdin/NDJSON and
followed-file/metrics soaks optional and non-blocking. Preserve any results
and report actionable failures separately.

## Research links to recheck as clients change

- **Codex** — [Configuration](https://developers.openai.com/codex/config-basic/)
  and [OpenTelemetry events](https://developers.openai.com/codex/config-advanced/).
- **Claude Code** — [Monitoring and exporter precedence](https://code.claude.com/docs/en/monitoring-usage),
  [hooks](https://code.claude.com/docs/en/hooks) and
  [Desktop Code settings](https://code.claude.com/docs/en/desktop).
- **Pi** — [Extensions](https://github.com/earendil-works/pi/blob/main/packages/coding-agent/docs/extensions.md),
  [session records](https://github.com/earendil-works/pi/blob/main/packages/coding-agent/docs/session-format.md)
  and [JSON events](https://github.com/earendil-works/pi/blob/main/packages/coding-agent/docs/json.md).
- **Cursor** — [Editor hooks](https://cursor.com/docs/agent/hooks),
  [terminal hooks](https://docs.grok.com/build/features/hooks) and
  [enterprise export boundaries](https://cursor.com/docs/enterprise/opentelemetry-export).
- **OpenCode** — [Service discovery and OTLP](https://opencode.ai/docs/troubleshooting/),
  [API and event types](https://opencode.ai/docs/build/api) and
  [server plugins](https://opencode.ai/docs/build/plugins/server/).

The goal is one reliable local monitor. Preserve useful extra evidence when
it comes with the selected capture path. Leave cost dashboards, new cloud
infrastructure and broad transcript collection for separate decisions.
