# One Tell-Tail

Product direction selected December 7, 2026 · Baseline 0.6.0

**Decision — Plan A, the live monitor you leave beside your code.** The layout and implementation sequence remain proposals. Plans B and C are retained as alternatives we considered.

> Tell-Tail turns logs and tool activity into a live readout in your terminal or browser. See what’s busy, what’s gone quiet and what failed.

The first user is a developer running something locally. They have a terminal pane to spare and want to know when to look closer. A single file, a pipe and an agent are each sufficient reasons to use Tell-Tail. The product earns its space on a good day by showing that work is moving. On a bad day the same screen leads to the evidence.

## Why the current design breaks down

The [original plan](PLAN.md) made a useful bargain. Process output as it passes, keep small measurements and let the user get on with work. That still fits an agent. A tool can report a result, a server can fail to start and a log can go quiet. All three deserve a place beside the work.

Today a user must understand how Tell-Tail collected the data before they know where to look. A [file launch and an AI launch](WORKSPACES.md) offer different destinations. From an AI session, Logs can show desktop totals or an app file. From a file session, AI Activity can send you to instructions for starting another process. The [terminal](../src/tui.rs) gets a log snapshot while the [agent commands](../src/mcp/cli.rs) offer text, JSON or web. A shared header cannot fix different answers to “what am I watching?”

## Three directions considered

We chose a single home organized by source. Shipping all three as modes would recreate the problem.

### A. Live monitor — organize by what is running

**Promise.** Keep an eye on your app and your agent while you work.

**Start.** Open one file. Its name, recent rate, errors, last input and recent error previews fill the available space. Add a worker or an agent and the same measurements become compact rows. Select one row for detail in place. A row keeps its position as the numbers change.

**First build.** Put the existing log snapshot and agent observations behind a shared read-only view. Implement the smallest terminal layout first, then a wider browser layout. Use one file, one agent and one mixed example. Keep detailed charts a selection away. Remove the workspace switch from the proposed home.

**Trade.** Even a healthy stream is useful. The hard part is giving different kinds of activity comparable space without combining unlike measurements. If the row labels and units do not make sense without a legend, simplify again.

**Choose A if** developers should leave Tell-Tail open while working, including on days when they never use an agent. This is my recommendation.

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
2. **Inspect.** Selecting an input or a problem freezes that view while collection continues. On a wide screen use the space beside the list. In a narrow browser, side panel or terminal, replace the list until Back. Preserve the row, time range and position. Return to live explicitly. If evidence expired, say so.

The always-visible information should fit in a **48-column by 14-row** terminal and a **360-pixel** browser. At **80 × 24**, show additional rates and recent evidence. Spend extra browser width on history and detail. Keep the same order, terms, units, selection and back behavior throughout. These are proposed design targets.

~~~text
tell-tail     last 60s            live

Source       Activity     Trouble       Last
api.log      182/s        3 errors        1s
worker.log   0/s          quiet          47s
Codex        8 calls      1 failed        2s
docs MCP     ready        recovered      12s

Enter inspect    Space freeze    s sources
~~~

In this example the worker has been quiet for 47 seconds. The last column measures age since receipt. Log rates use the most recent completed second. Trouble counts cover the labeled minute. “Quiet” describes the input, so it must never hide errors still in the window. “Recovered” means the selected failure has a matching ready event. Neither label predicts the next request.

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

## How to get there without another rewrite

| Step | Smallest useful change | Test before expanding |
| --- | --- | --- |
| 1. Test the layout | Compare several layouts for the same monitor with a quiet minute, burst, tool failure and recovery. No new ingestion. | People can explain the job, find the affected input and see what remains unknown. |
| 2. Prove the smallest pane | Render one real file or pipe in the proposed terminal layout from [existing snapshots](SNAPSHOTS.md). Keep the old renderer available during evaluation. | At 48 × 14, find rate, errors and age, inspect a preview and return. Preserve EOF, rotation, resizing, terminal cleanup and pipe behavior. |
| 3. Share the measurements | Define one bounded Rust view of source identity, interval, unit, age, collection state and detail references. Adapt log snapshots and [Activity evidence](DESKTOP-ACTIVITY.md) separately. | Give both renderers identical frozen fixtures. Compare displayed values, missing states and targets. Keep independent source revisions and clocks visible. |
| 4. Prove the mixed case | Use the [existing application followers](LOG-SOURCES.md) in one managed collector. Add the browser home and a read-only terminal attachment. | One follower per input. A log burst cannot hide a failed server. A duplicate result counts once. A different execution’s ready event leaves the original problem open. |
| 5. Consolidate entry points | Carry scope through the plugin, legacy links and offline viewer. Replace the switch once the same tasks are reachable. Align the demo, help and docs. | Existing bookmarks, scripts and privacy defaults survive. A file-only user never encounters agent onboarding. A chat stays scoped until explicitly widened. |

Keep the detailed parsers, follower logic, evidence stores and automation contracts. A shared view can read from several stores. Do not copy raw application lines into saved agent history or force every event through a new universal event database.

### Layout test

Give the candidate monitor layouts in rotating order to six developers, including people who rarely use an agent. Use the same data and no feature tour. Ask them to describe the product after ten seconds. Then ask them to find a quiet worker, locate a failed call, judge whether a server recovered, and return to live while new data arrives. Repeat on the other surface. Watch where they look first.

The proposed bar is five of six describing a live monitor in their own words and finding the affected input in 30 seconds on both surfaces. Treat confusion between silence and failure, or timing and causation, as a design defect. Ask which layout they would voluntarily keep open during an ordinary hour of work.

### What waits

Defer cost, loops, Claude Code, session summaries and wasted-work estimates until the home works. Then test each addition with one question. **Which existing source, measurement or investigation does this improve?** Cost can be a measurement, loops a finding, Claude Code a source, sessions a scope and wasted work an investigation. None needs a new home screen.
