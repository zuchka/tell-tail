# Coding agent validation

[Integration result](#integration-result) · [Implementation checklist](PLAN-AGENT-SUPPORT.md) · December 8, 2026.

Unless specified below, checks use macOS 27.0 arm64, Rust 1.89.0,
the 0.7.0 development executable and disposable homes. All examples are
synthetic. “Fixture” covers adapter or UI behavior only. Real client
verification is listed separately. No live settings or release changes.

## 1.1 · Baseline

Fetched main at `0410d4d`. Checks and Release were queued at inspection.
The preceding completed Checks run passed. The earlier Release failure
was on another revision. No publication workflow was run for this work.

- `cargo build --locked` passed. System Python lacks pyte. Use the validation
  virtual environment from [dashboard testing](TESTING-DASHBOARDS.md).
- `python scripts/check_project_terminal.py` passed the six original PTY
  scenarios and the added v1 fixture. Two sizes, passive MCP, a synthetic
  authenticated Codex result, disabled inspection and history, cancel,
  collector loss, offline resume and continued file intake passed.
- `cargo test --locked --lib -- tool_trace::otlp project::settings monitor::scope` passed 12 tests. Next, separate provider identity before adding new readers.

## 1.2 · Namespace call and parent identities by agent and surface

`cargo test --locked --lib -- tool_trace::store tool_trace::correlate tool_trace::model` passed 15 fixture tests. Duplicate, missing, late, denied, cancelled, conflicting and shared native IDs covered. Next, carry provenance through projection and archive.

## 1.3 · Project distinct agents through Watch, history and incident replay

`cargo test --locked --lib -- monitor:: history:: incident:: activity::` passed 88 tests. `node --test browser-tests/tool-facts.test.mjs` passed both checks. Six fixture agents with one tool name kept distinct rows and incident clients. Capture adapters are still planned at this interval. Next, scope evidence by verified project.

## 1.4 · Require verified project evidence before admitting local calls

`cargo test --locked --lib -- project::scope tool_trace::store` passed 10 fixture tests. Covered aliases, ambiguous roots, worktrees, rename and replacement, remote and missing context, and identical calls outside the selection. The shared attachment filter follows in 2.4.

## 2.1 · Discover client and session metadata without invoking project tools

`cargo test --locked --lib project::` passed seven tests. Fixture paths included broken links, duplicate locations, a checkout binary and stale settings. Service availability and ownership are separate picker checks. Timeout returns partial inventory. Next, version saved choices.

## 2.2 · Save scoped v2 selections with private atomic compare-and-replace

`cargo test --locked --lib project::settings` passed three tests covering v1 migration only on save, stale writers, corrupt or unknown versions, duplicates, private mode and separate roots. Next, surface discovered agents and staged settings.

## 2.3 · Stage keyed capture choices and scroll newly discovered project sources

`cargo build --locked` and all eight `python scripts/check_project_terminal.py` PTY cases passed. First launch and rescan start new candidates unchecked. A 25-file rescan, Home/End, resizing, review, watch once and cancellation passed. Newly inventoried clients remain unavailable until their adapters land. Next, negotiate subsets.

## 2.4 · Negotiate agent subsets and project evidence before projecting attachments

Four `cargo test --locked --lib -- monitor::scope tui::attach` tests and all eight picker PTYs passed after `cargo build --locked`. The v2 request bypasses the all-source cache. Legacy collectors retain Codex-only requests, including the passive MCP subset. Next, stage reviewed client edits.

## 3.1 · Stage reversible client edits and reject stale or conflicting settings

`cargo test --locked --lib -- service::change service::preferences` passed three tests. Fixture checks covered unchanged neighboring JSON, repeated insertion, duplicate keys, another destination, intervening edits, restore and existing Codex lifecycle choices. Client policy and restart rules follow with each adapter.

## 3.2 · Authenticate per-agent bridge events on the bounded loopback receiver

`cargo test --locked --lib tool_trace::receiver` passed three tests on real local sockets and a saturated queue. Wrong credentials, a different agent route, malformed or oversized events, private text, spaces in paths and the original Codex fixture were checked. Next, share service ownership and verify rollback.

## 3.3a · Track private observer receipts and roll back failed activation

`cargo test --locked --lib service::clients` passed. The disposable-file test checked failed verification, retry, credential reuse, inspection, concurrent edits and exact uninstall. Next, integrate service ownership.

## 3.3 · Keep the shared login service alive for remaining observers

`cargo test --locked --lib -- tool_trace::service tool_trace::receiver` passed 12 tests. `cargo build --locked` and the plan’s ignored native lifecycle test ran in a private GUI launchd domain job. The first two runs exposed a job-retirement race during replacement and uninstall. Waiting for job removal and both sockets fixed it. The rerun passed including rollback, Codex detach/rejoin, observer preservation, credential reuse and uninstall. The other observer was a fixture. Next, check local delivery independently of client receipt.

## 3.4 · Check authenticated delivery separately from real client results

`cargo test --locked --lib tool_trace::receiver` passed three tests. An authenticated probe on a real socket left the batch count, store, last receipt and result map empty. The picker reads last results separately. Next, verify real CLI exports with mock inference.

## 4.1 · Exercise isolated Codex CLI exports against a loopback mock model

Verified with Codex CLI 0.171.0-alpha.13.2 on macOS arm64. `python scripts/check_agent_clients.py codex` passed both configuration homes and inspection choices. One shell call, reported duration and success, no private text in the list, inspected input and exit 0 verified. `python scripts/check_attached_terminal.py` and five `cargo test --locked --lib -- service::preferences setup_config` tests passed. Interactive CLI and simultaneous Desktop delivery remain unverified. Next, verify Claude binary logs before enabling them.

## 4.2 · Decode authenticated Claude Code binary results and rejected decisions

Verified with Claude Code CLI 2.1.220 on macOS arm64. An isolated probe confirmed the resource, body, short event name and string scalars. `cargo test --locked --lib -- tool_trace::otlp tool_trace::receiver` passed 13 tests. After `cargo build --locked`, `python scripts/check_agent_clients.py claude` passed twice against the real receiver with mock inference, two Read calls, success and failure, duration and no private canary. Rejection is fixture only. Raw error strings and prompt identifiers are discarded. Next, integrate user settings.

## 4.3 · Stage Claude Code user telemetry in the project picker

`cargo test --locked --lib service::claude` passed repeat, signal isolation and exact disable fixtures. All nine `python scripts/check_project_terminal.py` cases passed after a default build, including Claude review, cancel, watch-once protection and managed skip. The CLI probe used isolated user settings with the same fields. Full installed picker-to-client acceptance remains separate. Next, bound optional inspection.

### Baseline CI follow-up

[Main Checks](https://github.com/zuchka/tell-tail/actions/runs/48131412552)
finished with two Linux dashboard failures. Saved MCP recovery failed during
history status and the log source edit test read text from an absent node.
[Main Release](https://github.com/zuchka/tell-tail/actions/runs/48131412030)
reported a cancelled macOS archive and skipped publication. No workflow
was dispatched or retried. Recheck both browser cases in Step 8.

## 4.4 · Look up Claude tool inputs by exact session and invocation on opt-in

`cargo test --locked --lib -- claude_inspect service::claude` passed both fixtures. After a default build, both `python scripts/check_agent_clients.py claude` variants passed with 2.1.220. A trace probe using enhanced telemetry yielded tool spans and IDs but no proven parent or command for the Read pair. Local input lookup distinguished both concurrent paths, with no inspection fields when off. Bash is fixture only. Nested Claude agents and denials need live verification. No extra trace destination or duplicate hook installed.

## 4.5a · Distinguish a local Desktop Code runtime from the chat application

`cargo test --locked --lib project::agents` passed two discovery fixtures. Desktop 1.24012.9 has runtime 2.1.209. Launching only that runtime in a disposable CLI home confirmed user telemetry settings and chunked HTTP/protobuf. The production receiver rejected the framing. Next, handle bounded chunked Claude logs. Interactive Code tab delivery, native trust and remote hosts remain unverified.

## 4.5 · Accept bounded chunked protobuf from the bundled Code runtime

`cargo test --locked --lib tool_trace::receiver` and both isolated `python scripts/check_agent_clients.py claude` runs passed with runtime 2.1.209, inspection off and on. Only the bundled executable was launched. Desktop UI, remote hosts and policy behavior remain unverified. Next, validate Pi saved sessions.

## 5.1 · Follow bounded project-matched Pi session tails after selection

`cargo test --locked --lib project::pi` passed rotation, partial record, large tail, project exclusion and fork fixtures against Pi 1.5.2’s documented format. All ten `python scripts/check_project_terminal.py` cases passed after a default build. New results appeared once, old failures stayed historical across reopen, and no extension was written. Next, test the bundled observer with real Pi.

## 5.2 · Bundle a passive Pi lifecycle observer in reviewed project setup

`cargo test --locked --lib service::pi` passed install, toggle, repeat, removal and collision checks. After a default build, `python scripts/check_agent_clients.py pi` passed Pi 1.5.2 with local mock inference and a real receiver in both saved and unsaved modes. Bash and read delivered two distinct timed results with opposite tool error flags. The first probe overlapped an older build and was rerun after linking. Next, check identity and simultaneous readers.

## 5.3 · Reconcile new saved Pi results with the same live invocation

Seven focused tests passed with `cargo test --locked --lib -- bridge::tests project::pi service::pi tool_trace::receiver`. Concurrent sibling order, explicit parents, session switches, gaps and opt-out are fixture tested. `cargo package --locked --offline --no-verify --allow-dirty` included the observer. `python scripts/check_agent_clients.py pi` with that extracted package and a rebuilt receiver passed both Pi 1.5.2 modes. Nested calls, reload during execution and interrupted shutdown still need interactive Pi verification. Next, separate Cursor and terminal hook formats.

## 6.1 · Distinguish Grok Build terminal metadata from legacy Cursor discovery

`cargo test --locked --lib project::agents` passed three tests including disposable editor and terminal layouts. Current vendor references are linked in WORKSPACES. No Cursor, Grok Build, cursor-agent or grok installation was found. Trust and actual hook delivery remain unverified. Next, add passive post events only because editor permission hooks can fail closed.

## 6.2 · Merge passive Cursor result hooks and bound offline delivery

`cargo test --locked --lib -- service::hooks monitor::activity` passed three fixture tests. `python scripts/check_agent_hooks.py` exercised a copied executable, malformed and oversized input, duplicate timeouts, an unavailable receiver and empty stdout and stderr. Timeout, denial, cancellation and multi-root exclusion are distinct in fixtures. No pre-tool gate installed. Model parameters, transcript and output are deliberately ignored. Client delivery is unverified.

## 6.3 · Observe passive Grok Build terminal results with a separate user hook

`cargo test --locked --lib service::hooks` passed three tests. `python scripts/check_agent_hooks.py` passed with the copied binary and real receiver, including shared IDs, terminal denial, blocked input timeout, offline delivery, a Grok compatibility invocation and empty responses. No native clients available. Subagent events without tool identity are ignored and no transcript paths are opened. Actual trust prompts, ID fields and command capture require verification in each client. Next, probe OpenCode.

## 7.1 · Authenticate and subscribe to an existing loopback OpenCode v2 service

Verified on macOS arm64 with the official isolated OpenCode 2.4.6 binary. `cargo check --offline` resolved the already locked base64 crate. `cargo test --locked --lib project::opencode -- --ignored` passed against a disposable service and proved registration, info, location and server.connected on /api/event. The older 1.19.6 CLI lacks this service interface. No existing service or client config touched. Next, project scoped messages after event notifications.

## 7.2 · Reconcile bounded OpenCode tool state on stream updates and restart

`cargo test --locked --lib project::opencode` passed the stale snapshot, fork, retry and replay fixture. `python scripts/check_opencode.py` passed on real OpenCode 2.4.6 with an authenticated service, isolated mock inference, one valid read and one missing-file failure at 48 × 14, offline transition and restart. Initially the mock used an obsolete argument name and correctly reported two errors. The test now compares actual client outcomes. The reader coalesces progress and marks gaps partial. Next, evaluate inspection and fallback.

## 7.3 · Remember optional OpenCode command inspection within the selected project

Four project reader and settings tests passed with `cargo test --locked --lib -- project::opencode project::settings`. After rebuilding, `python scripts/check_opencode.py` passed real v2.4.6 picker opt-in, opt-out, tool counts and restart. Command extraction and private serialization are fixture tested. No extra plugin or OTLP destination was justified for this service. Older clients remain unavailable. Next, test mixed layouts.

## 8.1a · Keep long mixed-agent reviews navigable at 48 × 14

All eleven `python scripts/check_project_terminal.py` cases passed against the default build. A compact eleven-choice review kept confirmation keys visible, scrolled to the last restart warning and cancelled without creating an extension or login service. Next, exercise two files and two agent rows together.

## 8.1b · Show tool duration while inspecting a mixed project in the terminal

Eighteen `cargo test --locked --lib -- monitor::activity tui::monitor::multi` checks passed. The mixed_agents PTY case passed first at 48 × 14 and then 80 × 24. Codex and Pi remained distinct beside two files, a frozen Pi call showed 30 ms, Back stayed frozen, Space resumed and the selected file showed the intervening error. A stopped collector left Pi historical and Codex offline after resume. Next, wide and narrow Chromium.

## 8.1 · Exercise authenticated mixed-agent Watch across desktop and mobile widths

`node --test browser-tests/agents.test.mjs` passed Chromium 1280 and 360 px with two real files, Codex and Pi, live updates during selection, Back, resume and private canaries. `cargo test --locked --lib -- panel_filters_full_retention providers_isolate_native_ids` passed. Default clippy passed. The separate native panel browser test requires a desktop-panel binary and will be rerun with that build during integration.

## 8.2a · Audit archive and incident privacy for all six agent identities

Five `cargo test --locked --lib -- history::fact history::diagnostics incident::record` checks and all four `cargo test --locked --test doctor_live` checks passed. Verified pre-origin decoding, provider and session isolation, stable keys across collector restarts, custom retention, private canaries, incident re-keying and diagnostics. Default Rust suite found a stale duration fixture. Chromium passed both prior main failures but had a rolling-window timing failure under concurrent builds. Both headed visibility cases passed. Next, refresh and independently recheck the fixture and browser suite.

## 8.2b · Refresh the shared browser minute for tool duration evidence

The fixture generator changed only tool note details. `cargo test --locked --lib browser_matches_the_terminal_minute_without_rounding_counters` passed without the update flag. All 24 isolated `node --test browser-tests/live.test.mjs browser-tests/monitor.test.mjs` checks passed, including the previously failing rolling-window assertion. Next, verify explicit parent links.

## 8.2 · Expose only proven local parent numbers at the inspected revision

`cargo test --locked --lib providers_isolate_native_ids` and five `node --test browser-tests/agents.test.mjs browser-tests/tool-trace.test.mjs` checks passed, including privacy, pinned parent, mobile inspection, explicit input requests, wrapper links and offline replay. A missing or expired parent stays absent. The preceding dashboard suite exercised Find, archive and incident readers. Next, verify shared lifecycle transitions.

## 8.3a · Preserve non-Codex observers through shared receiver upgrades and rollback

`TELL_TAIL_TEST_BINARY` with `cargo test --locked --lib native_lifecycle_preserves_credentials_recovers_and_uninstalls -- --ignored` passed on the macOS GUI domain in 27.84 s. The temporary label covered Codex-only upgrade, failed activation recovery, receiver-only upgrade and rollback, preserved credentials, re-enabling Codex and uninstall. No live label used. Next, test installed picker activation.

## 8.3b · Drive the packaged picker through real isolated Codex, Claude and Pi clients

`python scripts/check_agent_install.py` passed from an extracted Cargo package using a test-only launchd label and ports. A single reviewed `tell-tail .` activated all three clients against mock models. Verified cancellation, five calls without duplicated Pi results, two simultaneous projects, resume, v delivery check, removal and original Claude bytes. The first harness stopped draining the PTY while awaiting inference and hit backpressure. Continuously draining it fixed the test. `check_terminal.py --monitor --alerts`, multi, attached, twelve project checks and backpressure all passed.

## 8.3c · Offer reviewed collector repair without reconfiguring clients

macOS 27 arm64, default build. `cargo test --locked --lib service::preferences` passed both lifecycle selection tests. `cargo build --locked` and the managed and empty picker PTYs passed at 48 × 14, including staging repair, reviewing and undoing it. Resume keeps the files usable when ownership has drifted. Next, verify the feature-reduced builds and apply repair in the disposable installation.

## 8.3d · Keep archive checks available in builds without incident replay

`cargo fmt --check`, default clippy and `cargo test --locked` passed (383 passed, two isolated tests ignored). The first minimal and notifications runs exposed a web-only import and incident test dependency. Gated those assertions while preserving the archive tests. `cargo clippy --all-targets --locked --no-default-features -- -D warnings` now passes. Full reduced suites are running. Next, exercise the interactive client.

## 4.1 · Exercise interactive Codex with the same isolated exporter checks

During installed validation, `python scripts/check_agent_clients.py codex-tui codex` passed all four runs on 0.171.0-alpha.13.2 with a local mock model. Each produced one real timed call, matching command and exit code only when requested. The first ad hoc TUI probe started a temporary daemon that raced cleanup. The repeatable test uses the inline UI with `--no-daemon` and disables network Git transports. Shared native IDs are covered by store tests. Simultaneous Desktop and CLI delivery still needs a disposable Desktop profile.

## 8.3e · Restore reviewed observers when the final history change fails

`cargo fmt --check` and `python scripts/check_agent_install.py` passed with an extracted package and isolated service. A non-private archive directory forced the final write to fail after client activation. The picker restored Codex, Claude Code and Pi, removed the job and left the project list unsaved. Retrying from a fresh picker succeeded. Reviewed repair then restarted the collector, restored authenticated delivery and correctly cleared the old last-result time. The native lifecycle suite also checks rollback when removing the final observer and is queued for integration.

## 8.4a · Show the four-source first launch in the README and packaged guide

Captured and visually checked a synthetic 74 × 21 picker PTY with two logs, Codex timing, Pi-only command inspection and history off. `cargo package --offline --locked --allow-dirty --no-verify` passed. Inspected the 460-file tarball and verified both README images and the bundled Pi observer. The guide distinguishes this checkout from the older installer. Next, verify the full walkthrough and scope claims.

## 8.4b · Walk through selection, inspection and recovery in the project guides

Checked the walkthrough against the synthetic picker capture and the packaged PTY flow. A local link and heading scan resolved all 384 targets in the changed Markdown pages, including hosted reference aliases and preserved walkthrough anchors. Both reduced suites passed on macOS, 294 tests without defaults and 300 with snapshot notifications. The extended native lifecycle test passed in 24.52 s including final-observer rollback. Next, reconcile the plugin guidance and client matrix.

## 4.4b · Verify a real Claude Code denial separately from executed failures

`python scripts/check_agent_clients.py claude` passed on macOS with Claude Code CLI 2.1.220 and inspection both off and on. The isolated mock model requested two reads and one write under the client’s noninteractive permission policy. The client reported one denial and created no file. Tell-Tail showed one timed success, one timed failure and one denial with no duration or execution verdict. A safe printf was allowed by this client, so the test deliberately uses a disposable file write. Actual nested-agent linkage remains unverified.

## 7.3b · Verify opted-in shell evidence against a running OpenCode service

`python scripts/check_opencode.py` passed on the isolated macOS 2.4.6 service with two read attempts and a harmless shell command. Watch counted three calls and one failure without showing the command. Inspect showed the command and duration, and its coverage label now reflects that permission. Reconnect, opt-out and resume passed. All 17 `cargo test --locked --lib tui::monitor::multi` tests passed. The first assertion looked for the coverage label in Watch. The corrected probe verifies it inside Inspect.

## 8.1c · Keep denied and cancelled calls distinct in Watch and the terminal dock

`cargo test --locked --lib -- tui::monitor::multi monitor::activity` passed 19 tests. A projection check now follows a Claude Code denial and cancellation to the focused row and dock, preserving the reported decision with zero executed failures. The real denial probe above motivated the check. Next, finish the installed recovery scenarios and repeat the final build checks.

## 8.3 · Wait for the archive writer before accepting the first live Pi calls

The expanded `python scripts/check_agent_install.py` initially found two live calls but zero archived calls immediately after enabling history. The collector checks the preference once a second. The picker now waits up to two seconds for its writer lease. The rerun passed with Pi 1.5.2 installed alone after removal, exactly two summaries across reopen, inspection canaries absent and history disabled again. A second Git worktree opened at the same time, and moving it produced a fresh unselected list. The tests ran from an extracted package on macOS 27 arm64.

A disposable, networkless ARM64 guest booted Linux 6.10.14-linuxkit with a read-only disk and temporary home. Rust 1.89 plus Zig 0.13 cross-compiled the default executable and library tests for `aarch64-unknown-linux-musl`. Running the library test binary with `project:: monitor::scope tool_trace::store history::fact` passed 25 tests with the opt-in real OpenCode test ignored. A 48 × 14 guest PTY exercised log and Pi selection, historical versus new failure and saved resume. Linux OpenCode reconciliation is fixture tested. Live OpenCode and x86_64 Linux still need client runs. No Linux login service assumed.

## 8.3f · Recognize shared receiver results in diagnostics with Codex disabled

Both `cargo test --locked --lib -- doctor::collector service::health` tests and all four `cargo test --locked --test doctor_live` cases passed. A receiver-only job can be healthy with Codex disabled or separately managed. Recognized agent receipt clocks count for the general tool-result check, with batch and unknown-source checks kept separate. The picker still checks one client at a time. Both diagnostics and five archive integration checks passed after the writer readiness change.

## 3.3b · Recover an interrupted picker lock while preserving other managers

`cargo test --locked --lib setup_reclaims` passed on macOS. Both the lifecycle CLI and shared observer changes take the same kernel directory lock and atomically publish a versioned marker for older managers. A crashed current build can retry from the picker. The test also proves a concurrent editor is excluded and an older unrecognized lock stays untouched. Running the isolated package and native checks again before sign-off.

## 8.4 · Document agent coverage and keep project setup inside the picker

Updated the tracing and operations references and bundled Codex guidance. The project path uses only `tell-tail .` and distinguishes chat scope from a wider project view. All 391 local link and anchor checks resolved. `CAPTURE=watch node browser-tests/capture-docs.mjs` reproduced nine checked-in browser captures byte for byte. The final isolated package run and extended native lifecycle check passed with the new lock. Client versions and the remaining unavailable UI checks are explicit in the tracing table.

## 4.4 · Verify nested Claude calls without inferring a parent from timing

On macOS arm64 with CLI 2.1.220, `python scripts/check_agent_clients.py claude-nested claude pi` passed six checks. Repeating against the optimized executable with `codex codex-tui` added passed all ten. A mock keyed only to request order initially made the parent run the Read. The new probe routes by synthetic child context and verifies the tool ID in the disposable subagent transcript. Agent and Read each delivered one timed result with no private fields or unsupported parent link, with inspection off and on. The test alone checks the private child transcript. Production lookup remains limited to the matching session file. The next Claude check needs an isolated Desktop Code tab.

## 4.1b · Start the interactive Codex probe safely alongside the mock server

The local Python lint configuration flagged a child setup callback in the multithreaded probe. Switched to a new process session and limited dispatch to named probes. An unknown executable name was rejected before launch. `ruff check --select PLW,I,F scripts/check_agent_clients.py` and formatting passed. With `TELL_TAIL_TEST_BINARY` pointing at the optimized build, `python scripts/check_agent_clients.py codex-tui codex claude claude-nested pi` again passed all ten checks. Failure messages omit captured client output.

## 8.1d · Reveal only the selected private input in project Inspect

A final walkthrough found collector-backed inputs were available only in the browser. The project terminal now requests one frozen activity item on **i** and clears it on navigation. The private input stays outside both frames. `cargo test --locked --lib -- tui::attach tui::monitor::multi` passed 21 tests, including exact revision headers and escaped terminal controls. Default Clippy, build, all twelve project PTYs, the attachment PTY and 392 local links passed. `python scripts/check_agent_install.py` exercised an actual Pi 1.5.2 command in the extracted package at 48 × 14. The command appeared only on request, disappeared on switching calls and stayed out of history. The compact and standard Codex checks use synthetic results. Next, recheck the isolated feature builds and optimized archive.

## 8.1e · Publish the first demo batch before pinning terminal source order

A repeat of `python scripts/check_multi_terminal.py` occasionally showed the first MCP server ahead of the seeded tools, putting the calendar below the four visible slots. Demo startup now waits up to two seconds for the first poll. Live readers do not wait. Eight repeated AI and MCP PTY pairs and the complete multi-source script passed, including a new compact order assertion. `cargo test --locked --lib -- mcp::demo tui::monitor::multi` passed 19 tests. `cargo test --locked --test mcp_cli --test activity_cli` passed eight. All 76 browser tests across the nine suites using `--demo` passed with `node --test --test-concurrency=3`. Default Clippy and formatting passed.

<a id="integration-result"></a>

## 8.5 · Integration result

Development branch `codex/agent-support` starts at `origin/main` `0410d4d`.
The plan was brought over in `f84e21c`. Terminal inspection landed in
`b9856cf`. The final demo startup fix is `f94d8ef`. Use `git log --reverse --oneline 0410d4d..HEAD` for the
individual changes, tests and documentation. No release, version change,
publication, live installation or change to the production service.

### Using this checkout

Run **`tell-tail .`**. Select logs and agents together with **Space**.
**Enter** saves the private project list. **y** confirms reviewed Mac
changes. Reload only the named clients when prompted. **w** tries the
list once if no machine changes are pending. Project choices resume even
with history off. **s** scans again and leaves new candidates unchecked.
**v** tests local delivery separately from the last real client result.
**r** stages collector repair. An unavailable client leaves the other
readers running. Hiding a source in one project preserves shared capture.
The [walkthrough](WORKSPACES.md#watch-a-project) covers scope and removal.

### Evidence and remaining client work

All client checks below used disposable homes, local inference fixtures
and real client executables unless marked otherwise. The
[version table](PLUGIN-TRACING.md#development-client-checks) separates
working transports from unverified UI behavior.

| Source | Result and next verification |
| --- | --- |
| Codex CLI 0.171.0-alpha.13.2 | Interactive and exec, shared settings, alternate home, shell input and exit code verified. Repeat Desktop alongside CLI in a disposable profile to check concurrent delivery. |
| Claude Code CLI 2.1.220 | Parallel reads, denial, timed results, optional file paths, Agent and child Read verified. No proven parent in these logs. Bash input has fixture coverage. |
| Claude Desktop 1.24012.9 | Bundled Code runtime 2.1.209 verified as an isolated CLI process. Step 4.5 remains open for the Code tab, policy and remote delivery. Chat and Cowork are excluded. |
| Pi 1.5.2 | Saved and unsaved sessions, optional command reveal, deduplication and reinstall verified. Parent links, interruption and reload during execution still need interactive checks. |
| Cursor editor and Grok Build terminal | Steps 6.2 and 6.3 have passive observer and offline fixture coverage. Neither application was installed. Verify trust, event identity, permission outcomes and nesting independently before claiming native support. Legacy Cursor terminal remains unverified. |
| OpenCode 2.4.6 | Authenticated loopback service, scoped results, command opt-in, restart and opt-out verified. Requires a running v2 service. Version 1.19.6 lacks this path. Forks and retries use fixtures. |
| Linux arm64 | Kernel 6.10.14, 25 focused tests and a log plus synthetic saved Pi session in a real PTY. Recheck live OpenCode and x86_64 Linux separately. Managed setup uses macOS launchd. |

### Integration checks

- macOS 27 arm64, Rust 1.89.0 and Node 24.15.0. `cargo fmt --check`
  and all three `cargo clippy --all-targets --locked -- -D warnings`
  variants in the [verification recipe](PLAN-AGENT-SUPPORT.md#verification-recipe-for-the-implementing-chat)
  passed. Full `cargo test --locked` passed 386 tests. Without default
  features, 296 passed. With only `snapshot-notifications`, 303 passed.
  After the terminal preview change, the library reruns passed 291
  default and 224 minimal tests. The notifications count includes that change.
  A default build overwrote a notifications-only test binary in
  an earlier run. Running the variants sequentially resolved that failure.
  The two default opt-in tests passed separately with a real OpenCode
  service and a temporary launchd job.
- Default and optimized builds passed. All five terminal scripts in the
  recipe passed, including twelve project scenarios. The extracted
  package test exercised two worktrees, cancellation, rollback, repair,
  removal, reinstall, restart and the first saved Pi calls. Both Inspect
  sizes and the four-source layout passed. The client probes are listed in
  [development checks](DEVELOPMENT.md) and [installed checks](TESTING-DASHBOARDS.md#installed-agent-picker-checks).
- `npm --prefix browser-tests test` passed 145 tests and skipped two
  headed cases. `RUN_HEADED_TESTS=1 node --test browser-tests/visibility.test.mjs`
  passed both. The same counts passed at `b9856cf` with
  `node --test --test-concurrency=3 *.test.mjs` from the browser test
  directory and a separate headed run. The desktop-panel build passed
  `node --test browser-tests/panel/activity.test.mjs`. Both failures on the
  original main run passed locally. See the PR follow-up for Linux CI.
- `cargo package --locked --offline --no-verify` included both README
  images and the Pi extension. The local `aarch64-apple-darwin` archive
  from `scripts/package_release.py` passed `scripts/check_release_archive.py`
  for the executable, embedded web assets, installed MCP and opener failure.
  All 399 local documentation targets resolved. The two optional 24-hour
  soaks were left independent of this work.

### PR verification follow-up

All three [initial fuzz smoke jobs](https://github.com/zuchka/tell-tail/actions/runs/48166306408)
stopped at locked Cargo metadata on `61f7369`. The separate fuzz workspace
was missing Tell-Tail's direct dependency on the already locked `base64`
version. Reproduced on macOS arm64 with nightly-2026-10-14. After refreshing
the dependency list offline, `cargo +nightly-2026-10-14 metadata --locked
--manifest-path fuzz/Cargo.toml --format-version 1` succeeded and
`cargo +nightly-2026-10-14 test --locked --manifest-path fuzz/Cargo.toml
--lib` passed both tests. No package versions changed. The Linux smoke
results are tracked on [PR #41](https://github.com/zuchka/tell-tail/pull/41).

The Linux fuzz jobs passed on `07d92bc`. The [PR dashboard job](https://github.com/zuchka/tell-tail/actions/runs/48166530362/job/147845851568)
timed out twice on the hidden-tab retry. With four concurrent Chromium pages
on macOS arm64, the retry stalled in 4 of 96 trials as Playwright removed
the one-use route after cancellation. Keeping the route registered and
forwarding retries to the demo passed 96 of 96 trials. All 11 tests in
`node --test browser-tests/monitor-reliability.test.mjs` passed, along with
16 more runs of the selected case at four-way concurrency. The 3.5-second
deadline and the checks for request counts, frozen state and Back are unchanged.
