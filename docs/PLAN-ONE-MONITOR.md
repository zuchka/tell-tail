# One Tell-Tail

Product direction selected December 7, 2026 · Baseline 0.6.0

**Decision — Plan A, the live monitor you leave beside your code.** The approved design combines time strips with a bottom dock in the terminal and split focus in the browser. The [design contract](DESIGN.md) governs future work. Plans B and C record the alternatives we considered.

> Tell-Tail turns logs and tool activity into a live readout in your terminal or browser. See what’s busy, what’s gone quiet and what failed.

The first user is a developer running something locally. They have a terminal pane to spare and want to know when to look closer. A single file, a pipe and an agent are each sufficient reasons to use Tell-Tail. The product earns its space on a good day by showing that work is moving. On a bad day the same screen leads to the evidence.

The [Phase 5 source build](PLAN-MONITOR-IMPLEMENTATION.md#phase-5-verification-december-7-2026) opens Watch directly. The published 0.6.0 interface still has two workspaces. Next proposals cover [the documentation](#one-path-through-the-docs) and [what to remove](#what-to-simplify-next).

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

- Keep `tell-tail app.log` and `my-app 2>&1 | tell-tail` as the primary introduction. Keep `tell-tail app.log --output web --open` working. Propose `tell-tail app.log --open` as the short browser form. Both renderers use the same measurements. Consuming piped stdin does not imply forwarding raw bytes on stdout.
- Preserve `desktop`, `ai` and `mcp` as ways to select initial inputs. Preserve existing redirected output, explicit formats, exit codes and one-shot behavior. Add explicit terminal rendering for agent inputs before changing any interactive defaults. Keep existing URLs as compatible links to the same scope and evidence.
- A standalone launch owns its inputs. A terminal-only file monitor must work offline without a service or listening port. For a running managed collector, offer an explicit read-only attachment from the terminal. A browser or panel can already be served by that collector. Reuse the same followers and the same measurements. Closing a viewer detaches it. Stopping an owned foreground run retains its familiar lifecycle.
- Choose **Add source** to combine inputs in that monitor. Start with the existing managed collector plus selected application files. Extend standalone sessions deliberately. Do not scan for other processes, silently merge independent monitors, persist a transient pipe, enable an exporter or broaden a chat’s scope on navigation.
- No input in an interactive terminal should offer a short example, a file choice and an explicit connection to an existing collector. Redirected stdin still wins. With an empty file, show “Waiting for new lines” and the current start position. With incomplete tracing, distinguish passive diagnostics from missing tool results.

### One story for the demo and the docs

Open a single API log. Watch the rate change and inspect an error. Add the agent running tests. The test command reports exit 1 near the API errors. Select each in turn. The times make them worth investigating together, but do not prove a cause. A later MCP ready event only resolves the matching server execution. Return to the same live view.

Use the first ten seconds of that story on the homepage, in the README, in terminal help and in the browser demo. The first useful moment must work with no model account, tracing setup or stored history. Use synthetic data and label it. Only show a capture path when the user chooses that source.

## One path through the docs

**Proposed next work after Phase 5.** The [public homepage](https://tell-tail.dev/) and [quickstart](https://tell-tail.dev/docs/) start with a failed AI tool call. Application logs come third. The new monitor starts with whatever is already running. Give every newcomer the same first success before asking which integrations they use.

### The first screen

> **See what’s busy, what’s gone quiet and what failed.**
>
> Leave Tell-Tail beside your code. Follow a log file, inspect an error and get back to work.
>
> `tell-tail app.log`
>
> Replace `app.log` with your file. Tell-Tail waits for new lines. Use `--from start` to include existing ones. No log handy? Run `tell-tail --demo`.

Put one installation link and one real 48 × 14 capture beside that example. Follow with a pipe and the browser command, `tell-tail app.log --output web --open`. Explain that stdin is consumed to produce measurements. Do not promise that original bytes come back on stdout.

In the **new monitor** walkthrough, show a live count first. The current synthetic log demo produces timeouts around 16 seconds, goes quiet around 24 seconds and resumes around 30 seconds. Select a timeout, Inspect it, let another record arrive, go Back and then Go live. Show the keys next to the matching browser action. End with one link to add a worker. A reader who only watches a file is finished.

### Proposed navigation

| Reader’s question | Destination | Material to reuse |
| --- | --- | --- |
| How do I start? | **Start here** | Install, one file, demo fallback, pipe, stop. Keep the quickstart under 200 words. |
| What am I looking at? | **Read the monitor** | One annotated minute. Explain rate, age, errors, unobserved time, Watch and Inspect. Show 48 × 14 first, then 80 × 24 and the browser together. |
| How do I watch more? | **Add a source** | Add a worker first. Follow with system logs, tools, MCP and the scoped panel. Each recipe states what is read, what is saved, how to stop and how to verify receipt. |
| What went wrong? | **Investigate** | Start from a quiet worker, a timeout, a nonzero exit or a server failure. Follow evidence to its limits. Put saved history and offline export at the end of an investigation. |
| What are the exact options? | **Reference** | Commands, parsers, alerts, API contracts, output, retention and operating limits. Keep privacy and troubleshooting directly accessible from every page. |

Make **terminal** and **browser** examples within each task. Use the same source names, times and outcomes throughout. Label synthetic data. Avoid implying that a standalone file session can attach an agent in place. Until it can, show a mixed collector session explicitly and add the files to it.

### Delivery order

1. **Reconcile the two documentation branches.** Compare this checkout with `main` at `60ccb8c`. Keep its file-first introduction, developer index and screenshot harness. Retain this branch’s 48 × 14 controls, live selection and new browser routes. Remove the stale claim in [the docs index](README.md) that the browser is unchanged. Maintain one set of instructions per supported version.
2. **Separate the website channels before changing copy.** Ding’s `scripts/web/build_tell_tail_docs.py` currently pins reference files separately but copies the same `content/tell-tail` guides, navigation and screenshots into both builds. Keep that bundle for 0.6.0. Let the preview read guides, navigation and captures from the pinned Tell-Tail checkout. Test a stable build and a preview build side by side. A missing new guide should fail visibly.
3. **Stop extracting prose from the README.** The site builder slices CLI and webhook material by exact headings and sentences. Move those sections to a dedicated versioned command reference, teach the builder to use it for new revisions and keep the old extraction only for old pins. Verify `/docs/usage/` and its fragment links before trimming the [README](../README.md) to roughly one screen plus installation and links. Keep the old anchors as signposts.
4. **Consolidate the guides by task.** Turn [Workspaces](WORKSPACES.md) into the source and entry-point map. Combine the first-use material from [Demo](DEMO.md), [Monitoring](MONITORING.md) and [Browser](WEB-DASHBOARD.md) in the walkthrough. Keep formulas, parser tables and chart behavior in reference. Link to agent setup, history and MCP details at the step that needs them. Keep plans, audits and release records in the developer index. Preserve old URLs and meaningful fragments.
5. **Replace the illustrated examples and test the journey.** Adapt `browser-tests/capture-docs.mjs` from `main`. It expects old dashboards at `/`. Capture Watch there and visit `/logs`, `/activity` or `/mcp` only for specific diagnostic steps. Use the existing one-file and four-source fixtures, real terminal cells and a 360 px panel. Update Ding’s guide tests to check the copied command, navigation, search, keyboard access, screenshots, replay download and old bookmarks.
6. **Publish in order.** Align the website headline, CLI examples, README and quickstart. A log-first demo works on the released version today. Keep new controls and screenshots in preview until the matching binary ships. Follow the [release procedure](RELEASING.md#hosted-documentation) for source pins and verify rendered pages, including the revision in `build-info.json`. After migration, Tell-Tail owns versioned instructions and Ding owns presentation and delivery.

Use the [six-developer check](#layout-test) for the proposed wording as well as the layout. Start without a tour. Record the first command people copy, where they get stuck and whether they can explain why a quiet worker differs from a disconnected reader. Fix the first wrong turn before adding another page.

## What to simplify next

**Proposal.** A developer with one file should be able to use Tell-Tail every day without learning what a collector, workspace, adapter, exporter or investigation is. An agent user should be able to start directly with a tool call and learn the same controls.

### 1. Make the shortest path obvious

- Put one file, stdin, the demo and the browser example before the option list. In this checkout the first example starts around line 130 of `--help`. Keep every supported flag in full help and put its explanation with the relevant task. With no input on an interactive terminal, show a short start screen. Leave redirected input and machine output alone.
- Make `tell-tail app.log --open` an additive shorthand for `--output web --open` when output is Auto and a path is supplied. Today the long form is required. Test conflicting formats, one-shot scans, CLI-only builds, stdin and literal filenames like `./ai`. Keep `desktop`, `ai` and `mcp` as direct shortcuts to sources.
- Give the monitor one **Sources** control. Show the inputs already in this session, their state and how to add an allowed input. Put setup, access and persistence beside the affected source. The chat panel still requires an explicit desktop switch. A standalone session must explain when a separate collector is needed.

### 2. Retire the directory of dashboards

The [managed AI monitor](../web/monitor.html) can show nine links in **More**. The same tool results are also reachable via **Tool details**. Move each action to the place where someone would first want it.

| Current destination | Proposed home |
| --- | --- |
| Sources and trace setup, desktop counts, doctor | Sources → selected reader → coverage or setup |
| Log charts and parsing details | Inspect a file → measurements and parsing |
| Activity timeline, tool calls and Problems | Inspect the selected interval → nearby events, with an explicit filter for failures or all sources |
| MCP diagnostics | Inspect a server → failed start, matching ready event and other runs |
| Reliability and export | Select a count → contributing records → save this selection |
| Saved history and unmatched imports | Time selector → saved evidence, with the scope and retention shown |

Start with log charts. Prove that a user can inspect an error, check parsing and return to that frozen error. Then migrate tool calls and MCP. Keep **More** as a temporary fallback until every destination has a tested replacement, including an empty or unavailable source. Keep **Freeze** for the display, **Pause source** for intake, **Back** for the frozen position and **Go live** for the latest data.

Keep existing URLs as entry points. Retire an old page only when opening a bookmark preserves scope, filters, revision and evidence, and Back restores selection. An expired record must fail explicitly. Preserve exact charts, export, offline access and the existing machine contracts even when their old page shells disappear.

### 3. Remove duplicated work inside the project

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
