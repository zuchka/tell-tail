# Install Tell-Tail

Use an Apple Silicon Mac running macOS 14 or later, or x86_64 or ARM64 Linux.
Open a terminal in your project directory.

<a id="project-build"></a>

## Install and try it

```sh
curl -fsSL https://tell-tail.dev/install.sh | bash
~/.local/bin/tell-tail .
```

Choose files and coding agents with **↑/↓** and **Space**. Press **Enter** to
remember them. Review any Mac-wide settings, press **y** to apply and
restart the named client if prompted. [Watch a project](sources.md)

To use the short command in this shell, run these lines. Add the first
line to your shell startup file to keep it.

```sh
export PATH="$HOME/.local/bin:$PATH"
command -v tell-tail
tell-tail --version
```

Look for `~/.local/bin/tell-tail` under your home directory and version
`{{version}}`. Run `tell-tail .` again to resume. To reopen the picker,
press **s** in live Watch or run `tell-tail . --choose`.

## Try sample data

Run `tell-tail ai --demo --open` to [inspect synthetic tool calls](watch.md#practice-with-a-browser-demo)
in your browser. Stop the demo with **Ctrl+C** in the terminal.
For sample logs, run `tell-tail --demo`. Select an error around 16 seconds
and press **Enter**. Press **q** to quit.

![Inspect in a compact terminal showing a synthetic HTTP 504 response for checkout](screens/terminal-inspect.png "Inspect shows the retained record behind a preview. Here the checkout request took three seconds.")

## Other ways to install

Use `brew install ding-labs/tap/tell-tail` or `cargo install tell-tail --locked`. For an existing Homebrew install, use `brew upgrade ding-labs/tap/tell-tail`.

### Build from source

With Git and Rust 1.89 or later, install the [guide revision](https://github.com/zuchka/tell-tail/tree/{{ref}}) in a separate directory.

```sh
cargo install --locked --git https://github.com/zuchka/tell-tail.git \
  --rev {{ref}} --root "$HOME/.local/share/tell-tail-preview" tell-tail
~/.local/share/tell-tail-preview/bin/tell-tail .
```

## Connect your own tools

A file or pipe works offline. On a Mac, use the same [project picker](sources.md) to set up [tool results](watch.md#tracing), [command inspection](commands.md) and [history](history.md). No separate exporter package or chat plugin is needed.

[Read the monitor →](logs.md) [Troubleshoot installation →](troubleshooting.md)
{ .next }
