# Tell-Tail developer reference

[Return to the user guides](README.md)

## Build and test

Run from the checkout root. The terminal monitor checks use the Python
dependencies in [the dashboard validation guide](TESTING-DASHBOARDS.md).

```sh
cargo fmt --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
cargo build --locked
python3 scripts/check_terminal.py --monitor --alerts
python3 scripts/check_project_terminal.py
python3 scripts/check_backpressure.py
cargo build --release --locked
python3 scripts/benchmark.py
python3 scripts/soak.py --seconds 60
python3 scripts/soak.py --seconds 60 --tui
```

## Integrating and developing

| Guide | What it defines |
| --- | --- |
| [Web frame contract](WEB-FRAMES.md) | Exact field types, optional additions, coverage formulas, validation, compatibility, sequence handling, and bounds |
| [Snapshot API](SNAPSHOTS.md) | Owned snapshots, coalescing notifications, presentation fields, and serialization |
| [Web server](WEB-SERVER.md) | Loopback endpoints, stream limits, access checks, and shutdown |
| [Output isolation](OUTPUT.md) | Bounded output, backpressure, cancellation, and failure handling |
| [Dashboard validation](TESTING-DASHBOARDS.md) | Reproducible automated checks, feature coverage, manual acceptance, and evidence expectations |
| [Broader validation commands](TESTING-0.2.md) | Fuzzing, performance comparisons, packaging, and optional background soaks |
| [Distribution and releases](RELEASING.md) | Build/install artifacts, supported platforms, and publishing procedures |
| [Independent publishing plan](PLAN-INDEPENDENT-PUBLISHING.md) | Move the website, installer and Homebrew publishing out of Ding |
| [Design](DESIGN.md) / [Dependencies](DEPENDENCIES.md) | Visual conventions and dependency choices |

## Monitor design and implementation

The [one-monitor decision](PLAN-ONE-MONITOR.md) and [design contract](DESIGN.md)
describe Watch and Inspect. The [implementation record](PLAN-MONITOR-IMPLEMENTATION.md)
covers the terminal, browser, chat panel, offline evidence and local verification.
The [consolidation plan](PLAN-MONITOR-CONSOLIDATION.md) covers shared navigation,
file followers, browser rendering and the evidence required to retire a reader.
The [coding agent checklist](PLAN-AGENT-SUPPORT.md) and [validation
record](VALIDATION-AGENTS.md) track discovery, reviewed setup and project
scope. The deterministic tests need no agent installation. Optional probes
use real local clients, disposable homes and mock inference. Use
`python scripts/check_agent_clients.py codex codex-tui claude claude-nested pi` for the
individual transports and `python scripts/check_opencode.py` for v2.
On a Mac with a GUI login, `python scripts/check_agent_install.py` builds
an extracted package with a temporary service label and ports, then tests
the picker with Codex, Claude Code and Pi. Run these with the
[terminal test dependencies](TESTING-DASHBOARDS.md).
Use the [documentation migration plan](PLAN-ONE-MONITOR.md#one-path-through-the-docs)
when preparing a new release.

## Plans and historical evidence

The [agento11y release comparison](AGENTO11Y-COMPARISON-2026-12-04.md) records the
tested versions and findings that informed the [five reliability milestones](PLAN-RELIABILITY-ANALYTICS.md).

The [passive MCP watcher plan](PLAN-MCP.md) records the implemented
`tell-tail mcp --open` workflow, supported-source boundaries, implementation
increments, and acceptance checks. Its [local log audit](MCP-LOG-AUDIT-2026-11-12.md)
records the evidence for proceeding. [Implementation validation](VALIDATION-MCP.md)
records measurements and remaining external acceptance work.

[Linux log inputs](PLAN-LINUX-INPUTS.md) defines the proposed journal parser,
native system/user/kernel capture, later kernel-device support, and acceptance
checks. See [current system log support](WORKSPACES.md) for the shipped commands.

[HTTP status monitoring](PLAN-HTTP-STATUS.md) defines access-log and structured
status parsing, independent HTTP metrics, severity policy, bounded storage,
output compatibility, and alerting. It records a proposal.

The [state-machine inventory and implementation plan](PLAN-STATE-MACHINES.md)
maps observable transitions to their owners and tests, starting with dashboard retry behavior.

[Original scope](PLAN.md), [0.2 reliability plan](PLAN-0.2.md), and
[web delivery plan](PLAN-WEB.md) describe milestones and their decisions. Read
them alongside the [changelog](../CHANGELOG.md), not as a list of features that
are necessarily still pending.

The [0.3 release validation](VALIDATION-0.3-RELEASE.md),
[0.2 release validation](VALIDATION-0.2-RELEASE.md),
[0.2 implementation validation](VALIDATION-0.2.md),
[initial validation](VALIDATION.md), and dated records in
[validation/](validation/) apply to the revisions and environments they name.
Later changes need their own appropriate checks. The two 24-hour stdin/NDJSON
and followed-file/metrics soaks are optional background observations, never
release or publication prerequisites; retain results and review actionable
failures separately.
