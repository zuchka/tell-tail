---
title: Benchmarks
---

# Benchmarks (v0.10.0)

Tell-Tail `0.8`+ retires the `0.7` in-memory parsing microbenchmark (`21 million logs/s`) in favor of **real end-to-end measurements** on the stripped release `tt` binary: live ingestion through the 6-pass secret scrubber into durable SQLite WAL + FTS5, cold end-to-end FTS5 CLI query latency, binary footprint, and idle process memory and file descriptors.

## Verified `0.10.0` results

Measured with [`scripts/bench_v2.py`](https://github.com/zuchka/tell-tail/blob/v0.10.0/scripts/bench_v2.py) on **Apple M3** (`macOS 27.0 arm64`, Rust `1.89.0`, `cargo build --release --locked`, `strip = true`, `lto = "thin"`):

| Measurement | `0.10.0` Result | Notes |
| --- | --- | --- |
| Stripped release binary (`tt`) | **6.62 MiB** (`6,939,536` bytes) | Single binary with embedded Web UI + bundled SQLite FTS5 + 8 passive agent adapters (`SHA-256: a128bf839302...`) |
| Idle footprint (`tt tail --ephemeral`, empty home) | **6.41 MiB RSS** (`6,560 KiB`) | **9** total process FDs (`3 KQUEUE`, `3 CHR`, `3 unix`); lazy multiplexed watcher opens `0` dormant FDs and `--ephemeral` binds no UDS socket |
| Populated watch footprint (`tt watch <proj> --web`, 380 files) | **8.38 MiB RSS** (`8,576 KiB`) | **119** total process FDs under stock `ulimit -n 256` across passive sources (120 Codex, 120 Claude, 40 Antigravity, 60 Cursor + `state.vscdb`, 40 `.log` files): `66 REG` (`O_EVTONLY` kqueue vnodes + SQLite WAL), `33 DIR`, `12 KQUEUE`, `4 unix`, `2 CHR`, `1 PIPE`, `1 IPv4`; `0` idle session read handles |
| Live durable scrubbed ingestion (`tt tail - --json`) | **24,577 records/s** median (`2.42 MiB/s`) | 25,000 mixed JSON/logfmt/text records × 3 runs (`2,577,502` bytes/run), range `24,470–24,632 rec/s`, full 6-pass secret scrubbing + durable on-disk SQLite WAL + FTS5 (`13.2 MiB` DB) |
| Cold FTS5 CLI query (`tt query --failed --text upstream --limit 50 --json`) | **5.42 ms** median | 5 cold process invocations over 10,000 scrubbed events (`5,582,848`-byte `events.sqlite3`, strictly read-only open), range `5.21–5.70 ms`, canary secret verified redacted |

## Why these numbers matter

- **Honest end-to-end durable path:** Every ingested record in the ingestion benchmark passes through line parsing (JSON, logfmt, and plain text), the 6-pass deterministic secret scrubber (PEM keys, URL credentials, auth headers, 38 vendor tokens, sensitive keys, and Shannon entropy), and durable on-disk SQLite WAL + FTS5 indexing—not an `--ephemeral` RAM table or a stripped synthetic parser loop.
- **Bounded `kqueue` FD budget on macOS:** Because macOS defaults to `ulimit -n 256`, Tell-Tail never calls `RecursiveMode::Recursive` on `kqueue` and holds `0` idle read handles on session files (open → seek → drain → close). Instead, all passive JSONL session parsers share one lazy multiplexed OS watcher and watch only a capped set of newest active directories and files with non-recursive `kqueue` watches—verified at **9 total FDs** idle (`6.41 MiB RSS`) and **119 total FDs** (`8.38 MiB RSS`) with 380 files under `RLIMIT_NOFILE=256`.
- **Cold query speed:** `5.42 ms` includes process startup, opening the `5.6 MiB` WAL archive strictly read-only (zero `-wal`/`-shm` creation on checkpointed DBs), executing an FTS5 full-text + verdict filter query, serializing 50 JSON rows, and exiting—fast enough for interactive CLI scripts and agent sub-calls.

## Reproduce locally

Build the release binary and run the pure-stdlib benchmark harness from a checkout of Tell-Tail:

```sh
cargo build --release --locked
python3 scripts/bench_v2.py --binary target/release/tt --report work/bench-0.10.0.json
```

The harness fails automatically if any canary secret (`sk-proj-...`) leaks into SQLite or query output, ensuring every benchmark run also verifies scrubbing integrity.
