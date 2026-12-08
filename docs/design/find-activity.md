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
