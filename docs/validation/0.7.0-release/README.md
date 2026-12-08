# Tell-Tail 0.7.0 candidate verification

The candidate is [0250841](https://github.com/zuchka/tell-tail/commit/025084159f2cd17ee7b75c8e2b41120669e6a3ed),
the merge of [PR #42](https://github.com/zuchka/tell-tail/pull/42).
All results below refer to that source. The preceding candidate had different
packaging. Its results do not count toward this release.

## Two checks skipped by the maintainer

On December 8, 2026 the maintainer explicitly requested skipping both
one-hour dashboard runs and the 30-minute fuzz runs. The
[extended workflow](https://github.com/zuchka/tell-tail/actions/runs/48182302036)
was cancelled. Its extra unpinned performance trials stopped with it.
The two skipped checks remain marked unpassed. Only this version and
source can use those exceptions. The two optional 24-hour scenarios were
left separate.

The 120-second macOS and Linux arm64 dashboard runs each verified 117,000
records with 12 terminal interactions. Peak sampled process-tree RSS was
6.88 MiB and 5.59 MiB respectively. These short runs cannot establish the
long-term memory plateau. CI passed 30-second smoke runs for framing,
classification and the timed engine. Extended fuzz coverage is absent.

## Completed checks

- [CI](https://github.com/zuchka/tell-tail/actions/runs/48182049512)
  passed the Rust feature matrix, CLI and output compatibility, terminal
  and shutdown checks, clean package installs, dependency audit and all
  147 browser tests. The p95 terminal updates were under 500 ms on both hosts.
  See the [dependency review](dependency-review.md) for the two advisory
  warnings and three yanked Serde packages.
- [Distribution](https://github.com/zuchka/tell-tail/actions/runs/48182049558)
  passed native builds, Homebrew checks and bundle verification for macOS
  arm64 and Linux arm64 and x86_64. See [installed checks](installed-checks.md)
  for the CLI, plugin, client coverage and known limitations.
- At a 3,600-second window and 16 MiB record limit, the 60-second runs
  peaked at 28.67 MiB for the Mac terminal and 22.20 MiB for Linux JSON
  against a 128 MiB limit. All 6,000 records matched on each platform.
- The [controlled Linux benchmark](https://github.com/zuchka/tell-tail/actions/runs/48182302104)
  used separate CPUs for producer and consumer. Five matched mixed-input
  pairs gave a median dashboard throughput loss of 2.81% against a 10%
  ceiling. Cached text and JSON medians were 15.63 million and 3.59 million
  records per second. Neither timing spread nor producer load triggered
  a warning. [Measurements](measurements.json) retain absolute rates,
  variation, hashes, memory samples and shutdown timings.
