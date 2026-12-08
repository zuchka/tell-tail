# Tell-Tail

**See what’s busy, what’s gone quiet and what failed.**

Tell-Tail is a live, local monitor for logs, AI tool calls and MCP servers.
Follow a file or watch a command’s output in the terminal. Open the local
browser dashboard to inspect recent errors, find a slow tool call or check
whether an MCP server recovered.

It’s free, open source and runs on your machine. You can monitor logs offline
without an account, background service or AI assistant.

[Install](#install-and-try-it) · [Logs](#watch-your-own-logs) · [AI Activity](#ai-activity) · [MCP diagnostics](#mcp-diagnostics) · [Webhooks](#webhook-alerts) · [Documentation](https://tell-tail.dev/docs/) · [Website](https://tell-tail.dev/)

## Install and try it

On macOS 14 or later (Apple Silicon) or Linux (x86_64 or ARM64), install
Tell-Tail and start a synthetic log stream in your terminal.

```sh
curl -fsSL https://tell-tail.dev/install.sh | bash
export PATH="$HOME/.local/bin:$PATH"
tell-tail --demo --window 5
```

Watch the warning count rise. About 16 seconds in, errors start appearing.
The stream goes quiet for six seconds, then starts up again. Press **Space**
to freeze the display while counting continues, **?** for help or **q** to quit.

To try the [AI Activity demo](#ai-activity), run `tell-tail ai --demo --open`.
Both demos use synthetic data and read none of your logs.

<a id="built-in-demo"></a>
<details>
<summary>Try the log demo in your browser</summary>

```sh
tell-tail --demo --window 5 --output web --open
```

Look for an upstream timeout under **Recent errors**. The error count jumps
while throughput holds steady. Then both charts drop to zero.
The five-second window makes the changes easy to see, and the
charts keep the last 60 completed seconds. Press **Ctrl+C** in the terminal
to stop the demo.

<img src="docs/design/log-demo-charts.png" width="590" alt="Synthetic log demo showing a rise in warnings and errors, six seconds without records and a return to steady throughput">

[Walk through the demo](docs/DEMO.md)

</details>

<details>
<summary>Install with Homebrew, Cargo or a native download</summary>

With Homebrew, run `brew install ding-labs/tap/tell-tail`. To upgrade, run
`brew upgrade ding-labs/tap/tell-tail`.

With Rust 1.89 or later, run `cargo install tell-tail --locked` to install
from [crates.io](https://crates.io/crates/tell-tail).

[GitHub Releases](https://github.com/zuchka/tell-tail/releases/latest) has
native binaries with the browser dashboard built in. Check `tell-tail --version`
if you have more than one copy installed. These examples use Tell-Tail 0.6.0.

</details>

## Watch your own logs

Replace `app.log` or `my-app` with your own file or command.

| What to watch | Command |
| --- | --- |
| New lines in a file | `tell-tail app.log` |
| Output and errors from a process | `my-app 2>&1 \| tell-tail` |
| The same file in your browser | `tell-tail app.log --output web --open` |

File monitoring starts at the end. Add `--from start` to include existing
lines, or run `tell-tail app.log --once` for a final report.

Watch the last minute of throughput, warnings and errors. **Last record**
tells you how long it’s been since a complete line arrived. If the stream
goes quiet, check the input state to see whether Tell-Tail is still reading
or waiting for a file.

In a terminal at least 60 columns wide and 20 rows tall, use **↑** and **↓**
to freeze and scroll through recent errors. Press **f** to show only fatal
entries. Tell-Tail keeps up to 20 error and fatal previews in memory, each
capped at 512 bytes. [How to read a live stream](docs/MONITORING.md)

### Desktop system logs

Run `tell-tail desktop` in the terminal or
`tell-tail desktop --open` in the browser. Tell-Tail follows Apple Unified Logs
on macOS and the system journal on Linux with systemd. Linux requires
`journalctl` and permission to read the journal.
[System log setup](docs/OPERATIONS.md#desktop-system-logs)

## AI Activity

See which tools your assistant ran, how long each call took and what failed.
Try it in your browser with synthetic calls and MCP events.

```sh
tell-tail ai --demo --open
```

Select **demo-deploy · status**. The call failed after **194 ms**. Choose
**Show calls in this execution** to see what else ran. The view stays still
while collection continues. Choose **Return to live** to catch up or press
**Ctrl+C** in the terminal to stop the demo.

![AI Activity demo with the failed demo-deploy call selected and its duration and outcome in the inspector](docs/design/ai-demo-failed-call.png)

On macOS, run `tell-tail ai --open` to watch supported Codex Desktop events
and MCP logs from Codex Desktop and Claude Desktop. To follow your app in
the same browser dashboard, choose [Logs → Manage sources](docs/LOG-SOURCES.md#add-and-inspect-a-file).
Live Codex tool results require [tracing](#tool-call-tracing).

### Tool-call tracing

On macOS, `tell-tail tracing enable` configures Codex to send tool results
to a local collector that starts at login. Restart Codex once, run a tool,
then use `tell-tail tracing status` to find the dashboard and `tell-tail doctor`
to check that results are arriving. [Setup and removal](docs/PLUGIN-TRACING.md#persistent-macos-setup) · [Desktop plugin](docs/PLUGIN-TRACING.md#install-the-desktop-plugin)

By default, tracing keeps result metadata in memory. Codex can report
a completed tool call even when the command it ran exits with an error. To see the
command, exit code and available failure output, opt into
[local call inspection](docs/PLUGIN-TRACING.md#local-call-inspection) separately.

### MCP diagnostics

Run `tell-tail mcp --open` to watch existing MCP logs without changing server
settings or enabling tracing. On macOS, Tell-Tail finds supported desktop
logs automatically. On Linux, [specify a supported log directory](docs/MCP.md#cli-options).
Try a synthetic failure and recovery on either platform with
`tell-tail mcp --demo --open`.

A quiet server log alone can’t tell you whether the server recovered.
Tell-Tail looks for a **ready** event from the same client, server and
execution as the failure. [How MCP diagnostics work](docs/MCP.md)

### Investigate a failure

In [Tools & MCP → Reliability](docs/DESKTOP-ACTIVITY.md#investigate-reliability),
select a failure count to see the calls behind it. Select **p95** to see
which call set the 95th percentile for duration.

- **Missing results?** [Check collection](docs/DESKTOP-ACTIVITY.md#diagnose-collection-with-doctor) with `tell-tail doctor`. It leaves your settings alone.
- **Need history after a restart?** Run `tell-tail history preview` to review what [optional local history](docs/DESKTOP-ACTIVITY.md#saved-reliability-history) saves. You can also [import a Codex CLI session](docs/DESKTOP-ACTIVITY.md#workspace-context-and-codex-cli-history).
- **Revisiting an incident?** Choose **Investigate → Preview incident export → Save selected incident**. [Reopen it offline](docs/DESKTOP-ACTIVITY.md#save-and-reopen-a-frozen-incident) with `tell-tail incident open tell-tail-incident.json`.

## Everyday workflows

Tell-Tail recognizes common text, JSON, logfmt and syslog records. For
scripts, use plain text, NDJSON or Prometheus metrics. The local web server
also exposes [JSON snapshots and a live event stream](docs/WEB-SERVER.md#routes-and-events).

Alerts are off by default. Configure a webhook to hear when the error
percentage reaches your threshold and when it drops back below it.
Notifications include the source name and aggregate counts. Raw log lines
stay local.

<details>
<summary>Follow a worker, scan a capture or choose a log format</summary>

```sh
# Watch a service while deploying or debugging it
tell-tail app.log --window 10 --output web --open

# Observe a Python worker with unbuffered stdout and stderr
python3 -u worker.py 2>&1 | tell-tail

# Read JSON logs whose string severity lives in a different top-level field
tell-tail worker.ndjson --level-field severity

# Review a completed capture and print its final counts
tell-tail capture.ndjson --once
```

Tell-Tail measures records as they arrive. If your program buffers output,
configure it to flush promptly. When you scan an old file, the rate shows
how fast Tell-Tail reads it.

## Log formats with minimal setup

Tell-Tail recognizes common JSON severity fields, logfmt key/value records,
Python-style console prefixes, timestamped/colored levels, and syslog priority
headers automatically. Recognition runs per record, so supported styles can mix.

```sh
my-app 2>&1 | tell-tail --output web --open
# An explicit numeric convention needs just one flag:
node app.js 2>&1 | tell-tail --profile pino
# Choose a literal key or a nested JSON object path:
tell-tail app.log --level-field priority
tell-tail app.log --level-path /log/level
# Unwrap a saved container capture, then classify its application records:
tell-tail saved-cri.log --envelope cri --profile pino --from start
```

Other JSON profiles are `python` (numeric `levelno`), `otel` (one JSON LogRecord),
and `serilog` (compact JSON). Numeric conventions are not guessed. Explicit
selectors override automatic field selection; conflicting automatic candidates
remain unknown. Browser hints and terminal `?` help explain recognized rule counts
and corrective flags. See the [format reference](docs/LOG-FORMATS.md) for exact
mappings, examples, compatibility changes, container limits, and troubleshooting.

</details>

<details>
<summary>Write text, NDJSON or Prometheus metrics and use the local web dashboard</summary>

## Inputs and output

```sh
# Follow only new records, across rename-based rotation
 tell-tail app.log

# Include existing contents, then follow
 tell-tail app.log --from start

# Scan from the beginning and print a final report
 tell-tail app.log --once

# Read stdout and stderr from another process
 my-app 2>&1 | tell-tail

# Explicit parsing and a five-minute processing-time window
 tell-tail app.log --format json --level-field severity --window 300

# Headless summaries or machine-readable snapshots
 tell-tail app.log --output text
 tell-tail app.log --output json > stats.ndjson

# One Prometheus exposition at EOF
 tell-tail app.log --once --output prometheus

# Continuous atomic snapshots for a textfile collector
 tell-tail app.log --output prometheus --metrics-file tell-tail.prom
```

`--output auto` selects the dashboard for live input when stdout and a controlling
terminal are available and `TERM` is usable. Finite file scans default to plain
text. Force the dashboard with `--output tui`; piped logs still use a separate
terminal descriptor for keyboard input. Dashboard completion restores the screen
and prints a final text report. Small terminals show a compact view.

Text and JSON default to one snapshot per second (`--interval-ms 1000`) plus a
final report. JSON has `schema_version: 2`; ratios are fractions between zero and
one, with `null` for empty denominators. Counts and byte totals are cumulative
since process start; `window` contains recent measurements. Diagnostics use stderr.

Prometheus stdout contains one final document. A metrics file is required for
continuous file following in Prometheus mode. The file is replaced, never
appended, and can be read by Node Exporter's textfile collector. New files have
mode 0644; existing permissions are preserved. The snapshot timestamp detects a
stale file, and `tell_tail_running` is zero on orderly termination. Counters reset
on process restart. An HTTP scrape endpoint is a later increment.

## Local web dashboard

```sh
tell-tail app.log --from start --output web --open
my-app 2>&1 | tell-tail --output web
```

Web mode serves an embedded live dashboard and prints its loopback URL to stderr.
It shows rolling rates and ratios, exact session totals, a 60-second throughput
chart, severity counts, and ingestion diagnostics. It also shows
parsing coverage, warning/error histories, and activity ages as described above. Freeze/resume affects only
the display; connection and failure status stay live. Hidden tabs release their
stream and reconnect when shown. The binary works offline without Node or a CDN.
The compact layout also shows the latest 20 error/fatal previews with a fatal-only
filter. Freeze holds these previews for review; each is capped at 512 bytes and
retained only in memory.

`--open` optionally launches the default browser. Use
`--web-port 8765` for a fixed port; otherwise the OS selects one. It writes no
stdout snapshots. Normal stdin EOF keeps final metrics available until Ctrl+C;
`--once --output web` is rejected. Four live streams are supported; additional
tabs show a capacity message and a retry button. JSON and SSE are also available
at `/api/snapshot` and `/api/events`.

Stream live operating-system logs into the dashboard with Tell-Tail 0.6.0 or later.

```sh
tell-tail desktop --open
```

macOS capture uses `/usr/bin/log stream` at info level. Linux capture follows
new system journal entries and maps their `PRIORITY` to severity. Ctrl+C stops
the capture process and dashboard. Use `tell-tail desktop --output json` for
metrics snapshots.

For an existing Apple NDJSON capture, select its format explicitly:

```sh
tell-tail capture.ndjson --format apple-unified --once
```

Saved NDJSON parsing works on macOS and Linux; live `--apple-unified` capture is
macOS-only. See [Apple unified log input](docs/APPLE-UNIFIED.md) for levels, metadata,
byte accounting, and capture lifecycle. To try a predictable continuous demo, run
`python3 scripts/demo.py --rate 1000 | tell-tail --output web --open`
from this repository.

Web support is included by default. Build with `--no-default-features` for the
CLI-only binary. See the [dashboard guide](docs/WEB-DASHBOARD.md),
[server behavior and limits](docs/WEB-SERVER.md), and the
[web JSON contract](docs/WEB-FRAMES.md); CLI JSON schema 2 is unchanged.

</details>

<details>
<summary>Set up Slack, Discord or JSON alerts and see how errors are counted</summary>

## Webhook alerts

Send a JSON message when errors reach 25% of records in the rolling window,
and a recovery notification when they fall below it. Configure these options
when starting Tell-Tail; the receiver must accept JSON POSTs and return HTTP 2xx:

```sh
tell-tail app.log --window 60 \
  --alert-error-percent 25 \
  --alert-webhook https://example.com/hooks/tell-tail \
  --alert-message "Check the service: errors reached 25%"
```

For Slack, add `--slack` and use your Slack incoming webhook URL:

```sh
tell-tail app.log --slack \
  --alert-webhook "$SLACK_WEBHOOK_URL" \
  --alert-error-percent 25
```

To get a URL, [create a Slack app and enable Incoming Webhooks](https://docs.slack.dev/messaging/sending-messages-using-incoming-webhooks/),
then choose **Add New Webhook to Workspace**, select the destination channel,
and copy the URL into `SLACK_WEBHOOK_URL`. The webhook determines the channel;
Tell-Tail needs no bot token or formatting relay.

Slack messages include breach/recovery status, the message, error percentage,
error/fatal and total record counts, threshold, window, source, and session ID.
For example, a breach message looks like:

```text
🚨 Tell-Tail alert: error threshold reached
Tell-Tail error percentage reached its threshold.
Errors + fatal: 25.00% (25 / 100 records); threshold: 25%.
Window: 60s (60.0s observed).
Source: app.log
Session: 1234-1792010000000000000
```

`--alert-message` replaces the default breach message. Recovery has its own
status and fixed message. Message text is displayed literally, with Slack
formatting and link previews disabled; source names longer than 1024 characters
are shortened. The same threshold, minimum samples, cooldown, and delivery
limits apply.

For Discord, add `--discord` and use your Discord incoming webhook URL:

```sh
tell-tail app.log --discord \
  --alert-webhook "$DISCORD_WEBHOOK_URL" \
  --alert-error-percent 25
```

In Discord's **Server Settings → Integrations**, [create a webhook](https://support.discord.com/hc/en-us/articles/228383668-Intro-to-Webhooks),
choose the destination text channel, and use **Copy Webhook URL** to set
`DISCORD_WEBHOOK_URL`. Tell-Tail sends directly to that URL; no bot token or
formatting relay is needed.

Discord notifications use a red embed for breaches and a green embed for
recoveries, with the message, error percentage and counts, threshold, window,
source, and session ID. The full `--alert-message` (up to 4096 bytes) is included
in the breach embed; recovery uses its own fixed message. Discord text formatting
is supported, and user, role, and everyone mentions are disabled. Long source
names are shortened to fit Discord's field limit. The same alerting and
best-effort delivery rules below apply.

Choose one of `--slack` or `--discord` for a single endpoint. Omit both to send
the generic JSON payload below.

For a quick demo from a source checkout, run:

```sh
cargo build --locked
python3 scripts/demo_webhooks.py
```

The [demo](scripts/demo_webhooks.py) starts a temporary local webhook receiver
and runs the real binary through healthy logs (0% errors), a breach (50%), and
recovery (20%). It prints excerpts from both received JSON payloads, acknowledges
them with HTTP 204, and exits. Python 3 and the built binary are the only runtime
requirements. Use `--binary /path/to/tell-tail` to select a different binary.
Recovery arrives during the default five-minute breach cooldown.

For continuous testing with resource limits and optional Slack delivery, see the
[24-hour webhook validation guide](docs/WEBHOOK-SOAK.md). That harness captures
and validates generic alert JSON, then uses its own relay for Slack delivery.

The [October 22–23, 2026 run](docs/WEBHOOK-SOAK.md#reviewed-october-23-result-passed)
passed 24 uninterrupted hours at 1,000 records/second under one CPU, 1 GiB RAM
and no swap. All 86.4 million records matched the expected counters and bytes,
and all 24 breach/recovery pairs reached Slack. Peak sampled monitor/helper
memory was 7.95 MiB; peak memory for the whole test container was 42 MiB.

The rule uses `(error + fatal) / all records`, including unknown records in the
denominator. It evaluates each ingestion snapshot (roughly every 100 ms) and at
finite EOF, independently of the display/publication interval. It works with
stdin, files, every output mode, and a frozen dashboard display.

- `--alert-error-percent`: inclusive threshold from 0 to 100. Requires an endpoint.
- `--alert-webhook`: one HTTP(S) endpoint, up to 2048 bytes. Requires a threshold.
- `--slack`: format notifications for a Slack incoming webhook. Requires
  `--alert-webhook` and `--alert-error-percent`.
- `--discord`: format notifications for a Discord incoming webhook. Requires
  `--alert-webhook` and `--alert-error-percent`; cannot be combined with `--slack`.
- `--alert-message`: optional breach text, up to 4096 bytes, included as a JSON
  string. Recovery uses its own fixed message.
- `--alert-min-records`: minimum records in the window; default **100**. A partial
  startup window can qualify. Set this to 1 for very small test streams.
- `--alert-cooldown`: minimum seconds between new breaches; default **300**.
  Accepts 0 through 86400.

A sustained breach fires once. After a breach is queued, the first eligible
window strictly below the threshold sends one recovery notification and rearms
the rule when that notification is queued. Recovery requires the same minimum
record count as a breach. It bypasses the cooldown and does not restart it;
subsequent breaches can fire once the cooldown since the last queued breach
expires. A breach suppressed by cooldown does not produce a recovery notification.
Initially healthy, empty, and undersized windows do not send recovery. Stopping
the process or an input failure does not signal recovery. State resets when
Tell-Tail restarts. There are no repeated reminders. With a threshold of 0,
eligible windows always breach and cannot recover.

The generic webhook payload includes your message and aggregate statistics:

```json
{
  "schema_version": 1,
  "event": "error_threshold_met",
  "message": "Check the service: errors reached 25%",
  "session_id": "1234-1792010000000000000",
  "source": "app.log",
  "observed_at_unix_seconds": 1792010060.0,
  "window_seconds": 60,
  "observed_seconds": 60.0,
  "records": 100,
  "error_records": 25,
  "error_percent": 25.0,
  "threshold_percent": 25.0
}
```

Recovery uses the same payload shape with `event: "error_threshold_recovered"`
and `message: "Tell-Tail error percentage recovered below its threshold."`.
Its statistics describe the recovered window; `session_id` and `source` identify
the same monitoring session as the breach. Receivers should distinguish the two
event values rather than treating every message as a breach.

Webhook schema 1 is separate from the existing snapshot schema. Percentages are
on a 0–100 scale. No raw log records or endpoint URL are included in either payload.

Delivery uses `POST` with `Content-Type: application/json`; any HTTP 2xx response
counts as success. HTTPS verifies certificates. Redirects are not followed, and
URL userinfo/fragment syntax is rejected. Custom headers and arbitrary JSON
templates are outside this first version.

Delivery is best effort: one active request and one queued event, with a
five-second request deadline. A full queue leaves the current transition eligible
for evaluation on a later qualifying snapshot without changing the rule state.
There are no automatic retries or durable storage, so transient breaches,
recoveries, or failed deliveries can be lost. State changes when a notification
is queued, even if delivery later fails; a recovery can therefore arrive when
the receiver missed its breach. Failures write a
sanitized diagnostic to stderr and do not change log counts or the exit status.
Shutdown allows 250 ms for delivery, then cancels pending work; even a finite scan
can exit before a slow receiver acknowledges its final alert. Network I/O never
runs on the ingestion thread. Alerting is disabled unless configured.

## What is counted

Both dashboards show **severity recognition coverage** for the rolling window:
records with a recognized severity divided by all records. This is a measured
coverage fraction, not confidence in application health. An empty window shows
no percentage. The web dashboard breaks unknown records down into malformed,
oversized, and records without a recognized severity, with parsing guidance;
press `?` in the terminal for the supported prefix/field conventions.

Throughput, warning, and error-plus-fatal histories show the last 60 completed
seconds of processing time. Severity charts share a count scale, so a change in
severity remains visible even when total volume is steady. The web dashboard
also compares error counts and ratios over the last 30 completed seconds and
the preceding 30, after a full minute is available. These intervals are separate
from `--window`; empty intervals have no error percentage.

Activity freshness shows the time since the last complete record and the last
error/fatal record, measured at the displayed snapshot using processing time.
Partial input bytes do not reset these ages; a final unterminated record counts
at finite EOF. Ages freeze with the display and stop at the final snapshot.
“None observed” means none in this session, not that the application is healthy.
When a followed file has no new records, use `--from start` to include its existing
contents. Missing files and incomplete lines have separate waiting guidance.

- Each physical line is one record. Blank and unrecognized lines count as unknown.
  A final nonempty line without a newline counts at finite EOF. A trailing newline
  does not create another record. CRLF is supported.
- Severity categories are trace, debug, info, warn, error, fatal, and unknown.
  Names are case-insensitive. Aliases: warning → warn; critical and panic → fatal.
- Tell-Tail recognizes common JSON keys such as `level`, `severity`, and
  `log.level`. `--level-field` selects one literal key; `--level-path` selects a
  nested object value. Duplicate selected keys are malformed; conflicting
  automatically selected values remain unknown. Named profiles map numeric levels.
- Text accepts `INFO message`, `[WARN] message`, `ERROR:message`, Python prefixes,
  and ISO-shaped timestamps with `T` or a space. Bounded ANSI SGR colors are
  ignored for classification. Message keywords never set severity.
- Auto mode selects JSON, logfmt, syslog priority headers, or leading-level text
  per record. Malformed structured input never falls back to message guessing.
  Multiline event reconstruction and arbitrary custom layouts remain unsupported.
- Warning ratio is warn / all records. Error ratio is (error + fatal) / all records.
  Unknown records remain in both denominators. These are log ratios, not request
  failure rates.

Rates use monotonic processing time, not timestamps embedded in logs. A fast scan
of an old file measures scan throughput. Windows use 100 ms buckets and retain at least the requested duration
once warmed up, with less than 100 ms of extra coverage at the left edge.
`observed_seconds` reports that actual duration, including startup;
`window.resolution_seconds` is 0.1. Counts are exact for the included buckets.
Idle windows expire while session totals remain. The chart shows completed seconds.
See the [log format reference](docs/LOG-FORMATS.md) for supported fields
and the [monitoring guide](docs/MONITORING.md) for examples of each calculation.

</details>

<details>
<summary>Check memory limits, file rotation, backpressure and exit codes</summary>

## Operational behavior

The input buffer, partial record, time buckets, and latest snapshot are bounded.
`--max-record-bytes` defaults to 1 MiB and accepts up to 16 MiB. Oversized records
are drained, counted once as unknown, and recorded in `oversized_records`.
Consumed byte counts include delimiters and skipped bytes.

Following retries missing files and detects observed truncation. A replacement
file is read from its beginning after draining the old file to its observed end.
Incomplete records are discarded at generation boundaries, with counters. Starting
at EOF inside an existing line skips its later suffix. SIGINT/SIGTERM report
pending bytes without treating the unfinished record as complete.

Restarting the log monitor resets its counters and file position. Late writes to an old
rotated file after handoff and truncate/regrow cycles between polls can be missed.
Named file inputs must be regular files. Stdin accepts regular files, pipes,
stream sockets, and `/dev/null`; other devices and datagram sockets are rejected. Backlog is reported
for the current followed descriptor and is unknown for stdin.

A slow output consumer cannot grow a report queue or stop the ingestion worker.
Intermediate snapshots may be skipped. A complete stdout report or terminal frame exceeding two seconds
fails the process; cancellation allows up to 250 ms for output to finish.
Inherited stdout flags remain unchanged. An output failure
may leave an incomplete final report. Metrics-file failures are fatal. Missing
input files are represented by a waiting state rather than repeated diagnostics.

Exit status: 0 on EOF or `q`, 2 for argument errors, 1 for runtime failures,
130 for SIGINT, and 143 for SIGTERM. A closed downstream pipe exits quietly. An output failure takes precedence over
a signal exit code and returns 1; an undrained sink may prevent its diagnostic
from being displayed.
A service manager can supervise long-running headless processes. See the
[Linux service example and troubleshooting guide](docs/OPERATIONS.md).

</details>

[All guides](docs/README.md) · [Troubleshooting](docs/OPERATIONS.md) · [Changelog](CHANGELOG.md)

## Development

Build from a checkout with Rust 1.89 or later. The default build includes
the browser dashboard.

```sh
cargo build --locked
cargo run --locked -- --demo --window 5
```

<details>
<summary>Run tests, terminal checks and benchmarks</summary>

```sh
cargo fmt --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
cargo build --locked
python3 scripts/check_terminal.py
python3 scripts/check_terminal.py --alerts
python3 scripts/check_backpressure.py
cargo build --release --locked
python3 scripts/benchmark.py
python3 scripts/soak.py --seconds 60
python3 scripts/soak.py --seconds 60 --tui
```

</details>

CI runs on macOS and Linux. See the [developer reference](docs/DEVELOPMENT.md)
for API contracts and validation results, the [dashboard testing guide](docs/TESTING-DASHBOARDS.md)
for interactive checks and the [release guide](docs/RELEASING.md) for packaging.

## License

Created and maintained by [Matt Abrams](https://github.com/zuchka).
Tell-Tail is licensed under the [MIT License](LICENSE).
