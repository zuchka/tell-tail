# Phase 12 · Find activity without leaving Watch

Proposal · December 7, 2026 · Builds on [Phase 11](PLAN-ONE-MONITOR.md#what-to-simplify-next)

**Let me find the event I remember, see what happened around it and get back
to the exact minute I was watching.**

After Phase 11, **More** is gone. A developer still has to leave Watch to find
a connection close, a desktop event or a call beyond the previews. That trip
opens a live timeline, changes the time basis and loses the visible connection
to the minute that prompted the question.

I recommend **Find activity** in the existing footer position. It opens
Inspect across this collector, starting in the displayed minute. Use the
[Results rail](design/find-activity.md#results-rail) on wide screens and the
[list and detail sequence](design/find-activity.md#at-360-px) at narrow widths.
The [other two layouts](design/find-activity.md#keep-sources) are alternatives
to test. Ship one.

![Find activity with a connection close selected beside the matching events](design/find-activity-results.png)

## First use

1. In Watch, focus Codex and choose **Find activity** or press `/`. Freeze the
   displayed minute. Collection and connection status continue. Focus the
   search field and show **All events · This minute · This collector**. Opening
   Find is an explicit choice to search across sources.
2. Choose **Connections**. Find the close, retry and open even if the source
   list has no connection row. Open the close at 10:42:36.800. Show that its
   scope is app-wide. The warning does not establish that a chat failed.
3. Return to **All events** and select `run_tests`. The host finished the call
   and the process exited with code 1. The earlier close is a timing clue.
   The records supply no causal link.
4. Type `demo-deploy`. Show zero matches here and offer **Search all retained**.
   Keep the query, category and diagnostics choice when expanding. The
   [10:38:05 result](design/find-activity.md#outside-the-minute) belongs to
   collector memory. Keep Watch at 10:42:43 and label the older record.
5. **Back** restores the frozen source, strip interval or open investigation,
   keyboard focus and scroll offset. **Go live** explicitly catches up.

## Interaction contract

| Situation | Expected behavior |
| --- | --- |
| Above 760 px | Use the existing 38% rail for matches. Preview the selected record beside it. Arrow keys in the results change the record. Keep the query focused while typing. |
| 760 px and below | Start with the list. A tap or Enter opens detail in the same pane. **Results** restores the same row, page and scroll position. Verify at 360 and 320 px. A resize preserves the selection. |
| Follow a nearby record | **Previous** retraces that step before leaving the record. Keep only a bounded trail of IDs and positions. Never retain extra payloads to implement Back. |
| Keyboard | Esc retraces the visible return action. Preserve normal editing, composition, native select behavior and Space on controls. Space on the monitor background resumes. Keep shortcuts out of dialogs and text fields. |
| Older or newer page | Keep the query, scope and snapshot. Changing a filter resets the page and detail. Announce result counts and restore visible focus. |
| No match | Say which interval was searched. Offer to widen it once. In **All retained**, offer **Clear filters**. Never expand automatically. |
| No events or missing source | Keep Find available on an AI collector with zero source rows, a desktop aggregate or a stale source bookmark. Distinguish an empty store, partial coverage, disabled intake and an unresolved source. Keep **Sources** and **Full timeline** reachable. |
| Loading, disconnected or expired | Show loading separately from zero. Retry a transient error against the same snapshot. On expiry or restart, clear unusable results, explain why and offer **Go live**. Never substitute a later revision. |

Keep the original mark, appearance control, source management and live
connection notice. The mockups abbreviate the surrounding chrome. Keep the
time selector for **Last 60s**, **Saved history** and **Unmatched imports**.
Within Find, **This minute** and **All retained** only change the query against
the pinned collector. Leave Find before switching to an archive.

## What the results mean

- **Scope.** Search the supported activity metadata in the existing in-memory
  store. Keep the four [existing categories](DESKTOP-ACTIVITY.md#find-and-inspect-activity)
  and the matching hidden diagnostic count. Reuse the current text search,
  including operation or chat metadata only where already enabled. Never
  request private inputs, index log bodies, change capture or open a saved
  store. Keep queries out of page URLs, browser storage, exports and telemetry.
- **This minute.** Use the [Watch interval](../src/monitor/activity.rs).
  Round the displayed frame time down to a whole second. Include the start
  60 seconds earlier and exclude the end. For a completed tool use its result
  receipt when available at the frame, otherwise its first receipt. Other
  events use receipt time. Preserve the monitor’s exclusions for historical
  intake and replay outside the demo. A late or undated event can still match.
- **All retained.** Remove the minute bounds at the same revision. Include
  retained startup observations with their origin labeled. Show an explicit
  warning when retention or intake limits leave gaps. Show dates for older
  events and the time zone on exact times. Keep missing source time unknown.
- **Counts.** Count one current record per activity ID at that revision, in
  stable ingestion order. Label times as receipts. Watch counts call starts
  and results separately. Reliability uses first receipt. A call that started
  before the minute and finished inside it explains why those counts can differ.
- **Evidence.** Show source, scope, receipt, recorded source time, outcome and
  available provenance. Distinguish host completion, process exit and tool
  verdict. Require a strictly later Ready in the same client, server and run
  for recovery. A reconnect alone proves neither delivery nor recovery.
- **Context.** A minute strip needs all filtered records in 30 two-second
  intervals. Distinguish missing coverage from an observed zero. Nearby links
  show up to two other matching records of the same category within five seconds
  either side, by receipt. Preserve the query and the pin. If an exact strip
  or nearby query is unavailable, omit it until the data supports it.

## Implementation order

Make each increment a separate commit with its tests. Keep the direct
**Activity timeline** route available throughout development.

### 1. Carry the collector revision on browser frames

The [collector](../src/monitor/collector.rs) already reads the store epoch and
sequence under one lock. The [browser publication counter](../src/web/monitor/browser.rs)
advances independently. The [desktop fallback](../src/web/monitor.rs) can have
an elapsed-time generation, and an empty frame has no row to borrow from.

Carry an optional activity snapshot reference with the cached projection.
Expose the collector epoch and decimal `as_of` on the browser frame only.
Validate it in [monitor-frame](../web/monitor-frame.mjs). Never fetch a fresh
watermark to stand in for an old screen. With an older frame or no valid pin,
keep the live timeline link and explain why frozen search is unavailable.

**Prove it** with an empty collector, connection-only intake, a managed file
first, a reused frame, sequence zero, a value above JavaScript’s safe integer
limit and a restart. Keep the terminal wire format unchanged.

### 2. Make receipt-time matching explicit

The [activity filter](../src/activity/store/query.rs) currently tests
`occurred_ms`. Add an opt-in Watch clock to the [items query](../src/web/activity.rs)
and share the receipt rule with the monitor. Return the display receipt and
its basis. Bind clock, bounds and filters to the cursor alongside epoch and
revision. Keep the default source-time behavior of existing clients.

Apply filters before pagination. Preserve the existing maximum of 100 rows,
48 KiB row budget and 64 KiB response cap. Six visible rows in the mockups
illustrate navigation. They impose no new API limit.

**Prove it** with both interval boundaries, a delayed result, missing source
time, a historical observation, a hidden diagnostic, a match beyond row 100,
a mismatched cursor and a revised item while frozen. Check the original
timeline and reliability queries against their existing fixtures.

### 3. Deliver the smallest useful investigation

Start at 360 px. In [the browser monitor](../web/monitor.mjs), reuse the
history flow’s mounted minute and cancellation pattern. Load Find on demand.
Use the pinned items and item-detail endpoints. Hold the query, result cursor,
selected ID and return position locally. Abort superseded requests and reject
late responses, including after Back, resume and a tab visibility change.

Build **Find activity → Connections → close → Results → Back** first. Then
use the same state for the wide split. Reuse safe evidence formatting from
[Inspect](../web/monitor-inspect.mjs). Do not mount the timeline application
inside Watch or add a second stream.

**Prove it** with new intake during the investigation, an out-of-order response,
a removed source, a previously open inspection and no initial row. Verify
that opening Watch alone issues no new activity search requests.

### 4. Complete search and the return path

Add text search, all four categories, hidden diagnostics, explicit expansion,
cursor navigation and accurate empty, partial and expired states. Keep a
clearly labeled **Full timeline (live, new tab)** link in every state. It opens
`/activity` independently. The current [reader](../web/activity.mjs) only
initializes the requested view, so make no promise to transfer a frozen query.

**Prove it** with the older-result example, a desktop event without a source
timestamp, private input sentinels, a restart reusing an ID and a 410 during
detail lookup. Check light and dark appearance, keyboard-only navigation,
long labels and narrow-to-wide resizing.

### 5. Add trustworthy context

Compute the strip from the complete filtered snapshot before paging. Keep the
existing source-time bins intact. Reuse the same pinned predicate for nearby
events. Show a matched recovery cue only with its actual witness. Keep the
strip off **All retained**.

**Prove it** with records on different pages, a close followed by a retry,
two server runs, tied timestamps and missing coverage. Counts and cues must
survive paging. Never infer a relationship from proximity.

### 6. Simplify the footer last

Replace the direct footer link with **Find activity** once the common tasks
work even with no matching row. Keep the live reader for advanced filters,
source-time lanes, exact values, grouped problems, opt-in input disclosure
and existing links to reliability and MCP. Preserve all bookmarks. Leave
**More** retired. Reverting the footer change restores the old entry point
without moving data.

Update the [browser guide](WEB-DASHBOARD.md), [desktop activity guide](DESKTOP-ACTIVITY.md),
[entry points](WORKSPACES.md), hosted guides and screenshots from a running
build. Keep these concept images out of product documentation.

## How we know this helped

Use the existing [six-developer layout test](PLAN-ONE-MONITOR.md#layout-test).
Give participants the connection-close and older-call tasks without a tour.
Compare the current footer with Results rail, alternating which comes first.
Record time to the right evidence, departures from Watch and whether each
participant returns to the same frozen minute. Ask what the close proves and
whether expanding the search opened saved history.

Aim for five of six to find the close within 30 seconds and return to
their original position without help. Treat any mistaken claim of chat failure
or silent change of scope as a design issue. No product telemetry is needed.

Before changing the footer, run the [dashboard checks](TESTING-DASHBOARDS.md#automated-checks)
and extend [entry-point](../browser-tests/entry.test.mjs), [monitor](../browser-tests/monitor.test.mjs),
[history](../browser-tests/history.test.mjs) and [activity](../browser-tests/activity.test.mjs)
coverage. Verify one file, stdin, MCP-only, restricted chat and offline incidents
retain their current boundaries. Check both terminal sizes for regressions.

**Stop here.** This phase adds no terminal controls, new collector, permanent
source row, global search service or third dashboard. Decide the future of
the full reader from observed remaining tasks after this change.
