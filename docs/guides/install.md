# Install Tell-Tail (`tt`)

Supported platforms: **Apple Silicon macOS (14+)** and **Linux (`x86_64` / `ARM64` static musl)**.

## Shell installer (recommended)

Download the checksum-verified `{{version}}` binary into `~/.local/bin/tt`:

```sh
curl -fsSL https://tell-tail.dev/install.sh | bash
~/.local/bin/tt .
```

To use bare `tt` in future shells, ensure `~/.local/bin` is on your `PATH`:

```sh
export PATH="$HOME/.local/bin:$PATH"
command -v tt
tt --version
```

You can inspect the shell script before running it at [tell-tail.dev/install.sh](https://tell-tail.dev/install.sh). It verifies `SHA256SUMS` and stages the download atomically before moving `tt` into place.

## Homebrew

```sh
brew install zuchka/tell-tail/tell-tail
tt --version
```

Upgrade later with `brew upgrade zuchka/tell-tail/tell-tail`.

## Cargo

Requires Rust 1.86 or later (CI builds with 1.89.0):

```sh
cargo install tell-tail --locked
```

Prefer a headless CLI/TUI-only binary without the embedded web server?

```sh
cargo install tell-tail --locked --no-default-features
```

## Verify your environment

Run the strictly read-only health check (creates zero files and modifies zero configs):

```sh
tt doctor
```

## Uninstall

Remove any optional key-scoped Claude Code hooks (and optionally purge the local SQLite archive and socket):

```sh
tt uninstall
tt uninstall --purge
rm -f ~/.local/bin/tt
```
