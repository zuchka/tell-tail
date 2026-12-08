# Tell-Tail · AI Activity

For a terminal project, run [`tell-tail .`](WORKSPACES.md#watch-a-project).
On macOS you can select desktop MCP logs and Codex tool results alongside
application logs. The source list belongs to this directory. Agent events
can come from other local chats.

For a foreground browser session, run `tell-tail ai --open` with Tell-Tail 0.6.0 or later. The 0.5.0
release called this command `tell-tail desktop`.
The agent collector combines supported local desktop observations, MCP
server diagnostics, and opted-in Codex tool results. It does not read conversation
databases or claim to observe every ChatGPT cloud operation.

See the [implementation validation](VALIDATION-DESKTOP-ACTIVITY.md) for measured
limits, native migration evidence and live capture results.

## Watch agent activity alongside logs

Use **s** in live project Watch to reopen settings. Choose **Monitor tool
calls and timing** to start managed capture, then check **Show Codex tools
here**. With that source selected, the project connects to the existing
collector for Codex results. It follows selected Claude Desktop logs
separately. Starting a second foreground collector is unnecessary.

In the 0.7.0 browser, **Watch** opens with available tool results and server
observations. A passive collector can show desktop log counts while it waits for
those inputs. [Inspect a tool or server](WEB-DASHBOARD.md#inspect-a-tool-or-server)
to compare outcomes and nearby events. Choose **Sources → Coverage and trace
setup** to check collection. **Sources → Add log file** adds a
file to the same view. The 0.6.0 dashboard uses the Logs / AI Activity
switch.

**Sources → Desktop log counts** opens `/logs` for the aggregate from the existing
followers. The counts use complete record contents and source-reported severity.
The activity timeline applies its own event semantics. An ordinary warning-level
connection closure can count as a warning without becoming a Problem.

The desktop aggregate includes imported history at receipt time. Its byte counts exclude
line endings, oversized records, partial records and unread bootstrap history;
raw previews and unavailable ingestion diagnostics are hidden. The Activity
Sources view retains follower/discovery diagnostics. General file/stdin launches
keep their original physical-byte counters, parsers and recent-error previews.
See [entry points](WORKSPACES.md) for the full entry-point contract.

## Start with Activity

```sh
tell-tail ai --open
# Synthetic desktop events, connections, MCP failures and tool results:
tell-tail ai --demo --open
# Finite metadata-only NDJSON inspection:
tell-tail ai --once --output json
```

`--open` opens the default browser once at startup. `--output web` prints the
local URL without opening a browser. The login service does not open browser
windows at login or after crashes. The plugin opens the URL from `tracing status`
when you request the dashboard. The timeline remains at `/activity`. `/mcp` keeps the existing detailed MCP dashboard.
The independent `tell-tail mcp` command and APIs remain compatible.

On macOS, Tell-Tail checks both clients’ log directories. Codex Desktop supplies
supported desktop events and MCP diagnostics. Claude Desktop supplies MCP
diagnostics. Use `--source` to watch just one client, and `--log-dir` to select
a directory containing that client's log format.

```sh
tell-tail ai --source claude-desktop --open
tell-tail ai --source codex-desktop --log-dir /absolute/log/directory --open
```

Other platforms can use explicit directories containing supported log formats.
To follow a file named `ai`, use `tell-tail ./ai` or `tell-tail -- ai`.
Headless text and JSON work without the `web` feature; the dashboard and receiver
require it. Demo and trace replay read no client logs and cannot enable an intake.

## Find and inspect activity

From Watch, choose [**Find activity**](WEB-DASHBOARD.md#find-activity) or
press `/`. Search tools, MCP, connections and desktop events together or
choose a category. **This minute** uses the receipt clock. **All retained**
widens the same frozen search to collector memory, including observations
read at startup. Saved history and unmatched imports stay separate.

In 0.7.0, run `tell-tail ai --demo --open` and search for
`demo-deploy`. Select the failed status check to see the host result
alongside the other matches.

![Find activity with the failed demo-deploy status check selected](guides/screens/failed-call.png)

For source-time navigation, grouped problems or advanced filters, choose
**Full timeline (live, new tab)**. It opens `/activity` with its own live
selection. Your original search stays frozen.

- **Activity** starts with compact rows and a four-lane time navigator. Recorded
  source time positions observations on the chart; the feed uses stable ingestion
  order. Missing source time remains unknown. Late arrivals are labeled.
- **Tools & MCP** focuses the same workspace on plugin results and server
  diagnostics. Provider suggestions come from observed tool namespaces, not an
  installed-plugin inventory. Searches cover all retained items, including pages
  beyond the first 100 rows.
- **Problems** groups reported failures by verified execution scope. Unknown
  scopes stay separate. For an MCP startup failure or unexpected close, look
  for **Ready** from the same client, adapter, server and run after the last
  failure in the group. A tied timestamp leaves recovery unconfirmed. A
  normal close says nothing about application health.
- **Sources** explains followed files, exporter state, unsupported records,
  skipped history, collector limits, rejected input and retained evidence.

Select a row to inspect its outcome, timing, provenance, and safe diagnostic
metadata. **Linked evidence** looks for the same execution identifier.
**Nearby in time** looks within five seconds of the source timestamp. Both
keep the timeline’s filters and time bounds. To include hidden diagnostics,
enable **Show diagnostics** on the timeline. When a result lacks a source
timestamp, the feed labels its collector receipt time.

With local call inspection enabled, search for a chat title or operation. Select
**Show calls in this chat** to filter by the matching execution identifier, even
if two chats have the same title. Expand **Show shell command** or **Show tool
script** for the submitted input. A reported shell exit code appears separately
from the tool transport outcome. The collector reads names from the local Codex
name index. It keeps unmatched calls accessible by their execution label.
See the [inspection settings and data limits](PLUGIN-TRACING.md#local-call-inspection).

Pause, inspection, keyboard focus on evidence, and scrolling into history hold a
fixed view. Counts, filters, time bins, source status and details share its
watermark while collection continues. **Return to live** explicitly updates it.
Expired history and collector restarts are explained rather than silently
substituting newer evidence. Connection status remains live while the display
is paused. The live timeline resets when the collector restarts. Enabled
[saved reliability history](#saved-reliability-history) retains committed metadata across restarts.

The inspector sits beside the feed on wide screens and becomes a modal on narrow
screens. Escape closes it and restores focus. Light, dark, system appearance,
compact rows, reduced motion, and an **Exact times** table are supported. Only
appearance preferences are saved in the browser; searches and evidence are not.

<a id="investigate-reliability-unreleased"></a>

## Investigate reliability

In Watch, open a tool result or server observation. Choose
[**Reliability and export** in Inspect](WEB-DASHBOARD.md#follow-a-count-and-save-the-evidence)
to follow counts in the frozen minute. Use **Full investigation at this
snapshot** to open the same group in a separate tab.

For collector-wide comparisons, choose **Find activity → Full timeline →
Tools & MCP → Reliability**. In this full reader, choose
**Qualified tool** or **Tool transport server** for call outcomes. **Passive MCP
server** shows observations from the server logs. The default window is the last
hour of source time. Use **All retained** to include older and undated records,
or **First receipt** to place undated records on the collector's clock. Select
**Missing source time** to inspect the records that lack a source timestamp.
Source, origin, workspace and time filters travel with each drill.

| Select | Evidence you can inspect |
| --- | --- |
| Calls or any failure count | Each correlated call appears once. **All metrics** includes uncorrelated observations, running, denied, cancelled, incomplete and conflicting calls. |
| Execution failed / known or tool errors / known | Each side opens its own records. The percentage opens its numerator. Separate unavailable-verdict counts show which calls lacked evidence. The live Codex exporter supplies host results. The normalized replay adapter can also supply explicit tool-error flags. |
| Reported failure | The union of calls with a failed execution verdict, a reported tool error or a captured nonzero process exit. The row shows the available reasons together. For live exporter results, process exits require opted-in local inspection. A selected CLI rollout can supply an exit code from its structured result. |
| Timed / eligible, p50 or p95 | Every eligible terminal call and every usable timing sample has an Activity ID. Percentiles use nearest rank over durations ordered by milliseconds, then ID. Open the witness or jump to its position in the sample. |
| MCP failure or ready count | Each normalized event opens one record. A recognized mirrored event opens both file, generation and offset references. |
| Recovered group | Open the group's failure members and the affirmative ready event from the same client, server and execution. A later failure needs a new ready event. Unknown scope or ordering gives indeterminate recovery. |

Tool and server rows keep the reported provider and transport distinct. A passive
startup failure can exist without any observed call. Coverage describes the
retained collection, including evictions, source limitations and projection gaps.

In **This collector**, the first response pins a collector epoch, watermark and absolute bounds.
Following links, reloading or using browser Back preserves them. When new
evidence arrives, **Refresh to current evidence** opens a fresh summary. If the
collector restarts or drops the required history, the page closes the expired
drill and offers a refresh.

To try the worked example locally, run the following command and select
**All retained**. The fixture contains four identified calls, an uncorrelated
observation and a duplicate delivery. Its two reported failures open different
records. The p50 and p95 witnesses have durations of 90 ms and 240 ms.

```sh
cargo run --locked -- ai --trace-replay tests/fixtures/tool-trace/reliability.ndjson --open
```

### Save and reopen a frozen incident

In Inspect, choose **This execution** or **This server run** and open
**Highlights and records**. In the full reader, choose **Tool execution**
or **MCP server execution**, then **Investigate**.
You can also investigate a qualified tool, transport server or passive MCP server.
A tool execution can span multiple servers. The MCP execution view keeps each
client and server distinct. Each record with unknown execution scope gets its own row.

The first dated failure opens the terminal tool result or failing MCP event.
Source time orders failures by the terminal or event timestamp. On the receipt
clock, the tool witness uses the first observed terminal receipt. The range filter
still uses the call's source time or first receipt. A failure whose ordering
time is unavailable has its own witness. The slowest call opens the last member
of the ranked timing sample, including the ID tie-break. A qualifying recovery
opens both the failed group and the matching ready event.

Recovery requires a Ready strictly later than the last failure in the
group. Equal timestamps leave the order indeterminate unless a later
matching Ready arrives. Older incidents keep their recorded counts and
show a warning if they treated a tie as recovery. New incidents with
such ties use metric version 2 and require an updated reader. Other
exports keep metric version 1.

A dated per-call gap opens the affected call and shows when the collector
observed the gap. Earlier records that carry only a gap flag show an unknown
time. Collector-wide gaps appear in coverage. Their timestamps cannot establish
when an individual execution lost evidence.

1. In the frozen investigation, select **Preview incident export**. Review the
   source, adapter, selected interval, span of dated evidence, fields, omissions,
   record count and file size. Select the record count to inspect the full export membership.
2. Select **Save selected incident** to download the complete group. The file
   includes the separate missing-source-time drill, even for a bounded source
   interval. Exports work from live memory, saved history and unmatched imports.
   The limits are 2,048 records and 1 MiB. For an oversized group, choose a
   smaller interval in the preview or investigate a smaller group. An expired
   snapshot requires a fresh selection.
3. Open the downloaded file with a web-enabled Tell-Tail binary.

```sh
tell-tail incident open tell-tail-incident.json
tell-tail incident open --no-open tell-tail-incident.json
```

The command validates the file before serving an embedded, read-only viewer on
a temporary loopback port. The second form prints the URL for manual opening.
Press Ctrl-C to close it. The viewer works after the collector stops and the
source logs and saved-history database are removed.

Schema v1 records the metric version, selection, collector coverage, normalized
facts, ordered metric members, failure-group membership, percentile ranks and
witnesses. Record, revision, execution and source identifiers are local to the
file. Numeric exit codes and normalized tool, provider and server labels can be
present. Prompts, command text, arguments, output, chat titles, source paths
and native identifiers are omitted. On open, Tell-Tail recomputes every member
list and witness from those facts and rejects inconsistent references. Follow
the same counts, rate components, sample ranks and recovery links in the viewer.

Schema v2 also carries the workspace selection and native CLI evidence when
present. A bundle assigns its own project, source and turn identifiers. The
workspace display alias, recorded branch or revision, native field values and
byte offsets can be visible to the recipient.

### Saved reliability history

Use saved history to reopen a reliability count, rate, percentile sample or MCP
recovery witness after restarting the desktop collector. Capture is off by default.
On macOS, select **Remember activity for 7 days** in `tell-tail .`, review
the limits and confirm. A running desktop collector picks up the setting.
For new Codex results, enable **Monitor tool calls and timing** as well.
Choose [Last 60s → Saved history](WEB-DASHBOARD.md#change-the-time-window)
in the browser monitor to read the archive.

For custom limits or scripted setup, preview the fields and choose a retention
period and size. The picker preserves these limits when you toggle history.

```sh
tell-tail history preview
tell-tail history enable --days 7 --mib 100
tell-tail history status
```

The default limits are **7 days and 100 MiB**. Age is measured from when a
revision was committed. Metric time filters still use the record's source or
first receipt clock. SQLite reserves roughly half the byte budget for its
rollback journal. The writer prunes old revisions in batches as it approaches
the limit. One desktop collector writes each store. Intake uses a 256-entry
queue and commits up to 16 changes at once. The dashboard shows committed
evidence and the latest recorded gap interval. A gap can represent dropped
changes or an interrupted collector, so it cannot tell you how many tool calls
took place during that interval.

Every saved count uses the live dashboard's selection rules. Its member links
pin the store generation, committed revision and retention floor. Each record
opens its exact revision, including opaque file references for MCP mirrors.
Bookmarks work across collector restarts at the same dashboard address. A purge
or an advance in the retention floor expires older bookmarks with HTTP 410.
Refresh to query the remaining evidence. The archive allows two simultaneous
read requests with a five-second SQLite query budget.

**Local data.** The archive saves adapter version, tool/server/provider labels,
scope and correlation quality, observed outcomes, duration and basis, optional
numeric exit code, source and receipt times, evidence relationships and coverage.
Native conversation and call identifiers become store-local keyed digests.
Commands, prompts, output, chat titles, paths, credentials and raw OTLP batches
are excluded from saved records. The SQLite file uses owner-only permissions
and is readable by that OS user. On macOS the default directory is
`~/Library/Application Support/Tell-Tail/history`. On Linux it is
`$XDG_DATA_HOME/tell-tail/history`, with `~/.local/share` as the data-home
fallback. Set `TELL_TAIL_HISTORY_DIR` for both the collector and CLI to select
another private directory.

**Import from a selected file.** The normalized adapter accepts diagnostic
NDJSON fixtures up to 16 MiB. The OTLP adapter accepts one uncompressed Codex
OTLP logs protobuf request up to 1 MiB. Previewing only reads the source.
With `--apply`, facts and progress commit together. Rerun the same command to
resume. Use `--since` (inclusive) and `--until` (exclusive) in UTC epoch
milliseconds to filter on source time. A bounded time selection skips undated
records. Directory preview checks up to 256 entries and reports at most 16
eligible files. Apply takes one explicit file.

```sh
tell-tail history import --file tests/fixtures/tool-trace/reliability.ndjson --dry-run
tell-tail history import --file tests/fixtures/tool-trace/reliability.ndjson --apply
tell-tail history import --format otlp --file tool-results.pb --dry-run
tell-tail history import --format otlp --file tool-results.pb --apply
```

An imported OTLP result can share a saved live record only when its native
execution and call identifiers match. Fixture identifiers have their own scope.
Choose **Unmatched imports** in the time selector to inspect observations that lack a reliable
identity. They have separate counts. File imports write directly to the archive
and never trigger live alerts.

Clear **Remember activity** in the picker or run `tell-tail history disable`
to stop saving new records. This leaves the retained evidence
available for review. Opening or querying history enforces retention again
after downtime. `tell-tail history purge` erases the saved evidence and import
positions, rotates the store identity and disables capture.

### Workspace context and Codex CLI history

The project picker remembers what to watch. It never associates a desktop
call with a directory just because you opened Watch there, and it never
imports a Codex CLI rollout. Workspace attribution is opt-in for each exact root. Enable history, then
register the recorded working directory under an alias suitable for display
and export. The CLI returns a store-local project ID. Two roots with the same
basename or alias keep separate IDs, including two Git worktrees.

```sh
tell-tail history enable
tell-tail history workspace --path "$PWD" --alias backend
tell-tail history workspaces
```

After moving a checkout, link its new root using the ID returned for the old one.
Use `forget-workspace` to stop attributing new observations from the old root.
Previously saved records keep their frozen context.

```sh
tell-tail history workspace --path /new/checkout --alias backend --same-as "$PROJECT_ID"
tell-tail history forget-workspace --path /old/checkout
```

A store-keyed path fingerprint matches the recorded directory exactly. Missing
and unregistered paths appear as **Unknown workspace**. Tell-Tail uses the
checkout metadata recorded by the source. For CLI rollouts it can show a branch
or detached revision from the session header alongside its observation time
when the turn's working directory matches. A different turn directory requires
its own registration and has unknown checkout state. The importer never reads
the current Git checkout or saves a full source path or remote URL.

**Import one CLI run.** Select a rollout JSONL from your Codex sessions. Preview
works with history disabled. Apply requires enabled history. Each selected file
can be up to 16 MiB, with a 1 MiB limit per JSONL record.

```sh
tell-tail history import --format codex-rollout --file rollout.jsonl --dry-run
tell-tail history import --format codex-rollout --file rollout.jsonl --evidence selected
tell-tail history import --format codex-rollout --file rollout.jsonl --apply
```

The preview identifies CLI, Desktop or unknown origin from session metadata.
Only a recognized CLI rollout can be applied. The report gives the call
selection, malformed and unsupported records, interrupted turns, unfinished and
ambiguous calls, and whether the source contains usage records. A malformed
line prevents the file from being applied. Supported rows in a recognized file
with unsupported record shapes can still be imported. For a count, use
`--evidence` with `observations`, `selected`, `undated`, `malformed` (also
`invalid`), `unsupported`, `interrupted-turns`, `unfinished-calls`,
`ambiguous-calls` or `usage`. It returns zero-based byte offsets for up to 100
members. Pass its `next_cursor` to `--cursor` with the same file and filters.
Changes to the bytes or selection invalidate the cursor. For a call, the offset
locates its first observed record. For an interrupted turn, it locates the
abort or the start that remained open at end of input.

In **Saved history**, open **Source and workspace filters**. Choose
**Codex CLI rollout**, the workspace and **All retained** for an older run.
Choose **Apply filters**. Click a metric,
then a record. Requests, structured completions and output markers for the same
native call appear in one detail with recorded field values and individual
source byte offsets. Compare the opaque source reference to the apply receipt.
At most 24 source offsets are retained per call, with at least one for each
observed shape. The detail labels truncated provenance. Arguments, output
bodies and native IDs remain outside the archive.

A CLI call can match an exporter result on native conversation and call IDs
when the turn attribution is unambiguous. Either arrival order produces one
saved call. The detail preserves the exporter verdict and both sets of timing
evidence. CLI exit and duration can fill missing fields. The CLI source filter
includes those matched calls, so source-filtered totals can overlap. Use **All
sources** for a distinct total. If a second turn claims the same call ID,
Tell-Tail removes the match, keeps the native observations under **Unmatched
imports**, and expires bookmarks that depended on the invalidated mapping.
Missing identity also stays in that separate cohort.

**Sources → Host capabilities** and `tell-tail doctor --json` describe verified
adapter coverage. The versioned fixture comes from a real
`codex exec 0.171.0-alpha.13.2` run. This adapter provides retrospective
evidence. Token accounting and spend estimates are outside this version.

## Diagnose collection with doctor

Run `tell-tail doctor` when a dashboard is empty or stops updating. Each line
identifies the check, its evidence source, the observation time and an action.
For example, `tools.receiver` can be `ok` while `tools.result` is `waiting`.
In that case, run a tool in the configured Codex client and check again.
`tools.result` becomes `ok` when the collector accepts a recognizable result.

```sh
tell-tail doctor
tell-tail doctor --json --require tool-results
tell-tail doctor --require collector --require receiver --require tool-results
```

On macOS, doctor inspects the managed installation manifest, launch agent,
client exporter, and owned fragment. It checks whether launchd loaded the owned
definition and whether the client settings match the configured port and
credential. It probes a managed dashboard only for a loaded, matching launch
agent. For a manual collector, supply its actual dashboard and receiver ports.
The following example uses the usual managed port numbers.

```sh
tell-tail doctor --web-port 61193 --trace-port 63701 --require receiver
```

HTTP reads use IPv4 loopback with redirects and proxies disabled. The optional
TCP check requires agreement between the selected receiver port and the dashboard's
reported bound port. Doctor sends no tool calls or test batches. It does not edit
exporters, load services, create archives or run retention. A collector version
that lacks the relevant receipt fields yields `unsupported` for that check.

| Capability for `--require` | Evidence checked |
| --- | --- |
| `service`, `exporter` | Managed launchd service and owned Codex exporter configuration, respectively. Managed inspection requires macOS and the web feature. |
| `collector`, `receiver` | A Tell-Tail dashboard snapshot and a TCP connection to the matching configured receiver, respectively. |
| `tool-results` | Last authenticated result accepted by the tool adapter. Batch receipt is reported separately. Ignored records, rejected access, unsupported encoding and queue pressure have distinct findings. |
| `desktop`, `codex-mcp`, `claude-mcp` | Recognized records for that adapter. Each host also has discovery and file-readability checks. Without a live Activity source frame, doctor inspects the standard log roots and reports that receipt evidence is unavailable. |
| `history` | The latest committed tool or MCP revision in the selected private history store. A separate gap check gives the archive's recorded loss count and latest interval. The count includes missed updates and interruption markers. |

An inventory that produces a report exits **0**, including when it finds problems.
With `--require`, **0** means every requested check is `ok` or `quiet`.
**1** means at least one requirement is unverified. **2** indicates invalid
arguments or a report output error. Repeat `--require` to check multiple signals.

`quiet` preserves positive evidence from an idle source. Tool results become
quiet after 30 seconds. File and archive age checks use 24 hours. Recognized
bootstrap log evidence can also be quiet. `waiting` indicates missing evidence,
`degraded` indicates partial collection or rejected input, and `broken`
indicates an observed failure. Optional integrations can be `disabled` or
`unsupported` independently of the other checks.

The version 1 JSON report contains `checked_at_ms` and an ordered `checks`
array. Each check has a stable `code`, `status`, `source`, `observed_at_ms`,
`age_ms`, `finding`, and `action`. An absent observation time is JSON `null`.
Times use UTC epoch milliseconds. Readable-file and archive-gap checks can
include `count`, and the gap check can include `interval_start_ms`. The support
report omits paths, endpoints, credentials, tool arguments, titles and execution
identifiers. [Example report from the CLI tests](../tests/fixtures/doctor/report-v1.json)

## What the desktop adapter recognizes

`desktop-log-v1` accepts an explicit component/event allowlist from the local
metadata audit. Unknown fields and raw message bodies are discarded before storage.

| Observations | Meaning and limits |
| --- | --- |
| Transport opened, closed, reconnect scheduled | App-wide connection observations; ordinary closure stays informational even when the log level is warning |
| Subscription established | Routine diagnostic; topic values discarded |
| Plugin installed, marketplace added/synchronized | Lifecycle observations; plugin identifiers and URLs discarded; no inferred installed inventory |
| Browser backend startup/ready | Separate observations; no invented attempt pairing or duration |
| Runtime dependency check started/finished | Separate runtime observations, not proof of all dependencies being healthy |
| Response routed | Routine diagnostic; allowlisted method and bounded reported duration; not model latency, tool execution, or chat state |
| Existing MCP events | Existing server lifecycle, failure, recovery and mirror handling retained |
| Codex OTLP tool results | Existing result-only capture and unknown-outcome semantics retained |

Routine diagnostics are hidden initially and can be included with **Show
diagnostics**. The audited records came from this local ChatGPT/Codex Desktop
installation. This is an adapter for observed log shapes, not a stable logging
API or proof of support for every ChatGPT app version or surface. See the
[metadata audit](validation/desktop-event-audit-2026-11-19.json) and
[tool capture guide](PLUGIN-TRACING.md).

## Persistent capture and migration

The picker and `tracing enable` both install the `ai` collector. The
picker offers an update if a selected Codex source needs a newer monitor.
To migrate an owned installation manually, run the newly installed executable.

```sh
tell-tail tracing upgrade
tell-tail tracing status
```

The migration preserves the credential, ports and client configuration. It
checks both receiver and activity health. Rollback restores the previous
executable **and launch command**. Failed activation restores that generation
automatically. Edited service definitions/exporters are preserved and refused.
Disabled installations stay disabled. No Codex restart is needed when its loaded
endpoint and credential remain unchanged. See [lifecycle details](PLUGIN-TRACING.md).

Installing/updating a plugin alone does not silently replace the collector. This
source implementation adds no beta package, version bump or publication.

## Developer contract

One filesystem follower feeds the MCP parser and the desktop adapter. The
activity bridge projects sanitized MCP deltas and samples bounded accepted tool
revisions on collector ticks without holding both stores' locks together.
Intermediate tool revisions can coalesce; `projection_gaps` discloses coalesced
or missed revisions. There is no second unbounded event queue.

Activity has its own schema and epoch. `/api/activity/snapshot` returns a
watermark and source frame. Pass `epoch` and `as_of` to `/items`, `/bins`,
`/problems`, `/sources`, and `/item/{id}` under `/api/activity`. Item cursors bind
the watermark and filters; changing either invalidates the cursor. A restarted
collector or expired view returns HTTP 410. Unknown/duplicate/invalid query
parameters return 400. `/events` is SSE with coalesced watermark notifications,
not raw event payloads. Existing loopback Host/Origin and connection limits apply.

Supported filters: `view`, `category`, `q`, `plugin`, `server`, `source`, `client`,
`scope`, `outcome`, `historical`, `since`, `until`, `diagnostics`. Source timestamps
are milliseconds; `since` is inclusive and `until` exclusive. IDs, watermarks,
byte offsets and cumulative source counters use decimal strings. Time bins and
matched counts are bounded numeric values. Detail rows retain provenance and
qualified outcomes. NDJSON emits versioned `activity_item`, `activity_sources`
and explicit `activity_gap` envelopes.

Retention caps: 1,000 current items per category, 256 routine diagnostics, 8,000
revisions, 128 source frames, 4 KiB per normalized item, and a conservative 24 MiB
activity-store charge. Existing MCP/trace stores have separate bounds. Shared
bootstrap reads at most 2 MiB per file and 16 MiB total, across at most 64 followed
files. Evictions can expire frozen views even when the selected item remains
current. Pages contain at most 100 rows and 48 KiB of row data; failure group
responses disclose omitted groups. Source frames are capped at 32 KiB. These
are bounded local diagnostic views, not durable audit storage.

### Reliability HTTP reads

`GET /api/activity/reliability` accepts `by=tool|transport|mcp|execution|mcp_execution`,
`clock=source|receipt`, an optional `client` and `historical=true|false`.
Use `project=<store-local ID>` or `project=unknown` for a workspace. Follow `projects_next_href` to page through workspace options in the same snapshot. The filter
is part of the frozen summary, member, rank and export selection. A
`client=codex_cli` selection matches retained CLI evidence on a reconciled
record. Combining it with `historical=true` selects the imported side of that
record. Choose `range=all` or UTC epoch milliseconds `since` (inclusive) and `until`
(exclusive). Omitting both resolves the last hour once. Each response includes
its canonical `href`, the epoch and watermark as decimal strings, group
dimensions, and the full group count before pagination.

Follow a metric's `href` to `/api/activity/reliability/evidence`. Each count
is the size of the member set returned by paging that link. Rates reference the
two named metric cells. Failure-group rows link to their member observations
and, where available, the ready witness. Percentile details include the sample
size (`total`), one-based rank, duration basis, witness ID and pinned item
link. An empty selection has an empty row list. An empty timing sample also has
a null witness. Tool rows and pinned tool details also expose
`reliability_verdict`. Its execution basis distinguishes a reported host
verdict from a failed terminal phase. Raw observations remain visible alongside
the values that qualified for the counts.

Use the server-provided `next_href` for summary and member pages. Group handles
are local to the selected dimensions and frozen cohort. Record IDs are local to
the epoch. Cursors bind the complete query and offset. A malformed or reused
cursor on a different predicate receives HTTP 400. An expired pin receives
HTTP 410, including on individual record links. A collector restart expires
live pins. For saved pins use `dataset=saved` or `dataset=unmatched` and keep
the `epoch`, `as_of` and `floor` values in the returned links.
`GET /api/activity/history` reports archive availability, limits and watermarks.

The investigation drill returns a pinned `preview_href`. Follow it to
`GET /api/activity/reliability/preview`, then use its `download_href` for the
JSON attachment. Both endpoints require the group and full snapshot pin.
HTTP 410 means the pin expired. HTTP 413 means the complete selection exceeds
a bundle limit. Neither response produces a partial file.

Run the Rust feature matrix and browser tests described in
[dashboard validation](TESTING-DASHBOARDS.md). The finite
`scripts/activity_benchmark.py` exercises mixed input, bootstrap and burst load.
The two existing 24-hour soaks remain optional and non-blocking.

### Agent evidence in the development build

An agent identifies the client that ran a tool. The plugin field identifies
the tool namespace. A shared exporter may leave the surface unknown. Sessions,
invocations and explicit parent links are scoped to an agent and source
epoch. Native IDs stay private. A missing invocation cannot prove a distinct
call, and a missing parent cannot prove nesting. A denial has no execution
outcome. A completed host call can still report a tool or process failure.

Watch keeps the existing Codex row and groups other tool calls by agent
before counting results. The development format reserves distinct sources
for Claude Code, Pi, Cursor editor, Grok Build and OpenCode. See the
[validation record](VALIDATION-AGENTS.md) for adapter availability.
Historical Codex rollouts and normalized replay keep their own client
filters. The Codex panel excludes other agents even in its wider view.

A project reader compares canonical local directories, including verified
descendants up to the nearest checkout boundary. A replacement directory
or a rename needs fresh evidence. Several workspace roots without a working
directory are ambiguous. Shared Codex telemetry still covers all chats.
