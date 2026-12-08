# Implementing one live monitor

**First deliverable — one real log at 48 × 14.** Run `tell-tail api.log` in
a split terminal. Append an ordinary record, then an error. See the change,
open the error, let another record arrive, go back and resume live. Repeat
with a pipe. The whole loop must work offline with no browser, collector
service, exporter, database setup or account.

The [approved design](DESIGN.md) fixes the layout and interaction. Compare
[one file](design/monitor-one-file.png) with [four sources](design/monitor-four-sources.png).
[One Tell-Tail](PLAN-ONE-MONITOR.md) explains the product decision. This is
an implementation proposal against 0.6.0, reviewed December 7, 2026.
**The code for Phases 1–5 is implemented in this checkout.** Watch a single file or pipe
at [48 × 14](MONITORING.md#one-file-or-pipe-at-48--14) and
[80 × 24](MONITORING.md#one-file-or-pipe-at-80--24). Add several sources and
try the [compact](MONITORING.md#several-sources-at-48--14) and
[standard](MONITORING.md#several-sources-at-80--24) layouts.
Browser launches open Watch directly with
[full-width or split focus](WEB-DASHBOARD.md#live-monitor).
**The [Phase 5 checks](#phase-5-verification-december-7-2026) passed locally. The six-developer usability study is still open.**

| Order | What a developer can do at the end | Dependency |
| --- | --- | --- |
| 1. Small terminal, one input | Watch and inspect a real file or stdin at 48 × 14 | Existing log engine |
| 2. Small terminal, several inputs | Keep four stable rows visible and change focus live | 1, then real adapters and explicit attachment |
| 3. Standard terminal | Resize to 80 × 24 without losing the investigation | Same projection and controls as 1–2 |
| 4. Browser | Watch one file at full width or use split focus, down to 360 px | Proven terminal behavior and bounded data contract |
| 5. Entry points and rollout | Open the same monitor from CLI, links, panel or incident | Compatibility tests for each migrated path |

## 1. Ship the first useful 48 × 14 pane

### From the 0.6.0 terminal to the small monitor

[main.rs](../src/main.rs) resolves Auto to TUI before starting
[Running](../src/runtime.rs). [Engine](../src/engine.rs) already collects
interactive previews for TUI and web. [tui::run](../src/tui.rs) owns Crossterm,
reads a snapshot, draws through Ratatui, polls keys at 200 ms and returns the
final snapshot for the existing text report. Keep that ownership intact.

In 0.6.0, `draw_review` returned a resize prompt below 60 × 18. The new
[Watch renderer](../src/tui/monitor.rs) uses the [completed-second history](../src/monitor/log.rs)
from 48 × 14 up to that threshold. [Navigation](../src/tui/navigation.rs)
tracks a chosen record across live publications and pins one generation for
[Inspect](../src/tui/monitor/inspect.rs). Smaller panes retain the summary.
Phase 1 retained the larger dashboard until Phase 3a replaced it.

### Phase 1 implementation checklist (completed)

Keep each change and its tests together. Start with the real adapter. The first
renderer can take a single source directly. Generalize it when the second source
arrives. Leave the existing full-size path in place during this step.

1. **Give one snapshot an honest readout.** Add a small, synchronous
   `src/monitor/log.rs` behind an internal module in [lib.rs](../src/lib.rs).
   Borrow the published [Snapshot](../src/stats.rs) and derive name, lifecycle,
   last completed rate, covered totals, error count, receipt age, strip and
   preview references. Keep the input generation and session ID. No change
   to framing, parsing, alert evaluation, hot-path allocations or output schemas.
   Test a known minute, startup, idle expiry, odd-length history, and an
   error still in the open second.
2. **Draw Watch at 48 × 14.** Add `src/tui/monitor.rs` and an exact
   `TestBackend` case. Follow the [row budget](DESIGN.md#one-file-or-pipe).
   Route panes at least 48 × 14 that currently hit the compact branch to
   this renderer. Keep the smaller fallback for either dimension below the
   minimum. Preserve the public `draw` entry point. Do not start a second
   reader, bind a port or require the web feature.
3. **Move the keys into a testable state transition function.** Add
   `src/tui/navigation.rs`. Track depth, follow/frozen state, selected source,
   selected record, viewport, help and fatal filter separately. Make ↑/↓
   select a preview without freezing. If following the newest record, track
   the newest. Once the user moves away, retain that record's identity on
   refresh. Mark eviction explicitly. Allow Enter on a healthy file to
   inspect coverage, current window, severity and follower diagnostics.
4. **Implement Inspect, Back and resume.** Pin the frame the user actually
   saw, including the highlighted preview. Show receipt time, severity, record
   number, safe text, truncation and available context. Use the 14 rows for
   detail. ←/→ steps among retained observations. Esc closes help first,
   then returns to the frozen Watch position. Space freezes or explicitly
   resumes from either depth. Keep `?`, `f`, paging, Home/End, quit and
   interrupt reachable. Read the newest input for lifecycle and exit even
   while frozen. Freeze must never pause a follower or suppress an alert.
5. **Prove it in a real terminal.** Extend
   [check_terminal.py](../scripts/check_terminal.py) with a 48 × 14 run for
   piped stdin and a temporary followed file. Await rendered state with a
   deadline, send keys through the controlling terminal and data through
   the input. Check for a fresh error during Inspect, frozen Back, explicit
   resume, resize down and back, then quit. Check the visible screen after
   each change, since old ANSI output can contain the right string. Keep
   the existing shutdown, restoration and final-count assertions.

### Rules for the first adapter

| Readout | Derivation and edge cases |
| --- | --- |
| Rate | Last element of `history`, in records/s. Show “warming up” before the first complete second. A completed zero is meaningful. The rolling `window.records_per_second` is a different value. |
| Minute | Pair `history` and `severity_history` from the newest end. Both hold up to 60 completed seconds regardless of `--window`. Sum counts once, including fatal in `SeverityCounts.error` exactly once. Divide records by observed seconds for the mean. Preserve the original rolling window, ratios and configured duration in Inspect, alerts and machine output. |
| Strip | At elapsed whole second T use the half-open interval [T − 60, T). Each mark covers two seconds. Right-align early data. A partial pair uses its observed denominator and carries partial coverage. Missing history stays unknown. Use the same thresholds and collision priorities in both renderers. Show a failure mark ahead of a recovery or volume when space is tight. Preserve the underlying counts. |
| Fresh evidence | A new preview and last-receipt age can precede a closed bucket. Show the preview immediately as new, then incorporate it in the closed interval once. Clearly label minute totals and examples outside the interval. At EOF preserve the existing final totals, including a final partial second. |
| Last and Quiet | Use `activity.last_record_age_seconds` from monotonic processing time. Missing age means no complete record yet. Start with a proposed 30 s quiet cue for an observed, healthy follower, configurable in the view model for tests. Show the exact age. Keep errors visible during silence. Missing file, partial line, stopped, failed and disconnected take precedence over a quiet inference. |
| Evidence | [RecentError](../src/recent.rs) holds record number, elapsed time, level, sanitized preview and truncation. Retention is 20 entries of up to 512 bytes each, newest first. Match by session and record, never vector position. Show the number available versus the true count. Keep older retained examples reachable with their age. |
| Clock | Use elapsed time for membership and age. For display, map elapsed timestamps against a snapshot's observation clock, label receipt time and handle clock jumps. Use relative time if the mapping cannot be trusted. An embedded log timestamp remains separate. |

For generic logs the dock can read **3 errors in 60s** with severity and a safe
excerpt. A classified `ERROR GET /checkout 504` is a useful first fixture. The
mock's route, HTTP status, latency, request ID and timeout grouping require
explicit evidence. Start with the existing preview. Add typed fields only when
the parser supplies them, with tests for missing and conflicting values.
The [HTTP proposal](PLAN-HTTP-STATUS.md) is independent of this milestone.

### Acceptance at the smallest size

- One fixture has 7,240 records in 60 closed seconds, 182 in the final second,
  3 classified errors in the last three pairs and last receipt 1 s ago.
  Assert **182/s**, **120.7/s average**, **3 errors** and the three exact
  record IDs. Run with rolling windows of 1, 60 and 3600 s. The strip stays
  the same while configured statistics retain their own semantics.
- Cover a clean minute, a fresh empty file, `--from start`, partial bytes,
  ordinary unknown severity, parse failures, rotation, truncation, more
  than 20 errors, a fatal-only filter with no matches and a dropped selection.
  Keep coverage, skipped data and pending bytes discoverable in Inspect.
- Snapshot the Ratatui cell buffer at 48 × 14, 47 × 14, 48 × 13, 60 × 18
  and 1 × 1. Test long paths with the same basename, wide characters,
  combining marks, terminal control bytes, large counters and `NO_COLOR`.
  Assert the rightmost mark, fixed dock and footer. The minimum has no
  resize prompt. Below it keep exit safe and retain as much state as fits.
- Test **live → move → inspect → new data → back → resume**, manual freeze
  before Enter, eviction, and resize mid-inspection. Even frozen, EOF and
  signals must restore the terminal, preserve exit status and emit the
  existing final report. Check both explicit TUI and Auto with redirected
  stdout. Run the terminal checks below before connecting more inputs.

## 2. Keep 48 × 14 and add sources

**Implementation notes.** The [projection](../src/monitor/frame.rs) backs
[the four-row pane](../src/tui/monitor/multi.rs), local file sessions and
[explicit attachments](../src/tui/attach.rs). Each version 1 snapshot carries
bounded evidence so Inspect can pin the exact observation without a second
lookup. The first attachment scope is collector-wide. Chat-scoped requests
are rejected. The viewer pages within 64 rows and reports additional omissions.
[Regression checks](TESTING-DASHBOARDS.md#freshness-performance-and-evidence)
cover the approved 14 lines, real file followers and two successive attachments.
The original implementation checklist follows.

### 2a. Prove the dock with deterministic inputs

Extract a read-only model under `src/monitor/` once the single-file behavior is
covered. Keep it buildable without Tokio or HTTP. Use the same Rust projection
for terminal and browser. Keep separate view state in each client. The mock's
synchronized panes demonstrate equivalent behavior, with no requirement to
synchronize two users' cursors.

| Proposed value | Contents and lifetime |
| --- | --- |
| Monitor frame | Scope, receipt-time bounds, display state and ordered rows. Retain the latest complete frame and at most one frozen frame per viewer. |
| Source key | Collector identity plus stable configured source or scoped adapter identity. Separate a lifecycle revision from the row key. A file restart can keep its row while invalidating its old detail. |
| Source row | Label, kind, collection state, freshness, coverage, typed measures, 30 bounded marks and compact evidence references. Keep counts numeric until rendering. |
| Evidence reference | Log session and record, Activity epoch, watermark and item ID, or MCP collector and event identity. Resolve against that revision. Retain a local copy of bounded log previews needed for frozen review. |
| Viewer state | Scope, ordered source keys, visible range, focused key, depth, selected evidence, filter and frozen pin. Persist only preferences already allowed by the product. |

Add shared synthetic fixtures under `tests/fixtures/monitor/`. Give them fixed
clocks and independent revisions. Feed the real log adapter plus fixture tool
and server rows through the same renderer. Use the approved four-source order.

| Source | Watch | What Inspect must establish |
| --- | --- | --- |
| api.log | 182/s, 3 errors, 1s | Three classified timeouts at 10:42:38, :40 and :42. Last-minute counts survive preview eviction. |
| worker.log | 0/s, quiet 47s | 62 earlier records, still following. A lost reader changes collection state. |
| Codex | 8 calls, 1 failed, 2s | The host completed the test command. The inspected process returned exit 1. No causal link to the API timeouts is asserted. |
| docs MCP | Ready, recovered, 12s | Run A failed at 10:42:13. Run B ready at :25 leaves A unresolved. Only A ready at :31 proves recovery after 18s. |

Use rows 3–10 for up to four sources, two lines each. Move the focus cursor
without reordering. Dock content follows the selected key. Add, pause, resume,
rename and remove sources in tests. Exercise 1 → 2 → 4 → 5 → 1, including
scrolling beyond four, stable focus during a burst, removal while frozen and
a resumed follower with a new session. Keep a removed frozen row identifiable.
Choose the nearest remaining row on resume if its source disappeared.

### 2b. Replace fixtures one adapter at a time

1. **Two local files first.** Reuse [Running and its readers](SNAPSHOTS.md).
   Keep the first file or pipe as the foreground owner. Add a session-only
   file through an explicit Add source action. Start with a second local file,
   validate it with existing file and parser rules, and reject duplicate
   ownership. Each follower gets its own stop signal and read position.
   Preserve the primary input's final report. A secondary failure stays on
   its row. Quit joins owned followers. Test two files rotating independently
   with no web feature, no listener and no saved registry.
2. **Managed files.** [Manager](../src/log_sources.rs) already owns up to 16
   configured files, their running workers and a registry lock. It is currently
   web-gated and builds `--output=web` arguments. Factor reusable validation
   out of that path as part of the first step if needed. Keep persistence and
   mutation with the manager. Expose typed read-only summaries from its
   existing publications, including paused, unavailable and edited sessions.
   Retain the [registry and privacy rules](LOG-SOURCES.md). Never reopen a
   registry or duplicate a follower to populate a view.
3. **Tool calls.** Adapt [Activity](../src/activity/store/mod.rs) at one
   collector epoch and watermark. Apply authorized scope first. Use
   [existing tool membership and verdicts](../src/activity/reliability/mod.rs).
   Count distinct correlated calls once. Union supported failure evidence by
   call ID, preserving host, tool and inspected process outcomes separately.
   Expose unknown, missing, denied or conflicting results. Revisions, duplicate
   exports and imported history must never inflate live activity. Respect
   current inspection permissions and keep raw arguments out of summaries.
4. **MCP.** Adapt [projected events](../src/activity/project.rs) and reuse
   [server recovery evidence](../src/activity/reliability/mcp.rs). Preserve
   client, adapter, server and execution scope. A failure before any call
   deserves a row. Keep unknown scope and missing ordering indeterminate.
   In focused MCP sessions without an Activity store, adapt retained
   [MCP events](../src/mcp/store.rs) through the same projection. Preserve
   deduplication. Keep the desktop physical-record aggregate distinct from
   normalized call and server observations.

**Resolve the clock mismatch explicitly.** Today's
[Activity bins](../src/activity/store/query.rs) use `occurred_ms`.
The live monitor needs receipt time. Use `received_ms` for observations and
the appropriate `terminal_received_ms` for received call results. Keep first
receipt and outcome receipt distinct. Pin the selected cohort and show
in-flight or late results without double counting. Use source time for
existing recovery rules where required. Exclude historical replay from live
bins. Preserve the old query's behavior for existing consumers.

For mixed inputs take one display cutoff and record each source's observation
time, generation or watermark. Align completed log buckets by their receipt
boundaries, accounting for independently started followers. Mark partial or
stale edges. Never imply a transactional snapshot across stores. Test drift,
a wall-clock jump, stale publications, late completions and retention gaps.
If coverage is incomplete, expose that fact with the affected measurement.

### 2c. Open a real mixed terminal without taking over a collector

- Keep the [file CLI](../src/cli.rs) independent. The
  [agent CLI](../src/mcp/cli.rs) currently offers Text, Json and Web.
  Add explicit TUI output to `ai` and `mcp` through
  [their runtime](../src/mcp/runtime.rs). Separate the terminal driver from
  its current concrete log `Running` parameter. Let the owner handle stop,
  join and final output. Preserve text defaults and validation for `--once`,
  replay and web-only options. Test the explicit TUI against synthetic demos.
- Serve a bounded read-only monitor snapshot from the existing local collector
  for an explicitly attached terminal. Proposed routes are
  `GET /api/monitor/snapshot` and a scoped detail lookup by revision. Use a
  versioned response separate from [web frame v1](WEB-FRAMES.md). Validate
  scope, identifiers and sizes. Include only the summaries and permitted
  focus evidence required by the caller. Copy bounded state while locked,
  then format and send after releasing locks. Limit requests, rows, evidence
  and encoded bytes. Page excess rows with an honest omitted count.
- Start with one coalesced refresh for the visible monitor. Reuse the current
  publications. [SnapshotReader](SNAPSHOTS.md) permits one async subscriber.
  [Managed files](LOG-SOURCES.md) share a four-stream budget with the desktop
  aggregate. Never allocate a stream per row. Avoid rebuilding full reliability
  investigations on every paint. Cache by scope, revision and time bucket,
  and expire idle bins even without new events.
- Offer explicit read-only attachment to a chosen dashboard endpoint or known
  managed collector. Restrict it to loopback, reject redirects, enforce
  existing host, origin and access boundaries, and bound retries and response
  sizes. Keep exporter credentials out of URLs and arguments. A detached
  viewer leaves collection running. Reconnection must verify epoch and
  permissions before reusing a selection. A file-only launch never probes
  other processes or starts tracing.

**Exit check.** Follow two real sample files and synthetic tool/MCP activity
through one collector. Attach and detach twice. Prove one follower per file,
no duplicate calls, no leaked out-of-scope detail and no new listeners in
the standalone path. Show a useful compatibility message when the viewer
finds an older collector. An expired pin must stay expired. Only then expand
the layout.

## 3. Expand to 80 × 24

**First deliverable.** Open one real file or pipe at 48 × 14, select the
second error and widen to 80 × 24. The same error remains selected and
the stream stays live. Inspect it, let new records arrive and shrink the
pane. Esc returns to the same frozen Watch position. Space catches up.
Repeat with the [four-source reference](design/monitor-four-sources.png)
after the [one-file reference](design/monitor-one-file.png) passes.

### Why start with resize

Before Phase 3a, [single-file routing](../src/tui.rs) switched to the old
dashboard at 60 × 18. Scrolling began to freeze the display and Enter no
longer opened Inspect. [Navigation](../src/tui/navigation.rs) now keeps the
same controls across sizes. [File prompts](../src/tui/session.rs) use the
available pane. Adding a second source opens the [source list](../src/tui/monitor/multi.rs)
with the same controls for pinning, reviewing and resuming.

### 3a. One file or stdin

**Implemented and verified.** The [standard renderer](../src/tui/monitor/standard.rs)
uses the same completed seconds and selected record as the compact view.
During a paced run with a real file, all 24 Watch rows matched the
[reference](../tests/fixtures/monitor/one-80x24.txt) after allowing for the
running clock. The minute contained 7,240 records, 182/s in the last second,
178/s in the final pair and 120.7/s on average. GNU Screen checks with a
followed file and stdin kept the selected record through resize, Inspect,
new input, Back and resume. The [regression checks](TESTING-DASHBOARDS.md#freshness-performance-and-evidence)
cover both sizes. The original checklist follows.

1. **Define the layout and key behavior.** Use one size decision for drawing,
   keys, help, prompts and Inspect. Below 48 columns or 14 rows keep the safe
   summary. From 48 × 14, use the compact design until both 80 columns and
   24 rows fit. Give intermediate widths to labels and previews. Keep the dock
   on the bottom edge. Preserve the original 48 × 14 cell tests. Implement
   the new layout behind internal routing until its controls are ready.
2. **Draw the chart from the same minute.** Reuse [LogView](../src/monitor/log.rs)
   and the same 30 two-second marks. Draw six rows of bars at 80 × 24.
   Scale from zero, label the midpoint and peak, and distinguish empty time
   from measured zero. Keep error intervals visible with color disabled.
   Verify 182 records/s in the last completed second, 178/s in the last
   two-second bar and a 120.7/s mean across 7,240 records.
3. **Expand the evidence dock.** Use the [existing fixture](../tests/fixtures/monitor/four.json)
   for both one-file and mixed tests. The [request preview](../src/monitor/frame.rs)
   currently reads method, path, status and error. Accept optional duration in
   milliseconds and a safe request ID from complete previews. Test missing,
   conflicting, truncated and unsafe fields. Fall back to receipt time,
   severity and safe text. Keep the real input label when the sample's
   `checkout` scope is unavailable. A 504 alone never establishes a timeout.
4. **Preserve review and diagnostics.** Reflow [Inspect](../src/tui/monitor/inspect.rs)
   using the available width and height. Keep the selected record by session
   and ID. Mark its interval only when the receipt falls inside the strip.
   Preserve the scroll position where possible and show expired selections.
   Make byte totals and rates, severity counts and shares, rolling ratios,
   recognition, parse failures, partial and skipped input, backlog and longer
   review reachable before switching the default. Include clean and empty files.

**Review point.** Capture the same pinned minute at both sizes in a real
terminal, with Watch and Inspect open in turn. Verify the first deliverable
with a followed file and a pipe. Keep each change and its tests in a small
commit. Make the routing switch independently reversible.

### 3b. Four sources in the same pane

**Implemented and verified.** The [list](../src/tui/monitor/multi/standard.rs)
and [dock](../src/tui/monitor/multi/dock.rs) use the same bounded publications
as the compact view. The [pinned inspection](../src/tui/monitor/multi/inspect.rs)
marks the selected interval and keeps the full retained details below it.
The header uses a shared parent directory when one is known. The Codex row
says “Agent · tool results” because the collector can cover several chats.
Quiet files show interval ends and counts. A lone attached file uses the
same chart as a directly opened file.

At exactly 80 × 24 the following row numbers start at one.

| Rows | One file | Several sources |
| --- | --- | --- |
| 1–2 | Wordmark, scope when known, minute, clock, state, rule | Same header and rule |
| 3–4 | File, collection state, age, rate, total, errors and mean | Column labels, then first source |
| 5–13 | Space, chart legend, six bar rows and time axis | Finish four two-line sources through row 11, then legend and rule |
| 14–16 | Rule, finding and space | Focused name, finding, context and space |
| 17–20 | Received, request, status, duration and ID above three previews | Received, observation, result and context above three observations |
| 21–24 | Space, coverage, rule and keys | Same fixed lower edge |

1. **Align the rows.** Reserve columns 1–2 for focus, 3–15 for the name,
   16–45 for the strip, 46–48 for spacing, 49–59 for activity, 60–73 for
   status and 74–80 for age. Put source context and covered totals on the
   second line. Use display cells for clipping. Keep two- and three-source
   docks anchored. Scroll only the list when a fifth source arrives.
2. **Follow the selected source.** Show the three API failures, the worker's
   last observed intervals, the separate host and process outcomes, or the
   MCP recovery sequence. For the quiet worker use measured buckets and
   label them as intervals. Never invent successful log previews. Verify
   that another run's readiness leaves the original failure unresolved and
   that the matching run proves recovery after 18 seconds.
3. **Exercise every entry path.** Share layout and evidence formatting between
   local followers, explicit AI/MCP sessions and read-only attachments.
   Keep focus by source key and evidence by revision and ID. Test adding,
   pausing, resuming, renaming and removing peers, including 1 → 2 → 4 → 5
   → 1. A lone attached file should expand like a directly opened file.
   Preserve frozen evidence through restart, removal and disconnect.

### 3c. Switch defaults and verify the transition

Phase 3a switched the single-input default and retired the old renderer.
Phase 3b enabled the wider source list and covered the transition back to
one file. The [regression checks](TESTING-DASHBOARDS.md#freshness-performance-and-evidence)
exercise both layouts. A paced terminal run with two followed files and
synthetic collector input reproduced all four strips, 7,240 API records,
62 worker records, eight tool results and a matching recovery after 18s.
All 24 Watch rows matched after accounting for the clock and collector scope
label. GNU Screen preserved a frozen inspection while a recovery arrived
and left the collector running on detach.

One interrupt check missed the alternate-screen exit sequence during
concurrent build activity. The cause was not confirmed. Both terminal suites,
ten consecutive isolated interrupts and the stalled-output check passed on
repeat. Keep the restoration assertions in place.

Use this checklist when changing the terminal again.

- Compare all 24 rows against each approved reference using a fixed clock.
  Check selected backgrounds, the newest mark, dock, footer, long Unicode
  labels, large counters, partial coverage and `NO_COLOR`. Keep the 48 × 14
  references unchanged.
- Extend the [file](../scripts/check_terminal.py), [multi-source](../scripts/check_multi_terminal.py)
  and [attachment](../scripts/check_attached_terminal.py) terminal checks.
  Resize in both directions through 47 × 13, 48 × 14, 59 × 17, 60 × 18,
  79 × 23, 79 × 24, 80 × 23, 80 × 24 and 120 × 40. Include live selection,
  frozen Watch, scrolled Inspect, fatal filtering, help and a file prompt.
  Replace assertions tied to legacy labels and freeze-on-scroll with checks
  for the same information and the [approved controls](DESIGN.md#interaction-contract).
- Run the [Rust and terminal checks](TESTING-DASHBOARDS.md#automated-checks),
  including [stalled output](../scripts/check_terminal_stall.py), alerts,
  EOF, interrupts, final reports and terminal restoration. Repeat the mixed
  minute with two real files and synthetic agent events in a real 80 × 24
  terminal. Save Watch and Inspect captures alongside the compact comparison.
- Retire the old renderer in a separate cleanup commit after verifying
  diagnostic access. Update help and the [monitoring guide](MONITORING.md).
  Phase 4 starts with the same one-file story in the browser.

## 4. Translate the proven behavior to the browser

### 4a. One log across the full width

Start with the [standalone server](../src/web/mod.rs), [embedded assets](../src/web/assets.rs),
[frame validator](../web/frame.mjs) and [log dashboard](../web/dashboard.mjs).
Expose the same monitor projection for a single publication. Feed it from the
existing publisher. Keep the original snapshot and event endpoints intact.
Use the existing sequence and session reset rules. Validate new payloads
before painting, preserve large counters as exact decimals on the wire and
handle stale, duplicate, skipped, malformed and final frames.

Build a single embedded view with the local Tell-Tail mark, window, state,
Freeze, file identity, headline rate, strip, available evidence and Inspect.
One input fills the work area. Selecting an error mark must resolve exactly
that interval's evidence or explain why it is unavailable. Reuse the browser's
theme preference, keyboard behavior, accessible exact values and connection
feedback. Update changed cells in place. Avoid replacing focused controls or
announcing every tick. Test normal logs, final stdin, clean periods and errors
in both themes. No external assets, remote requests or additional installation.

### 4b. Add the source rail and narrow panel

Use the same focus component when a second input appears. At wide widths
place the sources on a graphite rail occupying roughly 38% of the reference
width. Keep their time strips and ages aligned. At 360 px stack compact rows
above the focus. Make Inspect reachable with the keyboard and touch. Restore
focus and scroll on Back. Remove the rail when one source remains.

Reuse [source management](../web/log-sources.mjs) and its
[protected routes](../src/web/log_sources.rs). Keep reading, adding a source,
pausing a follower and freezing the display distinct. Starting with a
standalone browser file, let the user explicitly add a session file through
the same validated path. Keep the primary reader owned by its launch. In a
managed session disclose when an addition persists. Do not introduce file
browsing, automatic discovery or unsanctioned cross-origin access.

**Exit check.** Run shared clock and evidence fixtures through Rust and browser
tests. Compare identities, mark positions, counts, units, selection, missing
states and frozen Back. Check one and four sources at 360, 768 and 1280 px,
plus narrow widths immediately around the stack breakpoint. Include keyboard
only, reduced motion, light/dark, long labels, safe text insertion, reconnect,
background tab resume and source changes from another tab. Watch requests
with 16 configured files. Adding rows must not add streams or followers.
Keep the deployed client's current frame-size, connection and input limits.

### Phase 4 verification, December 7, 2026

The [embedded browser](../web/monitor.html) is available at `/monitor` on
standalone, AI and MCP web servers. The [browser projection](../src/web/monitor/browser.rs)
reads the same publications and classifications as the terminal. The
[shared minute](../tests/fixtures/monitor/browser.json) is checked by Rust
and the [browser validator](../browser-tests/monitor-frame.test.mjs).
Phase 4 left the original root pages in place. Phase 5 changed the defaults
and retained the diagnostic links, SSE and v1 metrics.

- A paced Chromium run against a local collector followed two real files
  with synthetic Codex and MCP receipts. The API showed 7,240 records in
  60 seconds, 182 records/s at the end and three error marks. The worker
  was quiet. Eight calls included one failed execution. The separate
  server run remained visible alongside the matching 18-second recovery.
- [Watch and Inspect](../browser-tests/monitor.test.mjs) passed one- and
  four-source checks at 360, 759, 760, 761, 768 and 1280 px. Light and dark
  captures were compared at 360, 768 and 1280 px. Tests covered keyboard
  review, missing evidence, short final stdin, safe text, stale frames,
  reconnect and frozen Back.
- [Source tests](../browser-tests/monitor-sources.test.mjs) exercised two
  touch-enabled tabs, pause, resume, removal and the persistence disclosure.
  With 16 session followers plus the launch input, the visible page requested
  one aggregate endpoint, reused the existing sessions and left four SSE
  permits available. A [native tab switch](../browser-tests/visibility.test.mjs)
  stopped polling and preserved inspection through EOF.
- The default Rust suite passed 326 tests with the opt-in native service
  lifecycle test ignored. All 48 terminal and monitor tests passed without
  default features. Formatting, Clippy with warnings denied and all 85
  browser tests with `RUN_HEADED_TESTS=1` passed.

## 5. Migrate entry points, then retire the switch

| Existing entry | Destination and compatibility check |
| --- | --- |
| Path, stdin, demo, `desktop` | Open the chosen file, pipe, labeled simulation or OS stream directly. Preserve default read position, Auto, explicit output and redirected behavior. |
| `ai`, `mcp`, managed collector | Start at the chosen scope. Keep source coverage, trace setup, doctor, problems, call details, reliability evidence and recovery witnesses reachable in context. Preserve existing text, JSON, web and one-shot invocations. |
| Root, `/logs`, `/activity`, `/mcp`, saved links | Resolve to the same authorized scope, source, investigation and filters where available. Explain missing capabilities or expired records. Never start or widen collection by following a link. |
| [Codex panel](../src/tool_trace/service/panel.rs) | Reuse the narrow presentation over the existing scope-filtered responses. Keep the adjacent chat as default. Require an explicit switch to desktop. Ignore stale responses after a scope change. Verify a second chat cannot appear through a detail lookup. |
| [Saved history](DESKTOP-ACTIVITY.md) and [incidents](../src/incident/mod.rs) | Open a labeled historical or offline selection in the same read-only layout. Keep the saved revision and evidence. Hide live-only controls and prevent network access from an offline incident. |
| Automation | Preserve JSON schema 2, web frame v1 and its 64 KiB bound, existing API payloads, Prometheus, webhook semantics, final text, status codes and signal handling. No preview capture in machine-only paths. |

Keep the old renderers available internally until each replacement passes
its own checks. Use the existing command paths, with a development-only
selector if needed. Switch defaults in small reversible changes, beginning
with the small log terminal. Before deleting the workspace switch, account
for every existing destination in the [navigation mapping](PLAN-ONE-MONITOR.md#what-leaves-the-main-navigation).
Keep legacy URL resolution and existing APIs after the switch disappears.
Roll back a failing surface by reverting its routing change. No change to
registry, history or incident storage is required for the layout.

Update help, the [README](../README.md), [workspace guide](WORKSPACES.md),
[monitoring guide](MONITORING.md), [dashboard guide](WEB-DASHBOARD.md), demo
and plugin instructions as each behavior ships. Demonstrate the same story
everywhere. Start with one file, inspect an error, add sources, find the quiet
worker, separate the failed process from host completion, and verify the
matching recovery. Run the [usability check](PLAN-ONE-MONITOR.md#layout-test).
Record actual results and revise confusing labels before broadening scope.

### Phase 5 verification, December 7, 2026

Source builds open Watch at `/` for files, pipes, system logs, demos and
live AI and MCP collectors. The [entry-point guide](WORKSPACES.md) maps
the retained diagnostic URLs. Explicit trace replays open their recorded
timeline. No installed collector, plugin or published build was changed.

- [Collector tests](../browser-tests/entry.test.mjs) covered passive desktop
  counts without raw bodies, authenticated MCP tool results, saved links
  and pinned activity records. [Source navigation](../browser-tests/monitor-sources.test.mjs)
  returned to the selected file and explained a missing source. The old
  workspace switch is gone. The original diagnostic readers remain reachable.
- The [panel test](../browser-tests/panel/activity.test.mjs) ran against the
  desktop-panel binary, a local fixture collector and sandboxed Chromium at
  360 px. Both host transports kept chats isolated, pinned a call over a
  refresh, caught up on Go live and discarded a delayed desktop response.
  The feed exposes up to 30 calls with first receipt times. It cannot supply
  the separate result receipt timeline available to the full collector.
- [Saved evidence](../browser-tests/history.test.mjs) preserved the selected
  group, project and snapshot through Inspect and Back. [Offline tests](../browser-tests/incident.test.mjs)
  reopened an export after shutting down the collector and removing the
  replay. The viewer contacted only its own loopback origin and rejected
  links to another bundle. These views show frozen group totals and linked
  records. The summary API supplies no minute buckets.
- Rust passed 326 tests with defaults, 261 without default features and 267
  with snapshot notifications alone. The opt-in native service lifecycle
  test remained ignored. Formatting, Clippy with warnings denied, output
  and backpressure checks passed. All 91 browser tests passed with
  `RUN_HEADED_TESTS=1`. The panel test ran separately. Real PTY checks covered
  48 × 14 and 80 × 24, file and stdin, alerts, mixed inputs, two attachments,
  resize, disconnection, terminal restoration and a stalled output device.

#### Local browser comparison

Compared Phase 4 (`ad60f09`) with the Phase 5 browser code (`f9cd64e`) in
unoptimized builds on the same Mac. Each run used one visible Chromium tab,
four idle seconds, 30,000 synthetic error lines over three seconds to cycle
the preview buffer, then six individually timed errors. The timing includes
the wait until browser text was visible on an animation frame. The first
and third rows each cover two runs. The middle row is a single comparison.

| Page | Median / max visible delay | Collector CPU idle / under input, % of one core | Peak sampled RSS | Idle network per tab |
| --- | --- | --- | --- | --- |
| Phase 4 `/monitor` | 281 / 372 ms | 2.0–2.5 / 7.0–7.6 | 11.7 MiB | 2.5 reads/s |
| Phase 4 `/` charts | 126 / 135 ms | 1.7 / 4.7 | 10.8 MiB | One SSE stream |
| Phase 5 `/` Watch | 268 / 372 ms | 0.8–2.5 / 3.3–7.0 | 11.7 MiB | 2.5 reads/s |

All runs counted 30,007 records including the initial probe, had at most
one active API request per tab and shut down in 257–258 ms on SIGTERM.
Watch retains its 400 ms polling interval. In this sample an error appeared
about 140 ms later than on the old default SSE chart page, still available
at `/logs`. The short samples show considerable CPU variation and do not
establish a sustained throughput or memory bound.

**Open validation.** The [six-developer layout test](PLAN-ONE-MONITOR.md#layout-test)
has not been run. The ten-second description, 30-second identification and
five-of-six targets remain unmeasured. Automated tests cannot establish
whether someone will choose to leave the monitor open.

## Verification and delivery

Use small commits with their own tests. Run focused tests after each change
and the relevant integration checks before moving a default. Run feature
builds sequentially because external scripts share the debug binary.

**For the terminal monitor**, run the [cell comparisons](../src/tui/monitor/tests.rs)
and the [visible-screen checks](../scripts/terminal_monitor.py) alongside
the output and shutdown tests.

~~~sh
cargo test --locked --lib -- monitor:: tui:: stats::tests engine::tests recent::tests
cargo test --locked --no-default-features --lib -- monitor:: tui::
cargo build --locked
python3 scripts/check_terminal.py
python3 scripts/check_terminal.py --alerts
python3 scripts/check_terminal_stall.py
python3 -m venv work/validation-venv
work/validation-venv/bin/pip install -r scripts/requirements-validation.txt
work/validation-venv/bin/python scripts/check_terminal.py --monitor --alerts
~~~

**For adapters and rollout**, run the feature matrix and output checks in
[dashboard validation](TESTING-DASHBOARDS.md). Add coverage to
[CLI compatibility](../tests/compatibility.rs), [live input](../tests/live.rs),
[managed sources](../tests/log_sources_web.rs), [Activity](../tests/activity_web.rs)
and [MCP](../tests/mcp_web.rs). Compare idle CPU, sustained input, redraw
latency, memory under eviction, network fan-out and shutdown against the same
workload on the unmodified binary. Investigate regressions and attach
measurements to the change.

~~~sh
cargo fmt --check
cargo test --locked
cargo test --locked --no-default-features
cargo test --locked --no-default-features --features snapshot-notifications
cargo clippy --locked --all-targets -- -D warnings
cargo build --locked
python3 scripts/check_output.py
python3 scripts/check_backpressure.py
node --test browser-tests/frame.test.mjs
npm --prefix browser-tests test
~~~

**For the panel**, run its separate test on a supported macOS host with
the browser prerequisites installed. Restore the default binary afterward.

~~~sh
cargo build --locked --features desktop-panel
node --test browser-tests/panel/activity.test.mjs
cargo build --locked
~~~

The two 24-hour stdin/NDJSON and followed-file/metrics soaks remain optional
background observations. Preserve their results and report actionable failures
separately. Neither delays release or deployment.

**Baseline only.** On December 7, 2026, the existing TUI, stats, engine and
recent-error unit test filters passed 17 tests. The default build and the
existing PTY script passed quit, signal, interrupt and EOF cases. A separate
48 × 14 PTY probe with piped input reproduced the 60 × 18 resize prompt.
The replacement now passes the file and pipe scenarios at 48 × 14. A paced
file run reproduced the reference minute of 7,240 records, the final 182/s,
the 120.7/s average and all 30 marks. The dock showed the actual three error
previews. Default entry-point migration and the usability study remain pending.
