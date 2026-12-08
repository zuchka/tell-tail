# Validating coverage, history, freshness, and onboarding

This guide covers the log dashboard, parser and built-in demo, plus AI Activity and reliability investigations in this checkout. It complements the [broader validation commands](TESTING-0.2.md), which
cover packaging, fuzzing, performance, and extended campaigns. Run commands from
the repository root unless specified otherwise. The repository pins Rust 1.89.0;
browser development checks require Node 22+, npm, and Chromium. The installed
Tell-Tail binary itself does not require Node or Python.

For the passive MCP mode, see [MCP validation](VALIDATION-MCP.md) and its
[reference measurements](validation/mcp-watcher-2026-11-12.json). The browser suite
also exercises `mcp --output web`; package checks exercise the installed MCP demo
and failed-opener fallback. Run Rust feature builds sequentially: they share the
`target/debug/tell-tail` executable.

## Automated checks

Run the Rust checks in all supported feature configurations. Tests build their
own executable; rebuild the default binary afterward for the external scripts.

```sh
cargo fmt --check
cargo test --locked
cargo test --locked --no-default-features
cargo test --locked --no-default-features --features snapshot-notifications
cargo clippy --all-targets --locked -- -D warnings
cargo clippy --all-targets --locked --no-default-features -- -D warnings
cargo clippy --all-targets --locked --no-default-features --features snapshot-notifications -- -D warnings
cargo build --locked
python3 scripts/check_terminal.py
python3 scripts/check_terminal.py --alerts
python3 scripts/check_output.py
python3 scripts/check_backpressure.py
```

The terminal script uses a pseudo-terminal and requires a supported Unix host.
Its alert check uses a local receiver, not a real Slack or Discord destination.
For browser checks:

```sh
node --test browser-tests/frame.test.mjs
npm --prefix browser-tests ci --ignore-scripts
npm --prefix browser-tests exec -- playwright install chromium
npm --prefix browser-tests test
# In a desktop session, also exercise native tab hiding and showing:
RUN_HEADED_TESTS=1 npm --prefix browser-tests test
# On a Linux host with Xvfb installed, use this instead of the desktop command:
# RUN_HEADED_TESTS=1 xvfb-run -a npm --prefix browser-tests test
```

The pure frame tests need no Playwright installation. Run the two native
visibility tests separately with `RUN_HEADED_TESTS=1` before reporting their
results. Browser tests use `target/debug/tell-tail` by default. To test a
release binary, build it and set `TELL_TAIL_BIN=target/release/tell-tail` for the
npm invocation. A browser suite against an old binary is not validation of the
current source. Dependencies and Chromium may need network access during setup.

