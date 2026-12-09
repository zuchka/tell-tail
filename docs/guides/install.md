# Install Tell-Tail

Use an Apple Silicon Mac running macOS 14 or later, or x86_64 or ARM64 Linux.
Open zsh or Bash in your project directory and paste both lines.

<a id="project-build"></a>

## Install and try it

```sh
source /dev/stdin <<<"$(curl -fsSL https://tell-tail.dev/install.sh)"
tell-tail .
```

Choose files and coding agents with **↑/↓** and **Space**. Press **Enter** to
remember them. Review any Mac-wide settings, press **y** to apply and
restart the named client if prompted. [Watch a project](sources.md)

Run `tell-tail .` again to resume. To reopen the picker, press **s** in
live Watch or run `tell-tail . --choose`.

The installer verifies the download and makes `~/.local/bin/tell-tail`
available in this terminal immediately. On macOS, it also adds
`~/.local/bin` to PATH for future terminals when needed. It uses `.zshrc`
for zsh or your Bash login profile. It leaves symlinks and unwritable
profiles alone. On Linux it only updates the current shell.

To check an upgrade, run `command -v tell-tail` and `tell-tail --version`.
Look for `~/.local/bin/tell-tail` under your home directory and version
`{{version}}`.

## Try sample data

Run `tell-tail ai --demo --open` to [inspect synthetic tool calls](watch.md#practice-with-a-browser-demo)
in your browser. Stop the demo with **Ctrl+C** in the terminal.
For sample logs, run `tell-tail --demo`. Select an error around 16 seconds
and press **Enter**. Press **q** to quit.

![Inspect in a compact terminal showing a synthetic HTTP 504 response for checkout](screens/terminal-inspect.png "Inspect shows the retained record behind a preview. Here the checkout request took three seconds.")

## Other ways to install

Use `brew install zuchka/tell-tail/tell-tail` or `cargo install tell-tail --locked`. For an existing Homebrew install, use `brew upgrade zuchka/tell-tail/tell-tail`.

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
