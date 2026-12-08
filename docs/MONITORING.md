# Understanding a live log stream

Start in a [48 × 14 pane](#one-file-or-pipe-at-48--14). The same minute
expands at [80 × 24](#one-file-or-pipe-at-80--24) and in the
[browser](WEB-DASHBOARD.md#live-monitor). These controls use the
[0.7.0 monitor](COMMANDS.md#install-and-try-it).

## Start with your own logs

Replace `app.log` with your own file. To practice without one, run the
[synthetic demo](DEMO.md#a-guided-first-minute).

```sh
tell-tail app.log
my-app 2>&1 | tell-tail
tell-tail app.log --open
```

For a saved list of logs and agents, run [`tell-tail .`](WORKSPACES.md#watch-a-project).
For the commands above the primary input is one file or stdin. Tell-Tail can follow
[additional files in the terminal](#several-sources-at-48--14) or add them
from **Sources** in [browser Watch](WEB-DASHBOARD.md#live-monitor).
`--apple-unified` is a separate macOS source. See [Apple unified logs](APPLE-UNIFIED.md). File following starts at the
end unless `--from start` is supplied. Reading existing content may produce a
large initial throughput spike because history uses the time of processing.

For a pipe in the browser, use `my-app 2>&1 | tell-tail --output web --open`.
At EOF the browser keeps the final report until Ctrl+C. See
[inputs and output](COMMANDS.md#inputs-and-output) for scans and redirection.

<a id="one-file-or-pipe-at-48--14"></a>

## One file or pipe in a 48 × 14 pane

The compact monitor fills panes at least 48 columns wide
and 14 rows high. It expands when [80 × 24](#one-file-or-pipe-at-80--24) fits.
In a split terminal, run `tell-tail app.log` and let the application write
new lines. For a pipe, use `my-app 2>&1 | tell-tail`. Keep the producer running
while you inspect. EOF closes the pane and prints the final report.

**Watch** shows the last completed second in records/s. The total, average
and error count cover the completed seconds shown below it, up to 60. A mark
represents two seconds. A bar shows the mean rate for the observed part of
that pair, a dot shows zero records, and a blank marks time before startup.
`!` means at least one error or fatal. The right edge is the newest completed
second. Changing `--window` changes the rolling statistics in Inspect and
alerts independently of this strip.

The bottom four rows show recent errors or, on a clean input, session counts
and severity coverage. A preview labeled `new` arrived in the still-open
second. One labeled `old` predates the strip. Neither counts toward the strip
total. Times show when Tell-Tail received the line in UTC. If the system
clock jumps, the previews switch to relative ages. **Quiet** appears after
30 seconds without another complete record. A missing file or pending partial
line takes precedence.

| Key | What happens |
| --- | --- |
| ↑ / ↓, PgUp / PgDn, Home / End | Select a retained error live. Home follows the newest. An older choice stays selected until it expires. |
| Enter | Pin the displayed frame and **Inspect** the selected error. With no error, open input diagnostics. |
| ← / → in Inspect | Step to an older or newer retained error. ↑/↓ and page keys scroll the preview and diagnostics. |
| Esc | Close help first, then return to the same frozen Watch position. |
| Space | Freeze Watch or return live from either view. Ingestion and alerts keep running. |
| `f`, `?`, `q` | Toggle fatal-only previews in Watch, open help, or quit. |

Inspect includes the full safe input label, rolling window, session counts,
severity breakdown, pending and skipped bytes, discarded partial lines and
available backlog. A preview can end at the 512-byte capture limit. If the
selected record leaves the 20-entry buffer, press Home in Watch to start
following the newest again.

<a id="one-file-or-pipe-at-80--24"></a>

## One file or pipe in an 80 × 24 pane

Widen a live pane to at least 80 columns and 24 rows. The same 30 marks
become a six-row chart. Each bar shows the average records/s for its pair of
seconds. The headline rate still uses the last completed second. Coral bars
mark intervals with errors or fatals. With `NO_COLOR=1` a `!` marks them.
The header shows the file's parent directory when the supplied path has one.

The dock shows receipt times, severity and safe previews. For classified
errors with complete JSON previews, Tell-Tail can show the HTTP request
and status using top-level `method`, `path` and numeric `status`. Optional
`duration_ms` and `request_id` supply the duration and ID. Missing values
show as a dash. A mixed table falls back to text. The heading groups upstream
timeouts only when every counted error has a retained preview for the same
method and path and explicitly reports `"error":"upstream timeout"`. A 504
alone cannot establish the cause.

Select an older error and press Enter. **Inspect** places a `^` under its
two-second interval or labels it as new or earlier. Nearby errors give
context. Scroll down to see the original sanitized preview, byte rates,
severity counts and shares, and parser guidance. End jumps to the bottom.
Resize in either direction while reviewing. Esc returns to the frozen Watch
selection and Space brings the latest data into view.

<a id="several-sources-at-48--14"></a>

## Several sources in a 48 × 14 pane

To remember several files together, run `tell-tail .`. Choose the sources
with **Space** and save with **Enter**. From live project Watch, **s**
opens the [picker](WORKSPACES.md#picker-keys) again. While you choose,
the current readers keep running. **Esc** cancels. Saving starts the new
session at the ends of the selected files.

For a one-off session, specify the files directly. File monitoring also
works without the web feature.

```sh
tell-tail api.log --add-source worker.log
my-app 2>&1 | tell-tail - --add-source worker.log
tell-tail api.log --add-source worker.log --add-source queue.log --add-source proxy.log
```

For these commands the first file or pipe owns the session, alerts and final text report. EOF on
a pipe ends the session. Each added file has its own reader, position and
rotation handling. Added files inherit the primary parser and starting
position. The terminal keeps up to 16 extra files for this session only.
File-only launches open no network listener and write no source registry.

| Key in Watch | Effect |
| --- | --- |
| ↑ / ↓ | Move between sources. The cursor, highlight and bottom two lines follow the selected source. |
| PgUp / PgDn, Home / End | Move one page or jump to the first or last source. The scale shows the position when the list overflows. |
| Enter, then ← / → | Pin the displayed frame and inspect older or newer evidence for that source. Use ↑ / ↓ to scroll details. |
| Esc, Space | Esc returns to the frozen view. Space freezes a live view or catches up from Watch or Inspect. |
| `s` in a project | Reopen settings while live. Change the saved list here. |
| `a`, `r`, `p`, `d` | While live, add a file by path, rename an added file, pause or resume it, or remove it from the session. Resume starts a new reader at the end. Removing a source leaves the file on disk. |
| `f`, `?`, `q` | Filter a log's previews to fatals, open help, or quit. |

Four pairs of rows fit above the dock. A fifth source scrolls the list.
When only one remains, its strip and previews expand in place. A frozen view
preserves its evidence if the source is paused, removed or restarted. Returning
live keeps the same source when possible, otherwise the nearest remaining one.

If a paused path now points to the launch file or another added file, pressing
`p` shows **File already monitored** and leaves it paused. Restore the path to
a distinct file and press `p` again. The reader starts at the end of that file.

In live Watch, select an older error on an attached file. If another source
appears, the list shows the latest evidence. Keep focus on the file and the
earlier selection returns when the file fills the pane again. If the reader
restarted or the error expired, press Home to select the latest evidence.

<a id="several-sources-at-80--24"></a>

## Several sources in an 80 × 24 pane

Widen the same session. Each source keeps its place and gets a strip beside
its name. The second line shows what was measured and how many seconds were
covered. A shared directory appears in the header when the file paths supply
one. Four sources fit at 80 × 24. Taller panes show more sources. Only the
list scrolls when it fills up.

Select a source with ↑/↓. The bottom dock shows a finding, its scope and up
to three recent observations. Read the rows according to their source.

| Source | What the dock tells you |
| --- | --- |
| File with errors | Receipt time, message, severity and record number. Complete HTTP previews can supply a request, status and request ID. |
| Quiet file | End times and counts for the latest nonempty intervals when there are no retained errors. These are receipt counts. Successful log lines are not retained. |
| Codex | Tool results across the collector. A completed host call can still report a nonzero process exit. Calls and results can fall in different minutes. |
| MCP server | Which run failed, whether a ready event belongs to another run, and when a matching execution recovered. |

Press Enter to pin what you see. A caret marks the selected interval on the
strip. Use ←/→ to step through observations, then scroll down for full retained
labels, details and source diagnostics. Esc returns to the frozen list. Space
resumes live updates. Resizing preserves the selected source and pinned evidence.

A single attached file expands into the [one-file chart](#one-file-or-pipe-at-80--24).
Its diagnostics come from the bounded collector snapshot. If a selected preview
expires or its reader restarts, Home explicitly selects the latest available
preview.

### Reading different sources together

Every strip covers the same minute, in two-second intervals. Last measures
time since receipt. Files show the latest completed rate and the number of
records in the covered seconds. A blank means unobserved time, a dot means
observed inactivity and `!` marks an error or failure. A leading `~` warns of
partial coverage, including a file reader whose last bucket has yet to arrive.
Inspect shows the publication time and retained evidence.

For classified errors, a complete JSON preview with `method`, `path` and
numeric `status` can supply the compact HTTP line. The dock groups timeouts
only when every counted error has retained evidence with an explicit `error`
of `timeout` or `upstream timeout`. HTTP 504 alone leaves the ordinary error count.

To combine files with a synthetic collector, use a separate terminal session.

```sh
tell-tail ai --demo --output tui --add-source api.log --add-source worker.log
tell-tail mcp --demo --output tui
```

The demo label applies to the collector. Files passed by path are real.
Omit `--demo` to use the existing [desktop inputs](DESKTOP-ACTIVITY.md).
Tool rows require tool observations. Calls count distinct first receipts,
while bars and result counts use outcome receipt time. A late result can
appear after its call has left the minute. Inspect distinguishes a completed
host call from a process that exited with code 1. MCP rows show observed
events. An `o` marks readiness in another run. Only a later ready event in
the same known execution can establish recovery (`+`). Adjacency on the
strips gives timing, never a causal link.

### Attach to a running collector

Run `tell-tail --attach 8765` with the **dashboard port** printed by a
compatible local `ai` or `mcp` web collector. This is a read-only view of
that entire collector, including its existing managed files. For a local
example, start `tell-tail ai --demo --output web --web-port 8765` in another
terminal first. No browser, token or exporter port is needed to attach.
Use the existing dashboard to manage its files. Pressing `q` detaches and
leaves collection running. A disconnect keeps the last frame visible.
If the collector identity changes, start a fresh attachment.

The viewer pages through up to 64 rows and shows `+N` for additional omitted
rows. Each row carries up to 20 observations. The [local snapshot](WEB-SERVER.md#terminal-monitor-snapshot)
can shorten that list to stay within its byte limit. The counts remain independent
of preview retention.

## Three different time scopes

| Scope | What belongs to it | Duration |
| --- | --- | --- |
| Session | Cumulative records, bytes, severity counts, and last-observed activity | Since this process started |
| Rolling window | Rates, warning/error ratios, recognition coverage, and window counts | `--window`, default 60 seconds, range 1–3600 |
| Completed-second history | Throughput, warnings, and errors plus fatal per second | Up to the most recent 60 completed seconds |

All three use monotonic **processing time**, not timestamps embedded in logs.
A scan of yesterday's file measures today's scan speed. A producer that buffers
output can make old events arrive in a burst; Tell-Tail cannot measure them
before they arrive.

Rolling windows use 100 ms buckets. After warmup, they retain the configured
duration plus less than 100 ms at the oldest edge. Rates divide by the displayed
observed duration, including during startup. A `5.1s observed / 5s configured`
label can result from display rounding; it does not mean a five-second window
has silently become a different setting.

## Parsing coverage: what the percentage means

The UI calls this **severity recognized**. It is a measured coverage fraction,
not a model probability or an assessment that the application's logs are correct.

```text
recognized records = all records - unknown records
recognition coverage = recognized records / all records
warning ratio = warn records / all records
error ratio = (error records + fatal records) / all records
```

These calculations use the rolling window. Unknown records remain in every
denominator. An empty window has no coverage or severity ratio; it is not 0%.
The web view says coverage is unavailable, and the terminal shows an em dash.
Percentages are rounded for display; exact counts can reveal unknown records
even when the displayed coverage rounds to 100%.

For example, suppose the window contains:

| Category | Records |
| --- | ---: |
| Info | 70 |
| Warn | 10 |
| Error | 5 |
| Fatal | 1 |
| Unknown | 14 |
| Total | 100 |

Coverage is 86%, warning ratio is 10%, and error-plus-fatal ratio is 6%.
If three unknown records are malformed and two are oversized, the remaining
nine lack a recognized severity. Those categories explain the same 14 unknown
records; they are not additional records. Conversely, 100% coverage could
describe a stream consisting entirely of errors.

In the browser, expand **Understand parsing coverage** for the rolling breakdown
and supported-format guidance. **Ingestion diagnostics** shows session totals,
so its parse-failure count can remain nonzero after rolling failures expire.
For one file or pipe, the terminal shows session coverage in the clean dock.
Press Enter and scroll down in Inspect for rolling and session coverage,
recognized rule counts and format guidance.

### Why a record is unknown

| Category | Examples | Interpretation |
| --- | --- | --- |
| Malformed | Invalid structured input, invalid UTF-8 in JSON/logfmt, duplicate selected severity fields, invalid Unicode escapes | Also increments `parse_failures` |
| Oversized | A physical line exceeds `--max-record-bytes` | Drained and counted once as unknown; increments `oversized_records` |
| No recognized severity | Blank lines, missing or unsupported level values, numeric JSON levels without a matching profile, unrecognized text prefixes | May be valid application output; does not itself increment `parse_failures` |

The default record limit is 1 MiB and the maximum is 16 MiB. Increasing it raises
buffer capacity. Parsing coverage adds no retained raw-log archive. For supported parsers and
explicit profiles, see the [format reference](LOG-FORMATS.md).

### Supported input examples

With `--format auto` and no field/profile override:

| Record | Result |
| --- | --- |
| `INFO request completed` | Info |
| `[WARN] upstream slow` | Warn |
| `ERROR: upstream timeout` | Error |
| `2026-11-05T12:00:00Z ERROR upstream timeout` | Error |
| `{"level":"warning","message":"retrying"}` | Warn |
| `{"level":"panic","message":"failed"}` | Fatal |
| `{"level":50,"message":"timeout"}` | Unknown, not a parse failure |
| `{"severity":"error"}` | Error; a common field is recognized automatically |
| `{"context":{"level":"error"}}` | Unknown; select `--level-path /context/level` |
| `request completed with ERROR in its message` | Unknown; words inside the message do not set severity |
| `{bad}` | Unknown plus a parse failure |

Severity names are case-insensitive. `warning` maps to warn; `critical` and
`panic` map to fatal. Auto mode treats a record starting with `{` after whitespace
as JSON; malformed JSON does not fall back to text. `--format json` explicitly
requires JSON. Numeric mappings require a named profile; nested selectors use
`--level-path`. Explicit `--level-field` names a literal top-level key.

Current main also recognizes bounded ANSI SGR colors, logfmt fields, and syslog
priority headers. Explicit profiles and nested paths handle other conventions;
see [format recognition](LOG-FORMATS.md). Multiline reconstruction remains
unsupported. A multiline stack trace consists of
multiple physical records; continuation lines often have unknown severity.
Apple captures have their own [explicit format rules](APPLE-UNIFIED.md).

## Severity history: what changed while you looked away?

The throughput chart counts all records in each completed second. The severity
charts count warnings and combined errors/fatals over those same intervals.
They show counts per second, not percentages or the rolling average rate.
Unknowns contribute to throughput but not to either severity series.

At 12.4 seconds elapsed, history covers completed intervals from `[0,1)` through
`[11,12)`. The current `[12,13)` interval appears after it completes. History is
empty during the first second and grows to 60 points. Idle seconds are zero;
after a long idle, old spikes disappear from history while session counts remain.
Changing `--window` does not change the history length or bucket size.

The warning and error plots share a count scale with each other. Throughput has
its own scale. A steady throughput line with rising error counts can reveal a
severity change that volume alone hides. A rising error percentage without more
errors may instead reflect fewer informational records, so inspect the counts.

In the browser, warnings use an amber dashed line and errors/fatals a coral solid
line. **View exact severity values** lists their counts and elapsed intervals.
Terminal Watch combines volume and error marks on one strip or chart.
Inspect lists the warning, error and fatal counts for the window and session.

### Browser comparison: two adjacent 30-second intervals

After 60 completed seconds, the browser compares the last 30 completed seconds
with the preceding 30. At 75.6 seconds elapsed, those intervals are `[45,75)` and
`[15,45)`. Each interval's ratio divides its combined error/fatal count by its
own total records. It does not average individual second percentages.

For example, `60 / 300 (20%); preceding 30: 0 / 300 (0%)` reports both the change
and its sample sizes. `0 / 0 (no records)` is an empty interval, not evidence of
recovery. Before a full minute exists, the comparison reports that it needs 60
completed seconds. The comparison is currently browser-only and independent of
the configured rolling window. Restarting the process resets its warmup.

## Activity freshness: has anything arrived recently?

**Last record** is the age of the most recently completed, counted physical
record, including unknown and oversized records. **Last error or fatal** is the
age of the most recent record classified as either error or fatal. They use
processing time and persist even when the event leaves the rolling window.

| Situation | Effect on activity |
| --- | --- |
| Bytes arrive without a complete newline-terminated record | Ages do not reset; pending bytes may grow |
| A complete INFO record arrives | Last record resets; last error does not |
| A complete ERROR or FATAL record arrives | Both ages reset |
| A final nonempty unterminated record reaches finite EOF | Counted at EOF; ages update according to its severity |
| An incomplete record is discarded at rotation or truncation | Does not count as a completed record |
| Apple stream metadata is skipped | Does not reset record ages |
| Rolling counts expire | Ages continue increasing in live snapshots |
| The process restarts | Both start with no observations |

“None observed” means no matching record in this session. “Unavailable” in the
browser means the frame did not supply activity data, as with an older server.
It is distinct from zero seconds ago. Ages are captured with each snapshot:
freezing, a final frame, or retaining a stale frame also holds the displayed ages.
The browser does not advance them with its own wall clock. Check its connection
banner before treating a displayed age as current.

Quiet logs do not prove that a process has stopped or recovered. A quiet worker,
a buffering producer, a stalled process, and a broken upstream pipe can look
similar at the record level. Inspect the input state and underlying process.

## Reviewing and controlling the display

| Action | Terminal | Browser |
| --- | --- | --- |
| Freeze/resume displayed metrics | Space | Freeze or Go live, or press Space |
| Review recent errors | For one input, ↑/↓, PgUp/PgDn and Home/End move the live selection. Enter pins the view. | Select a preview or a strip mark to Inspect. Esc returns frozen. |
| Show only fatal previews | `f` | Live charts and exact totals → Fatal only |
| Show/hide terminal help | `?`, Escape closes help | Inspect → Measurements and parsing explains file coverage |
| Stop monitoring | `q` or Ctrl+C | Ctrl+C in the launching terminal; closing a tab leaves monitoring running |

Freeze does not pause ingestion, counts, or configured alert evaluation. Resuming
shows the latest snapshot; it does not replay each intervening display update.
Recent error previews are capped at 20 entries of 512 bytes each, newest first.
They are neither all historical errors nor a ranking of recurring errors. The
fatal-only filter applies only to that retained sample. Shortened previews are
marked; long terminal lines may also be clipped to fit the display width.

The dock fits at 48 × 14. Below that minimum the summary may clip.
Resize back to continue an open inspection.

The browser keeps connection and failure banners live even while its metrics are
frozen. If EOF occurs while frozen, resume to see final metrics. The terminal
exits its live view on final input and prints a final text report. See the
[browser guide](WEB-DASHBOARD.md) for reconnect, capacity, and hidden-tab behavior.

## Outputs and limits

Coverage is derived from existing counts. The new severity history and activity
fields are dashboard additions: they do not change CLI JSON schema 2, text
reports, Prometheus metrics, or webhook payloads. Machine consumers can derive
coverage from the rolling counts already present in JSON. The
[web frame contract](WEB-FRAMES.md) describes the additional web fields.

History is bounded, not an export of raw logs. No persistent history, selective
log forwarding, inference service, or automatic incident capture is enabled by
these features. Existing configured webhooks send aggregate breach/recovery
notifications; the new comparison and freshness displays do not create new
alert rules. See [operations and troubleshooting](OPERATIONS.md) for input,
rotation, buffering, and output-failure details.
