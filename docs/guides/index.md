---
title: Start here
hide: [toc]
---

# See what’s busy, what’s gone quiet and what failed. { #tell-tail }

<a id="install"></a>

[Install a build with the picker](install.md#project-build), then open a terminal in your project directory.

```sh
tell-tail .
```

Use **↑/↓** and **Space** to select logs and coding agents together. Press **Enter** to remember them. On a Mac, review any changes to tool timing, command inspection or saved activity and press **y** to confirm. The picker handles setup. Reload the named client if prompted.

The next `tell-tail .` opens the saved project. Press **s** in live Watch to change the list or rescan. [Try two logs, Codex and Pi together](sources.md).

For one file, run `tell-tail app.log`. Watch waits for new lines. Add `--from start` to include existing ones. No log handy? Try `tell-tail --demo`.

![Watch in 48 columns and 14 rows with three error marks and three HTTP 504 previews](screens/terminal.png "Synthetic API traffic. The last second had 182 records. The three marks on the right lead to recent timeouts.")

Press **Enter** on an error. Inspect holds the view while new lines arrive. **Esc** takes you back, **Space** catches up and **q** quits.

Pipe a process with `my-app 2>&1 | tell-tail` or open the same file in a browser with `tell-tail app.log --open`.

<div class="paths" id="go-further" markdown="1">

[**01** Read the monitor](logs.md){ #your-first-log-stream }

[**02** Watch a project](sources.md)

[**03** Investigate a failure](metrics.md#find-an-example)

</div>

[Watch tool calls](watch.md){ #explore-ai-activity } · [Check an MCP server](servers.md){ #inspect-desktop-mcp-logs }
