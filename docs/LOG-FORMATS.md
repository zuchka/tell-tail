# Log format recognition

These formats and parser flags require **0.3.0 or later**. See the
[installation guide](../README.md#install-and-try-it) to install or upgrade.

```sh
my-app 2>&1 | tell-tail --output web --open
tell-tail app.log --from start --output web --open
```

Try the [built-in demo](DEMO.md#try-parser-flags-without-a-log-file) with no input
file, including `--demo --profile pino` or `--demo --level-path /log/level`.

Automatic recognition runs independently on each physical record. It does not
lock the stream to the first format it encounters. Severity words inside a
message never determine severity. Unknown records still count toward throughput
and ratio denominators. Coverage is recognition, not application health.

## Linux system journal

`tell-tail desktop` selects journal JSON on Linux. For a saved journal export,
use `tell-tail capture.ndjson --format journal --once`. Each JSON entry counts
once. Its top-level `PRIORITY` string supplies the severity.

| PRIORITY | Tell-Tail severity |
| --- | --- |
| 0, 1, 2 | fatal |
| 3 | error |
| 4 | warn |
| 5, 6 | info |
| 7 | debug |

Missing or unsupported priorities count as unknown. Malformed JSON and duplicate
priority fields also count as parse failures.

## JSON fields

Without `--level-field`, JSON objects recognize these exact top-level keys:
`level`, `severity`, `levelname`, `Level`, `log.level`, `severityText`, `SeverityText`, `levelno`, and `severityNumber`.
Values are case-insensitive severity names; `Information` and
`Informational` map to info in addition to the existing warning/critical/panic
aliases. Field names are case-sensitive.

Multiple candidate fields must agree after normalization. Conflicting values,
or a recognized value alongside an unsupported value, produce unknown. Duplicate
candidate keys are malformed, even when their values agree. The entire JSON
record is validated, including ignored properties and Unicode escapes. Malformed
JSON does not fall back to text.

An explicit flag selects exactly one literal top-level key and disables field
inference, including when the selected key is `level`:

```sh
tell-tail app.log --level-field severity
tell-tail app.log --level-field log.level
```

The second example selects the literal dotted key, not a nested object path.
Absent or unsupported selected values remain unknown. Auto mode does not invent
severity for records with no level, or interpret bare numbers as severity.

The compatibility corpus is described in [the fixture guide](../tests/fixtures/README.md).
Its synthetic examples measure regression behavior, not real-world market coverage.

## Console text

Text accepts a leading severity (`WARN slow`, `[WARN] slow`, `ERROR:timeout`),
including Python's `WARNING:logger:message` layout. A preceding ISO-shaped
timestamp can use `T` or a space between date and time, dot/comma fractional
seconds, and optional surrounding brackets. These timestamps are recognized as
header structure, not used for metric time or calendar-validated.

ANSI SGR color/style sequences in the first 512 input bytes are ignored for
classification using a fixed stack buffer. Other escape sequences and incomplete
color codes remain unrecognized. Raw input byte counts do not change; dashboard
previews keep their existing sanitization. Levels buried after arbitrary logger,
thread, or message prefixes are not searched for. Stack-trace continuation lines
still count individually and usually remain unknown.

## Key/value records (logfmt)

Auto mode selects logfmt when a record begins with an unquoted `key=` token.
Use `--format logfmt` to require it, or `--format text` to disable this detection.
The JSON field-name allowlist and explicit `--level-field` override apply here too.

```sh
tell-tail app.log --format logfmt
tell-tail app.log --format logfmt --level-field priority
```

For example, `time=2026-11-05T12:00:00Z level=WARN msg="upstream slow"` is warn.
`msg="level=error" level=info` is info. Keys use ASCII letters/digits and
`_ . - / @`; values are unquoted tokens or JSON-style quoted strings with escapes.
The entire record must consist of pairs. Invalid quoting, invalid UTF-8, invalid
Unicode escapes, duplicate severity keys, and trailing non-pair text are malformed
and counted once as unknown plus a parse failure. Numeric logfmt values remain unknown; numeric profiles apply only to JSON. This is a defined logfmt subset, not a parser
for every application's loosely formatted key/value message.

## Nested JSON fields

`--level-path` selects an object path using JSON Pointer syntax:

```sh
tell-tail app.log --level-path /log/level
```

This reads `{"log":{"level":"error"}}`. It is separate from the literal
`--level-field log.level` selector. Escape a slash in a key as `~1` and a tilde
as `~0`; `/` selects an empty top-level key. Paths support at most 16 object keys
and 1024 UTF-8 bytes. Array indexing and recursive searches are not supported.
Missing paths or non-object intermediate values remain unknown. Duplicate keys
along the selected path are malformed. All other JSON still undergoes validation.

A path requires auto/JSON mode and selects JSON parsing exclusively. It conflicts
with `--level-field` and Apple unified format. Traversal uses
bounded streaming visitors and borrowed raw subobjects, not a full JSON tree.

## Explicit JSON profiles

A profile selects a field and its value convention in one flag. Profiles require
JSON records (auto or JSON format); they are never guessed from bare numbers.
`--level-field` or `--level-path` overrides the profile's default selector while
retaining its mapping. Profiles conflict with non-JSON formats.

| Flag | Default field | Numeric mapping |
| --- | --- | --- |
| `--profile pino` | `level` | 10 trace, 20 debug, 30 info, 40 warn, 50 error, 60 fatal |
| `--profile python` | `levelno` | 10 debug, 20 info, 30 warn, 40 error, 50 fatal |
| `--profile otel` | `severityNumber` | 1–4 trace, 5–8 debug, 9–12 info, 13–16 warn, 17–20 error, 21–24 fatal |
| `--profile serilog` | `@l` | No numeric mapping; compact JSON named levels, including Verbose → trace |

```sh
node app.js 2>&1 | tell-tail --profile pino
# Numeric values in a custom nested field, using Python's convention:
tell-tail app.log --profile python --level-path /event/priority
```

All profiles also accept recognized string severity names. Numbers must be JSON
integers in the listed set/range: fractions, exponent notation, numeric strings,
negative/custom values, and OpenTelemetry zero remain unknown. An explicit
profile selects its own field even when other fields disagree. The OTel profile
handles one JSON LogRecord per physical line, not an OTLP batch or binary stream.
Python's default text layout needs no profile; its profile is for numeric JSON.

Only the Serilog profile may interpret an omitted `@l` as info, and only with a
string ISO-shaped `@t` and a string `@m` or `@mt`. An explicit null/unknown level
remains unknown. Selecting a custom field/path disables that omitted-level
fallback. Auto mode never applies it. These are severity conventions, not
framework integrations, and custom logger mappings need explicit normalization
upstream until a suitable preset exists.

## Understanding parser evidence

The browser's parsing disclosure reports **session** recognized counts by text,
JSON, logfmt, explicit profile, Apple, and syslog rules. Numeric JSON levels left
unknown and conflicting severity fields produce a corrective hint above coverage.
For one file or pipe in the terminal, press Enter and then End in Inspect
to see the same session rule counts and a prioritized hint.
These counts freeze with the displayed snapshot and reset on restart; they are
separate from rolling recognition coverage. A historical mismatch can therefore
remain visible after that record leaves the rolling window.

Hints offer choices, not guesses: a numeric level alone cannot distinguish Pino
from Python. Parse failures and oversized records retain their existing diagnostic
counters. No additional raw samples, arbitrary field names, or message content are
retained for the hints. Headless CLI JSON, text, Prometheus, and webhook payloads
are unchanged.

Web schema 1 gains optional `parsing`: `recognized` is an array of six decimal
u64 strings in the rule order above; `numeric` and `conflicting` are decimal u64
strings for disjoint unresolved-record categories. Recognized sums cannot exceed
known session records, and issue sums cannot exceed session unknowns. The encoder
and browser reject invalid evidence. Older frames may omit the object. All fields
share the existing 64 KiB frame limit. Rust snapshots expose optional `parsing`
with `#[serde(skip)]`, populated by the ingestion engine.

## Syslog priority headers

Auto mode recognizes `<PRI>`-prefixed RFC 5424 version 1 and traditional RFC 3164
headers. `--format syslog` requires them. Priorities must be canonical decimal
0–191; severity is `PRI % 8`: emergency/alert/critical → fatal, error → error,
warning → warn, notice/informational → info, debug → debug. Message keywords do
not override the priority. Header fields and structured-data syntax are checked;
timestamp recognition is structural rather than calendar validation.

```sh
tell-tail syslog-capture.log --format syslog
```

Human-formatted syslog files often omit `<PRI>` and therefore cannot supply
severity through this parser. They remain unknown unless another supported
leading-level grammar applies. This is file/stdin parsing, not a syslog network
receiver. RFC 5424 structured-data names are bounded to 32 bytes, and headers
follow the protocol's field-length bounds. Source:
[RFC 5424](https://www.rfc-editor.org/rfc/rfc5424).

## Container envelopes

Prefer the runtime's normal log command for live use. Its application output
usually needs no envelope flag:

```sh
docker logs --follow my-container 2>&1 | tell-tail
kubectl logs --follow my-pod | tell-tail
```

For **saved captures** containing raw wrappers, select the outer envelope, then
optionally select the inner format/profile:

```sh
tell-tail saved-docker.ndjson --envelope docker --from start
tell-tail saved-cri.log --envelope cri --profile pino --from start
```

Envelope detection is explicit. Only one wrapper layer is removed. `stdout` and
`stderr` never determine severity. Docker requires unique string `log`, `stream`
(stdout/stderr), and ISO-shaped `time` fields, with complete JSON validation.
Escaped payloads use a temporary decoded buffer bounded by the input record size.
A trailing LF/CRLF is removed; a payload containing multiple physical lines
remains unknown rather than being split into invented extra records.

CRI requires timestamp, stdout/stderr, and F/P fields. Standalone `F` records are
classified. Every `P` fragment and its terminating `F` stay unknown: this increment
does **not** reconstruct multiline/fragmented events. Two booleans track pending
chains independently by stream; no fragment contents are retained. A malformed or
oversized outer record conservatively marks both streams pending until their
next `F`. A followed-file generation boundary resets that state. Starting in the
middle of a stream cannot establish whether an unseen `P` preceded the first `F`.

In both modes, one outer physical line is one counted record, bytes describe the
outer input, and previews show the original bounded envelope. Input/activity time
remains processing time. Malformed envelopes increment parse failures; valid but
unsupported multiline/partial payloads only increment unknown. Use runtime output
or normalize upstream when event reconstruction is required. Apple unified input cannot be combined with an envelope.

Docker advises using its own tooling instead of reading daemon-owned live files;
these examples use exported captures. See the
[Docker format](https://docs.docker.com/engine/logging/drivers/json-file/) and
[Kubernetes CRI reader](https://github.com/kubernetes/kubernetes/blob/master/staging/src/k8s.io/cri-client/pkg/logs/logs.go).
