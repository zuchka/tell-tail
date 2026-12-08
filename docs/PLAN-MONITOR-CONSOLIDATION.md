# One monitor with fewer implementations

Phases 13–16 implemented locally · First Phase 17 removal complete · December 8, 2026

This work follows [Find activity and the results rail](PLAN-ACTIVITY-SEARCH.md).
The [design contract](DESIGN.md) still applies. Start with one file or stdin in
48 × 14. Keep Watch live while moving focus. Inspect freezes what the user saw.
Back restores the frozen position. Space or Go live explicitly resumes.

**First change** — A [real terminal test](../scripts/check_multi_terminal.py)
selects an older error, adds a worker, inspects it during a burst, returns to
live and removes the worker. It checks the original record number and final
input count with both a file and stdin.

**First removal** — The standalone agent instructions now share their content
with Sources. Keep every evidence reader available until the corresponding
tasks below work from a cold bookmark as well as from Watch.

## Phase 13 · Prove and share terminal navigation

[Session](../src/tui/session.rs) now chooses one view for the draw and the
following key. A file or pipe uses its published snapshot directly. With extra
sources, [Viewer](../src/tui/monitor/multi.rs) uses the bounded frame. The
[shared controls](../src/tui/navigation.rs) handle help, Inspect, Back, Space,
scrolling and stepping between records. Watch still distinguishes moving
between previews from moving between sources.

Removing the last added file clears its edit target and fatal filter. A
temporary peer on an [attachment](../src/tui/attach.rs) leaves the older
selection available when the same source expands again. The source key,
reader revision and record ID must still match.

| Exercise | Required outcome |
| --- | --- |
| Select an older error, append a burst, press Enter between draws | Inspect pins the displayed record. New data continues to arrive. |
| Page through detail, resize, open help, press Esc twice | The first Esc closes help. The second restores the frozen Watch position. |
| Freeze, change the fatal filter, resume, evict the selection | The filter applies only where supported. Missing evidence stays explicit. |
| Add, rename, pause, resume and remove the final peer while live | One file fills the pane again. No duplicate intake, stale peer detail or jump to another file. |
| Restart an attached collector with reused IDs, then disconnect | No cross-run attribution, local follower or edit capability. Quit restores the terminal. |

**Local verification** — All 44 terminal tests passed in color and with
`NO_COLOR=1`. The [cell comparisons](../src/tui/monitor/tests.rs) used the
unchanged approved snapshots. Real PTYs exercised [file and stdin](../scripts/check_terminal.py),
[mixed inputs](../scripts/check_multi_terminal.py), [attachments](../scripts/check_attached_terminal.py)
and [stalled output](../scripts/check_terminal_stall.py). A separate loopback
replay changed the collector identity while keeping the same record IDs. It
exposed a clipped frozen indicator. The corrected reattach warning fits 48 × 14.

## Phase 14 · Share file rules and worker ownership

[Terminal Files](../src/monitor/files.rs) and the [browser Manager](../src/log_sources.rs)
use the same [file rules](../src/file_policy.rs) and [worker lifecycle](../src/runtime.rs).
Each added file has its own stop signal. Stopping a reader waits for it to finish.
The launch command keeps ownership of its original input. The interfaces retain
their [different file controls](LOG-SOURCES.md).

| Decision | Terminal session | Browser session or managed collector |
| --- | --- | --- |
| Add | Relative paths allowed, inherit launch parsing options | Absolute path, per-file parsing, limits and start position |
| Rename or edit | Rename changes the label in place | Editing starts a new session or clears a paused snapshot |
| Pause and resume | Release the worker and resume at end | Retain final totals when available and restart at the configured position |
| Persistence | Session only | Session by default, private registry when configured |

**File identity** — [Shared tests](../src/monitor/file_contract.rs) exercise
both owners with missing files, linked directories, hard links, symlinks,
invalid inputs, multibyte names and the 16-file limit. Paused files keep their
slots. Resume checks the path again. On restart, the collector keeps a conflicting
saved entry available for repair and skips starting its reader.

**Failed changes** — Manager owns the private registry, stable IDs and atomic
writes. An edit or resume only replaces the old reader after a successful save.
Tests force a failed write and verify the candidate closes, the original session
survives and a rejected addition consumes no ID. Removing a source leaves its
file intact.

