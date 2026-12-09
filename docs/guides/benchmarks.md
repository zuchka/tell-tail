---
title: Benchmarks
---

# Benchmarks (v0.8.0)

Tell-Tail `0.8.0` retires the `0.7` in-memory parsing microbenchmark (`21 million logs/s`) in favor of **real end-to-end measurements** on the stripped release `tt` binary: live ingestion through the 6-pass secret scrubber into durable SQLite WAL + FTS5, cold end-to-end FTS5 CLI query latency, binary footprint, and idle process memory and file descriptors.

## Verified `0.8.0` results

Measured with [`scripts/bench_v2.py`](https://github.com/zuchka/tell-tail/blob/v0.8.0/scripts/bench_v2.py) on **Apple M3** (`macOS 27.0 arm64`, Rust `1.89.0`, `cargo build --release --locked`, `strip = true`, `lto = "thin"`):

| Measurement | `0.8.0` Result | Notes |
| --- | --- | --- |
| Stripped release binary (`tt`) | **5.93 MiB** (`6,222,432` bytes) | Single binary with embedded Web UI + bundled SQLite FTS5 (`SHA-256: 3c21b1a26065...`) |
| Idle footprint (`tt tail --ephemeral`) | **6.52 MiB RSS** (`6,672 KiB`) | **25** total process FDs (stdio, kqueue, UDS, SQLite, tokio); zero idle open session files |
| Live scrubbed ingestion (`tt tail - --ephemeral --json`) | **25,814 records/s** median (`2.54 MiB/s`) | 25,000 mixed JSON/logfmt/text records × 3 runs (`2,577,502` bytes/run), range `25,598–26,010 rec/s`, full 6-pass secret scrubbing + SQLite WAL + FTS5 |
| Cold FTS5 CLI query (`tt query --failed --text upstream --limit 50 --json`) | **5.74 ms** median | 5 cold process invocations over 10,000 scrubbed events (`5,402,624`-byte `events.sqlite3`), range `5.43–6.45 ms`, canary secret verified redacted |

## Why these numbers matter

- **Honest end-to-end path:** Every ingested record in the ingestion benchmark passes through line parsing (JSON, logfmt, and plain text), the 6-pass deterministic secret scrubber (PEM keys, URL credentials, auth headers, vendor tokens, sensitive keys, and Shannon entropy), and durable SQLite WAL + FTS5 indexing—not a stripped synthetic parser loop.
- **FD budget safety on macOS:** Because macOS defaults to `ulimit -n 256`, Tell-Tail uses a single directory poller with bounded read-and-close offsets rather than holding open `kqueue` watchers on hundreds of historical agent transcripts. Even in repos with hundreds of session files, idle FDs stay flat.
- **Cold query speed:** `5.74 ms` includes process startup, opening the `5.4 MiB` WAL database, executing an FTS5 full-text + verdict filter query, serializing 50 JSON rows, and exiting—fast enough for interactive CLI scripts and agent sub-calls.

## Reproduce locally

Build the release binary and run the pure-stdlib benchmark harness from a checkout of Tell-Tail:

```sh
cargo build --release --locked
python3 scripts/bench_v2.py --binary target/release/tt --report work/bench-0.8.0.json
```

The harness fails automatically if any canary secret (`sk-proj-...`) leaks into SQLite or query output, ensuring every benchmark run also verifies scrubbing integrity.
