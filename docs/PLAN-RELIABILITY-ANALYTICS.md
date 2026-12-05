# Tell-Tail reliability analytics and investigation roadmap

The five milestones below are implemented in this checkout. They grew out of
the [December 4 comparison of the released tools](AGENTO11Y-COMPARISON-2026-12-04.md).
The original design and acceptance criteria follow the status table.

| Milestone | What you can do | Operator guide |
| --- | --- | --- |
| 1. Reliability analytics | Follow a tool or server count to its exact records, a rate to both member sets, a percentile to its ranked call, or an MCP recovery to its ready event. | [Investigate reliability](DESKTOP-ACTIVITY.md#investigate-reliability-unreleased) |
| 2. Bounded history | Opt into a private metadata archive, reopen committed evidence across restarts and resume selected imports. Expired records invalidate their frozen links. | [Saved history](DESKTOP-ACTIVITY.md#saved-reliability-history) |
| 3. Collection doctor | Inspect configuration, receiver health, per-signal receipt and archive gaps. Require a capability in scripts using the JSON report and exit status. | [Doctor](DESKTOP-ACTIVITY.md#diagnose-collection-with-doctor) |
| 4. Offline investigations | Find the first evidenced failure, slowest timed call, collection gap and qualifying recovery. Export the selection and reopen its members and witnesses without the collector. | [Frozen incidents](DESKTOP-ACTIVITY.md#save-and-reopen-a-frozen-incident) |
| 5. Workspace and CLI evidence | Register project roots, import a selected Codex CLI rollout and inspect the source offsets behind a call. A verified overlap shares one saved record. Ambiguous observations have their own cohort. | [Workspace and CLI history](DESKTOP-ACTIVITY.md#workspace-context-and-codex-cli-history) |

The CLI adapter covers retrospective imports. Its preview reports the presence
of usage records. Live CLI capture, token totals and spend estimates remain
future work. [Verification commands and fixtures](TESTING-DASHBOARDS.md#reliability-evidence-at-capacity)

## 1. Ship per-tool and per-server reliability first

**The acceptance rule is identity equality.** For a count of N, paging its evidence at the displayed snapshot must return precisely N distinct member IDs. The union of those pages must equal the set used to compute the headline. A rate exposes both sets. A percentile exposes the ordered sample and the contributing observation. Zero opens an empty result with the original filters. Missing data has its own state.

### Read from one existing snapshot

Use the versioned Activity store for the first release. Its bridge already keys trace updates by call ID and passive MCP updates by event ID. Its retained view resolves each item to a single revision at a watermark. The MCP follower collapses supported Claude log mirrors before projection and preserves both file references. Trace intake already deduplicates repeated deliveries. Building aggregates off the latest SSE frames or adding process-lifetime counters would lose the connection to queryable evidence. [Activity bridge](../src/activity/runtime.rs) · [Activity store](../src/activity/store/mod.rs) · [MCP deduplication](../src/mcp/store.rs) · [Trace identity](../src/tool_trace/store.rs)

- Extend the internal Activity projection with correlation availability, sanitized origin reference, trace status, explicit MCP failure phase/reason, and optional captured process exit code. Preserve existing API fields and meanings. Today the public trace-call link depends on inspection having a locator. The basic reliability drill must work in metadata-only mode, with no chat lookup. [Projection](../src/activity/project.rs) · [Trace model](../src/tool_trace/model.rs)
- Freeze one collector epoch, Activity watermark, absolute time range, time basis, source selection and normalized group/filter set. Default to source time over the last hour, with an explicit undated-evidence link. Offer all retained evidence and receipt time. For source time, reuse Activity's existing fixed occurrence time; for receipt-time queries, preserve the first receipt for an identity across revisions. Use half-open ranges. Keep bootstrap/imported and live selectable and identified. “Last hour” resolves once when the view is created.
- Build one Rust selector over the retained view. It yields member IDs and compact typed facts for grouping, rates, drill lists and export. Compute over all eligible rows before paginating. Expose coverage from the pinned source frame. Label the scope **retained observations**. Coalescing, eviction, missing sources and unrecognized formats can make this less than the host's actual activity. The existing cumulative duplicate and rejection counters lack individual retained rows. Keep them in collector diagnostics and show a coverage notice here. [Filters and queries](../src/activity/store/query.rs) · [Source frames](../src/activity/store/sources.rs)

### Define what each number opens

A **call** is one retained, correlated call identity, with the latest revision at the chosen watermark. An **MCP observation** is one retained, normalized event. A **failure group** is a set of matching server failures. These units have separate tables. In particular, a server startup error before any tool ran contributes one failure observation and zero tool invocations.

| Displayed metric | Membership and denominator | Drill destination |
| --- | --- | --- |
| Distinct tool calls | One member per correlated call in the tool group, including a still-running or conflicted call. Show uncorrelated observations separately. | One Activity ID and revision per call. Detail shows the qualified tool, provider/transport, phase, source and available timestamps. |
| Execution failed / known | Numerator has an explicit failed execution or a trustworthy failed-phase assertion about execution. Known has an explicit transport/host verdict. A tool-error-only failed status cannot manufacture a transport failure. Denied, cancelled, incomplete, conflicted and missing verdicts stay outside known unless an unambiguous applicable execution result exists; conflicted evidence always stays outside. | Select the failed set, known set, or complement labeled **without a usable execution verdict**. Expose the source field or phase that qualified each member. Preserve the terminal phase fact in projection/correlation if the existing folded status loses it. |
| Reported tool errors / known tool outcomes | Numerator has explicit `tool_error=true`. Denominator has an explicit true or false tool-error flag on an unconflicted terminal result. Host success alone leaves the tool outcome unknown. | Each side opens the qualifying calls. The same call can show host success and tool error. Keep the two rates separate. |
| Calls with a reported failure | Union of identified, unconflicted calls with an execution failure, explicit tool error or captured nonzero process exit. Each call appears once. No business-success percentage is inferred. | List distinct calls and show all matching reasons on each. For process failures use only exit evidence already available at this snapshot and permitted by the inspection setting. |
| Other states and missing identity | Running, denied, cancelled, incomplete and conflicting states each filter to their own call IDs. Uncorrelated observations have their own Activity IDs and never enter distinct-call totals. | Show the recorded status or the missing identity field. A source with zero observed results differs from an observed call with unknown status. |
| Timed / eligible and p50/p95 | Eligible = identified, unconflicted, executed terminal calls (completed/failed). Timed = eligible with a valid duration and source basis. Include 0 ms. Sort by duration, then stable ID. Nearest-rank uses rank ⌈p × N⌉, starting at 1. No samples gives “unavailable.” | Coverage opens either set. A percentile opens the timed set in rank order with the witness selected and its duration basis visible. A single sample supplies both percentiles and displays n=1. |
| Calls by reported server | Group eligible calls by client/adapter and source-reported transport server; tool rows additionally use the exact qualified tool and provider, when present. Keep unknown-server calls in an explicit unknown bucket. | Same call query and metric predicates with a server group key. A hosted provider such as Railway and a transport such as `codex_apps` are separate fields. Never join a passive MCP server to a transport on display name alone. |
| MCP observations, failures and ready events | Group by MCP client/adapter and normalized server. Count each MCP event ID once. Failure subtypes use explicit startup, discovery, server diagnostic and unexpected disconnect classifications. Ready counts are affirmative ready observations. | Each count opens event IDs. Each detail includes client, known scope, source time/receipt time, reason, and all retained source-file/generation/offset references, including mirrors. |
| Failure groups and evidenced recovery | Form groups from in-range failures using client, server, supported phase/kind, reason and verified execution scope. Give an unscoped failure its own group. A group qualifies as recovered only for startup or connection failures with known scope and recorded times, and a ready event in the same client/server/scope at or after its latest selected failure, before the range end, visible at the watermark. A later failure in the range needs fresh ready evidence. Suppress recovery claims when ordering cannot be established. | Clicking the group count lists **groups**, each keyed to its member failure IDs. A recovered group also links its qualifying ready ID. Show “no matching ready observed” or “recovery indeterminate” as appropriate. Witnesses can be outside a failure-only display filter. This is a statement about retained evidence in the range. |
| Group totals, time buckets and unknown-time counts | Any displayed facet count uses its own unit (tool groups, server groups, calls or MCP events) and exact base filter. Each time bucket adds its absolute half-open bounds. An undated count uses the non-time filters plus missing source time. | Group totals open group lists; group rows open members. A chart point opens the same evidence query as a table cell. Undated opens the missing-time rows and names their time limitation. |

Use one normalized status classifier for summary, detail, and test fixtures. Extend the existing trace model if a necessary fact is absent. In particular, distinguish the original failed phase from a folded failure caused by `tool_error=true`. Reuse the existing scoped MCP matching rule and extend it to return a deterministic ready witness (first qualifying ready by source time, then ID). Keep existing Problems and MCP API semantics compatible. [Trace correlation](../src/tool_trace/correlate.rs) · [Activity problem grouping](../src/activity/store/query.rs)

### API and click path

1. Add `GET /api/activity/reliability`. Resolve the snapshot once and return the epoch/watermark, absolute bounds, coverage, group keys, values, units and server-generated relative evidence links. Each metric link encodes the exact predicate, group and normalized filters. Rate fields supply numerator and denominator links. Percentiles supply sample, rank and witness ID. Start with table rows. A later chart consumes the same query contract.
2. Add `GET /api/activity/reliability/evidence` for members and groups. Return the total, bounded rows, stable ordering and next cursor. An evidence row opens the existing `/api/activity/item/{id}` at the identical epoch/watermark. Include the normalized facts required to explain membership in that frozen detail. Additional on-demand transcript inspection is separately labeled as a current local lookup. A canonical group key includes its domain and dimensions; a normalized filter fingerprint alone cannot substitute for retrievable filters.
3. Keep the summary, evidence list, inspected row and browser Back navigation pinned together. Cursor validation binds the epoch, watermark, predicate, filters, group, sort and range. Malformed/cross-filter cursors get 400. Expired watermarks or restarts get 410 with **Refresh to current evidence**. On expiry remove the stale count/list pairing from the actionable view. A live SSE update offers newer evidence without moving an open drill.
4. Retain the existing bounded query patterns. Start with 100 members per page and a 48 KiB row-data budget; return fewer records plus a cursor when the byte limit wins. Page high-cardinality group lists too. Use the Activity store's existing bounds and avoid holding a collector lock during serialization or network I/O. Do not keep a growing list of snapshot handles. [Activity routes](../src/web/activity.rs) · [Activity UI](../web/activity.mjs) · [Current API limits](DESKTOP-ACTIVITY.md)

### Worked acceptance fixture

In one frozen snapshot, `docs.search` has four identified calls. **C1** reports host success and tool success at 40 ms. **C2** reports host success and a tool error at 240 ms, with a duplicate delivery. **C3** reports host failure at 90 ms and has no tool verdict. **C4** completes without verdict or duration. **U1** is an additional result without a usable call identity. These labels are synthetic aliases for the actual epoch-scoped evidence IDs.

| Click | Exact rows or witness |
| --- | --- |
| Calls **4** · uncorrelated **1** | C1, C2, C3, C4 · U1 |
| Execution failures **1 / 3** · verdict unavailable **1** | Numerator C3 · denominator C1, C2, C3 · unavailable C4 |
| Tool errors **1 / 2** · tool verdict unavailable **2** | Numerator C2 · denominator C1, C2 · unavailable C3, C4 |
| Any reported failure **2** | C2 and C3, one row each |
| Timed **3 / 4** · p50 **90 ms** · p95 **240 ms** | Three ordered samples C1, C3, C2 · four eligible calls · percentile witnesses C3 and C2 |
| Server failure observations **2** | M1, a mirrored startup failure for execution A, and M4, an unscoped discovery timeout. M1 opens two source references. |
| Ready observations **2** · failure groups **2** · groups with recovery evidence **1** | Ready rows M2 (execution B), M3 (execution A). Groups rooted at M1 and M4. Only M1 → M3 supplies a recovery witness; M4 stays indeterminate. |

The passive server and the transport in this fixture are separate sources. Selecting **M1** can explain a startup fault even if there are no call records for that server.

### Merge order for milestone 1

| Increment | Implementation and proof |
| --- | --- |
| A. Facts and fixtures | Add the minimum privacy-safe facts to `tool_trace` and `activity::project`. Test call/result/duplicate, result-only success, contradictory evidence, redacted/missing identity, and mirror revisions. Existing passive/default modes must produce useful rows with inspection off. |
| B. Membership and ranks | Add a reliability query module beside `activity/store/query.rs`. Table-test every predicate above and both denominators. Verify set equality, ties, zero duration, one/no samples, and a call failing on multiple layers. Iterate over the full retained view. |
| C. Server groups and recovery | Return failure-member and ready-witness IDs, handle wrong scope, late evidence, missing timestamps, re-failure, and unknown server. Keep existing Problems behavior covered. Split this from tool math so each change is reviewable. |
| D. Read-only API | Add summary, evidence and detail wiring with route tests for multiple pages, byte budgets, duplicate or changed cursors, concurrent arrivals, eviction and restart. Verify each count against the complete paged ID set at the original watermark. |
| E. Dashboard and release | Put Reliability inside Tools & MCP. Make numeric controls keyboard-accessible, preserve focus on Back, and expose sample sizes/coverage. Drive the worked fixture from intake to rendered totals to evidence and detail in browser tests. Use the existing activity benchmark with near-capacity fixtures to measure ingestion and query latency against 0.5.0 before shipping. |

Ship A–E in small verified commits. The first release needs no new database, exporter setting, hosted service, or model account. Its release criterion is that an operator can explain **every displayed number** under concurrent intake, or see an explicit expiry when its evidence is gone. The two 24-hour soak scenarios stay optional background validation.

## 2. Keep bounded metadata history across restarts

An operator can opt in today and investigate yesterday's observed failure after the collector restarts. Use the same tool/server definitions and evidence drill as live mode. Proposed first defaults are **7 days and 100 MiB**, both user-visible. Leave persistence off for existing installations and offer a preview of the saved fields when it is enabled.

1. Add a local history module and an explicit CLI enable/status/disable/purge path. Start with SQLite in the private collector data directory. Store normalized facts, evidence relationships, event/receipt times, adapter version, source coverage, stable store-local IDs and revisions. Use a dedicated allowlisted serialization type. Exclude prompts, outputs, commands, titles, paths, credentials and original chat/thread IDs. Rotate a store-specific secret on full purge. Do not reuse the trace receiver credential for identity.
2. Feed a bounded, nonblocking writer from accepted domain changes, including mirror updates. Persist the fact, its evidence edges and the committed ingestion position transactionally. When the user opts in, derive a store-local keyed digest at the adapter boundary before the native identifiers are discarded. Use an adapter-defined, versioned key over the host and the native session/turn/call fields shared by the two sources; omit keys whenever the adapter cannot prove equivalence. Tag ambiguous inputs as uncorrelated. Record gaps on backlog overflow or failed writes, disclose unclean shutdown intervals, and keep live intake responsive. History becomes queryable at its **committed** watermark.
3. Reuse milestone 1's pure selectors over a store read interface. Include store generation and retention floor in history cursors. Prune in batches by both age and size, account for SQLite journal/WAL files, and impose a hard write ceiling under pressure. Reader lifetimes must be bounded. If pruning removes a required member or recovery witness, expire the old drill. Keep live and historical ranges distinct until source identities reconcile.
4. Add `history import --dry-run` with bounded discovery, source, time range, counts, and availability. Import only after explicit selection. Upsert with a per-adapter, per-source ledger committed alongside the facts. Resume cancelled imports and match live/import records only on verified native identity. Keep non-matchable imports in a separately labeled cohort, excluded from combined distinct totals. Preserve original timestamps. Imported records never enter live alert evaluation.

**Done when** reimport, interrupted import, overlap with a live capture, clean restart, disk-full, purge and both retention limits have integration tests. A restarted query can still open every retained member and witness. Test the database, journals, JSON exports and error messages with privacy canaries. Use the first adapter fixtures for replay; milestone 5 adds a user-facing native host importer. [Current identity model](../src/tool_trace/identity.rs) · [Local data contract](PLUGIN-TRACING.md)

## 3. Add a read-only doctor

One command distinguishes “the receiver is listening” from “this client has delivered a recognizable tool result.” This work can begin alongside history after the milestone 1 coverage fields are stable.

- Add `tell-tail doctor` and `tell-tail doctor --json`, reusing the lifecycle checks behind `tracing status`, MCP discovery and Activity source frames. Report host/adapter availability, discovery, readable source, recognized records, exporter ownership/config match, service health, receiver reachability and last accepted evidence **per signal**. Include committed-history age/gaps if history is enabled.
- Each check gets a stable code, status, observation time or “never observed,” evidence source and one corrective action. Distinguish waiting/quiet, degraded, broken, unsupported and intentionally disabled. A recently healthy socket does not prove tool coverage. Support output omits user paths, endpoints containing secrets, titles, commands and opaque execution IDs.
- Probe only the known, configured local collector. Add `--require <capability>` for scripts. Default inventory succeeds when inspected successfully, optional missing hosts are informational, and a broken requested capability returns a documented nonzero status. Running doctor must leave files, exporters and services unchanged.

**Done when** fixture-driven CLI tests cover missing installation, healthy socket with no tool results, stale input, unknown format, verified receipt and a disabled optional integration. Golden JSON tests pin the schema and privacy boundary. [Managed lifecycle](../src/tool_trace/service.rs) · [Activity source diagnostics](../src/activity/store/sources.rs)

## 4. Turn a frozen investigation into a reopenable incident

An operator can select an execution, find the first failure, slowest timed call, first evidenced collection gap and qualifying recovery, then save exactly what was visible.

- Build an execution or server-scope view on the milestone 1 selectors. Each highlight links to its witness. Label a gap's scope explicitly. A collector-wide gap may qualify confidence in an incident but cannot be assigned to an execution without evidence. If a source only has cumulative gap counters, show coverage as uncertain and leave the first-gap timestamp unavailable.
- Add **Save selected incident** with a preview of the retained time range, source types, fields and omissions. Export a versioned, size-capped bundle containing normalized rows, member and witness relationships, filter definitions and metric version. Re-key identifiers within the bundle. Include all evidence required for each included metric, including ready witnesses. If it exceeds the cap, offer a narrower selection or an explicitly partial bundle with recomputed counts.
- Add a read-only local opener, proposed as `tell-tail incident open <file>`. Validate schema, size and references. Open using the embedded viewer and the same selectors; offline bundles need neither a running collector nor access to original logs. Keep viewer rendering safe for untrusted labels. Save remains useful from bounded live data even when durable history is disabled.

**Done when** an exported incident reproduces the original member sets and ranks after collector shutdown. Exercise expired snapshots during save, absent witness, corrupt bundle, conflicting events and forbidden private fields. [Existing incident inspector](../web/activity-detail.mjs) · [Activity store queries](../src/activity/store/query.rs)

## 5. Add workspace context and Codex CLI history

Start with **Codex CLI rollout history** as the first additional host. It reuses the existing Codex reader and lets us test desktop/import overlap before supporting an unrelated event model. The deliverable is retrospective CLI coverage. Real-time CLI capture would require a separately verified adapter.

1. Add opt-in workspace identity at capture/import. Use a store-local opaque workspace ID and user-controlled display alias. Capture branch or detached revision only from a verified source at the time of the event. Keep a later checkout or a missing path labeled unknown. Distinguish worktrees, avoid collisions between repositories with the same basename, and keep absolute paths and remote URLs out of exports. Treat the project filter as another bound query dimension.
2. Extract the reusable bounded JSONL decoding from the existing on-demand reader. Keep on-demand inspection and bulk metadata import on separate allowlists. Preview and import only supported Codex CLI rollouts. Inspect the native origin when available so desktop, CLI and unknown-origin records stay distinguishable. Record adapter version and which fields were present. Ingest native conversation/turn/call identity only through the history identity boundary. Malformed lines, interrupted turns and unsupported formats need visible coverage states.
3. Add a host capability table in Sources and doctor. Only mark a field supported after a real CLI smoke check and versioned fixtures. If token usage is present, add input/output/cache/reasoning coverage in a later increment; spend estimates depend on a versioned price source and an unpriced-usage bucket. Neither blocks workspace filtering or call reliability.

**Done when** a CLI-only rollout produces inspectable rows, reimport produces no new identified calls, and a mapped desktop/CLI overlap appears once. An ambiguous identity stays separate. Test renamed paths, duplicate workspace basenames, detached HEAD, missing origin, and privacy-off defaults. [Existing Codex rollout reader](../src/tool_trace/turn/rollout.rs) · [Identity-aware inspection](PLUGIN-TRACING.md)

## Delivery and verification

| Order | Independently useful delivery | Main dependency |
| --- | --- | --- |
| 1A–E | Operator can click any live tool/server metric and account for its members. | Current Activity and trace stores. |
| 2A → 2B | Opt-in live metadata persistence, then previewable resumable intake. | Metric definitions, safe fact schema and witness identity. |
| 3 | Read-only diagnosis usable on unconfigured machines. | Source capability fields from 1. History-specific checks are optional. |
| 4A → 4B | Execution highlights, then a portable offline incident. | Frozen drill and witness contract from 1. Can ship before history is generally available. |
| 5A → 5B | Workspace filters, then verified Codex CLI import. | Privacy-safe identity/ledger from 2, coverage reporting from 3. |

For each increment run the affected Rust unit/integration tests and the existing feature matrix; exercise rendered navigation for changes to the viewer. Keep hot-path performance checks tied to the existing [activity benchmark](../scripts/activity_benchmark.py), [trace benchmark](../scripts/trace_benchmark.py) and [dashboard validation](TESTING-DASHBOARDS.md). Add a release fixture with more members than one page and a frozen click during a burst of new evidence. Milestone 1 is ready when both sets of IDs match or the viewer explicitly expires the drill. Later milestones must preserve that invariant after import, restart, retention and export.
