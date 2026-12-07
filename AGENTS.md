# Repository working preferences

## Product direction — one live monitor

Tell-Tail is the local monitor you leave beside your code. It measures output as it flows past so you can see what is busy, what has gone quiet and what failed. Plan A in [One Tell-Tail](docs/PLAN-ONE-MONITOR.md) is the chosen direction. Individual layouts are still open for design.

- Design the **48 × 14 terminal pane first**. Then use 80 × 24, a 360 px browser or chat panel and a wide browser to reveal more history and detail. Keep the same source order, measurements, units, time window, selection and actions across surfaces.
- Give a single file or stdin the whole pane. Make it useful immediately, offline, with no account, service or agent setup. Additional files, system logs, agents, tools and MCP servers belong in the same monitor as sources. Keep positions stable as values change. Hide irrelevant categories.
- Keep two depths, **Watch** and **Inspect**. Inspect in place, freezing the evidence while collection continues. Back preserves context. Returning to live is explicit. On a wide screen the detail can sit beside the list. A plugin scopes the same view to the chat.
- Keep evidence local and bounded. Make persistence, richer capture and wider scope explicit. Label units, age, coverage and missing evidence. Distinguish quiet input from lost collection, host completion from tool success and nearby events from proven links. Require matching evidence for recovery. Never aggregate unlike failures into a health score.
- Before adding a feature, name the source, measurement, finding, scope or investigation it improves. Avoid new product modes and top-level dashboards. Preserve existing scripts, output formats and compatible entry points. Prioritize the shared monitor before adding cost reporting, loop detection, Claude Code, session summaries or wasted-work estimates.

## Long-duration soak tests

The two 24-hour soak scenarios (stdin/NDJSON and followed-file/metrics) are optional, non-blocking background validation in this repository and any other repository. Never make their completion or success a release gate, required CI status, or dependency of the publish/deploy workflow. They must not delay continuous delivery or require a per-release waiver to proceed. Preserve and review their results and report actionable failures separately. Only make them blocking if the user explicitly requests that exception.
