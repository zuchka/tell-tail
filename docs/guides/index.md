---
title: Start here
hide: [toc]
---

# You tail your logs. Now tail your agents. { #tell-tail }

**`tail -f` for agents.** See AI tool calls, timing and failures alongside your app logs.

<a id="install"></a>

[Install Tell-Tail](install.md#install-and-try-it), then open a terminal in your project directory.

```sh
tell-tail .
```

Choose logs and agents with **↑/↓** and **Space**. **Enter** remembers them.
Review any Mac-wide changes, press **y** to confirm and reload the named client
if prompted. Next time, the same command resumes Watch. Press **s** to change sources.

![Two logs, eight Codex calls and an MCP server in a 48 × 14 terminal](screens/agent-watch.png "One of eight calls failed. Select Codex and press Enter to see the process exit code. Synthetic data.")

Inspect holds the evidence while new events arrive. **Esc** goes back,
**Space** catches up and **q** quits. [Try sample tool calls](watch.md#practice-with-a-browser-demo).

Follow a file with `tell-tail app.log`, open it in a browser with
`tell-tail app.log --open` or pipe a process with `my-app 2>&1 | tell-tail`.

<div class="paths" id="go-further" markdown="1">

[**01** Watch a project](sources.md)

[**02** Read the monitor](logs.md){ #your-first-log-stream }

[**03** Investigate a failure](metrics.md#find-an-example)

</div>

[Watch tool calls](watch.md){ #explore-ai-activity } · [Check an MCP server](servers.md){ #inspect-desktop-mcp-logs }
