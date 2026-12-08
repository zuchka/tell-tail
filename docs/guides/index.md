---
title: Start here
hide: [toc]
---

# See what’s busy, what’s gone quiet and what failed. { #tell-tail }

<a id="install"></a>

[Build the preview](install.md) and try one file in a terminal beside your code.

```sh
tell-tail app.log
```

Replace `app.log` with your file. Watch waits for new lines. Add `--from start` to include existing ones. No log handy? Try `tell-tail --demo`.

![Watch in 48 columns and 14 rows with three error marks and three HTTP 504 previews](screens/terminal.png "Synthetic API traffic. The last second had 182 records. The three marks on the right lead to recent timeouts.")

Press **Enter** on an error. Inspect holds the view while new lines arrive. **Esc** takes you back, **Space** catches up and **q** quits.

Pipe a process with `my-app 2>&1 | tell-tail` or open the same file in a browser with `tell-tail app.log --open`.

<div class="paths" id="go-further" markdown="1">

[**01** Read the monitor](logs.md){ #your-first-log-stream }

[**02** Add a source](sources.md)

[**03** Investigate a failure](metrics.md#find-an-example)

</div>

[Watch tool calls](watch.md){ #explore-ai-activity } · [Check an MCP server](servers.md){ #inspect-desktop-mcp-logs }
