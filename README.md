# Tell-Tail

**See what’s busy, what’s gone quiet and what failed.**

Leave Tell-Tail beside your code. It follows local logs, measures activity
and keeps recent errors close at hand. One file works offline without an
account or background service. [Install Tell-Tail](#install-and-try-it)

<a id="watch-your-own-logs"></a>

```sh
tell-tail app.log
```

Replace `app.log` with your file. Tell-Tail waits for new lines. Add
`--from start` to include existing ones. No log handy? Try `tell-tail --demo`.

<img src="docs/guides/screens/terminal.png" width="480" alt="A 48 × 14 terminal following api.log. Three error marks line up with three HTTP 504 timeouts.">

*Source build, 48 × 14 terminal, synthetic API traffic.*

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

These examples use the source build. A pipe supplies records for measurement.
Tell-Tail writes reports to stdout. [Read the monitor](docs/README.md)

## Install and try it

<a id="built-in-demo"></a>

**For the monitor shown above**, run `cargo build --locked` in this checkout
and use `./target/debug/tell-tail` in place of `tell-tail`.

**For the 0.6.0 release**, install on macOS 14+ (Apple Silicon) or Linux
(x86_64 or ARM64). This version has separate Logs and AI Activity pages.
Open a file in its browser with `tell-tail app.log --output web --open`.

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
