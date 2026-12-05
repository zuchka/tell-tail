# Tell-Tail · AI Activity

Available in Tell-Tail 0.5.0 and later.
The AI Activity workspace combines supported local desktop observations, MCP
server diagnostics, and opted-in Codex tool results. It does not read conversation
databases or claim to observe every ChatGPT cloud operation.

![Synthetic desktop activity with the evidence inspector](design/desktop-activity-implemented.png)

See the [implementation validation](VALIDATION-DESKTOP-ACTIVITY.md) for measured
limits, native migration evidence and live capture results.

## One Tell-Tail, two workspaces

Use the **Logs / AI Activity** switch beside the Tell-Tail name. ChatGPT and
Codex identify this integration, not a separate product. `/activity` opens the
activity workspace; `/logs` opens the original metrics dashboard with aggregate
counts from the desktop logs already followed. No second follower is started.
The metrics are based on complete record contents and source-reported severity;
AI Activity applies its own event semantics. Ordinary warning-level connection
closures can therefore contribute to Logs warnings without becoming Problems.

Desktop Logs includes imported history at receipt time. Its byte counts exclude
line endings, oversized records, partial records and unread bootstrap history;
raw previews and unavailable ingestion diagnostics are hidden. The Activity
Sources view retains follower/discovery diagnostics. General file/stdin launches
keep their original physical-byte counters, parsers and recent-error previews.
See [workspaces](WORKSPACES.md) for the full entry-point contract.

## Start with Activity

```sh
cargo run --locked -- desktop --open
# Synthetic desktop events, connections, MCP failures and tool results:
cargo run --locked -- desktop --demo --open
# Finite metadata-only NDJSON inspection:
cargo run --locked -- desktop --once --output json
```

`--open` opens the default browser once at startup. `--output web` prints the
local URL without opening a browser. The login service does not open browser
windows at login or after crashes. The plugin opens the URL from `tracing status`
when you request the dashboard. The root page is **Activity**; **Tools & MCP** is
one destination within it. `/mcp` keeps the existing detailed MCP dashboard.
The independent `tell-tail mcp` command and APIs remain compatible.

On macOS, discovery uses the existing Codex Desktop log roots. Default discovery
also includes supported Claude MCP logs; it does not implement a general Claude
activity adapter. To select a specific source or directory:

```sh
cargo run --locked -- desktop --source codex-desktop --log-dir /absolute/log/directory --open
```

Other platforms can use explicit directories containing supported log formats.
Files literally named `desktop` remain accessible as `./desktop` or after `--`.
Headless text and JSON work without the `web` feature; the dashboard and receiver
require it. Demo and trace replay read no client logs and cannot enable an intake.

## Find and inspect activity

- **Activity** starts with compact rows and a four-lane time navigator. Recorded
  source time positions observations on the chart; the feed uses stable ingestion
  order. Missing source time remains unknown. Late arrivals are labeled.
- **Tools & MCP** focuses the same workspace on plugin results and server
  diagnostics. Provider suggestions come from observed tool namespaces, not an
  installed-plugin inventory. Searches cover all retained items, including pages
  beyond the first 100 rows.
- **Problems** groups reported failures by available verified execution scope.
  Unknown scopes stay separate. Recovery requires affirmative, matching MCP
  evidence; a normal closure, silence, or successful transport is not a failure
  or proof of application health.
- **Sources** explains followed files, exporter state, unsupported records,
  skipped history, collector limits, rejected input and retained evidence.

Select a row to inspect its outcome, timing, provenance, and safe diagnostic
metadata. **Linked evidence** uses a shared local execution scope. **Nearby in
time** compares recorded timestamps. When a result lacks a source timestamp, the
feed labels its collector receipt time.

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
is paused. History is in memory and resets when the collector restarts.

The inspector sits beside the feed on wide screens and becomes a modal on narrow
screens. Escape closes it and restores focus. Light, dark, system appearance,
compact rows, reduced motion, and an **Exact times** table are supported. Only
appearance preferences are saved in the browser; searches and evidence are not.

## Investigate reliability (unreleased)

Open **AI Activity → Tools & MCP → Reliability** in the desktop dashboard. Choose
**Qualified tool** or **Tool transport server** for call outcomes. **Passive MCP
server** shows observations from the server logs. The default window is the last
hour of source time. Use **All retained** to include older and undated records,
or **First receipt** to place undated records on the collector's clock. Select
**Missing source time** to inspect the records that lack a source timestamp.
Source, origin and time filters travel with each drill.

| Select | Evidence you can inspect |
| --- | --- |
| Calls or any failure count | Each correlated call appears once. **All metrics** includes uncorrelated observations, running, denied, cancelled, incomplete and conflicting calls. |
| Execution failed / known or tool errors / known | Each side opens its own records. The percentage opens its numerator. Separate unavailable-verdict counts show which calls lacked evidence. The live Codex exporter supplies host results. The normalized replay adapter can also supply explicit tool-error flags. |
| Reported failure | The union of calls with a failed execution verdict, a reported tool error or a captured nonzero process exit. The row shows the available reasons together. Process exits require opted-in local inspection. |
| Timed / eligible, p50 or p95 | Every eligible terminal call and every usable timing sample has an Activity ID. Percentiles use nearest rank over durations ordered by milliseconds, then ID. Open the witness or jump to its position in the sample. |
| MCP failure or ready count | Each normalized event opens one record. A recognized mirrored event opens both file, generation and offset references. |
| Recovered group | Open the group's failure members and the affirmative ready event from the same client, server and execution. A later failure needs a new ready event. Unknown scope or ordering gives indeterminate recovery. |

Tool and server rows keep the reported provider and transport distinct. A passive
startup failure can exist without any observed call. Coverage describes the
retained collection, including evictions, source limitations and projection gaps.

The first response pins a collector epoch, watermark and absolute bounds.
Following links, reloading or using browser Back preserves them. When new
evidence arrives, **Refresh to current evidence** opens a fresh summary. If the
collector restarts or drops the required history, the page closes the expired
drill and offers a refresh.

To try the worked example locally, run the following command and select
**All retained**. The fixture contains four identified calls, an uncorrelated
observation and a duplicate delivery. Its two reported failures open different
records. The p50 and p95 witnesses have durations of 90 ms and 240 ms.

```sh
cargo run --locked -- desktop --trace-replay tests/fixtures/tool-trace/reliability.ndjson --open
```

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

New `tracing enable` installations run the `desktop` collector. Existing owned
MCP installations migrate with the **new executable's** `tracing upgrade`:

```sh
cargo run --release --locked -- tracing upgrade
cargo run --release --locked -- tracing status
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

`GET /api/activity/reliability` accepts `by=tool|transport|mcp`,
`clock=source|receipt`, an optional `client` and `historical=true|false`.
Choose `range=all` or UTC epoch milliseconds `since` (inclusive) and `until`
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
cursor on a different predicate receives HTTP 400. A restart or expired pin
receives HTTP 410, including on individual record links.

Run the Rust feature matrix and browser tests described in
[dashboard validation](TESTING-DASHBOARDS.md). The finite
`scripts/activity_benchmark.py` exercises mixed input, bootstrap and burst load.
The two existing 24-hour soaks remain optional and non-blocking.
