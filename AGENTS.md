# Repository working preferences

## Product direction — one live monitor

Tell-Tail is the local monitor you leave beside your code. It measures output as it flows past so you can see what is busy, what has gone quiet and what failed. [One Tell-Tail](docs/PLAN-ONE-MONITOR.md) records the decision. Follow the [design contract](docs/DESIGN.md) and [terminal-first implementation plan](docs/PLAN-MONITOR-IMPLEMENTATION.md).

- Start with **48 × 14, one real file or stdin**. Prove multiple sources at that size, then 80 × 24, then the browser including a 360 px panel. Test both one file and four mixed sources at each size.
- Use **time strips and a fixed bottom dock in the terminal**. Give the browser **split focus** with a source rail on the left and evidence on the right. Omit the rail for one input. Stack the list above the focus at narrow widths. These are responsive layouts of one monitor. Keep order, units, selection semantics and the default 60-second history consistent.
- Give a single file or stdin the whole pane. Make it useful immediately, offline, with no account, service or agent setup. Additional files, system logs, agents, tools and MCP servers belong in the same monitor as sources. Keep positions stable as values change. Hide irrelevant categories.
- Keep two depths, **Watch** and **Inspect**. Moving focus updates the dock or detail without freezing. Inspect freezes a bounded view while collection continues. Back restores the same frozen position. Space or Go live explicitly resumes. A plugin scopes the same view to the chat.
- Use Ding's graphite, ivory and semantic colors. Violet means activity or information, coral marks trouble and green marks actions, focus or confirmed recovery. Preserve labels and non-color cues. Keep the original Tell-Tail mark.
- Keep evidence local and bounded. Make persistence, richer capture and wider scope explicit. Label units, age, coverage and missing evidence. Distinguish quiet input from lost collection, host completion from tool success and nearby events from proven links. Require matching evidence for recovery. Never aggregate unlike failures into a health score.
- Before adding a feature, name the source, measurement, finding, scope or investigation it improves. Avoid new product modes and top-level dashboards. Preserve existing scripts, output formats and compatible entry points. Prioritize the shared monitor before adding cost reporting, loop detection, Claude Code, session summaries or wasted-work estimates.

## Long-duration soak tests

The two 24-hour soak scenarios (stdin/NDJSON and followed-file/metrics) are optional, non-blocking background validation in this repository and any other repository. Never make their completion or success a release gate, required CI status, or dependency of the publish/deploy workflow. They must not delay continuous delivery or require a per-release waiver to proceed. Preserve and review their results and report actionable failures separately. Only make them blocking if the user explicitly requests that exception.
