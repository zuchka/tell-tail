# Log throughput benchmarks

Tell-Tail 0.7.0 processed **21.0 million 200-byte text logs per second**
in the terminal on an Apple M3. With mixed input, the median was
**8.9 million records per second**. Both figures measure a single stream
piped into the running Rust monitor.

The stripped macOS arm64 executable was **9.6 MB** (9,592,448 bytes),
including the built-in browser UI. File size varies by platform.

## Results

Five timed runs per workload and output mode, December 8, 2026.
Each row gives the median and the slowest and fastest runs in logs per second.

| Input | Output | Records per run | Median | Range |
| --- | --- | ---: | ---: | ---: |
| 200-byte text | Terminal | 112,940,800 | 21,029,812 | 20,210,833–21,891,391 |
| 200-byte text | JSON reports | 112,940,800 | 22,113,428 | 20,712,950–22,777,214 |
| Mixed | Terminal | 48,115,200 | 8,934,896 | 8,606,556–9,692,184 |
| Mixed | JSON reports | 48,115,200 | 9,409,188 | 8,464,731–9,523,562 |

The mixed runs varied by more than 10% of the median in both modes.
Treat them as a range. The harness found sufficient producer capacity
for both workloads.

## What the benchmark measures

- **Text** repeats a seeded batch of 100 lines, each 200 bytes including
  the newline. Each batch contains 90 INFO, nine WARN and one ERROR.
- **Mixed** combines text, JSON and logfmt with deliberately malformed
  JSON and an oversized record. Each batch has 100 lines. The counts
  include the expected parsing failures.
- **Terminal** runs the live view in a 100 × 26 pseudo-terminal with a
  60-second window. **JSON** writes periodic reports. The harness warms
  both modes, sizes the workload for roughly five seconds, then varies
  the order within each pair. It divides the verified record count by
  wall time through final reporting.
- Each run checks bytes, record and severity counts, parsing failures,
  oversized lines, skipped bytes and partial records. All 20 measured
  runs passed. The producer feeds stdin as fast as it can. Disk speed,
  line length, parsing rules and concurrent sources affect other workloads.
  Agent calls and browser rendering have different costs.

## Reproduce the measurement

Use the [0.7.0 source](https://github.com/zuchka/tell-tail/tree/9b46e76b912aab0b6ead5f9e6c5278fcf6512c25)
with Rust 1.89.0 and Python 3. The test machine ran macOS 27.0 on an Apple M3.
From the checkout root, run the following on Apple Silicon.

```sh
cargo build --locked --release --target aarch64-apple-darwin
binary=target/aarch64-apple-darwin/release/tell-tail
wc -c < "$binary"
python3 scripts/benchmark.py --suite stream --binary "$binary" \
  --seconds 5 --pairs 5 --seed 1 --profile sustained --report work/sustained.json
python3 scripts/benchmark.py --suite stream --binary "$binary" \
  --seconds 5 --pairs 5 --seed 1 --profile mixed --report work/mixed.json
```

Read `streaming.throughput.tui.median` in each report. The reports also
include each trial, fixture hashes, machine details and measurement warnings.
The measured executable’s SHA-256 was
`99de7fb6bc03d3af454a8d9c8dbf76c5e1c942bc9abad6919a8ea57a8fc71329`.

[Benchmark harness](https://github.com/zuchka/tell-tail/blob/9b46e76b912aab0b6ead5f9e6c5278fcf6512c25/scripts/benchmark.py) · [Input generator and count checks](https://github.com/zuchka/tell-tail/blob/9b46e76b912aab0b6ead5f9e6c5278fcf6512c25/scripts/soak_support.py)
