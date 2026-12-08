# Find activity in Watch

Phase 12 design proposal · December 7, 2026

**What happened just before the tests failed?** The developer has Codex selected
in Watch. A test exited with code 1 at 10:42:40. A few seconds earlier the app
logged a connection close. The developer wants to compare the two and get back
to the same minute.

These are mockups with synthetic events. All three freeze the same minute
ending at 10:42:43. **Find activity** searches the collector across sources.
It includes tools, MCP, connections and desktop events. File contents and
saved history stay outside the search.

## Results rail

**Recommended.** Borrow Watch’s source list for the results. Keep the selected
event beside them. A developer can move from the close to the retry to the
failed test without losing the surrounding records. The strip shows when the
matches arrived, with the selected interval marked above it.

![A graphite list of matching events beside the selected connection close, its two timestamps, the minute strip and nearby events](find-activity-results.png)

The cost is losing sight of the sources during search. **Back** has to restore
the exact source, selected observation and scroll position. A reset to the
first source would break this design.

### At 360 px

Keep a single reading column. Start in the [four-source Watch view](find-activity-watch-360.png)
with Codex selected. Choose **Find activity**. Select the connection close at
10:42:36 to read its evidence. In the other direction, **Results** returns to
that row and **Back** returns to frozen Watch. Only **Go live** catches up.

| Find the event | Inspect the event |
| --- | --- |
| ![The results list with the ChatGPT transport close selected](find-activity-results-360.png) | ![The close is app-wide. The nearby retry and open are separate records.](find-activity-event-360.png) |

### Outside the minute

Search for `demo-deploy`. There are zero matches in the minute. Choose
**Search all retained** and open the one result from 10:38:05. The search
keeps its text and the frozen clock still reads 10:42:43. Placing that older
record on the current minute strip would invent a time, so the strip gives
way to an explicit **Outside the frozen minute** label.

| No match in this minute | Found in collector memory |
| --- | --- |
| ![No match for demo-deploy with Search all retained available](find-activity-empty-360.png) | ![The older failure shows both timestamps and the unchanged end of Watch](find-activity-older-360.png) |

The mockups simplify the surrounding controls. **Full timeline** stands in
for the existing live reader. The production link should say that it opens
live in a new tab.

## Keep sources

Keep the original sources visible. Show the matches in the evidence pane.
Opening one replaces the list with its detail.

![The four original source strips stay visible beside six matching events](find-activity-sources.png)

This gives the best reminder of where the investigation started. But the
selected Codex row suggests the results belong to Codex. The app-wide
connection event makes that implication especially risky. Comparing two
events also takes an extra trip back to the list.

## Inline list

Give the matches the whole width. Expand one record under its summary.

![A full-width list with the connection close expanded directly below its row](find-activity-inline.png)

Long event names get the most room here. Opening a record pushes later rows
down, and the minute strip disappears. Adding the missing context to every
expanded row would recreate much of the separate timeline.

## How to choose

Ask a developer which evidence explains the failing test. A good answer
identifies the process exit, notices the close and leaves the relationship
unknown. Then have them return to Codex while new events arrive. If people
lose their original source in Results rail, test a short return label such
as **Back to Codex** before keeping another column on screen.
