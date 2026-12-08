# One monitor with fewer implementations

Phases 13–14 implemented locally · Phases 15–17 proposed · December 7, 2026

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

Start with the existing [time strip](../web/time-strip.mjs),
[tool facts](../web/monitor-inspect.mjs), [reliability details](../web/reliability-render.mjs)
and [history status](../web/history-status.mjs). Extend one at a time. Keep
each reader responsible for fetching data and deciding what may be disclosed.

1. Compare the same failed call, unknown verdict, successful host with exit 1,
   delayed result, normal close and verified recovery across Inspect,
   [Find](../web/monitor-find.mjs) and [timeline detail](../web/activity-detail.mjs).
   Extract only the repeated evidence fields and labels. Keep command disclosure
   and turn lookup behind the existing explicit controls.
2. Share formatting and links for counts, missing denominators and percentile
   witnesses between [inline counts](../web/monitor-reliability.mjs) and the
   [full reader](../web/reliability.mjs). Test exact large counters, zero,
   unavailable values and links to both sides of a ratio. Keep the compact
   list and comparison table suited to their respective widths.
3. Test a delayed response after Back, a superseded filter request, tab hide
   and restore, expired history and a restarted collector. Share request
   cancellation and stale-response checks where identical. Keep live polling,
   timeline streams and saved-history metadata refresh separate. Opening a
   disclosure must never silently widen the query or start another live feed.
4. Remove each superseded formatter, listener and orphaned style once its
   callers have migrated. Leave the chat bridge and offline server independent.
   Reuse pure display functions there only when their existing inputs suffice.

**Exit check** — At desktop width and 360 px, check one and four sources,
keyboard focus, Results → detail → Previous → Back, and explicit Go live during
new intake. Compare identity, counts, provenance and requests as well as pixels.
Watch uses result receipt time, Find uses the receipt clock, and reliability
can group by first receipt or source time. Explain differences and test a call
that crosses the selected interval. Keep saved and unmatched evidence separate.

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
