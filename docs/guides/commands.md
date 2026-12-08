# Inspect commands and failures

A tool can launch a command successfully and still return a failing exit code. This synthetic example shows what to check. Codex ran `cargo test --lib`. The process exited with **101**. Which test failed?

![Command inspector showing cargo test, the chat title, shell exit code 101 and expanded input](screens/command.png "Show shell command reveals the exact input. Show calls in this chat isolates the matching conversation, even when titles repeat.")

## Turn on local inspection

On a Mac, run `tell-tail .` and press **s** if Watch opens. Check **Inspect commands and nested calls** in the picker. This also selects tool monitoring. Press **Enter**, review the change for all chats and press **y**. Changing inspection restarts an existing collector and clears its in-memory activity. Restart Codex when prompted.

Inspection can expose private commands, local paths, chat names and secrets. It uses linked traces and matching local records. Saved history is optional. The built-in demo has no real chat history.

## Reveal one input in the terminal

In project Watch, focus the agent and press **Enter**. Use **←/→** to
choose a call. If you see **Private input available**, press **i** to
reveal the command or path. Press **i** again to hide it. Moving to a
different call, going Back or resuming clears the preview. An expired
call stays unavailable. Collection continues while you inspect.

## Inspect one agent at a time

Each named inspection setting applies only to that client. Claude Code
can match a command or file path to the same local session and tool ID.
Pi's live observer can supply bounded command text and explicit parent
links. The saved Pi reader discards command text. A missing parent stays
unknown. Turn inspection off in the picker and reload the client if asked.

For OpenCode, focus its project row and press **i**. This allows command
previews in terminal Inspect for that project. Press **i** again to
disable them. **Enter** saves the choice and **w** uses it once.

## Find the cause

Open the managed collector’s dashboard. Its default address is [127.0.0.1:61193](http://127.0.0.1:61193/). If you configured a different port, use the address from [collector status](plugin-tracing.md#persistent-macos-setup).

1. Run a tool in Codex. Select the result in Watch and check **Process** for a nonzero exit. To see private details you enabled, open **Source details → All tool calls** and search by chat title or operation.
2. Select the row. Expand **Show shell command** or the tool input to check what ran.
3. Under **Chat turn**, read the matching request. Check **Tools inside this call** for nested calls and **Failures in this turn** for the process exit. Expand **Failure output**.

![Chat turn with the original question, a nested shell call and the failing parse_request test](screens/turn.png "The failure excerpt names parse_request. The test expected a successful response.")

Tell-Tail reads matching local history on demand. Missing IDs or incomplete records can leave a request or child list unavailable. **Copy diagnostic summary** excludes chat titles, requests, commands and output.

To keep just the tool results and timings, uncheck **Inspect commands and nested calls**, confirm and restart Codex. [Read the inspection limits](plugin-tracing.md#local-call-inspection).

[Explore past sessions →](history.md) [Check tool reliability →](reliability.md)
{ .next }
