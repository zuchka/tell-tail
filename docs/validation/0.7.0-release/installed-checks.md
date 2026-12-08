# Installed checks for Tell-Tail 0.7.0

On December 8, 2026, I tested the Apple Silicon archive built from
`025084159f2cd17ee7b75c8e2b41120669e6a3ed` on macOS 27.0 arm64.
The [build](https://github.com/zuchka/tell-tail/actions/runs/48182049558)
produced the archives for all three targets. I verified the manifest and
checksums with `scripts/release_artifacts.py` and ran
`scripts/check_release_archive.py` on the Mac archive. The version, four
input records, embedded dashboard, MCP view and opener failure checks
passed. [Measurements](measurements.json) include the binary and ZIP hashes.

## Extracted executable

I pointed `TELL_TAIL_TEST_BINARY` and `TELL_TAIL_BIN` at the extracted
executable. All 12 project scenarios in `scripts/check_project_terminal.py`
passed, including empty projects, discovery, selection, resume, rescan
and mixed agents. The multi-source and attached terminal scripts passed
with live file intake, frozen inspection, resize and collector restart.

The browser suite passed 145 headless cases with three test workers.
Both headed visibility cases passed separately with `RUN_HEADED_TESTS=1`.
That includes the history, cross-tab and hidden-tab cases that had intermittent
failures during [PR #41](https://github.com/zuchka/tell-tail/pull/41).
All 147 also passed on Linux on the merged commit. The cause of the
intermittent history and cross-tab failures remains open.

The maximum TUI run used a 3,600-second window, a 16 MiB record limit,
100 records per second and the mixed profile for 60 seconds with terminal
interaction. All 6,000 records matched. Combined sampled RSS peaked at
28.67 MiB and shutdown took 146 ms.

## Agent setup and recovery

The probes used disposable homes, local services and mock inference.
The real executables ran locally. No live agent settings were changed.

| Check | Result |
| --- | --- |
| `scripts/check_agent_clients.py` | Codex CLI 0.171.0-alpha.13.2 in interactive and exec modes, Claude Code CLI 2.1.220 including a nested call, and Pi 1.5.2 all passed with inspection off and on. Claude Desktop's bundled runtime 2.1.209 also passed as a standalone CLI. |
| `scripts/check_opencode.py` | OpenCode 2.4.6 delivered a successful read, a failed read and a shell call. Private command inspection, offline transition, restart and opt-out passed. |
| `scripts/check_agent_hooks.py` | Passive Cursor and Grok Build observer fixtures passed. Neither client was installed. |
| Two opt-in Rust tests | The extracted executable passed the isolated launchd lifecycle test. A disposable OpenCode service passed registration and authenticated stream checks. |
| `scripts/check_agent_install.py` | The source package built outside the checkout with a random test label and two temporary ports. The `tell-tail .` picker passed setup, two worktrees, rollback, repair, removal, Pi reinstall and saved history. |
| `scripts/package-tracing-plugin.py` | Both local marketplace and standalone ZIPs contained the same desktop-panel executable and clean candidate identity. The packaged panel passed the chat isolation test. No catalog was updated. |

The [client verification table](../../VALIDATION-AGENTS.md#evidence-and-remaining-client-work)
still applies. In particular, simultaneous Codex Desktop and CLI capture,
the Claude Desktop Code tab, native Cursor and Grok Build delivery,
Pi interruptions and live OpenCode on Linux remain unverified.

The Linux arm64 archive also passed all four applicable project PTY
scenarios in an isolated Linux 6.10.14 container. They covered project
resume, an empty directory, rescan and saved Pi input.
