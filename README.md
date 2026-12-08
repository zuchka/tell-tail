# Tell-Tail

**See what’s busy, what’s gone quiet and what failed.**

Watch your application logs, Codex tool results and MCP servers in one
terminal. [Install Tell-Tail](#install-and-try-it)

## Watch a project

In a build from this checkout, run this in your project directory.

```sh
tell-tail .
```

Use **↑/↓** and **Space** to choose logs and agents. Press **Enter** to
save and watch. The next `tell-tail .` resumes that project. Press **s**
in live Watch to reopen settings, or **w** in the picker to watch once.

Files work offline. On macOS, the same picker shows which Codex settings
are on and lets you change tool monitoring, command inspection and local
history. Review any changes that affect all chats and press **y** to
confirm. Restart Codex if prompted. No separate setup commands are needed.

[What gets discovered and what needs setup?](docs/WORKSPACES.md#watch-a-project)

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

Install Tell-Tail 0.7.0 on macOS 14+ (Apple Silicon) or Linux
(x86_64 or ARM64). If you already use Tell-Tail, check
`tell-tail --version` after upgrading.

```sh
curl -fsSL https://tell-tail.dev/install.sh | bash
export PATH="$HOME/.local/bin:$PATH"
tell-tail --demo
```

[Other install options](docs/COMMANDS.md#install-and-try-it) · [Released guides](https://tell-tail.dev/docs/) · [Preview](https://tell-tail.dev/docs/next/)

## Go further

<a id="desktop-system-logs"></a><a id="ai-activity"></a><a id="tool-call-tracing"></a><a id="mcp-diagnostics"></a><a id="investigate-a-failure"></a>

- [Add another file](docs/WORKSPACES.md) or watch [system logs](docs/WORKSPACES.md#input-boundaries), [tool calls](docs/PLUGIN-TRACING.md) and [MCP servers](docs/MCP.md).
- [Investigate a failure](docs/DESKTOP-ACTIVITY.md#investigate-reliability) or [troubleshoot missing logs](docs/OPERATIONS.md).

<a id="log-formats-with-minimal-setup"></a><a id="what-is-counted"></a><a id="webhook-alerts"></a><a id="operational-behavior"></a>

[Commands and output](docs/COMMANDS.md) · [Parsing](docs/LOG-FORMATS.md) · [Counting rules](docs/COMMANDS.md#what-is-counted) · [Webhook alerts](docs/COMMANDS.md#webhook-alerts) · [Limits](docs/COMMANDS.md#operational-behavior)

<a id="development"></a><a id="license"></a>

[Build and test](docs/DEVELOPMENT.md#build-and-test) · [MIT license](LICENSE) · Created and maintained by [Matt Abrams](https://github.com/zuchka).