| Behavior | Regression coverage |
| --- | --- |
| Common format fixtures, ambiguous fields, profile boundaries, nested paths, and container fragments | [`log_styles.rs`](../tests/log_styles.rs), [`format guide`](LOG-FORMATS.md) |
| Coverage includes unknowns, distinguishes no observations, expires with the window | [`stats.rs`](../src/stats.rs), [`frame.test.mjs`](../browser-tests/frame.test.mjs) |
| Completed-second alignment, idle zeroes, ring reuse, independence from window length | [`stats.rs`](../src/stats.rs), [`web_frame.rs`](../tests/web_frame.rs) |
| Exact large counters, optional fields, malformed history and impossible ages rejected | [`web_frame.rs`](../tests/web_frame.rs), [`frame.test.mjs`](../browser-tests/frame.test.mjs) |
| Weighted comparison of adjacent 30-second intervals, including empty denominators | [`frame.test.mjs`](../browser-tests/frame.test.mjs) |
| Record ages, freeze/resume, retained final values, exact history tables | [`dashboard.test.mjs`](../browser-tests/dashboard.test.mjs) |
| Same evidence, allowed reads and return position from existing bookmarks and Watch | [Task matrix](PLAN-MONITOR-CONSOLIDATION.md#phase-16--prove-each-remaining-workflow), [paired readers](../browser-tests/reader-paths.test.mjs), [saved and unmatched exports](../browser-tests/history.test.mjs) |
| Host completion, tool verdict, process exit, first and result receipts, matching MCP recovery | [Tool fields](../browser-tests/tool-facts.test.mjs), [Inspect and Find](../browser-tests/monitor-find.test.mjs), [timeline](../browser-tests/activity.test.mjs) |
| Late results across an interval boundary, exact ratios, unavailable timings and the records behind each count | [Clock boundaries](../src/web/activity/reliability/cohort.rs), [compact counts](../browser-tests/monitor-reliability.test.mjs), [full comparison](../browser-tests/reliability.test.mjs) |
| Back during a pending read, hidden tabs, expired revisions and separate saved and unmatched evidence | [Find](../browser-tests/monitor-find.test.mjs), [history](../browser-tests/history.test.mjs), [native visibility](../browser-tests/visibility.test.mjs) |
| Stale/disconnected status, burst coalescing, session reset and live history wrap | [`live.test.mjs`](../browser-tests/live.test.mjs) |
| Terminal chart, error focus, inspection and resize | [48 × 14 and 80 × 24 cell tests](../src/tui/monitor/tests.rs), [visible terminal checks](../scripts/terminal_monitor.py) |
| Demo phases, mixed-format evidence, intentional numeric/conflicting unknowns, partial reads without an accumulating queue | [`demo.rs`](../src/input/demo.rs) |
| Demo profiles, custom/escaped paths, literal fields, and Docker/CRI combinations across read boundaries | [`demo.rs`](../src/input/demo.rs), [`cli.rs`](../src/cli.rs) |
| Demo stdin independence, profile/envelope/selector CLI wiring, and cancellation with a final report | [`live.rs`](../tests/live.rs) |
| CLI JSON schema remains unchanged | [`web_frame.rs`](../tests/web_frame.rs), existing output fixtures |

For a focused demo regression run:

```sh
cargo test --locked --lib input::demo
cargo test --locked --lib cli::tests::demo
cargo test --locked --test live built_in_demo
```

The unit cases exercise representative phase times without waiting through a
40-second cycle. They feed generated records through the real engine, checking
severity totals, parser evidence, ambiguous-record counters, and zero malformed
records. Selector cases cover all four profiles, escaped JSON paths, custom
keys (including `message`), and both envelopes with 1-byte, 7-byte, and large
reads. Live cases verify that the actual CLI passes flags to the source and
shuts down correctly; they do not substitute for watching a full cycle below.

Test counts are revision-dependent. Preserve actual command output rather than
copying a count from an older milestone document. A pass on one host does not
establish performance or browser compatibility on other platforms.

## Manual first-use and interpretation checks

Build once with `cargo build --locked`, then run:

```sh
./target/debug/tell-tail --demo --window 5 --output web --open
```

Observe at least one 40-second cycle and continue past 60 seconds for the browser
comparison. Use the [phase table](DEMO.md#what-happens-during-each-cycle) for expected timing.

1. **Startup:** the source identifies synthetic input; coverage becomes 100% as
   recognized records arrive. Before a complete second, history has no points.
   Expand parsing coverage: text, JSON, logfmt, and syslog session counts grow.
2. **Warning and error phases:** warning and error histories change while volume
   stays approximately steady. Expand the exact tables and check that severity
   counts never exceed total records for the matching interval.
   After the window fills with this phase, coverage is about 80%; numeric and
   conflicting-field hints appear. Unknowns increase but parse failures remain
   zero. Recent errors include text, JSON, logfmt, color, and syslog examples.
3. **Quiet phase:** last-record and last-error ages increase, and the live
   connection remains live. After the five-second window expires, coverage and
   ratios are unavailable, not zero. Session totals and previews remain.
4. **Recovery:** new info records reset last-record age; last-error age continues
   increasing. Recovery is an observed change in the synthetic stream, not a
   claim about an application's health.
   Rolling coverage returns to 100%; session parsing counts and hints persist.
5. **Freeze:** focus Freeze display and press Space. Counts, ages, charts, and
   previews hold while connection status stays live. Resume jumps to current
   values. There is no global browser space shortcut.
6. **Comparison:** after 60 completed seconds, the two adjacent 30-second
   intervals appear. Their percentages use summed error/total counts and can
   differ from the five-second rolling card.
7. **Presentation:** inspect a narrow browser viewport and light/dark appearance.
   Check keyboard focus, exact-value disclosures, and readable labels without
   relying only on color. Stop the server with Ctrl+C.

Repeat in the terminal with `./target/debug/tell-tail --demo --window 5`. Use
Space, `?`, Escape, arrows, `f`, and `q`. Try both a followed file and a pipe.
At 48 × 14 select the second error. Widen through 60 × 18, 79 × 24 and
80 × 23. The dock stays anchored and the selection stays live. At 80 × 24
the chart should expand with the same error selected. Press Enter and verify
the marker under its interval. Scroll down to the diagnostics. Append a new
line and resize below the minimum and back. Verify that Esc restores the
frozen selection and Space shows new data. The terminal must restore after
quitting, signals and input completion.

Restart the browser demo with each flag combination below. Keep `--demo
--window 5 --output web --open` and append the selected flags. Allow at least
24 seconds per run to observe warnings, errors, and raw error previews.

| Additional flags | Expected evidence and previews |
| --- | --- |
| `--profile pino` | Profile counts; error preview contains numeric `"level":50` |
| `--profile python` | Profile counts; error preview contains numeric `"levelno":40` |
| `--profile otel` | Profile counts; error preview contains numeric `"severityNumber":17` |
| `--profile serilog` | Profile counts; error preview contains `"@l":"Error"` |
| `--level-field priority` | JSON counts; the literal `priority` field carries the severity |
| `--level-path /log/level` | JSON counts; severity is inside a `log` object |
| `--profile python --level-path /event/priority` | Profile counts; nested `priority` contains numeric `40` for errors |
| `--envelope docker` | Mixed rule counts and intentional unknowns remain; previews retain the outer JSON wrapper |
| `--envelope cri --profile pino` | Profile counts; previews retain the timestamp, `stdout F`, and inner numeric JSON |

Profile/field/path runs should have no unknowns or parse failures at the default
record-size limit, with 100% coverage in nonempty windows. Envelope-only runs
preserve the default demo's ambiguity. These flags generate matching synthetic
input; do not describe the result as reclassifying the original mixed stream.

Use real parser cases as well: the synthetic demo mixes formats and intentional
ambiguity, but does not include malformed records. This finite example has four
records, one recognized severity, one malformed record, and two otherwise
unrecognized records:

```sh
printf '%s\n' 'INFO ready' '{broken' '{"level":30}' 'request complete' |
  ./target/debug/tell-tail --output web --open
```

Expect 25% rolling coverage, three unknowns, one parse failure, and zero errors.
The web server retains this final frame and its ages until Ctrl+C. Repeat with
`--output json` and check that no `activity`, `severity_history`, or
`recent_errors` fields appear in CLI schema 2. An empty input instead has no
coverage percentage. For followed-file checks, start with an existing file,
confirm EOF-following guidance, append a partial line, and then finish it with a
newline: only the completed record resets activity age. Use `--from start` to
confirm the onboarding guidance includes preexisting lines when requested.

## Freshness, performance, and evidence

For end-to-end terminal freshness, install the pinned development dependency in
a virtual environment and run the existing observation harness:

```sh
python3 -m venv work/validation-venv
work/validation-venv/bin/pip install -r scripts/requirements-validation.txt
work/validation-venv/bin/python scripts/check_terminal.py --monitor --alerts
work/validation-venv/bin/python scripts/check_multi_terminal.py
work/validation-venv/bin/python scripts/check_attached_terminal.py
work/validation-venv/bin/python scripts/check_project_terminal.py
work/validation-venv/bin/python scripts/check_freshness.py
```

The monitor check reconstructs the visible terminal cells from PTY output.
It covers a followed file, `--from start`, stdin, `NO_COLOR`, partial lines,
rotation, truncation, live selection, Inspect, alerts and terminal restoration.
It resizes from 48 × 14 to 120 × 40 and back, including both sides of the
80 × 24 threshold. The [one-file tests](../src/tui/monitor/tests.rs) compare
the structured minute against all 14 [compact rows](DESIGN.md#one-file-or-pipe)
and all 24 [standard rows](../tests/fixtures/monitor/one-80x24.txt).

The [four-source tests](../src/tui/monitor/multi/tests.rs) compare the
[compact grid](DESIGN.md#several-sources) and all 24 [standard rows](../tests/fixtures/monitor/four-80x24.txt).
The reference says “local chat”. The collector covers tool results across
chats, so the test explicitly substitutes “tool results” in that column.
It also checks both highlighted lines, the dock background, Unicode labels,
large counters, measured intervals, process exits and recovery witnesses.

The [multi-source PTY check](../scripts/check_multi_terminal.py) adds, pauses,
renames and removes files, exercises stdin and checks synthetic AI and MCP
sessions. It follows focus as the pane goes from one to five sources and
back to one. The [attachment check](../scripts/check_attached_terminal.py)
uses an isolated temporary home, two followed files, synthetic desktop events
and loopback tool receipts. It attaches twice, checks session identity and
deduplication, and exercises both sizes during frozen review, restart and
disconnection. Finish builds before running these checks so subprocesses
use the same binary throughout shutdown.

The [project picker check](../scripts/check_project_terminal.py) opens the
default build in a real terminal with a temporary home. It exercises first
selection, watch once, resume, adding a future file and pressing **s** to
reopen the picker while a log receives new lines. On macOS it also exercises the capture
review without accepting a service change, toggles an isolated history
archive, preserves an unrelated exporter and attaches to a synthetic
collector. It checks both 48 × 14 and 80 × 24 layouts.

For a manual review, follow the [two-log walkthrough](WORKSPACES.md#follow-an-api-a-worker-and-codex).
Check that **Now** stays fixed while the proposed choices change. Cancel
with **Esc** and check the original selection. Press **w** on a source-only
change and confirm it disappears on the next launch. Press **Enter**
instead and confirm it returns. Use an isolated service label to avoid
changing your own collector during setup tests. A temporary home alone
still shares your macOS login domain. See [native lifecycle verification](PLUGIN-TRACING.md#upgrade-roll-back-or-uninstall-the-collector).

The freshness check measures producer-write-to-visible-terminal acknowledgment under controlled
low load. It is distinct from the **activity age** shown in a snapshot, and from
browser transport freshness. The built-in demo is paced, synthetic input and is
not a throughput benchmark. Use the [paired benchmark procedure](TESTING-0.2.md#performance-comparisons)
when a change could affect ingestion or display overhead; run it separately from
compilation, browser tests, and other heavy jobs.

Keep the source commit/dirty state, binary identity, tool versions, commands,
stdout/stderr, and any screenshots or benchmark JSON with a validation result.
Record skipped checks and platform limits explicitly. Historical results apply
to their named revision, not automatically to current main.

The stdin/NDJSON and followed-file/metrics **24-hour soaks are optional,
non-blocking background validation**. They must not delay release or publication,
require a waiver, or become required CI statuses. Retain and review their results
and report actionable failures separately. This documentation does not add a
new long-duration gate.

## Find activity

Run `node --test browser-tests/monitor-find.test.mjs browser-tests/entry.test.mjs`
after rebuilding the default binary. The tests follow temporary logs, freeze
a minute, open an app-wide connection event and receive new input. They cross
API cursors, widen an empty search, reject stale replies and restore Inspect
after resizing. A simulated five-minute clock advance exercises the older
result without changing collector data.

Use `cargo test --locked --lib activity::store` to check interval boundaries,
missing source time, late results, diagnostic counts and the two exact
record IDs behind a recovery cue. Keep the existing source-time timeline
and first-receipt reliability tests alongside these checks.

## Reliability evidence at capacity

The reliability browser suite starts disposable desktop collectors with a replay
fixture or synthetic log files. The HTTP integration test independently reads
the ordinary Activity feed, walks all member pages, and compares identity sets.
It also walks all 881 server groups in a high-cardinality fixture. The browser
tests cover a percentile witness on a later page, a scoped ready witness, a
late mirror, frozen revisions, browser Back and expiry during intake.

```sh
cargo test --locked --test activity_web --test history --test doctor --test doctor_live
cargo build --locked
node --test browser-tests/reliability.test.mjs browser-tests/history.test.mjs browser-tests/incident.test.mjs
node --test browser-tests/activity.test.mjs browser-tests/tool-trace.test.mjs
cargo build --release --locked
python3 scripts/activity_benchmark.py --binary target/release/tell-tail --output /tmp/tell-tail-activity.json --reliability
```

| Check | Evidence compared |
| --- | --- |
| [Monitor time selector](../browser-tests/history.test.mjs) | At 360 px, review four saved calls and one unmatched observation, then reopen both downloads offline. Page through 28 groups while a 29th arrives. Verify Refresh, purge, a missing source and Back to the frozen receipt. |
| [Saved history and workspace filters](../browser-tests/history.test.mjs) | A 125-call rollout has 18 nonzero exits. Adding a matching live result preserves all 125 IDs. The test opens paged members, percentiles and individual source offsets, then compares the reopened incident with the original selection. |
| [CLI preview](../tests/history.rs) | Preview counts resolve to exact byte offsets, including 101 malformed records across two pages. A changed file invalidates the old cursor. |
| [Offline incidents](../browser-tests/incident.test.mjs) | The same selectors resolve frozen and reopened membership, ranks, highlights and recovery witnesses. Expired and oversized selections return explicit errors. |
| [Read-only doctor](../tests/doctor_live.rs) | Local collector fixtures distinguish socket health from actual result receipt. The checks compare files and receiver state before and after doctor runs. |

The [sanitized rollout fixture](../tests/fixtures/codex-rollout/exec-0.171.jsonl)
records the request, structured shell result and output shapes verified with
`codex exec 0.171.0-alpha.13.2`. It is suitable for local previews with
`history import --format codex-rollout`.

A December 4, 2026 local release-build comparison used the same 4,800 tool
results, 1,200 steady log records and 10,000-record burst on the baseline and
feature builds. Both retained 1,000 tool records and the quiet MCP server, with
zero backpressure retries or projection gaps.

| Sample | 0.5.0 | Reliability build |
| --- | ---: | ---: |
| Post to observable Activity record, p95 | 112.65 ms | 115.83 ms |
| Burst drain | 1.17 s | 1.26 s |
| Maximum sampled collector RSS | 18,080 KiB | 24,496 KiB |

With 1,000 distinct retained tools, the first tool-summary page took 2.07 ms
p95. The transport summary took 0.53 ms and its first call-evidence page took
1.02 ms. Each figure uses 40 loopback HTTP reads, including JSON decoding in the
benchmark client. These are single-machine measurements. Peak sampled memory
increased by about 6.3 MiB. These timings end before browser rendering.

### Installed agent picker checks

On a Mac with a GUI launchd domain, local Codex, Claude Code and Pi
executables and the PTY test environment, run
`python scripts/check_agent_install.py`. This contributor test extracts
a local Cargo package, substitutes a random test label and two unused
loopback ports, and builds a temporary executable outside the checkout.
It uses disposable homes and mock inference. The test drives the same
`tell-tail .` picker as a user. Do not point a normal production label
at a temporary home.

For the separate OpenCode v2 service use
`python scripts/check_opencode.py`. Hook fixtures run against a copied
default build with `python scripts/check_agent_hooks.py`. The latter
does not require Cursor or Grok Build and cannot verify a native prompt.
