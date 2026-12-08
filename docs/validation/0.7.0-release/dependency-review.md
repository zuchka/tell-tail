# Dependency review for 0.7.0

The [audit on the frozen candidate](https://github.com/zuchka/tell-tail/actions/runs/48182049512/job/147887319901)
at `025084159f2cd17ee7b75c8e2b41120669e6a3ed` reported zero vulnerabilities
and two informational unsoundness warnings. It also reported three yanked packages. The RustSec database revision
was `35cac1c5054654c38bccc4e77818412dd03f1f3d` on December 8, 2026.
The SHA-256 of the downloaded `audit.json` was
`64a135ade852ba2f8b24613b8523f2dfb093220576407551ce2f9f8a0bf8d935`.

I resolved the locked normal dependency trees for Apple Silicon and both
Linux musl targets, plus the Apple Silicon `desktop-panel` build. The union
contained 172 package/version pairs including Tell-Tail. I searched the
resolved Rust sources for the affected symbols and reviewed the matches.

| Warning | Findings |
| --- | --- |
| RUSTSEC-2026-0486 · rustix 1.1.5 | The affected functions read or list extended attributes with an empty buffer. Searches for `getxattr`, `listxattr` and their `l` and `f` variants found only the rustix implementations, libc bindings and comments. No consumer called those APIs. |
| RUSTSEC-2026-0386 · tokio 1.52.3 | Passing an invalid or non-owned file descriptor to an `AsyncFd` constructor can violate I/O safety. All `AsyncFd` matches were in Tokio itself. Outside its implementation they were re-exports, documentation or comments. |

Both warnings remain visible in CI. This source review applies to these
builds. Repeat it when dependencies change or a caller starts using either
API. The search cannot establish the absence of all possible runtime paths.

To repeat the review, use `cargo metadata --locked --format-version 1
--features desktop-panel` to locate each package. Match package names
and versions to the output of the following commands, then inspect the
Rust source files for each match.

```sh
for target in aarch64-apple-darwin aarch64-unknown-linux-musl x86_64-unknown-linux-musl
do
  cargo tree --locked --edges normal --target "$target" --prefix none --format '{p}'
done
cargo tree --locked --edges normal --features desktop-panel \
  --target aarch64-apple-darwin --prefix none --format '{p}'
```

## Yanked Serde dependencies

The lockfile pins serde, serde_core and serde_derive at 1.0.229.
The [maintainer confirmed the yank](https://github.com/serde-rs/serde/issues/3088#issuecomment-7533912106)
in response to Cargo selecting a derive dependency that requires Rust 1.71
when resolving for older compilers. [Serde 1.0.230](https://github.com/serde-rs/serde/pull/3140)
aligns the declared compiler requirements. Tell-Tail requires Rust 1.89.
The locked source package passed clean installation on macOS and Linux
after the yank. Keep this candidate reproducible and update all three
together at the next lockfile refresh.
