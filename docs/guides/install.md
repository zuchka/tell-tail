# Install Tell-Tail

The preview includes the new terminal and browser monitor. For the packaged release, use the [0.6.0 installation guide](https://tell-tail.dev/docs/install/).

## Install and try it

With Git and Rust 1.89 or later on macOS or Linux, build the exact revision used for these guides. The first build downloads dependencies. The separate install directory keeps the released binary in place.

```sh
cargo install --locked --git https://github.com/zuchka/tell-tail.git \
  --rev {{ref}} --root "$HOME/.local/share/tell-tail-preview" tell-tail
export PATH="$HOME/.local/share/tell-tail-preview/bin:$PATH"
tell-tail --demo
```

Look for **synthetic** in the source name. Around 16 seconds, select an error and press Enter. Press **q** to quit. This demo reads no personal logs.

![Inspect in a compact terminal showing a synthetic HTTP 504 response for checkout](screens/terminal-inspect.png "With your own file, Inspect shows the retained record behind a preview. Here the checkout request took three seconds.")

The PATH change applies to this shell. Open a new terminal to use your previous installation. Run `command -v tell-tail` to check which binary will run.

## Other ways to install

From a checkout of [this revision](https://github.com/zuchka/tell-tail/tree/{{ref}}), run `cargo build --locked` and replace `tell-tail` in the examples with `./target/debug/tell-tail`. The default build includes the browser.

## Connect your own tools

A file or pipe works offline. To add an agent, start with [supported desktop logs](watch.md) or a [synthetic server](servers.md). Tool results require an explicit capture setup.

[Read the monitor →](logs.md) [Troubleshoot installation →](troubleshooting.md)
{ .next }
