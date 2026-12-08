# One monitor with fewer implementations

Proposed phases 13–17, following [Find activity and the results rail](PLAN-ACTIVITY-SEARCH.md).
The [design contract](DESIGN.md) still applies. Start with one file or stdin in
48 × 14. Keep Watch live while moving focus. Inspect freezes what the user saw.
Back restores the frozen position. Space or Go live explicitly resumes.

**First change** — Add a regression test for a developer who selects an error,
adds a worker, inspects it during a burst, returns to live and removes the worker.
The launch file should still have one follower and the original error should
still be identifiable if retained. This crosses both terminal navigation paths
without requiring a new screen or storage format.

**First deletion candidate** — The separate agent instructions on a file-only
server. Keep every evidence reader available until the corresponding tasks
below work from a cold bookmark as well as from Watch.

## Phase 13 · Prove and share terminal navigation

Today [run_files](../src/tui.rs) switches between
[Navigation](../src/tui/navigation.rs), backed by a published file snapshot,
and [Viewer](../src/tui/monitor/multi.rs), backed by a monitor frame.
[Session](../src/tui/session.rs) switches back when its last extra file goes
away. Both paths decide what Enter, help, Back and Space do.

Make each numbered change a separate commit with its tests.

1. Replay the same actions against both paths. Assert visible depth, live or
   frozen state, focused source, evidence identity, scroll position and displayed
   revision after every step. Start at 48 × 14, then resize to 80 × 24 and back.
   Exercise one file, stdin, two files, four mixed sources and a read-only
   [attachment](../src/tui/attach.rs). Compare outcomes appropriate to the input.
2. Extract the shared decisions for opening and dismissing help, entering
   Inspect, backing out and toggling freeze. Let each caller supply the actual
   displayed snapshot when a transition pins it. Keep prompts and quit handling
   in the session. Keep file preview movement and source-row movement distinct.
3. Put the handoff between one and many inputs in one place. Retain file
   selection by session and record, and source selection by stable key. Check
   the collector revision before reusing an event ID. If a record expires,
   say so. A surviving row at the same index cannot stand in for it.
4. Remove the duplicate key branches after both paths pass the same cases.
   Preserve the direct single-file render path, bounded frame and fixed dock.

| Exercise | Required outcome |
| --- | --- |
| Select an older error, append a burst, press Enter between draws | Inspect pins the displayed record. New data continues to arrive. |
| Page through detail, resize, open help, press Esc twice | The first Esc closes help. The second restores the frozen Watch position. |
| Freeze, change the fatal filter, resume, evict the selection | The filter applies only where supported. Missing evidence stays explicit. |
| Add, rename, pause, resume and remove the final peer while live | One file fills the pane again. No duplicate intake, stale peer detail or jump to another file. |
| Restart an attached collector with reused IDs, then disconnect | No cross-run attribution, local follower or edit capability. Quit restores the terminal. |

**Exit check** — Run [terminal cell tests](../src/tui/monitor/tests.rs) in color
and with `NO_COLOR=1`, then [file and stdin](../scripts/check_terminal.py),
[mixed inputs](../scripts/check_multi_terminal.py) and
[attachments](../scripts/check_attached_terminal.py) in real PTYs. Keep the
approved snapshots unchanged during this refactor. Investigate any drift.

## Phase 14 · Share file rules and worker ownership

[Terminal Files](../src/monitor/files.rs) and the [browser Manager](../src/log_sources.rs)
already share file identity checks and the underlying `Running` worker. Their
policies differ. Preserve the [documented file controls](LOG-SOURCES.md).

| Decision | Terminal session | Browser session or managed collector |
| --- | --- | --- |
| Add | Relative paths allowed, inherit launch parsing options | Absolute path, per-file parsing, limits and start position |
| Rename or edit | Rename changes the label in place | Editing starts a new session or clears a paused snapshot |
| Pause and resume | Release the worker and resume at end | Retain final totals when available and restart at the configured position |
| Persistence | Session only | Session by default, private registry when configured |

1. Add table-driven cases to both owners for missing and newly created files,
   symlinks, hard links, aliases of the primary, invalid files, name and path
   boundaries, and the 16th and 17th added files. Recheck aliases on resume
   after path replacement. Record any behavior difference before changing it.
2. Move the shared limits, name and path checks and existing `duplicate` helper
   to a small file-policy module available without the web feature. Leave
   permission checks, registry self-exclusion and request validation in their
   current owners. Never reopen the launch file to create a second follower.
3. Reproduce the [Linux ARM64 registry reopen failure](https://github.com/zuchka/tell-tail/actions/runs/48007738032/job/147278084287)
   before changing worker lifetime. Test a second writer while locked, immediate
   reopen after drop, and reopen with unrelated child processes running.
   Establish which process holds the lock. Keep the exclusion assertion intact.
4. Share worker creation, cancellation and join only where the lifecycle agrees.
   Exercise rotation, truncation, failed start, failed save, pause, removal and
   shutdown. A failed replacement must drop its candidate, retain the prior
   worker and configuration, and leave no reader behind. Keep atomic writes,
   permissions, stable IDs and locking in Manager.

**Exit check** — [Source API](../tests/log_sources_web.rs),
[browser controls](../browser-tests/log-sources.test.mjs) and the terminal
scenarios agree on common behavior. Two tabs and a read-only attachment leave
one active follower per configured input. Removing a file leaves it intact.
Re-run with and without web support. Delete superseded validators and worker
setup branches in the commits that replace them.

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
