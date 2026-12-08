# Install Tell-Tail

The live monitor requires Tell-Tail 0.7.0 or later. The installer supports Apple Silicon Macs running macOS 14+ and x86_64 or ARM64 Linux.

## Install and try it

```sh
curl -fsSL https://tell-tail.dev/install.sh | bash
export PATH="$HOME/.local/bin:$PATH"
tell-tail --version
tell-tail --demo
```

Look for **synthetic** in the source name. Around 16 seconds, select an error and press Enter. Press **q** to quit. This demo reads no personal logs.

![Inspect in a compact terminal showing a synthetic HTTP 504 response for checkout](screens/terminal-inspect.png "With your own file, Inspect shows the retained record behind a preview. Here the checkout request took three seconds.")

The PATH change applies to this shell. Add it to your shell startup file to keep it. Run `command -v tell-tail` to check which binary will run.

## Other ways to install

Use `brew install ding-labs/tap/tell-tail` or `cargo install tell-tail --locked`. For an existing Homebrew install, use `brew upgrade ding-labs/tap/tell-tail`.

To try the exact revision of these guides alongside a release, use Git and Rust 1.89 or later.

```sh
cargo install --locked --git https://github.com/zuchka/tell-tail.git \
  --rev {{ref}} --root "$HOME/.local/share/tell-tail-preview" tell-tail
~/.local/share/tell-tail-preview/bin/tell-tail --demo
```

From a checkout of [this revision](https://github.com/zuchka/tell-tail/tree/{{ref}}), run `cargo build --locked` and replace `tell-tail` in the examples with `./target/debug/tell-tail`. The default build includes the browser.

## Connect your own tools

A file or pipe works offline. To add an agent, start with [supported desktop logs](watch.md) or a [synthetic server](servers.md). Tool results require an explicit capture setup.

[Read the monitor →](logs.md) [Troubleshoot installation →](troubleshooting.md)
{ .next }
