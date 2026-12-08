# Production loopback server and lifecycle

`--output web` serves the production
[web frame contract](WEB-FRAMES.md) over loopback HTTP and SSE. The root page serves
the [live monitor](WEB-DASHBOARD.md#live-monitor) in a source build. Use
`tell-tail app.log --open` to launch it in the default browser. The log charts at `/logs`
still read the v1 frame and SSE stream.

## Run

```sh
tell-tail app.log --from start --output web
my-app 2>&1 | tell-tail --output web
tell-tail app.log --output web --web-port 8765
tell-tail desktop --open
```

Tell-Tail prints `http://127.0.0.1:<port>/` through its bounded stderr diagnostic
path. Port zero, the default, asks the OS for an available port. `--web-port`
accepts 0 through 65535 and requires web output. For a file, `--open`
selects web output automatically in the source build. Binding happens before
input is opened or ingestion/alert workers start. An occupied requested port exits
with code 1. Invalid arguments exit with code 2.

Web mode emits no stdout snapshots and uses native approximately 100 ms snapshot
notifications, independently of `--interval-ms`. Each notification encodes once,
outside the ingestion lock, into shared immutable JSON and SSE bytes. HTTP handlers
reuse those bytes; each subscriber sees the latest available generation.

Normal stdin EOF retains exact final metrics, prints a completion notice, and
keeps the server available until Ctrl+C. Following a file continues across its
supported rotation/reappearance behavior. Closing a browser or SSE connection does
not stop ingestion. `--once --output web` is rejected because finite scans promise
exit at EOF. Alerts continue observing native snapshots in web mode.

AI Activity collectors also serve `/activity/reliability`. Its summary,
member pages, record details and export links carry a snapshot pin. The
`incident open` command starts a separate read-only loopback viewer from a
validated file. [Reliability HTTP reads](DESKTOP-ACTIVITY.md#reliability-http-reads)

## Terminal monitor snapshot

Source builds of the AI and MCP web collectors also serve
`GET /api/monitor/snapshot` for [read-only terminal attachment](MONITORING.md#attach-to-a-running-collector).
The request requires one `X-Tell-Tail-Monitor: 1` header and the normal local
host and origin checks. The header identifies the protocol version. It is
not a credential. This route is collector-wide. It rejects query strings
and requests with `X-Tell-Tail-Thread`.

The independent version 1 frame includes a collector epoch, receipt cutoff,
typed rows and bounded evidence. File previews can contain sensitive log
text. Tool arguments, raw output and exporter credentials stay out of the
projection. The server reuses existing readers, coalesces reads for 150 ms
and allocates no SSE slot. A frame holds up to 64 rows and 20 observations
per row. Over 512 KiB, the server reduces long lists to three previews,
marks the affected rows and fails the read if it still exceeds the limit.
The terminal polls the selected IPv4 loopback port, bypasses proxies,
refuses redirects and verifies the epoch after a disconnect.

## Browser monitor snapshot

The embedded [live monitor](WEB-DASHBOARD.md#live-monitor) at `/` and `/monitor`
reads `GET /api/monitor/browser` with the same explicit local header and
scope restrictions. The server builds the view from existing publications.
The browser format adds an exact decimal sequence and nullable interval
indices to the shared projection. Counters, generations and observation
IDs travel as decimal strings. A single row is limited to 64 KiB. A combined
view uses the terminal projection limits above. Neither v1 API changes.

Tool and server previews can carry an optional `investigation` object.
Tool fields describe the reporting plugin when known, host and qualified
verdicts, receipt timestamps, duration and coverage. MCP fields describe
the client, event, reason and recovery evidence. A matched recovery keeps
the failure and Ready IDs and source times even if a preview drops out.
Execution references are opaque and local to the reader. The browser
compares this frozen data without fetching call inputs or outputs.

Expanding reliability on an AI collector sends the activity row’s
`revision` as `epoch`, `generation` as `as_of` and the observation ID as
`anchor` to `GET /api/activity/reliability`. A pinned live summary can
select the group containing that record before pagination. An excluded
record gives an empty selection. The server returns the canonical
evidence and incident preview links for that group. An expired pin
returns HTTP 410. A cursor, saved dataset or export request cannot use
`anchor`.

Choosing [saved evidence](WEB-DASHBOARD.md#change-the-time-window) sends
`dataset=saved` or `dataset=unmatched` to the same summary endpoint.
Each group includes `record_count` and `preview_href` for its complete
incident. The reader keeps the returned `epoch`, `as_of` and `floor`
when changing grouping, clock or interval. The dataset also travels with
every record, preview and download.

While the saved view is visible, `GET /api/activity/history` reports
capture status, retention limits and changes to the store. A newer
commit leaves the selection intact. A changed generation or retention
floor expires it. Neither selecting history nor reading status starts
capture. The ordinary minute needs no archive request.

Each visible tab requests one complete view at a time, normally 400 ms
after its previous response. A hidden tab cancels its request. Failures
retain the displayed view and back off up to eight seconds. Additional
rows consume no SSE slots and create no extra followers.

Standalone web sessions also expose the [protected file controls](LOG-SOURCES.md)
under `/api/log-sources`. Only an explicit same-origin mutation can add a
follower. The session registry stays in memory, accepts at most 16 additions
and excludes the launch file and its aliases.

## Routes and events

The following routes describe the log metrics dashboard.

| Request | Result |
| --- | --- |
| `GET /` | Embedded dashboard HTML |
| `GET /dashboard.css`, `/dashboard.mjs`, `/frame.mjs`, `/render.mjs`, `/favicon.svg` | Fixed embedded assets, with explicit content types |
| `GET /api/snapshot` | Current complete web schema 1 frame as JSON |
| `GET /api/events` | Current frame immediately, followed by newer complete frames |
| Unknown path | 404 |
| Other methods, including HEAD | Rejected with 405 |

Requests with bodies, transfer encoding, upgrades, or absolute-form targets are
rejected. JSON and SSE are uncompressed; responses use `Cache-Control: no-store`.
There is no HTTP Prometheus scrape route, filesystem browser, WebSocket route, or
mutable API.

Successful snapshot responses include `X-Tell-Tail-Streams-Available` (0 through
4). This advisory count lets a browser diagnose stream capacity after EventSource
reports an opaque error, without consuming a stream slot or changing the frame
schema. Admission remains authoritative; another tab can take a slot immediately.

To inspect the server using a fixed port:

```sh
curl http://127.0.0.1:8765/api/snapshot
curl --no-buffer http://127.0.0.1:8765/api/events
```

Each SSE frame has this framing; `data` is the complete web JSON:

```text
retry: 500
event: snapshot
id: <session_id>:<publication_generation>
data: <web frame JSON>

```

`Last-Event-ID` does not request replay. Every reconnect starts with current state,
so generation gaps are expected. A final frame is sent using the same shape and
then its SSE response ends. Consumers must close EventSource on final state to
avoid its automatic reconnect. A new connection after normal EOF immediately gets
the retained final frame. A 15-second `: heartbeat` comment keeps a quiet live
stream open without changing sequence numbers or metric timestamps. The 500 ms
retry hint is sent. The dashboard owns retries instead: it closes EventSource on
error, checks one snapshot for capacity/finality, then backs off from 500 ms to
8 seconds. Capacity requires a manual retry; see the dashboard guide.

An ingestion error produces a normal final frame with state `failed`. If encoding
or server failure makes such a frame unavailable, existing SSE consumers get a
best-effort terminal `failure` event with the bounded JSON
`{"message":"web output failed"}`. This is a transport control event, separate from
web frame schema 1. It must not be decoded as a metrics frame. The publisher fails
instead of silently serving stale metrics. Unexpected ingestion closure without a
final publication follows this failure path.

## Bounds and local access

| Resource | Limit / behavior |
| --- | --- |
| Accepted HTTP connection tasks | 16; excess accepted sockets close before another task is spawned |
| Active SSE responses | 4; excess streams receive 429 with `Retry-After: 1`; snapshot requests remain available |
| Request headers | 8 KiB including the request line, at most 64 fields, two-second total read deadline |
| JSON frame | 64 KiB serialized UTF-8, enforced by the frame encoder |
| HTTP I/O buffer | 8 KiB buffering threshold; one bounded body chunk can exceed that threshold |
| Socket send buffer | 64 KiB requested from the OS; the OS may adjust its allocation |
| Pending socket write | Closed after two seconds without a successful write; successful partial writes reset this deadline |
| Final delivery / server drain | At most 250 ms after shutdown begins; no browser acknowledgment required |

The listener binds only `127.0.0.1`. Host must match that bound address and port;
on HTTP port 80, its canonical form without `:80` is also accepted. Any supplied
Origin must match the same HTTP origin, with the corresponding default-port
normalization. Foreign, duplicate, and `null` Origin values are rejected. No CORS
access grant is sent. Responses include a restrictive content security policy,
frame blocking, `nosniff`, same-origin resource policy, and no-referrer policy.

Each stream holds its current bounded body chunk plus the shared latest frame,
without a per-client snapshot queue. SSE framing can add the bounded session ID
to the JSON size. Hyper may buffer a bounded amount of encoded output; this is
separate from a frame queue. Kernel/browser buffers can still contain older bytes,
so the dashboard must handle freshness and reconnect on visibility return.

The write deadline wraps the actual socket beneath Hyper. Polling the HTTP body
is not treated as network progress. Request/header work, blocked sockets, and
per-client serialization never run on the ingestion thread. HTTP keep-alive is
disabled: each snapshot request closes after its response, while SSE retains its
one connection until final state, disconnect, timeout, or shutdown.

## Shutdown and build modes

SIGINT/SIGTERM share the existing ingestion signal flag. A 10 ms control tick
observes that flag for shutdown; it does not poll or delay metrics publication.
The server stops accepting connections, gives existing streams up to 250 ms to
send final state, then aborts and drains connection tasks. Ingestion is stopped
and joined. Signal exits remain 130/143; fatal input/server errors exit 1. Native
webhook delivery retains its separate bounded shutdown allowance. Tests enforce
the existing one-second overall shutdown target, including stalled sockets.

Default builds enable the `web` feature. Only web mode starts a single-threaded
Tokio runtime. CLI-only builds exclude the server's active HTTP/runtime dependencies:

```sh
cargo build --release --locked
cargo build --release --locked --no-default-features
cargo test --locked --no-default-features --features snapshot-notifications
```

The last command checks the independent notification API with only Tokio sync
enabled. Browser tooling is development-only; the installed binary needs no Node,
external assets, CDN, or separate frontend server. Fuzzing and the isolated
transport experiment explicitly disable default web features on their library
dependency.

## Verification

At the server milestone on macOS / Rust 1.88.0, all 82 default, 61 CLI-only, and
67 notification-only Rust tests pass, with Clippy warnings denied in all three
modes. Tests exercise live
stdin/file input, EOF retention/reconnect, SIGINT/SIGTERM, occupied ports, input
failure, alerts, Host/Origin/body rejection, malformed/oversized/slow headers,
connection/stream capacity and release, quiet heartbeats, encoder failure, and
unexpected worker closure.

The undrained-socket test uses 60,000 bytes of valid source text and a small client
receive buffer, without a production padding option. Test-only probes around the
real `TcpStream::poll_write` verify successful bytes, a partial socket write, a
blocked write, and deadline expiry. It then admits four new streams, checks current
snapshots from another client, and shuts down with those sockets undrained.

An extracted source package installs offline from cached Rust dependencies and
passes CLI JSON and production web smoke checks, including final state retained
after EOF and signal exit 143. CI is configured to run all three modes on macOS
and Linux; remote CI has not been run here. See the
[validation record](validation/web-server-2026-10-20.json) and
[dependency review](DEPENDENCIES.md). Current dashboard checks are recorded in the
[dashboard guide](WEB-DASHBOARD.md). One-hour resource validation and
maximum-ingestion overhead gates remain later milestones.
