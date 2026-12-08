# Browser monitor and log diagnostics

Follow a file in [Watch](#live-monitor). Select an error to inspect it, then
expand **Measurements and parsing**. Choose **Back** and **Go live** to
catch up.

```sh
tell-tail app.log --open
tell-tail --demo --output web --open
tell-tail desktop --open  # System logs on macOS or systemd Linux (0.6.0 or later)
my-app 2>&1 | tell-tail --output web
```

The printed `http://127.0.0.1:<port>/` URL works in a browser without Node, an
internet connection, or a frontend server. `--web-port 8765` selects a fixed port;
the default lets the OS choose. Normal stdin EOF retains final metrics until
Ctrl+C. Browser closure never stops ingestion. File and stdin sessions keep a bounded set of recent error and fatal previews in memory.
The [Apple unified source](APPLE-UNIFIED.md) starts and owns native live capture;
it does not need piped stdin or `jq`.

## Live monitor

In a source build, the printed address opens Watch directly for files,
stdin, the log demo, system logs, AI and MCP. The same view is at `/monitor`.
An explicitly opened trace replay keeps its recorded timeline. Visit
[entry points and source boundaries](WORKSPACES.md) for saved links and scopes.

One source fills the page. With two or more, the source list occupies 38%
of the width above 760 px and stacks above the selected source at smaller
widths. Select a row or use ↑/↓ to move focus while collection continues.
For one file, ↑/↓ moves among the three visible previews.

- **Watch** shows 30 two-second intervals, oldest first. Blank space means
  missing coverage. A short dash means an observed interval with no input.
  The headline uses the last completed second. The average uses covered
  seconds only. A short pipe can end before a full second elapses. In that
  case the session total and retained previews still appear.
- **Inspect** pins the displayed snapshot. Choose an observation or select
  a mark for its exact interval. Use Tab to reach the strip, ←/→ to move and
  Enter to inspect. An exclamation point means at least one failure. If the
  relevant preview has expired the monitor says so. Use **Prev** and **Next**
  to review retained evidence. For a file or pipe, **Measurements and parsing**
  shows recognition over the configured window, session counts, parse failures
  and backlog at the frozen moment. Other inputs have **Source details**.
- **Back** or Esc restores Watch at the same frozen position. **Go live** or
  Space resumes. **Freeze** pauses display updates while collection and
  alerts continue. Connection and source changes remain visible.
- **Sources** shows current reader states even when Watch is frozen.
  Choose **Add log file** and enter an absolute local path. Standalone
  additions last until this process exits. You can pause, resume, edit and
  remove these followers. The launch command owns the original input.
  A managed collector discloses when its registry saves changes across
  restarts. [File options and privacy](LOG-SOURCES.md)

In a mixed view, log bars show mean records/s, tool bars count received
results and MCP bars count events. A completed tool call can show a failing
process exit. A plus sign identifies matched recovery evidence. An `o` marks
a different run. Select the mark to inspect the observations behind it.

### Inspect a tool or server

Select a tool result to see what the host reported, whether execution
succeeded, whether the tool reported an error and any known nonzero process
exit. Unknown means the evidence is missing. A reported duration and the
time between receipts can differ. Select a server failure to see its reason
and check for a later Ready from the same client, server and run. Inspect
shows the matching record IDs and explains which other runs it excluded.

**Nearby events** compares previews from the frozen snapshot. It opens on
tool and server rows. Expand it on a file when the monitor also has tool or
server evidence.

- Select a strip mark for **Selected 2s**, or a preview for **Within 5s**
  on either side of its receipt. **All retained previews** includes evidence
  outside the minute when available.
- Start with **This source**. **Same execution** requires a known execution
  on that source. **All sources** compares receipt times across inputs.
  Events arriving together can have unrelated causes.
- **Failures only** keeps errors and reported failures. The selected event
  stays pinned above the list. Expand any of the latest 20 matches in place.
  The counts cover available previews. Check the coverage warning before
  interpreting an empty list.

On an AI collector, **Full record at this snapshot** opens the selected
revision. **Source details** offers a live search of all tool calls or MCP
diagnostics. **Failures only** also reveals **Grouped problems**. These
links open in new tabs so the original selection stays frozen.

### Follow a count and save the evidence

On an AI collector, select a call or server event in Watch and expand
**Reliability and export**. The group starts with this tool or server.
Choose an execution, server run or transport to change the group. Counts
come from the frozen collector revision, including records beyond the
20 previews. A file, desktop aggregate or MCP-only session has no such
activity store.

- **Frozen 60s** ends at the snapshot. Select a strip mark to also offer
  **Selected 2s**. Watch places results on the strip when they arrive.
  Reliability counts calls by **First receipt**. For example, a call first
  received at 10:41:59 with a result at 10:42:01 appears on the mark for
  10:42:00–10:42:02. Inspect explains why those counts exclude that call.
  Choose **All retained** to include earlier calls from the same intake.
- Select a count, either side of a ratio, or a percentile. Open a record
  to see its evidence. **Previous evidence** retraces the drill and
  **Return to counts** restores focus. **Highlights and records** shows
  failures, gaps, slow calls and recovery witnesses for the group.
- **Preview incident export** shows the size, time bounds and privacy
  details. Open the record count to review the complete group. The file
  preserves the denominators and witnesses, even when you were looking
  at one failure. Changing the group, time range or selected observation
  clears the preview. **Save selected incident** downloads a local file.
  [Reopen it offline](DESKTOP-ACTIVITY.md#save-and-reopen-a-frozen-incident).

Opening **Nearby events** closes reliability review. **Back** returns
to frozen Watch. Only **Go live** or Space catches up with intake.

### Change the time window

On an AI collector, open **Last 60s** in the header. The two archive
choices read local records across all workspaces, even when Watch has
no selected source. Opening either leaves capture settings unchanged.

- **Saved history** shows committed tool results and MCP events. Choose
  **Tools** or **MCP servers** to start. Read the capture setting, retention
  limits and snapshot number above the [group list](guides/screens/saved-groups.png).
- **Unmatched imports** keeps ambiguous imports separate from the saved
  totals. An [observation without a call identity](guides/screens/unmatched.png)
  can also lack a timestamp. Select either count to check its record.

The archive starts at **All retained**. **Last hour** uses the hour ending
when you opened or refreshed the snapshot. **Source time** lists undated
records separately. Their evidence travels with an export. **First receipt**
places records by the collector’s clock. Archive totals have no live strip.

Changing the grouping, interval or clock keeps the same saved revision.
Select a count to inspect its members or preview an incident as above.
**Source and workspace filters** opens the same snapshot in the full
reader, where you can bookmark a selection. **Refresh** reads the latest
committed evidence. If retention or a purge expires a snapshot, its
records and download disappear.

**Back**, Esc or **Last 60s** restores the frozen minute and any open
investigation. **Go live** returns to current intake. To start or stop
saving, see [Saved reliability history](DESKTOP-ACTIVITY.md#saved-reliability-history).

### Find activity

On an AI collector, choose **Find activity** below Watch or press `/`.
The minute freezes while collection continues. Search across this collector
even if the selected file has disappeared or Watch has no tool previews.

1. Choose **Connections** and search for `transport closed`. The search
   covers the entire selection, including results beyond the first page.
   **Diagnostics** includes the hidden matching records in the count.
2. Select a result. In a wide browser, ↑/↓ in the results moves the
   selection beside the evidence. At 760 px or less, **Results** returns
   from the event to the same row. **Older** and **Newer** page through
   matches in ingestion order.
3. Compare **Source time** with **Received**. For tool calls, compare
   **First receipt** and **Result receipt** separately. A host can complete
   a call even when the process exits with an error. Missing verdicts stay
   **Unknown**. The 30 marks cover the same completed minute as Watch, using
   result receipt for a finished call when available. The strip counts matches
   across every page. A blank interval lacks full coverage. A dash means zero
   observed matches.
4. Follow a nearby match to compare up to two other events in that category
   within five seconds of the receipt. **Previous** retraces the step.
   An app-wide close cannot establish whether a particular chat failed.
5. Choose **All retained** to search earlier records in this collector’s
   memory. The original clock stays fixed. The minute strip disappears
   and older receipts are labeled. For committed data, return to the
   [time selector](#change-the-time-window).

**Back** restores the same frozen Watch or Inspect position. Esc follows
the displayed return action. Choose **Go live** to catch up. If the
collector restarts or drops the selected revision, Find clears the results
and explains why. A search never enables capture or reads file bodies.

### Open the full readers

In **Measurements and parsing**, **Live charts and exact totals** opens
[log diagnostics](#log-diagnostics) in a new tab for the selected file.
The charts can advance independently. Close the tab to see the same frozen
error. **Open live monitor** in the chart tab opens Watch on that file.

On a collector, open **Sources** for desktop log counts and trace setup.
On an AI collector, choose **Find activity → Full timeline (live, new tab)**.
It starts a separate live view at `/activity` with its own filters. If the
collector cannot pin searches, Watch keeps the **Activity timeline** link.
Even without a selected source, the timeline has **Problems**.
**Tools & MCP** reaches both **Reliability** and
**MCP diagnostics**. On an MCP-only
collector, **MCP diagnostics** opens the timeline directly from Watch.
The [Codex panel](PLUGIN-TRACING.md)
stays in the current chat until you switch to **All desktop activity**.

## Log diagnostics

The details below describe the chart viewer at `/logs` and its own controls.

- Source, input state, elapsed time, and exact session entry/byte totals.
- Last complete record and last error/fatal ages, measured at the displayed
  snapshot. They freeze with the view; none observed and unavailable are distinct.
  Empty input explains file-following, missing files, or buffered partial lines.
- Rolling entries/s, MiB/s, warning ratio, and error-plus-fatal ratio. The observed
  window duration is shown alongside the configured duration during warmup.
- Rolling severity recognition coverage, with separate malformed, oversized, and
  otherwise unrecognized counts and guidance for supported fields and prefixes.
- Throughput for up to 60 completed process-elapsed seconds, including idle
  seconds. A monotone cubic curve connects samples without overshooting them;
  one-second transitions use native transform animation with SVG geometry
  updates bounded to 20 Hz.
  Each snapshot replaces the chart history. Expand **View exact chart
  values** for a table with exact counts and elapsed intervals.
- Warning and error-plus-fatal counts per completed second, sharing a scale and
  using different line styles. Exact values are available in a separate table.
  After 60 seconds, error counts and ratios compare the last 30 completed seconds
  with the preceding 30. This comparison is independent of `--window` and retains
  no raw logs. Empty intervals have no ratio.
- Severity counts and distribution for the entire session. Session ratios are
  separate from the rolling ratios above.
- The latest 20 error/fatal previews, newest first, with processing time and
  exact session entry numbers. **Fatal only** filters this retained sample;
  **Freeze display** holds the list for review. Each preview is capped at
  512 UTF-8 bytes with shortened records marked, and controls are replaced with
  spaces. JSON inputs show a preview of the original record. Previews stay in
  memory and are absent from CLI JSON, text, Prometheus, and webhook payloads.
- Expandable ingestion diagnostics: parse failures, oversized and discarded
  partial records, skipped/pending/backlog bytes, and rolling entries/bytes.

Empty ratios and unavailable backlog use an em dash; zero remains zero. Decimal
counter strings are formatted through BigInt, including u64::MAX. SVG coordinates
and displayed percentage/rate rounding are approximate; count labels stay exact.
Source names use DOM text APIs. The layout adapts down to 320 px; controls and
disclosure elements are keyboard accessible with visible focus indicators. Status
messages use text as well as color and announce connection transitions politely.

The palette follows the browser's light/dark preference using Ding's shared
color tokens: warm ivory or graphite surfaces, pine or original Ding green
(`#7EE787`) accents, violet information and unknown states, amber warnings, and
coral errors/fatals. A live connection uses violet; it does not claim that the
logs are healthy. Text labels distinguish every severity, including error from
fatal. The green upright-hook cat-tail SVG is used in the masthead and on a graphite
favicon backing. See [the visual foundation](DESIGN.md) for palette roles.
Typography, controls, and panels follow Ding Console's system font stacks,
14 px body, heading hierarchy, 4 px spacing grid, 6 px control corners, and
12 px panel corners. Panels use 24 px insets (16 px on mobile), and buttons
provide 40 px targets with visible keyboard focus.

**Freeze display** holds all displayed metrics and chart values while the live
connection retains one latest frame. **Resume display** paints that frame on the
next animation frame. Connection, capacity, and failure messages continue to
update while frozen. If input completes while frozen, the banner reports the
final state and asks you to resume to view its metrics. Use Tab to focus the
button and Space or Enter to activate it; the browser has no global space-bar
freeze shortcut. **Fatal only** filters the retained preview list without
changing counts, charts, ingestion, or alerts.

## Connection behavior

The client opens one EventSource to `/api/events`. There is one latest pending
frame, one displayed frame, and at most one scheduled metrics-paint callback.
Synchronous bursts produce one metrics paint; there is no accumulating frame
queue. A separate bounded chart animation interpolates between completed-second
histories for up to one second; it does not add measured subsecond samples.
Freeze, hidden tabs, and reduced-motion preferences stop chart animation. Final
frames, session changes, and gaps in history render immediately.
Generation zero is valid, duplicates/older generations are ignored within a
session, and a new session resets comparison and chart history.

After one second without an advancing generation on a connected live stream,
the banner reports stale data and reconnects. An error closes EventSource before
its automatic retries can start. One snapshot request checks final state and the
advisory available-stream header; subsequent SSE attempts back off from 500 ms to
8 seconds. The snapshot fetch has a two-second deadline. Last values remain
visible, and a disconnect alone never reports completion.

Four live streams are supported. A fifth tab obtains a current snapshot, reports
capacity, and waits for **Retry connection** after another stream closes. It does
not retry automatically. An invalid/unsupported frame or terminal publisher
failure closes the stream and shows a clear error with manual retry.

Hiding the tab closes its stream, cancels pending paint/retry/fetch work, and
retains only current display/latest values. Showing it reconnects for current
state, including while frozen. Capacity and invalid/failure states continue to
require manual retry. A final `complete`, `stopped`, or `failed` frame closes
EventSource and retains final values without reconnecting. Reloading after
normal EOF retrieves the server's retained final frame.

## Browser opening

With a file in a source build, `--open` selects web output automatically.
For a pipe, the built-in log demo or a file on 0.6.0, use `--output web --open`.
Use `--output web` alone to print the address without opening a tab.
The [loopback server](WEB-SERVER.md) passes only the bound dashboard URL as one
argument to `open` on macOS or `xdg-open` on Linux, without a shell, after the
listener and initial frame are ready. Standard input/output/error are redirected
to null, and the opener gets its own process group. Spawn/exit failures produce a
bounded diagnostic and leave the printed URL usable.

The server never waits for an opener to finish. It polls/reaps an exited child
and leaves a still-running desktop process alone at monitor shutdown; some
desktop openers can stay alive with their application. This preserves prompt
shutdown without closing the user's browser. Fake openers cover success, missing
command, nonzero exit, and a long-running handoff without opening a real browser.

## Implementation and checks

`web/` contains the HTML, CSS, small ES modules with JSDoc frame types, and SVG
logo/favicon. Rust embeds only fixed routes with explicit MIME types under the
existing security headers and CSP. There is no framework, chart library, font download,
CDN, or generated frontend bundle. Cargo includes these assets in source
packages; development browser tooling is excluded.

See [dashboard validation](TESTING-DASHBOARDS.md) for the feature regression
matrix, terminal checks, and manual acceptance walkthrough. Development browser
checks use a separate pinned Playwright package (Node 22+):

```sh
cargo build --locked
npm --prefix browser-tests ci --ignore-scripts
cd browser-tests
npx --no-install playwright install chromium
npm test
# In a desktop session; Linux CI uses xvfb-run -a:
RUN_HEADED_TESTS=1 npm test
```

`node --test browser-tests/frame.test.mjs` runs the pure contract/formatting
tests without Playwright. Set `TELL_TAIL_BIN` relative to the repository root to
test a release binary. `PLAYWRIGHT_MODULE_DIR` optionally points at an existing
development installation. The native visibility test uses a disposable browser
profile and CDP without Playwright focus emulation; the default headless run
skips that one test.

At the **October 20, 2026 dashboard milestone**, local macOS validation passed
12 JavaScript/browser tests, including native
visibility, against debug and release binaries, plus 84 default, 61 CLI-only,
and 67 notification-only Rust tests. Clippy passed with warnings denied in all
three modes. An extracted source package installed offline and served all six
dashboard routes and exact final metrics. See the
[validation record](validation/web-dashboard-2026-10-20.json).

Those counts and package results describe that historical revision, not a
fresh run of current main. For the current features, the frame suite also covers
coverage, aligned severity history, interval comparison, and activity ages; the
browser suite checks rendering, exact values, and freeze behavior. CI is
configured for the browser suite on Linux and the Rust/package matrix on
macOS/Linux. Consult [the web plan](PLAN-WEB.md#delivery-increments) and dated
validation records for historical milestone status; a configured workflow is not
evidence that it has passed on a new revision.
