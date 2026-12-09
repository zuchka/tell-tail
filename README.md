# Tell-Tail

**You tail your logs.<br>Now tail your agents.**

**`tail -f` for agents.**

See AI tool calls, timing and failures alongside your app logs.
Inspect a call while new events keep coming in. Tell-Tail runs locally
in your terminal or browser.

<a id="install-and-try-it"></a>

## Watch a project

Paste both lines into zsh or Bash in your project directory on an Apple
Silicon Mac (macOS 14+) or x86_64 or ARM64 Linux. On Mac, the installer
also saves the PATH change in your shell startup file when needed.

```sh
source /dev/stdin <<<"$(curl -fsSL https://tell-tail.dev/install.sh)"
tell-tail .
```

Already installed? Run `tell-tail .`. Use **↑/↓** and **Space** to choose
logs and agents. Press **Enter** to remember them. Review any Mac-wide
changes and press **y** to apply. Reload the named client if prompted.

<img src="docs/guides/screens/agent-watch.png" width="544" alt="A 48 × 14 terminal showing two logs, Codex and an MCP server. Codex has eight tool calls and one failure. The selected process exited with code 1.">

*Eight calls. One failed. Synthetic data in Tell-Tail 0.7.0.*

Press **Enter** on Codex. In this example the host completed the tool call,
but the test process exited with code 1. **Esc** goes back to the frozen
minute. **Space** catches up. Press **q** to quit.

<a id="built-in-demo"></a>

Try synthetic agent calls in your browser with `tell-tail ai --demo --open`.
[Install options and PATH](docs/COMMANDS.md#install-and-try-it) · [Project walkthrough](docs/WORKSPACES.md#watch-a-project) · [Troubleshooting](docs/OPERATIONS.md)

The next `tell-tail .` resumes your selection. **s** in live Watch
rescans or changes the list. New sources start unchecked. Press **w** in
the picker to try a list once with current capture settings. Your project
remembers its sources even with activity history off. If you enabled
inspection and **Private input available** appears, press **i** in Inspect
to show or hide the selected command.

### What needs setup?

| What you want | Choose in the picker |
| --- | --- |
| Project logs | Select files, or press **a** to add a relative path. Works offline on macOS and Linux. |
| Codex CLI and Desktop | On macOS, **Monitor tool calls and timing** covers all chats sharing the exporter. **Show Codex tools here** controls visibility. |
| Claude Code CLI | Select **Claude Code · All projects** on macOS and restart Claude Code after confirming. Delivery from the Desktop Code tab is unverified. |
| Pi | Select **Pi · This project** for saved results. On macOS, turn on **Pi · live extension and timing** for unsaved sessions and reload Pi. |
| OpenCode | Select **OpenCode · This project** to attach to an existing authenticated local service. Tested with 2.4.6. Press **i** to allow command previews. |
| Cursor editor or Grok Build terminal | Experimental macOS user hooks have fixture coverage only. Actual client delivery is unverified. |
| MCP server starts and failures | Select **Codex Desktop MCP** or **Claude Desktop MCP** when those logs are available on macOS. These are separate from tool results. |
| Tool and MCP summaries across restarts | **Remember activity for 7 days** saves collector summaries locally, capped at 100 MiB by default. |

[Discovery and scope](docs/WORKSPACES.md#what-is-discovered) · [Client versions and limits](docs/PLUGIN-TRACING.md#development-client-checks) · [Verification record](docs/VALIDATION-AGENTS.md)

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

[Install Tell-Tail](https://tell-tail.dev/docs/install/) · [Read the guides](https://tell-tail.dev/docs/) · [Build from source](docs/DEVELOPMENT.md#build-and-test)

## Performance

Built in Rust. The macOS arm64 binary is 9.6 MB, including the browser UI.
On an Apple M3 the terminal monitor processed a median of 21 million
200-byte text logs/s and 8.9 million mixed records/s over five runs.
[Benchmarks and reproduction steps](https://tell-tail.dev/docs/benchmarks/)

## Go further

<a id="desktop-system-logs"></a><a id="ai-activity"></a><a id="tool-call-tracing"></a><a id="mcp-diagnostics"></a><a id="investigate-a-failure"></a>

- [Add another file](docs/WORKSPACES.md) or watch [system logs](docs/WORKSPACES.md#input-boundaries), [tool calls](docs/PLUGIN-TRACING.md) and [MCP servers](docs/MCP.md).
- [Investigate a failure](docs/DESKTOP-ACTIVITY.md#investigate-reliability) or [troubleshoot missing logs](docs/OPERATIONS.md).

<a id="log-formats-with-minimal-setup"></a><a id="what-is-counted"></a><a id="webhook-alerts"></a><a id="operational-behavior"></a>

[Commands and output](docs/COMMANDS.md) · [Parsing](docs/LOG-FORMATS.md) · [Counting rules](docs/COMMANDS.md#what-is-counted) · [Webhook alerts](docs/COMMANDS.md#webhook-alerts) · [Limits](docs/COMMANDS.md#operational-behavior)

<a id="development"></a><a id="license"></a>

[Build and test](docs/DEVELOPMENT.md#build-and-test) · [MIT license](LICENSE) · Created and maintained by [Matt Abrams](https://github.com/zuchka).