**Registry lock** — A Linux ARM64 experiment reproduced the
[immediate reopen error](https://github.com/zuchka/tell-tail/actions/runs/48007738032/job/147278084287)
when a child paused between fork and exec. After the old manager dropped,
`/proc` showed zero lock descriptors in the parent and one in the child.
The original CI log did not identify its lock holder. Manager now explicitly
unlocks after joining all readers. The same experiment allowed immediate
reopen with the child still alive and rejected a second active writer.
The regression test duplicates the descriptor to avoid a scheduling race.

**Local verification** — Rust tests ran with and without web support, including
the [live file tests](../tests/live.rs) for rotation and truncation. The
[source API](../tests/log_sources_web.rs) passed on macOS and Linux ARM64.
With [two Chromium tabs](../browser-tests/monitor-sources.test.mjs) and a
[read-only terminal](../scripts/check_attached_terminal.py) open together,
`lsof` counted one handle to the log in the collector and zero in the terminal.
Pause closed the handle, resume restored one and detaching left it open.

## Phase 15 · Render the same evidence consistently

Inspect, Find and the timeline now use the same [tool fields](../web/tool-facts.mjs).
A successful host execution can still report a process exit of 1. Missing
verdicts stay unknown. The [source labels and references](../web/activity-format.mjs)
identify the same record in Find and the timeline. The formatter ignores
command and chat data and sends no requests. Local inspection still
controls those reads.

| Investigation | What the user can verify |
| --- | --- |
| A result arrived after the start left the interval | Watch and Find place the result by receipt. [Inspect](../web/monitor-reliability.mjs) explains why first-receipt counts exclude it. Only an explicit range change includes earlier calls. The full comparison also offers source time. |
| A server failed and then reported Ready | [Problems](../src/activity/store/query.rs) uses the [same recovery rule](../src/activity/reliability/mcp.rs) as Watch and Find. The first matching Ready must follow the last failure in the same run. A tie, another run or a normal close cannot prove recovery. Filtering out a later failure cannot manufacture a recovery. |
| A ratio or percentile needs checking | [Shared links](../web/reliability-render.mjs) lead to the contributing records in both the compact list and comparison table. Unknown denominators and unavailable timings stay distinct from zero. |
| A timeline row has related evidence | Linked and nearby records keep the filters and snapshot that produced the row. Nearby intersects the selected interval with five seconds on either side of the source timestamp. |

The [shared reader](../web/frozen-read.mjs) cancels superseded requests and
checks again after decoding the response. Back discards unfinished work.
Revealing a tab retries only an unfinished read at its original URL. The
[comparison page](../web/reliability.mjs) owns its stream. Restoring it during
a slow response used to append the result twice. [Saved history](../web/monitor-history.mjs)
checks retention independently and keeps unmatched imports separate. The
offline server and restricted chat bridge keep their own access boundaries.

**Local verification** — [Browser checks](TESTING-DASHBOARDS.md#automated-checks)
cover keyboard focus, Results → detail → Previous → Back during intake,
explicit Go live, expiry and a restarted collector reusing IDs. The
[late-result test](../src/web/activity/reliability/cohort.rs) follows one call
across the exact start of the minute. All 135 headless checks, both native
tab tests and the separate [chat isolation test](../browser-tests/panel/activity.test.mjs)
passed. Library tests and Clippy passed in the default, no-default and
snapshot-notifications builds. The opt-in macOS launchd test stayed skipped.

Watch and Inspect matched Phase 14 pixel for pixel with one
and four sources at 360 and 1280 px. All nine standard Watch captures matched
the checked-in images. The [connection](guides/screens/search.png) and
[command](guides/screens/command.png) examples show the updated details.

**Local comparison** — Three runs per debug build on the same Mac, with two
1280 px Chromium tabs following one temporary file. The table reports medians.
After the first error appeared in both tabs, 10,001 more errors evicted it.

| Measurement | Phase 14 | Phase 15 |
| --- | ---: | ---: |
| Collector handles to the file | 1 | 1 |
| Reads per tab in three idle seconds | 7 | 7 |
| Collector CPU while idle | 1.66% | 1.66% |
| First error visible in both tabs | 289 ms | 292 ms |
| Last error visible after the burst | 790 ms | 791 ms |
| Collector RSS after eviction | 13,488 KiB | 13,392 KiB |
| Shutdown | 258 ms | 254 ms |

Two [activity benchmark](../scripts/activity_benchmark.py) runs per build
used 6,000 observations and a 10,000-record burst. All four retained 2,257
items including the quiet MCP event, with zero retries. Phase 15 had higher
sampled peak RSS in both pairs (38,032–39,920 vs 34,480–36,592 KiB) and
higher p95 latency from POST to a matching query (118–123 vs 113–117 ms).
Host load varied during the runs. This benchmark queries items and never
opens Problems.

In a separate check of 400 failed runs with matching Ready events, 24
alternating requests per build each counted 400 groups. Every displayed
group pointed to the expected recovery time. Median Problems response time
was 69.5 ms before and 62.6 ms after. Repeat on an idle machine with release
builds before drawing conclusions about performance.

## Phase 16 · Prove each remaining workflow

**Decision** — Keep every [existing link](WORKSPACES.md#existing-links).
The file and pipe instructions are ready for a bookmark trial. Every evidence
reader still has at least one job that would be lost if we removed it today.

The [paired browser cases](../browser-tests/reader-paths.test.mjs) open the
existing reader first, then use the same collector and input in Watch. The
[history cases](../browser-tests/history.test.mjs) do the same for two saved
datasets. Run these from the repository root after [browser setup](TESTING-DASHBOARDS.md#automated-checks).

```sh
cargo build --locked
node --test browser-tests/reader-paths.test.mjs browser-tests/history.test.mjs
```

### What each path proves

| Server and starting action | Same task in the monitor | Evidence and return position |
| --- | --- | --- |
| File or stdin · open `/activity` and follow Monitor | At `/monitor` inspect the first error. Expand **Sources → How to add agent activity** while another line arrives. | Both show `tell-tail ai --open`, the separate demo and the existing collector option. Esc returns focus to Sources with the first error frozen. Go live shows the second. No startup, tracing, port scan or new tab. |
| Pipe · open `/logs`. Registered file · open `/logs?source=ID`. Read the tables and filter to fatal. | Follow Monitor with the same source query. Inspect **FATAL stopped → Measurements and parsing**. | Three records, zero unknowns and the same parse failure count. The chart shows one warning, two errors and one fatal on its own. Back focuses the frozen fatal preview. The unrelated launch error stays out. |
| AI demo · open `/activity/reliability?by=execution&clock=receipt&range=all`. Follow p95, then Investigate and preview the export. | From `/` inspect the failed `status` call. Choose **Reliability and export → All retained → This execution**. | Same collector and revision, identical ranked rows, rank 3 of 3 at 265 ms, byte-identical four-record downloads. Back focuses the frozen failure. |
| AI history · open `/activity/reliability?dataset=saved&range=all&by=tool&clock=source` and repeat with `dataset=unmatched`. Inspect the group. | From a frozen receipt choose each dataset in the time selector. Preview, check the members, inspect a record and save. | Identical download URLs and bytes for each dataset, including generation, revision and retention floor. Four saved calls stay separate from one undated import. Esc restores the original minute and frozen receipt. |
| MCP only · open `/mcp?view=timeline`, then `/activity`. Inspect the failure at byte 0. | Follow Monitor and inspect **Recovered after 2s** without an AI store. | Same failure and Ready IDs. A tied Ready and another run cannot prove recovery. Back focuses the frozen recovery even after the failure leaves the three previews. |
| AI demo · open `/?view=tools`. AI trace replay · open `/`. Inspect the failed call. | Start with no selection at `/monitor?source=999` or an empty `/monitor` for replay. Choose **Find activity → Tools** and select **All retained** for replay. | Same ID, title, synthetic origin and UTC source time. At 360 px, Esc focuses the result, then returns to Find on the original frozen missing or empty view. |
| [Offline incident](../browser-tests/incident.test.mjs) · stop the collector, open the downloaded file at its own `/` | Follow p95 to the record in the bundle. | The same rank and 265 ms witness resolve with file-local IDs. Return through the incident overview. Keep this independent reader. |
| [Chat panel](../browser-tests/panel/activity.test.mjs) · open each chat through the host bridge | Inspect, press Esc and resume. Explicitly toggle **All desktop activity** and switch back. | Esc preserves the frozen chat. Changing scope clears the selection. A late desktop result cannot repopulate chat scope. Keep the restricted panel. |

### Permitted reads

For the paired journeys, allow the named documents, local assets and same-origin
GETs below. Watch polls `/api/monitor/browser`. The right column lists additional
reads inside the monitor. Opening instructions or evidence must never leak an
input, start another event stream or change configuration. The registered-file
fixture adds its file before observation starts.

| Task | Existing reader | Inside Watch or Inspect |
| --- | --- | --- |
| Agent instructions | Static `/activity` | `/api/log-sources` for Sources. Expanding the instructions needs no request. |
| Log totals | `/api/events` and snapshot recovery at `/api/snapshot`, or both under `/api/log-sources/ID/` | None |
| Live reliability | `/api/activity/events` and `/api/activity/reliability` with its `/evidence`, `/preview` and `/download` endpoints | The pinned reliability endpoints. Preview precedes download. |
| Saved and unmatched | Reliability endpoints and `/api/activity/history` for retention status | Same, plus `/api/activity/item/ID` for the selected member. Keep the dataset and pin. |
| MCP recovery | `/api/mcp/` events, history, snapshot and event by ID, plus `/api/traces/` events and calls | None |
| AI and replay calls | `/api/log-sources` and `/api/activity/` events, snapshot, sources, bins, items and item by ID | Pinned `/api/activity/items` and `/api/activity/item/ID` only. No input or turn lookup. |
| Incident and panel | Bundle-local reliability, evidence and item reads for incidents. Host resource or tool calls scoped to the current chat for the panel. | Neither crosses into the live monitor. |

### Why the other readers stay

- **Logs** still owns [exact tables and fatal filtering](../browser-tests/dashboard.test.mjs),
  rolling totals and adjacent windows. Inspect links out for [independently advancing charts](../browser-tests/monitor.test.mjs).
  Preserve [paused totals](../browser-tests/monitor-sources.test.mjs),
  [removed registrations](../browser-tests/log-sources.test.mjs) and
  [desktop counts without raw previews](../browser-tests/workspaces.test.mjs).
- **Reliability** still owns [unanchored comparisons](../browser-tests/reliability.test.mjs)
  and workspace, client and origin filters. Prove both clocks, group and member
  paging, rank, witness and export for each supported query before switching it.
  The time selector still links out for source and workspace filters.
- **MCP diagnostics** still owns [search, filters, grouped failures, safe copy,
  offsets and Latest evidence](../browser-tests/mcp.test.mjs). Preserve mirror
  counts, freshness, limits, missed input and [MCP-only replay](../browser-tests/tool-trace.test.mjs).
  The comparison exposed false recovery in the [issue summary](../src/mcp/store.rs).
  It now uses the first strictly later Ready in the same run, even when events
  arrive out of order. An undated failure leaves recovery unproven.
- **AI activity** still owns [live follow and pause, source-time navigation,
  advanced filters](../browser-tests/activity.test.mjs), grouped Problems,
  coverage, [private detail on request](../browser-tests/tool-trace.test.mjs)
  and [collectors without a searchable revision](../browser-tests/entry.test.mjs).
  Find searches a frozen receipt window. Replay receipt time can differ from
  source time, so the test expands the range explicitly.

### Local verification

All 143 headless checks, both native tab tests and the separate chat isolation
test passed. Library tests and Clippy passed in the default, no-default and
snapshot-notifications builds. The targeted web, CLI and history tests passed.
The opt-in macOS launchd test stayed skipped. All nine Watch captures match
after updating the [Sources screenshot](guides/screens/file-controls.png).
The six-developer study remains open.

In six runs per build, `mcp --once` read 400 synthetic failures, each followed
by Ready at one and two seconds in the same run. Both builds retained 1,200
events and 400 groups. For all 40 groups visible in each summary, Phase 15
reported two seconds. Phase 16 correctly reported one second.

The file comparison used three runs per debug build on the same Mac. Two
Chromium tabs followed one file. After the first error appeared in both tabs,
10,001 more errors evicted it. These short runs report medians and do not
establish a speed difference.

| Measurement | Phase 15 | Phase 16 |
| --- | ---: | ---: |
| Collector handles to the file | 1 | 1 |
| Reads per tab in three idle seconds | 7 | 7 |
| Collector CPU while idle | 1.66% | 1.65% |
| First error visible in both tabs | 284 ms | 286 ms |
| Last error visible after the burst | 790 ms | 798 ms |
| Collector RSS after eviction | 13,296 KiB | 13,312 KiB |
| Shutdown | 257 ms | 253 ms |

Keep the live `/` and `/monitor` aliases, CLI, JSON, Prometheus, webhooks,
snapshots and incident formats stable. Removing a page must leave parsers,
intake stores and API routes intact.

## Phase 17 · Remove one obsolete page at a time

### File and pipe instructions

The [standalone route](../src/web/assets.rs) now uses the [monitor's Sources
disclosure](../web/monitor.html) at `/activity`. A pasted bookmark shows the
commands immediately, even without JavaScript. It loads the shared appearance
controls and makes no API requests. **Monitor** and **Log diagnostics** open
the original input on the same server. Inside Watch or Inspect the disclosure
stays in Sources, where Esc keeps the current receipt and keyboard focus.

The [bookmark checks](../browser-tests/reader-paths.test.mjs) ran against the
old page before the route changed. They cover reload, Back, Forward, a second
tab, a query and fragment, and continuing intake. The [installed package
checks](../scripts/check_package.py) distinguish the passive instructions from
the MCP timeline at the same path. The [collector routes](../src/web/mcp.rs)
still resolve AI and MCP evidence independently.

Removed `web/activity-start.html` and twelve private style rules. No private
script or API needed removal. In Chromium at 320 px the bookmark went from
six local requests and 21,646 decoded bytes to five and 18,228. With scripts
disabled it went from 20,243 to 16,825 bytes. Both runs kept log bodies out
of the page. All nine Watch captures matched the checked-in images.

**Live file check** — Three alternating runs per debug build used the same
two-tab workload as Phase 16. The median first error appeared in 286 ms before
and 293 ms after. The end of the burst appeared in 791 and 797 ms. Resident
memory after eviction was 13,328 and 13,456 KiB. Shutdown took 263 and 257 ms.
Both builds held one file handle. A separate 30-second side-by-side idle check
measured 74 reads per tab on each build and collector CPU of 1.53% and 1.43%.
These short local samples do not establish a performance change.

### Remaining readers

The instructions contained no evidence. All [remaining reader dependencies](#why-the-other-readers-stay)
still apply. The six-developer study has yet to run. Use these steps for each
candidate before retiring another implementation.

1. **Prove the bookmark.** Test a pasted URL, reload, browser Back and Forward,
   an in-app return and a new tab. Check source, dataset, filters, time basis,
   interval, revision, page, record, focus and scroll where applicable. Test a
   missing source, eviction, pruning and a restart reusing IDs. Preserve valid
   links exactly. Expired evidence must yield an explicit explanation.
2. **Prove the task.** Run the [six-developer layout test](PLAN-ONE-MONITOR.md#layout-test)
   and [search tasks](PLAN-ACTIVITY-SEARCH.md#usability-check-still-to-run)
   before retiring an evidence reader. Alternate the two paths. Record time to
   the right evidence, departures from Watch and return to the same position.
   Aim for five of six finding the close in 30 seconds and returning unaided.
   Stop on silent scope changes or false attribution. Use local notes only.
3. **Switch one entry point.** Route only the proven server and query cases.
   Keep the old implementation available for other cases. Change the
   [installed package checks](../scripts/check_package.py) alongside the route
   so they prove the task at the old URL. Update links and captures together.
   Revert this routing commit if behavior or resource use regresses.
4. **Delete separately.** Once no supported case depends on the old page,
   remove its template, embedded asset registrations, private scripts and CSS.
   Keep bookmark and behavior tests. List deleted assets and remaining callers
   in the PR. If one workflow still needs the page, keep it and name that gap.

For each phase run the relevant [dashboard checks](TESTING-DASHBOARDS.md#automated-checks)
and [performance comparisons](PLAN-MONITOR-IMPLEMENTATION.md#verification-and-delivery).
Run the [chat isolation test](../browser-tests/panel/activity.test.mjs) separately.
Compare idle CPU, memory after eviction, time to first error, active readers,
requests per visible tab and shutdown against the same input on the same machine.
The two 24-hour soaks remain optional background checks.
