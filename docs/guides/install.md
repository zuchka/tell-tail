# Install Tell-Tail

The installer supports Apple Silicon Macs running macOS 14+ and x86_64 or ARM64 Linux. The 0.6.0 release predates the project picker. Check for `--choose` in `tell-tail --help` to see whether your installed copy accepts directories.

## Get the project picker { #project-build }

To install the exact revision of these guides alongside a release, use Git and Rust 1.89 or later.

```sh
cargo install --locked --git https://github.com/zuchka/tell-tail.git \
  --rev {{ref}} --root "$HOME/.local/share/tell-tail-preview" tell-tail
export PATH="$HOME/.local/share/tell-tail-preview/bin:$PATH"
```

In the same terminal, change to a project directory and run `tell-tail .`. Choose your logs and agents, then press **Enter** to remember them. [Follow the walkthrough](sources.md).

Already have [this checkout](https://github.com/zuchka/tell-tail/tree/{{ref}})? Run `cargo build --locked` in its root and try `./target/debug/tell-tail /path/to/project` without installing it. The default build includes the browser and macOS capture support. The picker can set up Codex, Claude Code CLI and the bundled Pi extension on a Mac. Saved Pi sessions and an existing authenticated OpenCode v2 service use local readers. [Check tested versions and platform limits](plugin-tracing.md#development-client-checks).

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

## Connect your own tools

A file or pipe works offline. On a Mac, use the same [project picker](sources.md) to set up [tool results](watch.md#tracing), [command inspection](commands.md) and [history](history.md). No separate exporter package or chat plugin is needed.

[Read the monitor →](logs.md) [Troubleshoot installation →](troubleshooting.md)
{ .next }
