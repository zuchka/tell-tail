# Changelog

## 0.10.1

Dogfooding & teardown hardening release fixing macOS `kqueue` FD safety, Antigravity queue desync, `mcp-proxy` / `wrap` lifecycle reliability, `doctor` HTTP MCP reporting, and 80-column TUI layout (#54).

- **Direct `rustix` `kqueue` watcher on macOS (`src/ingest/fs_watch.rs`, `src/ingest/watcher.rs`, `src/ingest/sessions/`):**
  - Replaced `notify 7`'s `macos_kqueue` backend on macOS with a direct `rustix::event::kqueue` + `O_EVTONLY` + `EVFILT_USER` non-recursive watcher, preventing `NOTE_LINK` recursive `WalkDir` FD escalation under stock macOS `ulimit -n 256` and removing `notify`/`kqueue`/`walkdir` from macOS builds (`[target.'cfg(not(target_os = "macos"))'.dependencies]`).
  - Added immediate dead-inode eviction and atomic rebinding on `DELETE`/`RENAME`/`REVOKE`, inode-aware watch sync, transient parent-directory recovery (`mv logs logs.old && mkdir logs`), strict watch-before-drain ordering (eliminating `open(O_CREAT)`/`write()` races), up-front FIFO rejection (`tt tail <fifo>`), and prompt shutdown checks during cold-start session/SQLite backfills.
- **Antigravity transcript alignment & read-only DB init safety (`src/ingest/sessions/antigravity.rs`, `src/store/mod.rs`):**
  - Prevented `pending_queue` desync on aborted/failed/canceled `PLANNER_RESPONSE` turns, failed pending calls cleanly on `ERROR_MESSAGE`, and drained interrupted turns as `Cancelled` on `USER_INPUT`/`PLANNER_RESPONSE` with zero ghost `Running` rows.
  - Updated `Store::open_default_read_only` (`open_read_only_if_initialized`) to treat 0-byte or pre-schema initializing `events.sqlite3` files as absent instead of returning `no such table: events`.
- **`mcp-proxy`, `wrap`, and `doctor` hardening (`src/ingest/mcp_proxy.rs`, `src/ingest/wrap.rs`, `src/setup/mod.rs`, `opencode.rs`, `hermes.rs`):**
  - Registered `SIGINT`/`SIGTERM` handlers synchronously before child spawn in both `mcp-proxy` and `wrap`, upserted `lifecycle:start` on `notifications/initialized`, flushed `lifecycle:exit` as `Cancelled` (with `exit_code: None` so clean host `SIGTERM` teardown never pollutes `tt query --exit-nonzero`), and flushed live multiline stderr errors after 150 ms while MCP servers or wrapped commands stay running.
  - Added accurate stdio vs. HTTP/URL MCP server counts across JSON, Codex TOML, OpenCode, and Hermes configs in `tt doctor`, printed the resolved binary path in `tt mcp-wrap`, and returned actionable guidance when attempting to stdio-wrap HTTP/HTTPS MCP entries.
- **80-column TUI & CLI polish (`src/tui/render.rs`, `src/main.rs`):**
  - Raised the side-by-side split breakpoint from 80 to 96 columns so 80-col panes keep full-width Stream summaries, budgeted header left spans so `● LIVE` / `❚❚ FROZEN` never clips off-screen with multiple filters active, always reserved `q Quit` in the footer, and omitted duplicate `source_name == tool_name` labels in Inspect and `tt inspect`.

## 0.10.0

Adaptive TUI/Web themes, universal all-projects mode (`tt -a`), broad-directory safety, agent-ergonomic cross-layer querying, bounded inspection, honest freshness metadata, and a bundled Agent Skill (`skills/tell-tail/SKILL.md`).

- **Universal `tt -a`, broad-dir safety & adaptive TUI/Web themes (#51):**
  - Added `tt -a` (`--all` / `--all-projects`) shorthand for watching all coding agents from anywhere without crawling cwd for `.log` files, plus automatic broad/TCC directory guards (`$HOME`, `/`, `~/Desktop`, `~/Documents`, `~/Downloads`, `~/Library/**`, Apple bundles, child `.git` repos) and BFS log discovery.
  - Added OSC 11 terminal background auto-detection (`--theme auto`), Ding Alabaster light mode, 7 curated `--theme` / `TT_THEME` presets (`auto`, `dark`, `light`, `catppuccin`, `gruvbox`, `tokyo-night`, `ansi`) with WCAG AA 4.5:1 selected-row contrast and live `t` cycling, plus refreshed Web UI light mode that persists across reloads and hardened scoped `--add`.
- **Cross-layer `tt query` surface (`src/cli.rs`, `src/store/mod.rs`, `src/main.rs`):**
  - Added `--around <SEQ>` + `--window <DURATION>` (default `30s`) backed by symmetric anchor-centered selection (`Store::query_around`) so post-failure log bursts never evict the anchor event or pre-failure causal edits.
  - Added `--kind <agent|mcp|log|process>`, `--exclude-source`, `--session` (indexed via `idx_events_session_ts`), `--after-seq <SEQ>` (strict ascending `seq` cursor order), and `--include-self`.
  - Aligned `tt query --project <DIR>` with `tt watch` / `--web` to include unscoped Desktop MCP events (`project_id IS NULL`) when MCP is in scope, and validated explicit `--project` paths strictly as existing directories instead of silently widening to all projects.
- **Ingest-time self-noise classification (`events.self_inspection`):** Classifies pure read-only `tt query`/`tt inspect`/`tt doctor` agent shell commands once at ingest strictly on `BlobKind::Command` (handling multiline scripts, comments, `cd`/env/`set -o pipefail` prefixes, read-only downstream pipes like `| jq`, harmless `/dev/null` and `2>&1` redirects, quoted `sh/bash/zsh -c`, and Codex space-joined `bash -lc`), filtering successful self-calls in SQL (`self_inspection = 0 OR verdict IN ('failed', 'denied')`) with exact `LIMIT`, zero overscan starvation, read-only schema sniffing for unmigrated DBs, and zero hiding of failed/denied self-queries, side-effecting pipes/redirects (`| xargs`, `> file`), or non-shell tools like `Grep: tt query`.
- **Token-safe `tt inspect --max-bytes` & compact JSON (`src/event.rs`, `src/main.rs`):** Added UTF-8- and line-aware 35/65 head+tail blob truncation on `tt inspect --max-bytes <N>`, omitted unset (`null`) optional fields on `Event` and `EventDetail` JSON across `query`/`inspect`/`tail`/`--web`, and auto-compacted `tt query --json` / `tt inspect --json` when stdout is not a TTY.
- **Freshness metadata & lock-free IPC `Ping` (`src/ipc/mod.rs`, `src/store/mod.rs`):** Added a strictly read-only `store` block (`db_exists`, `daemon_running`, `latest_seq`, `latest_received_ms` via `MAX(received_ms)` on `idx_events_received`, `latest_age_ms`) to `tt query --json`, gated UDS pings to `--json` only (`100ms` timeout), and served `Request::Ping` from lock-free `Store::ping_health()` (eliminating `COUNT(*)` reader-lock contention while staying wire-compatible).
- **Bundled Agent Skill (`skills/tell-tail/SKILL.md`):** Concise skill guiding coding agents on when (and when not) to query `tt` across context boundaries.

## 0.9.0

Zero-mutation passive monitoring for **OpenCode**, **Hermes**, and **Pi**—bringing
Tell-Tail to 8 auto-discovered coding agent harnesses—backed by a shared read-only
SQLite WAL watcher, a multiplexed lazy JSONL session watcher, and living adapter
specifications.

- **OpenCode adapter (`src/ingest/sessions/opencode.rs`):** Auto-discovers
  OpenCode's read-only SQLite WAL store (`~/.local/share/opencode/opencode.db`,
  `XDG_DATA_HOME`, `OPENCODE_DB`, and channel-scoped `opencode-*.db` files) with
  `immutable=0` + `query_only=ON`, streaming `pending` → `running` → terminal
  transitions, real diffs (`edit`, `apply_patch`), MCP tool calls, subagent links,
  and linked-worktree scoping (`docs/specs/opencode.md`).
- **Hermes Agent adapter (`src/ingest/sessions/hermes.rs`):** Auto-discovers
  default and multi-profile Hermes Agent SQLite WAL databases
  (`~/.hermes/state.db`, `HERMES_HOME`, `~/.hermes/profiles/*/state.db`, and
  `HERMES_STATE_DB`) read-only, streaming `terminal`, `execute_code`, file edits,
  `delegate_task` child runs, MCP tool calls, and linked-worktree scoping
  (`docs/specs/hermes.md`).
- **Pi coding agent adapter (`src/ingest/sessions/pi.rs`):** Auto-discovers Pi
  v3 tree-JSONL sessions (`~/.pi/agent/sessions/`, `PI_CODING_AGENT_DIR`,
  `PI_CODING_AGENT_SESSION_DIR`, and `<agentDir>/settings.json` `"sessionDir"`
  validated via `O_NOFOLLOW`), covering all 8 built-in tools (including multi-edit
  + native `details.patch` unified diffs), interactive `!`/`!!` `bashExecution`,
  `codemode` + `nestedCalls.calls[]` children, `tool_search`, MCP tools, `/fork`
  ancestor replay guarding, and native `tt mcp-wrap` / `tt uninstall` / `tt doctor`
  support for `~/.pi/agent/mcp.json` (`docs/specs/pi.md`).
- **Shared SQLite & multiplexed JSONL watchers (`sqlite_watch.rs`, `sessions/mod.rs`):**
  Consolidates Cursor `state.vscdb`, OpenCode, and Hermes onto one shared
  read-only SQLite WAL watcher and multiplexes all 5 JSONL session parsers (Codex,
  Claude, Antigravity, Cursor transcripts, Pi) onto one lazy OS watcher (`0` FDs
  when dormant, well inside stock macOS `ulimit -n 256` with zero idle session
  handles and zero new Cargo dependencies).
- **Living agent adapter contract (`docs/specs/AGENT_ADAPTER_SPEC.md`):**
  Establishes a reusable spec template and per-agent living specs covering passive
  discovery, FD/symlink safety, canonical verdicts, secret scrubbing, and
  end-to-end verification across all 8 agent harnesses.

## 0.8.1

TUI v2 visual polish and end-to-end teardown hardening across watchers, IPC,
secret scrubbing, SQLite, CLI lifecycle, and the local Web UI.

- **Responsive TUI v2 activity histogram & semantic source colors:** Upgrades
  the `ACTIVITY` strip to a full-width 2-row Unicode histogram with a time axis
  on desktop panes (auto-collapsing on compact panes), adds a grouped Sources
  bar (`Agents | MCP | Logs | Procs`) with semantic color families and full
  `NO_COLOR` fallback, follows live-head events at row 0 while `LIVE`, and adds
  rounded pane borders, tinted unified diff lines, Amber `[REDACTED:*]` chips,
  and a keycap footer.
- **Watcher, scoping & IPC hardening:** Enforces single-primary passive agent
  watchers across concurrent windows, fixes non-git subdirectory and custom
  worktree scoping (including Linux `/tmp` and `0711` Cursor slug walks),
  prevents persistent UDS socket binding in `--ephemeral` mode, adds UDS write
  timeouts, deduplicates logs across `>16`-file churn, and guards the Linux
  inotify zero-recheck window.
- **Scrubber & MCP proxy security:** Closes recall gaps across YAML secrets,
  CLI flags, cookies, `curl -u`, multi-slash Base64 tokens, and JSON-escaped
  PEM keys while preventing over-redaction; validates `Origin` and fails
  pending RPCs cleanly on non-JSON HTTP errors in `tt mcp-proxy`.
- **SQLite, CLI & Web UI fixes:** Opens SQLite strictly read-only in
  `tt doctor` and `tt query`, adds call-lookup indexes and batch `cwd` caching,
  fixes zero-drop `tt tail` catch-up and persistent `SIGINT`/`SIGTERM` handling,
  kills full process groups cleanly in `tt wrap`, unwraps wrapped MCP configs
  in `tt uninstall`, and fixes Web UI keyboard accessibility, SSE sorting/status,
  and `j`/`k` navigation.

## 0.8.0

Clean-room architecture rewrite shipping as the single `tt` binary. Replaces
0.7.0's 9 fragmented stores, 7 browser apps, interactive setup picker, and
unauthenticated loopback listener with one hardened local flight recorder.

- **Single `tt` binary & composable CLI:** Bare `tt` or `tt .` launches the
  responsive Watch TUI. Composable subcommands cover `tt tail`, `tt query`
  (SQLite FTS5), `tt inspect`, `tt mcp-proxy`, `tt mcp-wrap`, `tt wrap`,
  `tt setup claude`, `tt uninstall`, `tt doctor`, and `tt demo`.
- **Zero-mutation passive agent watchers:** Auto-discovers Codex CLI & Desktop
  (`~/.codex/sessions/`), Claude Code & Claude Desktop Code (`~/.claude/projects/`,
  nested subagents, worktrees, and Code manifests), Antigravity Desktop / IDE /
  `agy` CLI (`~/.gemini/antigravity*/brain/`), Cursor IDE (`state.vscdb` read-only
  `O(log N)` tailing + `agent-transcripts/`), and up to 16 project `.log` files—all
  under bounded `kqueue` budgets safe for stock macOS `ulimit -n 256` with zero
  idle open file descriptors.
- **Scrub, don't amputate:** Captures real multiline shell commands, colored
  unified diffs, MCP JSON-RPC arguments/responses/latency, live `tt wrap`
  output, and multiline stack traces—deterministically scrubbed across 6 stages
  (PEM keys, URL passwords, Auth/Cookie headers, sensitive keys & CLI flags, 38 token prefixes,
  and Shannon high-entropy Base64) before hitting SQLite or clipboard (`y`).
- **1 SQLite WAL + FTS5 store & real local security:** 7-day / 256 MiB
  `0600` archive (`--ephemeral` `:memory:` supported), `0600` Unix domain socket
  IPC (zero open TCP ports by default), and fail-closed `--web` on ephemeral
  `127.0.0.1:0` with a 30s single-use 256-bit `/auth` token exchanged into an
  `HttpOnly; SameSite=Strict` cookie and zero mutating HTTP endpoints.
- **Universal MCP proxy & process wrapper:** `tt mcp-proxy` / `tt mcp-wrap` tap
  stdio and local Streamable-HTTP MCP servers with key-scoped reversible config
  edits; `tt wrap -- <cmd>` streams live output every 250 ms without breaking
  stdout/stderr passthrough.

**Upgrading from 0.7.0:** The installed executable is now `tt` (no `tell-tail`
symlink). Codex OTLP exporters, background login services, and the v0.7 Codex
desktop plugin are no longer required.

## 0.7.0

Tell-Tail is `tail -f` for agents. Run `tell-tail .` to watch your agents’
tool calls alongside your app logs. Select a failed call and press Enter
to inspect the result while collection continues. Esc goes back to the
frozen minute. Space catches up.

- **Coding agents.** Review Codex, Claude Code CLI and Pi live capture
  on macOS. Read saved Pi sessions or connect to an existing authenticated
  OpenCode v2 service. Cursor and Grok Build hooks are experimental.
  [Client coverage](docs/VALIDATION-AGENTS.md#integration-result)
- **Project picker.** Run `tell-tail .` to select several logs and supported
  desktop sources. The next run resumes the saved list. Press `s` in live
  project Watch to scan again or change settings. On macOS, review and
  apply Codex tool monitoring, command inspection and local history in
  the same picker. Capture across chats and writing history require opt-in.
- **One live monitor.** Try `tell-tail --demo` or follow a file with
  `tell-tail app.log`. Start in a 48 × 14 terminal pane, resize to
  80 × 24 or open `tell-tail app.log --open` for the same time strips and
  evidence in a browser. A single input gets the full width.
- **Multiple sources.** Press `a` in live terminal Watch or use
  `--add-source worker.log`. Choose Sources in the browser. Pause a file
  independently of freezing the display. Use `--attach PORT` for a read-only
  terminal view of a running local collector.
- **Find activity.** On an AI collector, search a frozen minute or all
  retained observations. Inspect tool results, matching server recoveries,
  reliability counts and incident exports in place. Use the time selector
  for saved history and unmatched imports.
- **More reliable evidence.** Keep the selected record across updates,
  distinguish tool verdicts from host completion and require a strictly
  later Ready from the same run before reporting MCP recovery.

**Upgrading from 0.6.0.** Existing log, activity, MCP and reliability
bookmarks still work. Use `--output web --open` for stdin or the log demo.
Upgrading a managed collector restarts it and clears in-memory activity.
Saved history remains on disk. Capture and persistence remain opt-in.

## 0.6.0

Open `tell-tail ai --demo --open` to explore AI Activity with synthetic data.
In **Tools & MCP → Reliability**, select a tool or server, then select a count
to inspect the records that produced it.

1. **Tool and server reliability.** Inspect execution failures, reported tool
   errors, nonzero exits and missing evidence separately. Each rate opens both
   its numerator and denominator. Select p50 or p95 to see the ranked call,
   or an MCP recovery to see the ready event that qualified it.
2. **Saved history.** Preview the normalized fields with `tell-tail history preview`
   and opt into a private SQLite archive. The default limits are seven days and
   100 MiB. Reopen a saved count at its committed revision after a restart.
   An expired link reports that its evidence has aged out.
3. **Read-only collection doctor.** Run `tell-tail doctor` to see which sources
   were discovered, whether the receiver is reachable, when it last accepted
   each signal, and where the archive has gaps. Use `--json` for scripts.
   Diagnosis leaves collector and client settings untouched.
4. **Execution highlights and offline investigations.** Jump to the first
   evidenced failure, slowest timed call, collection gap or qualifying recovery.
   Preview and export a frozen investigation, then run
   `tell-tail incident open <file>` to follow the same records, ranks and
   witnesses offline.
5. **Workspace context and Codex CLI history.** Register project roots and
   aliases, distinguish worktrees, and preview or import selected rollout files.
   A verified exporter/CLI match counts once and retains both sources.
   Ambiguous observations can be inspected in **Unmatched imports**. Native
   witnesses identify the input revision and byte offsets.

**Upgrading from 0.5.0.** Use `tell-tail ai --open` for AI Activity.
The former `desktop` command now follows operating-system logs on macOS
and systemd Linux. `tell-tail mcp` opens focused MCP diagnostics.
History and workspace attribution are opt-in. Codex CLI import is retrospective.
Source builds require Rust 1.89 or later and bundle SQLite 3.54.1.

## 0.5.0

- Add unified application log sources to the desktop/plugin dashboard: add, edit,
  pause, resume and remove files from Logs or AI Activity → Sources. Reuse the
  original parser/follower, charts, error previews and diagnostics per source.
- Persist managed source settings privately across collector restarts; bound source
  counts and protect mutations with same-origin checks. Preserve automatic desktop
  metadata-only capture and all existing file/stdin CLI behavior.

- Unify Logs and AI Activity under Tell-Tail with a shared workspace switch,
  branding and appearance. File/stdin launches keep the original Logs dashboard;
  desktop collectors provide real aggregate log metrics through the same follower.
- Preserve file/stdin parsers, counters, charts, recent errors and APIs. Desktop
  metrics remain metadata-only. Inactive AI Activity offers explicit setup guidance;
  navigating there does not start desktop discovery or change tracing settings.

- Add `desktop` mode: an allowlisted general desktop event adapter and a unified
  Activity workspace for ChatGPT and Codex, alongside Tools & MCP, Problems and
  Sources. Include a time navigator, frozen evidence inspector, retained-history
  filters, themes, responsive layout and isolated synthetic demo.
- Add bounded activity projections, revision/source history, metadata-only API
  and watermark SSE; preserve the existing MCP command and APIs.
- New managed collectors open Activity. Upgrade migrates owned MCP launch
  definitions; rollback and failed activation restore the executable and command.

- Add managed collector upgrade, rollback, and uninstall commands. Preserve
  credentials and client settings during replacement, recover failed activation,
  and retain user-added files during removal.

- Capture Codex OTLP tool results across hosted provider namespaces, with automatic
  observed-plugin filters and a compact inspectable call table. Default capture retains diagnostic metadata.
- Add macOS `tracing enable/status/disable` for an owned exporter and persistent
  login service. Preserve unrelated config and refuse existing/edited exporters.
- Add opt-in local call inspection for chat and turn context, bounded command inputs,
  nested tool dispatches, process exit codes and failure excerpts.
- Package the Apple Silicon desktop plugin 0.3.0 with onboarding, a privacy policy,
  a local marketplace ZIP and a standalone directory ZIP.
- Reserve `tracing` for service management; use `./tracing` or `-- tracing` to
  monitor a file with that name.

## 0.4.0

- Add `tell-tail mcp --open`: passive macOS Codex/Claude Desktop log discovery,
  bounded multi-file following, scoped failure/recovery groups, Claude mirror
  deduplication, and an embedded searchable timeline with safe evidence details.
- MCP mode includes text/NDJSON output, explicit source directories, one-shot
  inspection, and a synthetic `mcp --demo --open` replay. No client configuration
  changes or server calls are required. Raw payloads and execution IDs are omitted.
- Reserve the first positional argument `mcp` for diagnostics; files named `mcp`
  remain accessible as `./mcp` or after `--`.

## 0.3.0

- Broaden automatic severity recognition to common JSON keys, logfmt, Python
  console prefixes, bounded ANSI SGR colors, and syslog priority headers.
- Add explicit Pino/Python/OpenTelemetry/Serilog JSON profiles, bounded nested
  JSON object paths, and Docker/CRI capture envelopes. Fragment reconstruction
  remains out of scope; physical-record counting is unchanged.
- Add session parser evidence and corrective hints to both dashboards without
  changing CLI JSON schema 2 or webhook/Prometheus/text payloads.
- Automatic JSON classification now leaves conflicting severity fields unknown.
  Use `--level-field level` to retain the earlier exact-key selection. Previously
  unknown formats may now affect severity counts and configured alert thresholds.

- Both dashboards show rolling severity recognition coverage, completed-second
  warning/error histories, and time since the last complete record and error.
  The web view explains unknown records and compares two completed 30-second
  error intervals. Activity ages freeze with displayed snapshots.
- Added waiting guidance for new file records, missing files, and partial lines.
- `--demo` runs a bounded offline synthetic stream through normal ingestion,
  cycling through mixed-format activity, warnings, errors, silence, and recovery.
  Intentional numeric/conflicting-field unknowns demonstrate parsing hints;
  profile, field/path, and envelope flags select matching built-in samples.
- Installation-first onboarding includes practical recipes and clearly separates
  published 0.2.0 commands from features available only in the source checkout.
- Web schema 1 gains additive `severity_history` and `activity` fields. CLI JSON
  schema 2, Prometheus metrics, and webhook payloads remain unchanged.

- Dashboard restoration now preserves manual-retry states and coalesces reconnects.
- File rotation keeps read position and replacement ownership with the open file,
  including draining unread data when a followed path disappears.
- Web serving, retained EOF, and bounded shutdown have explicit lifecycle states;
  publisher failures remain distinct from input failures.

## 0.2.0 (2026-10-28)

### Added

- `--apple-unified` streams macOS unified logs directly, without a shell pipeline
  or `jq`. `--format apple-unified` parses saved NDJSON captures on macOS/Linux,
  maps Apple's message types, and excludes stream metadata from entry counts.
- `--output web` serves an embedded local metrics dashboard over SSE, with exact
  counters, rolling rates, severity counts, completed-second history, diagnostics,
  freeze/resume, and connection status. `--open` launches the default browser;
  `--web-port` optionally selects a fixed loopback port. EOF retains final stdin
  metrics until Ctrl+C. Web support is default-enabled and can be omitted with
  `--no-default-features`; CLI JSON schema 2 is unchanged.
- Optional `--alert-error-percent` and `--alert-webhook` send a fixed JSON payload
  with a custom message when the rolling error percentage meets a threshold.
  Minimum samples, breach suppression, and cooldown limit noise. HTTP(S) delivery
  uses bounded state, request deadlines, and prompt cancellation; failures are
  best effort and do not stop ingestion. See the README for payload and options.
- Threshold webhooks also send one `error_threshold_recovered` notification when
  an eligible rolling window falls below the threshold after a queued breach.
  Recovery bypasses breach cooldown, uses a separate message, and requires the
  same minimum sample size. Empty windows and shutdown do not signal recovery.
- `--slack` formats breach and recovery notifications for a Slack incoming
  webhook, including the message, window statistics, source, and session. Use it
  with `--alert-webhook` and `--alert-error-percent`; no formatting relay is needed.
- `--discord` sends breach and recovery embeds directly to a Discord incoming
  webhook, including the full custom message and window statistics, with mentions
  disabled. Use with `--alert-webhook` and `--alert-error-percent` instead of `--slack`.

### Changed

- JSON reports now use `schema_version: 2`. Consumers that validate the schema
  version must explicitly accept version 2. Existing fields remain and
  `window.resolution_seconds` is added with value 0.1.
- Rolling windows now retain the requested duration plus less than 100 ms of
  older data, using exact integer counts in 100 ms buckets. Previously a window
  included the current partial second and W-1 preceding seconds, causing short
  windows to reset at each whole-second boundary. Use `observed_seconds` for the
  actual covered duration. Cumulative counts and ratio denominators are unchanged.
- Prometheus metric names, labels, and types remain unchanged; its window ratios
  and observed-duration gauge follow the new window coverage.
- Stdin accepts regular files, pipes, stream sockets, and `/dev/null`. Other
  devices and datagram sockets fail immediately instead of risking a blocked read.

### Fixed

- Unpaired Unicode surrogate escapes in ignored JSON fields now count as parse
  failures. Valid escaped pairs and large numbers in ignored fields still work.

- Stdout status flags are preserved. A bounded helper isolates blocked writes;
  metrics-file output does not initialize stdout.
- A complete stdout report/frame has a two-second deadline. Shutdown, terminal
  cleanup, and runtime diagnostic writes have bounded waits. Output errors return
  status 1 even when shutdown was requested by a signal.
- Fullscreen initialization no longer waits for a cursor-position reply.

- Compact dashboards now expose unknown counts and parse failures.

### Validation and operations

- Added classification fixtures, generated properties, isolated sanitizer fuzz
  targets, exact-count/resource soak tooling, and paired throughput benchmarks.
- Added output compatibility checks, terminal freshness observation, dependency
  auditing, clean-package installation, and separate fast/extended CI tiers.
- Added Linux service and troubleshooting examples. Release-duration and paired
  performance gates remain open; see `docs/VALIDATION-0.2.md`.
