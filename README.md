# Tell-Tail

**See what’s busy, what’s gone quiet and what failed.**

Follow your API and worker logs beside Codex tool results and MCP server events.
Select a spike or a failure to inspect the evidence while new events keep arriving.

[Install Tell-Tail](#install-and-try-it) · [Project setup](docs/WORKSPACES.md#watch-a-project) · [Troubleshooting](docs/OPERATIONS.md)

## Watch a project

Run one command in your project directory with the [build from this checkout](#install-and-try-it).

```sh
tell-tail .
```

Tell-Tail finds log files and, on macOS, supported desktop activity. Use
**↑/↓** to move and **Space** to check what you want. Here’s a first run
with two logs selected and Codex tool monitoring ready to turn on.

```text
tell-tail  /  Project sources  shop
Codex · all chats on this Mac                Now
› [x] Monitor tool calls and timing          Off
  [ ] Inspect commands and nested calls      Off
  [ ] Remember activity for 7 days           Off
This project · 3 selected · 4 found
  [x] Show Codex tools here · all chats
  [ ] Codex Desktop MCP · all chats
  [x] logs/api.log
  [x] logs/worker.log
────────────────────────────────────────────────
Enter reviews changes · Now shows saved state
↑↓ Move   Space Toggle   a Add file   c Clear
Enter Review changes   Esc Cancel   q Quit
```

**Now** shows the current settings. The checkboxes show your choices.
Press **Enter** to save and watch. If a change affects all chats on this
Mac, review it and press **y** to apply. Restart Codex if prompted.

The next `tell-tail .` resumes your saved sources. Press **s** in live
Watch to change settings or scan for new files. To try a source list
without saving it, press **w** in the picker.

### What needs setup?

| What you want | Choose in the picker |
| --- | --- |
| Project logs | Select files, or press **a** to add a relative path. Works offline on macOS and Linux. |
| MCP server starts and failures | Select **Codex Desktop MCP** or **Claude Desktop MCP** when their logs are available on macOS. |
| Codex tool results and durations | **Monitor tool calls and timing** sets up local delivery and a background service on this Mac. |
| Commands, chat names and linked calls | **Inspect commands and nested calls** adds sensitive details when available. |
| Tool and MCP summaries across restarts | **Remember activity for 7 days** saves a local archive, capped at 100 MiB by default. Project choices are remembered even with history off. |

Codex includes the exporter. The Mac picker handles setup without additional
commands, plugins or a separate OpenTelemetry Collector. **Show Codex tools
here** controls this project's view. The calls come from all local Codex
chats. Hiding them here leaves capture running.

[Discovery rules and privacy](docs/WORKSPACES.md#what-is-discovered) · [Change capture settings](docs/WORKSPACES.md#what-do-the-three-settings-do)

## Watch one file

<a id="watch-your-own-logs"></a>

```sh
tell-tail app.log
```

Replace `app.log` with your file. Tell-Tail waits for new lines. Add
`--from start` to include existing ones. No log handy? Try `tell-tail --demo`.

<img src="docs/guides/screens/terminal.png" width="480" alt="A 48 × 14 terminal following api.log. Three error marks line up with three HTTP 504 timeouts.">

*Tell-Tail 0.7.0 in a 48 × 14 terminal with synthetic API traffic.*

Use ↑/↓ to select an error. **Enter** freezes the view for inspection while
collection continues. **Esc** goes back. **Space** catches up. Press **q** to quit.

<a id="everyday-workflows"></a>
<a id="inputs-and-output"></a>
<a id="local-web-dashboard"></a>

| To watch | Run |
| --- | --- |
| A command’s output | `my-app 2>&1 \| tell-tail` |
| Two files together | `tell-tail app.log --add-source worker.log` |
| The same file in a browser | `tell-tail app.log --open` |

A pipe supplies records for measurement.
Tell-Tail writes reports to stdout. [Read the monitor](docs/README.md)

## Install and try it

<a id="built-in-demo"></a>

**For the project picker**, install from this checkout with Rust 1.89 or
later. Run these commands from the repository root, then change to the
project you want to watch in the same terminal.

```sh
cargo install --locked --path .
export PATH="$HOME/.cargo/bin:$PATH"
```

**For the published release**, use the installer on macOS 14+ (Apple Silicon)
or Linux (x86_64 or ARM64). The 0.6.0 release predates the project picker.

```sh
curl -fsSL https://tell-tail.dev/install.sh | bash
export PATH="$HOME/.local/bin:$PATH"
tell-tail --demo
```

If you have multiple installations, `tell-tail --help` lists `--choose`
in builds with the picker. The demo uses synthetic data.

[Other install options](docs/COMMANDS.md#install-and-try-it) · [Released guides](https://tell-tail.dev/docs/) · [Preview](https://tell-tail.dev/docs/next/)

## Go further

<a id="desktop-system-logs"></a><a id="ai-activity"></a><a id="tool-call-tracing"></a><a id="mcp-diagnostics"></a><a id="investigate-a-failure"></a>

- [Add another file](docs/WORKSPACES.md) or watch [system logs](docs/WORKSPACES.md#input-boundaries), [tool calls](docs/PLUGIN-TRACING.md) and [MCP servers](docs/MCP.md).
- [Investigate a failure](docs/DESKTOP-ACTIVITY.md#investigate-reliability) or [troubleshoot missing logs](docs/OPERATIONS.md).

<a id="log-formats-with-minimal-setup"></a><a id="what-is-counted"></a><a id="webhook-alerts"></a><a id="operational-behavior"></a>

[Commands and output](docs/COMMANDS.md) · [Parsing](docs/LOG-FORMATS.md) · [Counting rules](docs/COMMANDS.md#what-is-counted) · [Webhook alerts](docs/COMMANDS.md#webhook-alerts) · [Limits](docs/COMMANDS.md#operational-behavior)

<a id="development"></a><a id="license"></a>

[Build and test](docs/DEVELOPMENT.md#build-and-test) · [MIT license](LICENSE) · Created and maintained by [Matt Abrams](https://github.com/zuchka).

### Coding agents in this checkout

Run `tell-tail .` to select files and agent sources together. New sources
start unchecked. **s** reopens the list. On macOS the picker can configure
the shared Codex CLI and Desktop exporter after review. See the
[client checks](docs/VALIDATION-AGENTS.md) for versions and limits.

Claude Code CLI can send tool outcomes and durations to that receiver.
Select **Claude Code · All projects** and restart Claude Code after review.
Passive Claude Desktop MCP diagnostics are a separate source.

Select **Pi** for this project's saved sessions. For unsaved sessions
on macOS, enable the Pi live extension in the same picker and reload Pi.
The [source guide](docs/guides/sources.md#pi-saved-sessions) covers both.

Cursor editor and Grok Build terminal hooks are experimental on macOS.
Both have fixture coverage only. See the [hook limitations](docs/guides/troubleshooting.md#cursor-hooks-show-no-results).

OpenCode 2.4.6 can be selected directly when its authenticated local
service is running. Watch reconnects after a restart. Press **i** on the
OpenCode row to opt into command previews for that project.
