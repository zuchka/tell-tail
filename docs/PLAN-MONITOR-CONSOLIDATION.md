# One monitor with fewer implementations

Phases 13–15 implemented locally · Phases 16–17 proposed · December 7, 2026

This work follows [Find activity and the results rail](PLAN-ACTIVITY-SEARCH.md).
The [design contract](DESIGN.md) still applies. Start with one file or stdin in
48 × 14. Keep Watch live while moving focus. Inspect freezes what the user saw.
Back restores the frozen position. Space or Go live explicitly resumes.

**First change** — A [real terminal test](../scripts/check_multi_terminal.py)
selects an older error, adds a worker, inspects it during a burst, returns to
live and removes the worker. It checks the original record number and final
input count with both a file and stdin.

**First deletion candidate** — The separate agent instructions on a file-only
server. Keep every evidence reader available until the corresponding tasks
below work from a cold bookmark as well as from Watch.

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

Use the [entry-point contract](WORKSPACES.md#existing-links) to build a table
of executable cases for each server type. Record the starting URL, user action,
expected selection, allowed requests, expected evidence and return position.
Run each case against the existing reader first. Then run it against its proposed
replacement with the same synthetic input. A link back to the old reader still
counts as a dependency.

| Existing entry | Proposed home and evidence still required | Decision |
| --- | --- | --- |
| File or pipe `/activity` | **Sources → How to add agent activity** must show the separate launch and demo instructions, keep ingestion running and return to the original file. Verify no port scan, agent startup or capture. | First small trial. Only the file-server instructions can go. |
| `/logs` and `/logs?source=ID` | **Inspect → Measurements and parsing** needs the exact chart tables, session and rolling totals, comparison windows, fatal filter, retained paused totals and ingestion diagnostics. Prove independently advancing charts, removed-file handling and desktop counts without raw previews. | Keep live diagnostics while Inspect depends on the chart tab. |
| `/activity/reliability` | **Inspect → Reliability and export** and the **time selector** need unanchored cross-group comparison, project/client/origin filters, both clocks, group and member paging, ranks, witnesses and complete pinned exports. Open the exported file after stopping the collector. | Try one pinned group first. Keep the comparison reader for every unsupported query. |
| `/mcp` and MCP-only `/activity` | **Find activity**, **Inspect** and **Sources** need the standalone MCP timeline, client/server and time filters, grouped failures, duplicates and offsets, safe copy, freshness, missed input and explicit Latest evidence. Prove recovery within the same run on an MCP-only server. | Keep until this works with no AI activity store. |
| AI `/activity`, root `?view=…` and trace replay | **Find activity** must cover source-time navigation, live follow and pause, advanced filters, grouped Problems, coverage, gated input and turn details, replay and older collectors without a searchable revision. Start with no selected row. | Last candidate. A frozen receipt search cannot replace a live source-time timeline on its own. |
| Offline incident server at `/` and the restricted chat panel | Reopen the bundle with the collector stopped. Verify the panel receives only the selected chat through its bridge and requires an explicit scope change. | Keep both. Their access boundaries are part of the product. |

The live `/` and `/monitor` already open Watch. Preserve both aliases. Keep CLI,
JSON, Prometheus, webhook, snapshot and incident formats stable. Leave parsers,
intake stores and API routes in place when deleting a page.

## Phase 17 · Remove one obsolete page at a time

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
