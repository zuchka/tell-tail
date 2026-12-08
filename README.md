# Tell-Tail

**See what’s busy, what’s gone quiet and what failed.**

Follow API and worker logs beside coding agent calls and MCP server events.
Select a spike or a failure to inspect the evidence while new events keep arriving.

[Install Tell-Tail](#install-and-try-it) · [Project setup](docs/WORKSPACES.md#watch-a-project) · [Troubleshooting](docs/OPERATIONS.md)

## Watch a project

Run one command in your project directory with the [build from this checkout](#install-and-try-it).

```sh
tell-tail .
```

Tell-Tail finds log files and local agents. Use **↑/↓** and **Space** to
choose the sources you want. New sources start unchecked. This example
follows two logs, Codex and Pi. Only Pi can show command inputs.

<img src="docs/guides/screens/agent-picker.png" width="740" alt="Project picker with two log files, Codex and Pi selected. Pi inspection is checked. Saved activity is off.">

**Now** shows the current settings. Press **Enter** to save and watch.
If a change affects other chats or projects, review it and press **y**
to apply. Restart or reload the named client when prompted. The macOS
picker handles the local setup, including the shared login service.

The next `tell-tail .` resumes those sources even with history off.
Press **s** in live Watch to find new files or agents. Hiding an agent
here leaves it available elsewhere. Use **w** to try a list once with
your current capture settings. Press **Enter** on an agent to inspect a
call. When **Private input available** appears, **i** shows or hides it.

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
