# One Tell-Tail

Product direction selected December 7, 2026 · Baseline 0.6.0

**Decision — Plan A, the live monitor you leave beside your code.** The approved design combines time strips with a bottom dock in the terminal and split focus in the browser. The [design contract](DESIGN.md) governs future work. Plans B and C record the alternatives we considered.

> Tell-Tail turns logs and tool activity into a live readout in your terminal or browser. See what’s busy, what’s gone quiet and what failed.

The first user is a developer running something locally. They have a terminal pane to spare and want to know when to look closer. A single file, a pipe and an agent are each sufficient reasons to use Tell-Tail. The product earns its space on a good day by showing that work is moving. On a bad day the same screen leads to the evidence.

The [Phase 5 source build](PLAN-MONITOR-IMPLEMENTATION.md#phase-5-verification-december-7-2026) opens Watch directly. The published 0.6.0 interface still has two workspaces. [Phase 6](#one-path-through-the-docs) simplified the first run and repository guides. [Phase 7](#phase-7-hosted-guides-and-homepage) applied the same model to the website. [Phases 8–12](#what-to-simplify-next) brought source controls and investigations into Watch and Inspect. Next, [share the implementation and prove which readers can retire](PLAN-MONITOR-CONSOLIDATION.md).

<a id="why-the-current-design-breaks-down"></a>

## Why the 0.6.0 design breaks down

The [original plan](PLAN.md) made a useful bargain. Process output as it passes, keep small measurements and let the user get on with work. That still fits an agent. A tool can report a result, a server can fail to start and a log can go quiet. All three deserve a place beside the work.

In 0.6.0 a user has to understand how Tell-Tail collected the data before they know where to look. A file launch and an AI launch offer different destinations. From an AI session, Logs can show desktop totals or an app file. From a file session, AI Activity can send you to instructions for starting another process. A shared header cannot fix different answers to “what am I watching?”

## Three directions considered

We chose a single home organized by source. Shipping all three as modes would recreate the problem.

### A. Live monitor — organize by what is running

**Promise.** Keep an eye on your app and your agent while you work.

**Start.** Open one file. Its name, recent rate, errors, last input and recent error previews fill the available space. Add a worker or an agent and the same measurements become compact rows. Select one row for detail in place. A row keeps its position as the numbers change.

**First build.** Make one real file or pipe useful in 48 × 14. Prove the same dock with several inputs before expanding to 80 × 24 and the browser. Keep the small time strips visible in Watch. Reach deeper evidence through Inspect.

**Trade.** Even a healthy stream is useful. The hard part is giving different kinds of activity comparable space without combining unlike measurements. If the row labels and units do not make sense without a legend, simplify again.

**Why A won.** Developers can leave Tell-Tail open while working, including on days when they never use an agent.

### B. Live tail — organize by what just happened

**Promise.** Follow the moments that matter without reading every line.

**Start.** A narrow strip shows the selected stream’s rate, error count and age. The rest is a scrolling sequence of meaningful changes. For example, “API logged 12 timeouts in 5 s”, “test command exited 1”, “docs server ready”. Freeze on a moment, expand it, then jump back to live.

**First build.** Start with stdin and file snapshots. Emit bounded, timestamped summaries for intervals, selected error previews and source state changes. Interleave supported tool and MCP observations by receipt time with source time available on inspection. Collapse repeats within each source. Keep an explicit count of omitted entries.

**Trade.** This best preserves the feel of following output in the terminal. A busy source can bury a quiet one and silence has no natural row. Full raw scrollback would require a new content and retention decision. The first build uses summaries and the previews Tell-Tail already permits.

**Choose B if** the primary user spends the day staring at scrolling output and reaching for grep. Test whether they can notice that a second source has gone quiet during a burst.

### C. Agent debugger — organize by the execution

**Promise.** Find the tool that failed and see whether it recovered.

**Start.** Open on the current chat or selected execution. Show failed calls, missing evidence and recovery first. Expand a failure to follow related tool results and server events. App errors sit in a separately labeled nearby list unless the evidence actually links them. A server that failed before any call still gets a row.

**First build.** Start from the existing scoped plugin panel and reliability evidence. Give the browser and terminal the same execution selector and failure list. Show unscoped events separately. Preserve ordinary log commands as a supported utility with a compact stream view. Lead onboarding entirely with agent diagnosis.

**Trade.** This has the sharpest agent demo. It makes ordinary log monitoring secondary, relies on narrower client coverage and gives users less reason to keep the pane open when everything works. A file alone cannot deliver the headline promise.

**Choose C if** we deliberately want an agent product and are willing to stop presenting general log monitoring as an equal reason to install it.

## The design contract for A

### One screen, two depths

1. **Watch.** Show the selected input or a stable list of active inputs. Give each the most useful measurement, recent trouble and age. Keep one time window visible. A single input opens expanded. Hide irrelevant categories and empty setup panels.
2. **Inspect.** Moving focus in Watch updates the dock or detail and keeps the current live or frozen state. Opening evidence freezes that view while collection continues. Back restores the frozen row, time range and position. Return to live explicitly. If evidence expired, say so.

One input occupies the entire pane. With several inputs, keep the rows in place and update only the selected evidence. Use a fixed bottom dock at **48 × 14** and **80 × 24**. The wider terminal adds history detail and evidence columns. A wide browser places the list beside the focus. Stack them at **360 px**. See the [visual foundation](DESIGN.md) for the reference layouts and the meaning of each mark.

The last column measures age since receipt. Log rates use the most recent completed second. Trouble counts cover the labeled minute. “Quiet” describes the input, so it must never hide errors still in the window. “Recovered” means the selected failure has a matching ready event. Neither label predicts the next request.

| Input | At a glance | On inspection |
| --- | --- | --- |
| File, pipe or system log | Records/s, error + fatal records in window, last input | Rate history, severity coverage, available error previews and follower state |
| Exported tools | Distinct calls, calls with reported failures, last result | Verdict basis, known and missing outcomes, timings and exact calls |
| Passive MCP | Server, last observed state, last observation | Startup failure, matching ready event or unknown recovery |
| Collection itself | Waiting, paused, ended, disconnected or gaps as applicable | Affected source, last receipt and relevant doctor check |

Show the exception beside its source. A quiet source can be completely normal. A disconnected collector can conceal failures. Never combine log errors, failed calls and server failures into one total or a global health score. A log count can outlive the retained previews. Show how many examples remain. A clock showing receipt time must say so.

### What leaves the main navigation

| Existing capability | Where it goes |
| --- | --- |
| Logs, AI Activity, desktop and MCP | Inputs or scoped selections in one monitor |
| Problems, tool reliability and detailed charts | Select the relevant measurement or source |
| Source management, tracing and doctor | One source picker with setup and diagnostics in context |
| History and CLI imports | Time or saved-data selection, clearly separate from live input |
| Incident export and offline viewer | Save from an investigation and reopen in the same read-only layout |
| Codex plugin | The narrow monitor scoped to the adjacent chat by default |
| JSON, text, Prometheus, webhooks and APIs | Existing automation interfaces, outside the interactive navigation |

### Entry points and ownership

- Keep `tell-tail app.log` and `my-app 2>&1 | tell-tail` as the primary introduction. Keep `tell-tail app.log --output web --open` working. In source builds, `tell-tail app.log --open` is the short browser form. Both renderers use the same measurements. Consuming piped stdin does not imply forwarding raw bytes on stdout.
- Preserve `desktop`, `ai` and `mcp` as ways to select initial inputs. Preserve existing redirected output, explicit formats, exit codes and one-shot behavior. Add explicit terminal rendering for agent inputs before changing any interactive defaults. Keep existing URLs as compatible links to the same scope and evidence.
- A standalone launch owns its inputs. A terminal-only file monitor must work offline without a service or listening port. For a running managed collector, offer an explicit read-only attachment from the terminal. A browser or panel can already be served by that collector. Reuse the same followers and the same measurements. Closing a viewer detaches it. Stopping an owned foreground run retains its familiar lifecycle.
- Press **a** in live terminal Watch or choose **Sources → Add log file** in the browser. For mixed agent and file inputs, add files to the agent collector. Do not scan for other processes, silently merge independent monitors, persist a transient pipe, enable an exporter or broaden a chat’s scope on navigation.
- No input in an interactive terminal should offer a short example, a file choice and an explicit connection to an existing collector. Redirected stdin still wins. With an empty file, show “Waiting for new lines” and the current start position. With incomplete tracing, distinguish passive diagnostics from missing tool results.

### One story for the demo and the docs

Open a single API log. Watch the rate change and inspect an error. Add the agent running tests. The test command reports exit 1 near the API errors. Select each in turn. The times make them worth investigating together, but do not prove a cause. A later MCP ready event only resolves the matching server execution. Return to the same live view.

Use the first ten seconds of that story on the homepage, in the README, in terminal help and in the browser demo. The first useful moment must work with no model account, tracing setup or stored history. Use synthetic data and label it. Only show a capture path when the user chooses that source.

## One path through the docs

**Phase 6 · December 7, 2026.** The [README](../README.md), [quickstart](README.md) and interactive CLI now start with one file. The [command reference](COMMANDS.md) holds the full examples and webhook contract. [Development](DEVELOPMENT.md) holds project history. The public site and package pins are unchanged.

### Local verification

- Reconciled the file-first introduction, developer index and [capture script](../browser-tests/capture-docs.mjs) from `main` at `60ccb8c` with the new routes. The capture run produced 32 synthetic browser views, including one and four sources at 360 px. The README shows [real 48 × 14 cells](guides/screens/terminal.png) from a followed file with synthetic API traffic.
- Ran the demo in a 48 × 14 PTY. Enter revealed the clipped timeout, Esc returned frozen and Space caught up. At 28 seconds the reader reported zero records/s. At 32 seconds the rate was positive again. Verified the short greeting, restoration on quit, signals and EOF, and file browser handoff with an isolated opener.
- Checked both sets of README fragments, the Rust and browser suites, CLI-only compatibility and strict local MkDocs builds. The separate Ding builder work keeps all 16 existing `usage/` fragments on the 0.6.0 pin and the new reference. A temporary task bundle exercised separate navigation, screenshots and search. Deleting a linked page failed the preview build.

### Phase 7 hosted guides and homepage

**Verified locally, December 7, 2026.** Both homepages and quickstarts lead with one file. The release homepage follows the installed 0.6.0 demo through an error burst, silence and resumed traffic. The preview shows Watch and Inspect at 48 × 14, four sources at 80 × 24 and the browser split view. The old dashboard tabs and feature catalog are gone from the homepage.

The preview bundle has 16 task guides and 33 synthetic captures. Its first walkthrough follows one log from 48 × 14 through the wider terminal and browser. It adds a worker before agents and MCP. The mixed examples include a 360 px panel. The release keeps its own compatible commands and images.

The Phase 7 preview guide bundle is in `1ae2027`. The 0.6.0 guides use `5a98b71`. Both built locally. The preview install ran against a local Git mirror in a separate directory. A real file passed Watch, Inspect, Back and resume in a 48 × 14 terminal. Checks covered both copied commands, keyboard navigation, narrow screens, old bookmarks, search, full-size images and replay download. All 120 page, theme and viewport combinations passed in the full website check.

Publication is separate. Make the preview commit available upstream before the website build fetches it. Follow the [release procedure](RELEASING.md#hosted-documentation) and keep the released binary and its documentation together. The [six-developer study](#layout-test) remains open.

### The first screen

> **See what’s busy, what’s gone quiet and what failed.**
>
> Leave Tell-Tail beside your code. Follow a log file, inspect an error and get back to work.
>
> `tell-tail app.log`
>
> Replace `app.log` with your file. Tell-Tail waits for new lines. Use `--from start` to include existing ones. No log handy? Run `tell-tail --demo`.

Put one installation link and one real 48 × 14 capture beside that example. Follow with a pipe and the browser command, `tell-tail app.log --open` in source builds or `tell-tail app.log --output web --open` on 0.6.0. Explain that stdin is consumed to produce measurements. Do not promise that original bytes come back on stdout.

In the **new monitor** walkthrough, show a live count first. The current synthetic log demo produces timeouts around 16 seconds, goes quiet around 24 seconds and resumes around 30 seconds. Select a timeout, Inspect it, let another record arrive, go Back and then Go live. Show the keys next to the matching browser action. End with one link to add a worker. A reader who only watches a file is finished.

### Guide navigation

| Reader’s question | Destination | Material to reuse |
| --- | --- | --- |
| How do I start? | **Start here** | Install, one file, demo fallback, pipe, stop. Keep the quickstart under 200 words. |
| What am I looking at? | **Read the monitor** | One annotated minute. Explain rate, age, errors, unobserved time, Watch and Inspect. Show 48 × 14 first, then 80 × 24 and the browser together. |
| How do I watch more? | **Add a source** | Add a worker first. Follow with system logs, tools, MCP and the scoped panel. Each recipe states what is read, what is saved, how to stop and how to verify receipt. |
| What went wrong? | **Investigate** | Start from a quiet worker, a timeout, a nonzero exit or a server failure. Follow evidence to its limits. Put saved history and offline export at the end of an investigation. |
| What are the exact options? | **Reference** | Commands, parsers, alerts, API contracts, output, retention and operating limits. Keep privacy and troubleshooting directly accessible from every page. |

Make **terminal** and **browser** examples within each task. Use the same source names, times and outcomes throughout. Label synthetic data. Avoid implying that a standalone file session can attach an agent in place. Until it can, show a mixed collector session explicitly and add the files to it.

### Delivery order

1. **Repository onboarding and references — complete locally.** Begin with one file. Follow the synthetic [first minute](DEMO.md#a-guided-first-minute), [add a worker](WORKSPACES.md#add-a-worker) and [investigate a change](OPERATIONS.md#investigate-a-change). Keep detailed parser, chart and API behavior in reference.
2. **Versioned site builder — verified locally on a separate Ding branch.** Land the builder before moving any pins. Keep the legacy extractor and guide bundle for 0.6.0. Use the dedicated command page for newer revisions.
3. **Hosted guides and images — verified locally.** Keep the task URLs and bookmarks. Capture Watch at `/`. Use `/logs`, `/activity` and `/mcp` for their diagnostic steps.
4. **Publish in order.** Align the homepage with the file-first quickstart. Keep new controls and screenshots in preview until the matching binary ships. Verify rendered pages and the revision in `build-info.json`.

Use the [six-developer check](#layout-test) for the proposed wording as well as the layout. Start without a tour. Record the first command people copy, where they get stuck and whether they can explain why a quiet worker differs from a disconnected reader. Fix the first wrong turn before adding another page.

## What to simplify next

**Proposal.** A developer with one file should be able to use Tell-Tail every day without learning what a collector, workspace, adapter, exporter or investigation is. An agent user should be able to start directly with a tool call and learn the same controls.

### 1. Make the shortest path obvious

- **Implemented in source.** A bare interactive launch shows examples that fit a 48 × 14 pane. Full help starts with the file, pipe and demo. Web builds also show the browser command. Redirected input still wins.
- **Implemented in source.** With a file and automatic output, `--open` selects web output. The explicit form still works. Stdin and the log demo use `--output web --open`. Tests cover conflicting formats, one-shot scans, CLI-only builds and literal filenames like `./ai`.
- **Implemented in Phase 8.** [Sources](LOG-SOURCES.md) shows the current inputs and what the session saves. A path is enough to add a file. The original input belongs to the launch command. A standalone session explains when a separate collector is needed. The chat panel still requires an explicit desktop switch.

### 2. Retire the directory of dashboards

**Phase 8 · Verified locally, December 7, 2026.** The [browser monitor](../web/monitor.html) puts collector setup and desktop counts in **Sources**. Standalone and MCP-only sessions have no **More** menu. MCP diagnostics has a direct link on MCP-only collectors. AI collectors keep seven investigation and history links in two groups, down from nine links and a duplicate tool shortcut.

The [file investigation](../browser-tests/monitor.test.mjs) pinned the first error in a real file with two malformed lines. **Measurements and parsing** stayed at four records and 50% recognition while a fifth record appeared in the live charts tab. Closing that tab preserved the error, Back restored the frozen selection and Go live showed the fifth record.

[Source tests](../browser-tests/monitor-sources.test.mjs) covered stdin ending during Inspect, two tabs, a missing file, paused totals, persistence, the 16-file limit and unavailable settings. [Navigation tests](../browser-tests/entry.test.mjs) covered missing readers, setup and the remaining destinations at 360 px. All 97 browser tests and the separate chat panel test passed. Rust passed 326 tests with one opt-in native lifecycle test ignored. Formatting, Clippy and both local guide builds passed. The hosted pins remain unchanged.

**Phase 9 · Verified locally, December 7, 2026.** [Inspect](WEB-DASHBOARD.md#inspect-a-tool-or-server) now answers two questions in the frozen minute. [Did the command fail even though the host completed the call?](guides/screens/inspect-tool.png) [Which Ready belongs to the failed server run?](guides/screens/inspect-server.png) The browser compares receipts on the selected source by default. Widening to all sources requires a choice. No new capture or saved history is needed.

Phase 9 left four links in **More** on AI collectors. Activity timeline still covers connection and desktop events beyond the monitor previews. Reliability and export, Saved history and Unmatched imports kept their readers. The old tool, Problems and MCP links work from bookmarks. [Navigation tests](../browser-tests/entry.test.mjs) reach all three through the timeline at 360 px with an empty collector and an unavailable source. Live searches from Inspect open separately.

[Browser tests](../browser-tests/monitor.test.mjs) paired failure 9 with Ready 11 after 18 seconds and excluded Ready 10 from another run. Filtering nearby errors, expanding evidence and receiving a new frame preserved the selected receipt. [Frame tests](../src/web/monitor/browser.rs) kept the recovery pair for 64 busy servers after trimming previews. All 103 browser tests and the separate chat isolation test passed. Rust passed 329 tests with one native lifecycle test ignored. The build without web support passed 48 monitor and terminal tests. Both terminal attachment sizes, formatting, Clippy and local guide builds passed.

**Phase 10 · Verified locally, December 7, 2026.** [Reliability and export](WEB-DASHBOARD.md#follow-a-count-and-save-the-evidence) opens on the selected call or server event. [Select a count](guides/screens/inspect-count.png) to see its records at the frozen revision. Changing the group or receipt interval clears the [export preview](guides/screens/inspect-export.png). The file keeps the whole selected group so its denominators, timing ranks and recovery evidence can be verified offline.

Phase 10 left three links in **More** on AI collectors. Activity timeline reached the full reliability reader through Tools & MCP when there was no observation to inspect. Saved history and Unmatched imports opened their own evidence selections. File and MCP-only sessions and the chat panel kept their existing scope.

The [browser checks](../browser-tests/monitor-reliability.test.mjs) followed a failure and a percentile, reviewed a four-call export, reopened it offline and rejected an expired download. The MCP checks compared a new incident with a [previously exported file](../tests/fixtures/mcp/tied-ready-v1.json). New calculations require a strictly later Ready. The older file retains its original count and displays a warning about event order.

All 111 browser tests and the separate chat isolation test passed. Rust passed 330 tests with one opt-in native lifecycle test ignored. Another 54 tests passed without web support. Both terminal sizes, formatting, Clippy and both local guide builds passed.

**Phase 11 · Verified locally, December 7, 2026.** The [time selector](WEB-DASHBOARD.md#change-the-time-window) on AI collectors opens [Saved history](guides/screens/saved-groups.png) or [Unmatched imports](guides/screens/unmatched.png) from the same minute. Each shows its scope, capture state, retention limits and committed revision. Inspect a count, follow a record or save an incident in place. Back restores the frozen minute, including an open investigation. The footer links directly to **Activity timeline**. The monitor has no **More** menu.

The [history checks](../browser-tests/history.test.mjs) verified separate offline downloads for four identified calls and one unmatched observation. A 29th group appeared only after Refresh. A missing live source, disabled capture, a delayed response and a purge all kept the two selections separate. Opening history with no store created no directory. Existing bookmarks and advanced source and workspace filters still use the full reader.

All 117 browser tests and the separate chat isolation test passed. Rust passed 330 tests with one opt-in macOS lifecycle test ignored. The 48 × 14 and 80 × 24 terminal checks, formatting, Clippy and both local guide builds passed.

| Destination | Current home or remaining work |
| --- | --- |
| Trace setup, desktop counts, doctor | Available in Sources beside reader state and access issues |
| Log charts and parsing details | Inspect a file → Measurements and parsing. Live charts open separately to preserve the frozen view. |
| Tool calls and Problems | Inspect a result → Nearby events. Filter by execution, failures or source. Use Find activity to search across the collector and Full timeline for grouped problems. |
| MCP diagnostics | Inspect a failed start → reason, matching Ready and other runs. Source details opens the live timeline. |
| Reliability and export | Inspect a call or server → Reliability and export → select a count → review records → preview and save the incident |
| Saved history and unmatched imports | Last 60s → Saved history or Unmatched imports. Refresh updates the saved snapshot. Go live returns to current intake. |
| Activity search | Find activity in Watch → This minute or All retained. Full timeline opens the live reader in a new tab. |

**Phase 12 · Verified locally, December 7, 2026.** Choose [Find activity](PLAN-ACTIVITY-SEARCH.md) or press `/` on an AI collector. The [wide Results rail](guides/screens/failed-call.png) puts matches beside the evidence. At [360 px](guides/screens/search.png), Results returns to the selected row. Back restores the frozen source or investigation. All retained searches the same collector revision, including startup observations. Saved history stays in the time selector.

The [browser checks](../browser-tests/monitor-find.test.mjs) paged through 116 records without gaps or duplicates and found the oldest record by searching the full selection. They also checked new intake, a restart that reused event IDs, nearby events and resizing after a page change. The full live timeline remains available for advanced filters and existing bookmarks. A collector that cannot pin the displayed revision keeps the original timeline link.

All 127 browser tests and the separate chat isolation test passed. Rust passed 336 tests with one opt-in macOS lifecycle test ignored. Formatting, Clippy and both terminal sizes passed. The alert shutdown check timed out once during concurrent testing and passed on two isolated runs.

The six-developer [layout test](#layout-test) is still open. Check whether people can explain a process exit, find the correct recovery, distinguish a saved count from an unmatched import and predict which records a file will contain. Include the [connection close and older call tasks](PLAN-ACTIVITY-SEARCH.md#usability-check-still-to-run) before deciding which other timeline tasks belong in Watch. Keep **Freeze** for the display, **Pause source** for intake, **Back** for the frozen position and **Go live** for the latest data.

Keep existing URLs as entry points. Retire an old page only when opening a bookmark preserves scope, filters, revision and evidence, and Back restores selection. An expired record must fail explicitly. Preserve exact charts, export, offline access and the existing machine contracts even when their old page shells disappear.

### 3. Remove duplicated work inside the project

The [phases 13–17 plan](PLAN-MONITOR-CONSOLIDATION.md) starts with one terminal
changing from one file to several and back. It lists the remaining jobs for each
reader and the bookmark, evidence and usability checks required before removal.

| Current split | First small change | Delete only after proving parity |
| --- | --- | --- |
| Single-file [navigation](../src/tui/navigation.rs) and multi-source [viewer](../src/tui/monitor/multi.rs) | Run the same key sequences through one file, two files and back to one. Share focus, pin, Back and resume transitions. | Duplicate navigation branches in the [terminal loop](../src/tui.rs). Keep the optimized single-file read path and both layouts. |
| [Terminal session files](../src/monitor/files.rs) and [browser registry](../src/log_sources.rs) | Share file limits, validation and follower lifecycle tests. Keep session-only ownership, permissions and registry writes explicit. | Duplicate worker startup and stop logic once pause, edit, rotation, shutdown and persistence tests agree. |
| Browser Watch, individual readers and the panel | Reuse the existing [monitor frame](../src/monitor/frame.rs), common controls and evidence fixtures. Introduce shared rendering a piece at a time. | Replaced headers, navigation, selection code and page-specific styling. Keep the panel’s restricted bridge and the offline viewer’s local-only routes. |
| Website, repository guides and onboarding examples | Maintain one tested example per task beside the product. Link to it from shorter introductions. | Duplicated setup prose, screenshot variants from obsolete layouts and README scraping after the last supported pin moves. Preserve release evidence. |

Keep one distributable binary. Keep a plain file or pipe useful offline with bounded memory, no account, no background service and no saved history by default. Avoid a new shared database, frontend rewrite or service split. Those changes would add work to the simplest case.

### 4. Stop when the job is easy

Prioritize the docs and first-run help together, then **Sources** and one file investigation. Run the [layout test](#layout-test) before extending that pattern to every reader. Measure how often people leave the monitor to answer a question and whether they can return to the same evidence. Use local test sessions, with no new product telemetry.

Keep a short list in each change of what disappears for users and which old implementation can now be removed. Prefer a reversible change with a visible benefit. If the only benefit is a cleaner module diagram, defer it. Preserve the latency, memory, terminal restoration and compatibility checks in the [implementation plan](PLAN-MONITOR-IMPLEMENTATION.md#verification-and-delivery).

## Migration principles

Follow the [implementation plan](PLAN-MONITOR-IMPLEMENTATION.md) from one real file in 48 × 14 through mixed inputs, 80 × 24, browser parity and entry-point migration. Its engineering proposals can evolve as the implementation uncovers constraints.

Keep the detailed parsers, follower logic, evidence stores and automation contracts. A shared view can read from several stores. Do not copy raw application lines into saved agent history or force every event through a new universal event database.

### Layout test

Give the approved monitor to six developers, including people who rarely use an agent. Start with one file in 48 × 14 and no feature tour. Ask them to describe the product after ten seconds. Add three sources. Ask them to find a quiet worker, locate a failed call, judge whether a server recovered, and return to live while new data arrives. Repeat in the larger terminal and the browser. Watch where they look first.

The proposed bar is five of six describing a live monitor in their own words and finding the affected input in 30 seconds on both surfaces. Treat confusion between silence and failure, or timing and causation, as a design defect. Ask which layout they would voluntarily keep open during an ordinary hour of work.

### What waits

Defer cost, loops, Claude Code, session summaries and wasted-work estimates until the home works. Then test each addition with one question. **Which existing source, measurement or investigation does this improve?** Cost can be a measurement, loops a finding, Claude Code a source, sessions a scope and wasted work an investigation. None needs a new home screen.
