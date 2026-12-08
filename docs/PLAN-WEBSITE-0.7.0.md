# Tell-Tail 0.7.0 website and launch copy

December 8, 2026 · Plan for a release built from [main after PR #41](https://github.com/zuchka/tell-tail/commit/9b46e76b912aab0b6ead5f9e6c5278fcf6512c25).

## The first screen

> **Watch your AI coding agent work.**
>
> See tool calls, timing and failures alongside your app logs. Pick a call
> to inspect it while new events keep coming in.
>
> Run `tell-tail .` in your project directory.

**Install Tell-Tail** opens the copy block. **Try sample data** links to
the agent demo instructions at `/docs/watch/#practice-with-a-browser-demo`.
Under the command, write “Runs locally. Open source. No account.”
Give the rest of the space to the terminal.

Show the [48 × 14 Watch pane](guides/screens/sources.png) with **Codex**
selected. Recapture it with focus on the failed call. The current image
selects the API. Keep the API, worker and MCP rows in view. Label the data
synthetic and use the default 60 seconds.

**Eight calls. One failed.** Let the reader switch from **Watch** to
**Inspect**. Show the same call in both frames. The host finished
`run_tests` and the process exited with code 1. That distinction is the
reason to look closer. The [narrow browser example](guides/screens/inspect-tool.png)
shows the evidence. Capture the matching terminal view for the switch.
Keep the nearby HTTP 504 on its own row. Timing alone cannot explain the exit.

## The rest of the page

1. **Choose what to watch.** Use ↑/↓ and Space to select logs and agents.
   Enter remembers the list. Review any Mac-wide changes and reload the
   client if prompted. Next time, `tell-tail .` resumes. Press **s** in
   live Watch to change sources. Put the [full picker](guides/screens/agent-picker.png)
   and per-client instructions in the project guide.
2. **Inspect a failure.** Enter holds the selected evidence as collection
   continues. Esc returns to the frozen minute. Space catches up. Link to
   the browser view and its **Back** and **Go live** controls.
3. **Just following a file?** Show `tell-tail app.log` and the pipe example
   on two compact lines. Both work offline. Link to the browser shortcut.
4. “You choose which agents to monitor, when to reveal commands and whether
   to save activity.” Link to privacy, installation options, agent support,
   MCP diagnostics and the Codex panel. Keep the panel reachable
   at `#use-in-codex`. Move detailed setup, history, exports and reliability
   walkthroughs into the guides.

Remove the lilac fox, its column, responsive sizing, asset and image test.
Keep the original green mark. Use Ding’s ivory page and graphite terminal,
violet activity, coral failures and green focus with visible text labels.
Drop the four-step log replay and the compact-monitor preview pitch.
The two product frames should work with a keyboard. Render Watch and its
caption in the initial HTML.

## One set of commands

**Install and watch this project** is the only primary copy block. Run it
from the project directory. Use the installed path so the first run also
works in a fresh shell or with an older Homebrew binary on PATH.

```sh
curl -fsSL https://tell-tail.dev/install.sh | bash
~/.local/bin/tell-tail .
```

In the install guide, show how to add `~/.local/bin` to PATH and check
`command -v tell-tail` and `tell-tail --version`. Use the short form for
installed users. Keep the other commands where the reader needs them.

| Goal | 0.7.0 command | Where |
| --- | --- | --- |
| Choose or resume a project in the terminal | `tell-tail .` | Homepage, Ding, README, portfolio and Start here |
| Reopen the picker immediately | `tell-tail . --choose` | Project guide and troubleshooting |
| Try synthetic agent calls in the browser | `tell-tail ai --demo --open` | Sample data link and agent guide |
| Follow a file or process | `tell-tail app.log` or `my-app 2>&1 \| tell-tail` | File example and quickstart |
| Open a file in the browser | `tell-tail app.log --open` | File guide and README |
| Try synthetic logs | `tell-tail --demo` | File guide and empty-project help |
| Open the log demo or a pipe in a browser | `tell-tail --demo --output web --open` or `my-app 2>&1 \| tell-tail --output web --open` | Browser reference |
| Try synthetic server failures | `tell-tail mcp --demo --open` | MCP guide |
| Install with Homebrew or Cargo | `brew install ding-labs/tap/tell-tail` or `cargo install tell-tail --locked` | Install options |

The directory picker is terminal-only. In the browser, add files to the
agent collector through **Sources**. The two views save source lists
separately. The project example uses a prepared fixture. The built-in
agent demo supplies its own events. [Command reference](COMMANDS.md) ·
[Project sources](guides/sources.md)

## Audit and implementation order

The findings below describe the pages inspected on December 8. Build the
new pages for **0.7.0 as the installed release**. Take each item as a
focused change with its checks. Work from the latest main in each repo.

### 1. GitHub and the guides · zuchka/tell-tail

- [ ] The [README](../README.md) already leads with the picker but sends
  people to a Rust build. Lead with the banner, install block and failed
  call. Move the client matrix below that first run. Align GitHub About,
  social preview, release summary and the [changelog](../CHANGELOG.md).
  Suggested About text is “A local terminal and browser monitor for AI
  tool calls, app logs and MCP servers.”
- [ ] Remove pre-release setup from [Start here](guides/index.md),
  [Install](guides/install.md), [Troubleshooting](guides/troubleshooting.md),
  [Sources](guides/sources.md), [Commands](COMMANDS.md) and
  [Workspaces](WORKSPACES.md). Check [the docs index](README.md) and
  [distribution notes](RELEASING.md). Retain source builds under development,
  old anchors including `#project-build`, and version-specific upgrade advice.
- [ ] Use the [client checks](VALIDATION-AGENTS.md#integration-result) for
  the support table. Explain macOS setup for Codex and Claude Code CLI,
  Pi saved sessions and its optional Mac extension, and OpenCode’s existing
  authenticated v2 service. Label Cursor and Grok Build experimental.
  Distinguish Claude Desktop MCP logs from Claude Code CLI results.
  Explain cross-chat or cross-project capture before confirmation.
  Remembering a source list, inspecting private inputs and saving history
  are separate choices. Link to [privacy](guides/privacy.md).
- [ ] Check the [plugin catalog](https://github.com/zuchka/tell-tail-plugins)
  against its own bundled version and chat scope. Check the [tap](https://github.com/ding-labs/homebrew-tap/blob/main/tell-tail.rb)
  and crate install examples. The formula template and Cargo description
  still describe log throughput only. Align their source descriptions for
  the next package build. Keep published 0.7.0 artifacts tied to the release SHA.

### 2. Tell-Tail site and docs · ding-labs/ding

- [ ] The [live homepage](https://tell-tail.dev/) opens with a log demo
  using a five-second window. The [released guides](https://tell-tail.dev/docs/) use the old
  controls. At audit time `/docs/sources/` returned 404 and the preview
  pointed to `28dde0b`. In [content/tell-tail.json](https://github.com/ding-labs/ding/blob/main/content/tell-tail.json)
  set `version` to `0.7.0` and `releaseRef` to `v0.7.0`. Pin `docsRef` to
  the reviewed documentation-only follow-up to `9b46e76` so stable guides
  include the install corrections. Advance `previewRef` at least that far.
  Verify both full SHAs in their respective `build-info.json` files.
- [ ] Implement the page above in [workers/website/site/tell-tail](https://github.com/ding-labs/ding/tree/main/workers/website/site/tell-tail).
  Update the copy confirmation, accessible names and installer’s final tip
  in `workers/tell-tail/install.sh`. Replace release-specific frame logic in
  `tell-tail-example.mjs` and obsolete image copies in `build.mjs`.
  Use stable guide captures under `/docs/screens/` for production.
  Review the separate preview Worker, which still serves an older AI page.
- [ ] Update the title, description, Open Graph text, image alt and
  `monitor-social.png`, plus the docs description in `build_tell_tail_docs.py`.
  Remove `design/assets/tell-tail/fox-lilac.webp` at the source because the
  build copies the asset directory into both sites and the guides. Refresh
  the asset README. Check plugin-specific `/privacy` and general `/docs/privacy/`
  against their respective scopes.

### 3. Ding and zuchka.dev

- [ ] [Ding](https://ding.ing/) promotes log throughput and a long browser
  command. In `workers/website/site/index.html`, use “Watch your AI agent
  alongside your app logs.” Show `tell-tail .`, update its accessible
  label and point to Install and the project guide. Keep Ding’s own hero
  focused on persistent watches and alerts.
- [ ] [zuchka.dev](https://zuchka.dev/) and the [project page](https://zuchka.dev/projects/tell-tail)
  install straight into the AI browser demo. Use the project copy block
  on both. Keep the personal example. “When I ask Codex to run the tests,
  I want to know if they passed.” Show the sample exit code and how to
  select that result. Replace old workspace directions and explain when
  private command text is available.
- [ ] In [zuchka/zuchka.dev](https://github.com/zuchka/zuchka.dev/tree/main/site),
  check the homepage metadata and both project listings, About and Now.
  Keep the dated Render case study and video clearly labeled v0.6.
  Check every copy button and link back to the released guide.

## Publication checks

1. Run the [Ding public checks](https://github.com/ding-labs/ding/blob/main/workers/README.md#local-verification)
   for production and preview. Update `tell-tail.test.mjs`,
   `tell-tail-installer.test.mjs`, `tell-tail-guides.mjs` and
   `browser-check.mjs` with each change. They currently expect the fox,
   old first commands, replay frames or navigation. Check visible text,
   clipboard contents, fallback selection, search and downloaded images.
2. Paste the published install block in a clean project and check the
   resulting binary reports 0.7.0. Try an empty directory, save and reopen
   a selection, then inspect a failure while another event arrives.
   Compare one file and four mixed sources at 48 × 14, 80 × 24, wide
   browser and 360 px. Check the homepage at 360 px and desktop with
   keyboard navigation, reduced motion and JavaScript disabled.
3. Publish Tell-Tail and its guides together. Verify `/install.sh`,
   `/docs/sources/`, the sample data link, `/docs/watch/#tracing`,
   `/docs/usage/#webhook-alerts`,
   `#install`, `#use-in-codex`, old Ding redirects and the social image.
   Then publish the referring pages on Ding and zuchka.dev. Follow the
   links from all four entry points and compare the command they deliver.

**Audit verification.** Built 0.7.0 from `9b46e76` with `cargo build --locked`.
The single-input, multi-input, attached and project terminal checks passed,
including all 12 project scenarios. A test launcher captured the browser
URLs for a file and the log, agent and MCP demos. Each served HTTP 200.
The publication checks above cover the final hosted pages and packages.
