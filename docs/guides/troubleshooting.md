# Troubleshooting

## I ran `tell-tail .` and the picker didn’t open

Press **s** in live Watch or run `tell-tail . --choose` to review a saved project.
If you see a directory error, check `command -v tell-tail` and `tell-tail --version`.
[Install 0.7.0 or later](install.md#project-build) and use an interactive terminal
at least 48 columns wide and 14 rows high.

## A log or desktop client is missing

Press **s** to scan again. The picker skips hidden entries, links and common build directories. Press **a** in the picker to add a project-relative path and **Enter** to save it. A file added directly in Watch lasts for this run. [Discovery limits](workspaces.md#what-is-discovered)

On macOS, desktop rows appear after the client writes a supported log. If a setting shows **?**, Tell-Tail couldn't verify it. Check for a third-party exporter, an edited setup or an unreadable history store. On Linux, check for project files, saved Pi sessions or an existing OpenCode v2 service.

## My file looks empty or shows no errors

By default Tell-Tail waits for new lines. Check that the reader is connected, the display is live and your program writes complete lines. Try `tell-tail app.log --from start --open`. Choose **Inspect → Measurements and parsing**. Open **Live charts and exact totals** to see new arrivals. If session entries climb but the error count seems low, [check severity recognition](parsing.md).

![Ingestion diagnostics for parse failures, oversized records, pending bytes and backlog](screens/diagnostics.png "Pending bytes can be a partial line. A rising file backlog means the reader is falling behind.")

## My shell can’t find Tell-Tail

If you previously piped the installer to Bash, [run the current installer](install.md#install-and-try-it) in zsh or Bash. It updates PATH in the same terminal. If your shell manages its own startup files, you can also run `~/.local/bin/tell-tail .` directly. Check `command -v tell-tail` if an older copy runs.

## The browser didn’t open

Visit the exact `127.0.0.1` address and port printed by Tell-Tail. Keep the terminal running. Stop a foreground monitor with **Ctrl+C**. For the managed Mac collector, use the URL from `tell-tail tracing status`.

## I see events but no tool calls

Open project settings. Check **Monitor tool calls and timing** and **Show Codex tools here**. **On** means capture is configured. For **No results**, restart Codex after setup and run a tool. For **Offline**, the files keep updating. When the collector returns, press **s** and **Enter** to reconnect.

If results still don’t appear, [check receipt with doctor](doctor.md).

Check **Sources → Coverage and trace setup** on the agent collector. Passive desktop logs show connections and server failures. [Live Codex tool results](watch.md#tracing) require an exporter and a Codex restart. [Command inspection](commands.md) is a separate choice. The demo can’t verify live receipt.

## An MCP server still looks broken

Select the failed server event in Watch. Check the client, server and run in Inspect. Another run’s success won’t close this failure. For repeated failures, open **Source details → MCP diagnostics → Failure groups**. [Look for the matching ready event](servers.md#verify-recovery).

## My saved link expired

A restart can invalidate an in-memory selection. Saved bookmarks also expire when records age out or are purged. Refresh for the remaining records. To preserve a specific result independently of retention, [save an incident](incidents.md).

### Check local agent delivery

In the macOS picker, focus a configured exporter or live observer and press **v**. “Delivery OK”
confirms the local receiver accepted its credential. Look for the separate
last-result age or “waiting for first result”. The check contributes no
tool calls or saved activity. Restart the named client if prompted, then
use a tool and check again. If delivery is unavailable, open **s** to
review the current setup. A policy lock leaves other sources usable.

### Cursor hooks show no results

The macOS picker offers experimental user-level result hooks. The editor
adapter has fixture coverage only. Reload the editor after review. A
permission hook can block an action if its response is malformed, so
Tell-Tail subscribes only to passive completion and failure events. It
returns no instructions, even on delivery failure. A multi-root workspace
without a unique match cannot be shown as this project. The observer
ignores supplied transcript paths, error text, model parameters and output.
A changed or incompatible hook file stays untouched.

The Grok Build adapter uses a separate user-level file and handles
completion, failure and permission-denied notifications. A terminal reading
a compatible editor file also supplies a Grok environment marker. The editor
observer ignores that invocation. A missing tool ID stays uncorrelated.
Subagent lifecycle notifications alone do not identify individual calls.
Optional inspection allows bounded command previews and explicit parent
tool links where supplied. Legacy Cursor terminal support and actual
delivery from both clients remain unverified. Follow the client's own
trust prompts for your project. Tell-Tail never grants trust.

### Repair a stopped local collector

In live Watch press **s**, then **r** on a Mac with an owned collector.
Review the restart with **Enter** and confirm with **y**. The restart
clears live evidence, preserves the receiver credential and leaves the
archive alone. Press **v** on a configured exporter or observer to check
local delivery. A healthy receiver can still be waiting for its first
real result. If another tool owns the settings, leave them alone and
keep watching the files. A manual edit can prevent automatic repair.

[Diagnose missing telemetry →](doctor.md) [Find less common issues →](operations.md#diagnosing-unexpected-results)
{ .next }
