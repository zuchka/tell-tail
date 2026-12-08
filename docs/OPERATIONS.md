# Operating Tell-Tail

## Investigate a change

Start with the affected source. In the [0.7.0 monitor](COMMANDS.md#install-and-try-it),
press Enter or select an observation in the browser. Esc or **Back** keeps
the view frozen. Press Space or choose **Go live** to see new arrivals.

| What you noticed | What to check |
| --- | --- |
| A worker went quiet | Check that the reader is live and the last record is getting older. A missing file, a partial line or a disconnected reader can all explain a gap. [Check input and connection states](#diagnosing-unexpected-results) |
| An API timeout | Inspect the selected preview and nearby marks. Three error lines can describe one request. [Check the counting rules](COMMANDS.md#what-is-counted) |
| A command failed near the timeout | Check the exit code even when the tool host completed the call. Timing alone cannot tell you which event caused the other. [Review tool evidence](DESKTOP-ACTIVITY.md#investigate-reliability) |
| A server returned | Look for a later ready event from the same execution. A different run leaves the original failure unresolved. [Check server evidence](MCP.md) |

Each monitored log keeps bounded counters and up to 20 recent error or
fatal previews, each capped at 512 UTF-8 bytes. Restarting clears them.
For tool and MCP evidence, [saved history](DESKTOP-ACTIVITY.md#saved-reliability-history)
is opt-in. To preserve one investigation, [export a frozen incident](DESKTOP-ACTIVITY.md#save-and-reopen-a-frozen-incident).

## Project picker problems

| What you see | What to check |
| --- | --- |
| A directory error or no picker | Check `tell-tail --version`. The [0.7.0 picker](COMMANDS.md#install-and-try-it) needs an interactive terminal at least 48 × 14. Use a file for redirection or browser output. |
| Watch opens immediately | A list was saved for this directory. Press **s** while live. If frozen, press **Space** first. |
| A missing file or **Partial** scan | Press **s** to rescan. Use **a** in the picker for a relative path, including a file that hasn't been created yet. Check the [scan limits](WORKSPACES.md#what-is-discovered). |
| My choices disappeared | **w** watches once. Edits made directly in Watch last for that session. Use **s**, edit and press **Enter** to save for this directory. Another worktree has a separate list. |
| **Waiting** or zero records | Confirm the path and have the application write a complete new line. Project Watch starts at the end of an existing file. |
| No desktop rows | Automatic client discovery uses supported macOS logs. A client must have written a recognized log. Linux and builds without managed capture support don't offer Mac login service management. |
| **?** under **Now** | Tell-Tail couldn't verify the setting. Check whether another exporter owns the configuration or whether the private history store is accessible. Opening the picker leaves those settings alone. |
| History is on but empty | A desktop collector needs to receive new activity. History stores tool and MCP summaries. Project file contents and earlier calls aren't imported by the switch. |

## Missing AI Activity or tool results

In `tell-tail .`, check **Monitor tool calls and timing** under the Mac
settings and **Show Codex tools here** under the project. **On** reports
configuration. **No results** means Watch has no result to show yet. Restart
Codex after an exporter change and run a tool. Check for that specific call.
MCP startup events alone can't verify tool delivery.

If the row says **Offline** or the collector disconnects, project files keep
running. Once the collector is available, press **s** and **Enter** to
reconnect. For an owned collector that is stopped or needs updating,
press **r** in the picker, review with **Enter** and confirm with **y**.
A restart clears recent in-memory activity. Press **v** on the configured
client to check its delivery path and then run a real tool. **Now** can
show **On** while a client is still waiting for reload.

Run `tell-tail doctor` with Tell-Tail 0.6.0 or later to see which signals the
collector has received. A healthy listener can still be waiting for its first
tool result. For a script, `tell-tail doctor --json --require tool-results`
returns the receipt finding and an exit status for that capability. For a
manually launched `tell-tail ai` collector, pass its printed dashboard port
with `--web-port`. [Doctor checks and exit codes](DESKTOP-ACTIVITY.md#diagnose-collection-with-doctor)

For a missing saved call, check `tell-tail history status`, the dashboard's
time range and the **Unmatched imports** selection. A CLI file preview reports
malformed rows and incomplete calls before import. A frozen link returning
HTTP 410 has expired. Refresh to select the remaining evidence, or open a
previously saved incident to inspect its original membership. [Saved history](DESKTOP-ACTIVITY.md#saved-reliability-history)

## Desktop system logs

With Tell-Tail 0.6.0 or later, run `tell-tail desktop` in a terminal or
`tell-tail desktop --open` for the browser dashboard. The command follows new
entries from the current OS using the privileges of the account running Tell-Tail.

| Host | Live source | Saved capture |
| --- | --- | --- |
| macOS | Apple Unified Logs via `/usr/bin/log stream` | `tell-tail capture.ndjson --format apple-unified --once` |
| Linux with systemd | System journal via `journalctl --system --follow --lines=0 --output=json --no-pager` | `tell-tail capture.ndjson --format journal --once` |

If `journalctl` is unavailable, follow a local log file with `tell-tail /path/to/log`.
Ctrl+C stops the monitor and its capture process. An unexpected capture exit
reports a runtime error. See [Apple capture details](APPLE-UNIFIED.md) and
the [journalctl manual](https://www.freedesktop.org/software/systemd/man/latest/journalctl.html).

## Tell-Tail's own diagnostics

Runtime errors, capture failures, webhook delivery failures, and web startup/opening
messages go to **stderr**, separate from stdout metrics. For a web session, capture
them with `tell-tail desktop --open 2>tell-tail.stderr.log`.
There is no persistent internal log file or configurable log level. Runtime stderr
writes have a 250 ms budget so blocked diagnostic output cannot hold up shutdown.
Argument validation errors go directly to stderr before startup. Web bind errors
identify the loopback address and port; frame encoding errors identify the
publication sequence and elapsed seconds alongside the cause.

The dashboard writes `[tell-tail]` diagnostics to the browser developer console:
validation and publisher/input failures are errors; disconnections, stale streams,
snapshot HTTP/network failures, and stream capacity are warnings. Repeated stream
and snapshot warnings are suppressed until new live metrics arrive; recovery is
logged once. Error context includes the endpoint, last accepted sequence, and
elapsed seconds. Invalid frames identify the failing field and constraint in both
the console and status banner. Raw frames, source names, and log contents are not
included in these diagnostics. Failed input and publisher errors point to terminal
stderr for the underlying cause. No browser diagnostics are sent to a server.

If the dashboard rejects a frame, save its field-specific console error and the
terminal diagnostic output. The previous instruction to always update the monitor
was misleading: validation failures can also indicate a dashboard bug. A prior
bug rejected valid `window.observed_seconds` values just above 60 after the rolling
window filled; the 100 ms bucket contract now permits that partial edge.

## Linux service example

[examples/tell-tail.service](../examples/tell-tail.service) follows a single file
and publishes `/var/lib/tell-tail/tell-tail.prom`. Adapt its binary and input
paths, create the `tell-tail` account, and grant that account read/traverse access
to the application's log file and parent directories, including newly rotated
files. The service's state directory is writable under its filesystem sandbox.
The example follows new records from EOF; add `--from start` only when replaying
the existing file on every restart is intended.

Configure a textfile collector to read `/var/lib/tell-tail`. New metrics files
are mode 0644, and replacements preserve existing permissions. This example
starts no HTTP server and does not install or configure a collector. Adapt the
sandbox if your input is under a protected home directory.

The service retries missing input paths internally. Runtime failures trigger a
bounded restart policy; argument errors do not restart. SIGTERM normally produces
a final snapshot with `tell_tail_running 0`. The systemd timeout is a supervisor
limit, not a guarantee about uninterruptible filesystem operations. Check the
journal for runtime errors and the metric timestamp for freshness.

## Diagnosing unexpected results

| Symptom | Check |
| --- | --- |
| `tell-tail` printed examples and exited | In an interactive shell, give it a file or run `tell-tail --demo`. Use `tell-tail --help` for the full option list. Piped input is read automatically. |
| `tell-tail app.log --open` asks for web output | On 0.6.0 use `tell-tail app.log --output web --open`. For stdin or the log demo also specify `--output web --open`. |
| Following an existing file shows no records | Following starts at EOF. Append a complete new line, or restart with `--from start` to include existing contents. Use `--once` for a finite text/JSON scan. |
| `--demo` is an unexpected argument | Upgrade to 0.3.0 or later. Check `command -v tell-tail` and `tell-tail --version` to detect an older installation on `PATH`. |
| `--demo --profile pino` is rejected even though `--demo` works | An earlier development build rejected parser flags in demos. Install 0.3.0 or later and check the binary on `PATH`. See the [demo flag guide](DEMO.md#try-parser-flags-without-a-log-file). |
| The default demo has unknowns and parser hints | Warning/error phases deliberately include numeric and conflicting-field records: coverage settles near 80%, with zero parse failures at the default size limit. Hints are session totals and persist through recovery. |
| A selected-profile demo works but real input still has unknowns | Demo selectors generate matching JSON examples. Real-input flags only configure the parser; confirm the producer's field and numeric convention. Follow the [transition guide](DEMO.md#move-from-the-demo-to-your-logs). |
| Bytes arrive but activity still says none observed | Check pending bytes: a partial line is not yet a record. Ensure the producer flushes and terminates records with newlines. A nonempty unterminated line counts at finite EOF; stopping with a signal does not complete it. Apple stream metadata is skipped. |
| Coverage is unavailable | The rolling window contains no records, including after idle expiry. Session totals and last-record age can remain nonzero. This differs from 0% coverage, where records exist but none have recognized severity. |
| High unknown count | Current main recognizes common JSON fields, logfmt, leading text levels/colors, and syslog priority headers. Use `--level-field` for a literal key, `--level-path` for nested JSON, or `--profile` for numeric conventions. Inspect parser hints and the [format reference](LOG-FORMATS.md). Multiline grouping and arbitrary layouts remain unsupported. Unknowns stay in ratio denominators. |
| Conflicting levels hint | Automatic candidate fields disagree. Select the authoritative key with `--level-field`, or use `--level-path` for nested JSON. The hint counts the session, while coverage is rolling. |
| Numeric levels hint | Choose the producer's convention with `--profile pino`, `python`, or `otel`. The same number can mean different levels; custom values remain unknown. |
| Container records stay unknown | Prefer piped `docker logs` or `kubectl logs`. For saved raw captures, select `--envelope docker` or `cri`. CRI partial chains and multiline Docker payloads intentionally remain unknown; no event reconstruction is performed. |
| Apple Default/Fault messages show as unknown | Use `--apple-unified` for native capture or `--format apple-unified` for saved NDJSON. Generic JSON parsing does not apply Apple's level mapping. |
| Apple capture ends unexpectedly | Check the bounded stderr diagnostic from `/usr/bin/log`. Capture runs with your account's permissions and is not silently restarted or reported as normal completion. |
| Parse failures | Malformed structured input, invalid UTF-8 in JSON/logfmt, duplicate selected keys, or unpaired Unicode escapes count once as unknown plus a parse failure. Unrecognized plain text is unknown without a parse failure. |
| Oversized records | Check `--max-record-bytes` (default 1 MiB, maximum 16 MiB). An oversized physical line is drained and counted once as unknown; increasing the limit increases retained-buffer capacity. |
| Coverage shows 100% but unknown count is nonzero | Percentages are rounded. Inspect the exact recognized/total counts and unknown breakdown. Also compare the same time scope: coverage is rolling; the severity distribution and diagnostic totals are session-wide. |
| No severity chart points yet | Wait for the first completed second. Charts omit the current partial second. The browser comparison needs 60 completed seconds even with `--window 5`. |
| Charts cover a different duration than the cards | Histories cover at most 60 completed seconds; rolling cards follow `--window`. A narrow terminal shows only the newest points that fit. Neither uses timestamps inside the logs. |
| Error ratio rises while errors/s stays flat | Total volume may have fallen. Ratios use all records as the denominator; compare total and error counts before concluding that more errors are arriving. |
| Last error is old but its preview remains | Previews are the newest bounded sample, not the current rolling window. They remain until displaced or the session ends. Read the age and processing timestamp to judge recency. |
| Old metrics timestamp | Check the process, destination permissions, collector path, and `--interval-ms`. A stale file can outlive a crashed process; do not rely only on its last `running` value. |
| `source_up` is zero | The followed path may be missing, or the process may have terminated. Check `running` and the timestamp together. A missing source is retried. |
| Growing backlog | The current file is arriving faster than it is being read. Check storage/CPU pressure and record mix. Backlog is unavailable for stdin and does not measure unread data in other rotated generations. |
| Output error/status 1 | For stdout, a full report/frame could not complete within two seconds, or an I/O operation failed. Drain stdout continuously. Cancellation gives output a shorter grace period. Broken downstream pipes exit quietly. |
| Counts differ after rotation | Use rename-based rotation with completed lines. Late writes after handoff and truncate/regrow cycles between observations can be missed. Partial records at observed generation boundaries are discarded and counted separately. |
| Web process stays running after stdin EOF | This is intentional: final metrics remain available until Ctrl+C. `--once --output web` is rejected. |
| Web stream receives 429 | Four SSE streams are already active. Close another stream; current metrics remain available through `/api/snapshot`. |
| Dashboard shows stream capacity | Close another live tab or SSE client, then use Retry connection. Capacity does not automatically retry. |
| Dashboard shows stale/reconnecting | Last values remain visible, including when frozen. Check that the local monitor is running; retries back off to eight seconds. A disconnect alone does not indicate completion. |
| Activity ages stop increasing | Ages belong to the displayed snapshot. Freeze, stale/disconnected data, and final state intentionally preserve them. Check the display and connection status; a quiet but live input continues publishing increasing ages. |
| Browser space bar does not freeze | Tab to **Freeze display** and press Space or Enter, or click it. Only the terminal dashboard has a global space shortcut. |
| Dashboard display does not advance | Check Freeze display / Resume display. Hidden tabs disconnect deliberately and reconnect when shown; freezing the display does not pause ingestion or alerts. |
| `--open` cannot launch a browser | Use the printed loopback URL manually. The desktop opener is optional and never owns server shutdown; no Node runtime is needed. |
| Web page receives 403 | Use the exact printed `127.0.0.1` URL and port; foreign Host and Origin values are rejected. |
| Web stream disconnects while ingestion continues | A socket with no write progress for two seconds is closed independently. Drain the stream or reconnect for current state. |
| Ratios differ from request failure rates | Ratios describe physical log lines, including unknowns. Error ratio combines error and fatal. A request can emit many lines or none. |

## Compatibility and validation

CLI JSON is NDJSON with schema 2; [web JSON](WEB-FRAMES.md) has a separate schema 1
with decimal counter strings. See [web server behavior](WEB-SERVER.md) for local
access and shutdown limits. Empty ratios are `null`; Prometheus window ratios
are `NaN` when empty. Prometheus counters reset on restart, and the set of severity
labels is fixed. Window membership uses processing time with 100 ms buckets;
replaying an old file measures present scan throughput. See the
[migration notes](../CHANGELOG.md), [output isolation contract](OUTPUT.md), and
[validation commands](TESTING-0.2.md).

In 0.7.0, the 48 × 14 monitor shows recent errors in a bottom dock.
Press Enter for unknown and parse-failure counts, skipped bytes and other
input diagnostics. Below that minimum the summary can clip, but `q` still
works. At 80 × 24, a single file or pipe expands into a chart and error
table. With [several sources](MONITORING.md#several-sources-at-80--24), the
dock follows the highlighted row. See the
[controls and display guide](MONITORING.md#reviewing-and-controlling-the-display).

### Recover a reviewed observer change

In the development picker, an owned observer has a private receipt with the
original file, exact installed bytes and format version. Treat receipts like
the original settings. They can contain existing secrets. The credential is
in a separate private grant. If another program edited the file, Tell-Tail
leaves it in place and reports a conflict. Reopen **s** after resolving a
conflicting policy or client edit. Clearing a project row only hides it.
Disabling an unchanged observer restores the original file or removes a
file created by Tell-Tail.

A shared Mac login service can run with no Codex exporter. Removing one
observer keeps the other grants active. Revoking access restarts the
collector to clear private in-memory revisions. Files in project Watch
remain session-owned. Uninstall checks the owned client files before
removing credentials. A managed destination or modified file blocks
automatic replacement.

For a shared Codex home, restart clients using that home after exporter
changes. Check for an actual tool result after restart. An interactive
session using another home may have a different destination.

Claude Code changes apply to fresh local processes. If an inherited OTLP
destination or managed setting controls delivery, keep that policy and
skip the row. Neither a project file nor a remote relay is needed.

<a id="opencode-service-discovery-in-this-checkout"></a>

### OpenCode service discovery

The project reader uses the private XDG state registration and HTTP Basic
authentication for an existing IPv4 loopback OpenCode v2 service. It checks
the process ID and version against the [public info endpoint](https://opencode.ai/docs/build/api)
and resolves the selected directory through the location API. It disables
proxies and redirects. The registration password stays in memory. The
reader never changes the private service configuration, stops the server
or opens its database. OpenCode 1.19.6 lacks this discovery contract.

The v2 service already provides the required tool states and timing.
A [server plugin](https://opencode.ai/docs/build/plugins/server/) would
install code in OpenCode's process. Its [OTLP settings](https://opencode.ai/docs/troubleshooting/)
would affect that process across projects and could compete with existing
destinations. This checkout enables neither fallback. Unknown versions,
missing authentication and remote endpoints stay offline. No additional
user setup command is required.

A shared receiver can keep running with Codex disabled. An upgrade or
rollback must still serve the remaining observers. Tell-Tail checks their
scope protocol before accepting the replacement and restores the prior
collector on failure. No Codex exporter is added during that transition.
