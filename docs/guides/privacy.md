# Privacy and data storage

Tell-Tail is free and runs on your computer. The dashboard uses the local loopback address. There’s no hosted dashboard or account, and Tell-Tail sends no usage analytics. Anyone with access to your local dashboard can see what it displays.

## What stays on this machine?

| Feature | What it keeps |
| --- | --- |
| [Project picker](workspaces.md#where-are-the-choices-saved) | A private list of relative paths, sources, scope and the OpenCode inspection choice for each directory. It contains no log lines, chat text, metrics or credentials. **w** skips saving. |
| [Application logs](logs.md) | Metrics and up to 20 recent error previews in memory. Previews can contain secrets. Files added directly in live terminal Watch last for that session. A managed browser collector can save local paths separately. |
| Demos | Generated events. A file you explicitly add to a demo is still a real local input. |
| Desktop logs and tracing | A limited set of recent events and tool metadata in memory. Live tool tracing requires setup. |
| [Local call inspection](commands.md) | An optional chat title and up to 1,536 bytes of a command, path or script in memory. For a collector result, press **i** in terminal Inspect to request the selected input. The inspector reads matching requests and failure excerpts from local history when opened. |
| [Saved history](history.md) | An optional SQLite archive of outcomes, times, tool and server labels, exit codes and source references. It excludes prompts, commands, raw output and chat titles. |

The default archive limits are **7 days** and **100 MiB**. On macOS it lives under `~/Library/Application Support/Tell-Tail/history`. On Linux it uses `$XDG_DATA_HOME/tell-tail/history`, normally `~/.local/share/tell-tail/history`.

## Which settings affect other projects?

Run `tell-tail .` and press **s** if a saved project opens. **This project** controls which inputs you see in this directory. Desktop activity can come from any local chat. Opening a repository never applies capture settings from that checkout.

The Mac settings above the project list apply across projects. **Now** shows the saved state. You review changes before they take effect. The picker preserves third-party exporters. [What each setting does](plugin-tracing.md#what-the-picker-configures)

## What can leave this machine?

- **Exports** create local files. Review the preview before sharing. Tool names, workspace aliases and branches can identify a project.
- **Webhooks** send aggregate counts, the source name, your message and a session ID to the destination you configure.
- **Chat requests** can bring results into your conversation when you ask Codex or ChatGPT to inspect them. [Read the plugin privacy policy](https://tell-tail.dev/privacy).

![Export preview showing the included metadata and omitted private content](screens/export.png "Preview the selection before saving. An exported file remains available even after you clear history.")

## Stop or remove capture

- **Hide calls here** by clearing **Show Codex tools here**. Other projects keep their view.
- **Stop inspecting commands** by clearing **Inspect commands and nested calls**. Tool results and timings can stay on.
- **Stop collecting Codex results** by clearing **Monitor tool calls and timing**. Other enabled observers keep the login service running. Private setup files remain for later. Quitting Watch or removing the plugin alone leaves the service running.
- **Stop saving new records** by clearing **Remember activity**. Existing evidence stays on disk subject to retention. **Deleting the archive is permanent.** The separate `tell-tail history purge` command also clears import checkpoints and invalidates bookmarks.

Press **Enter** to save your choices. Review any Mac changes, confirm with **y** and restart Codex if prompted.

## Agent credentials and inspection

Each bundled observer uses its own private credential on the shared
loopback receiver. The receiver checks the route and credential before
decoding a bounded event. One agent's permission to inspect commands does
not apply to other agents. With inspection off, command text and parent
references from the observer are discarded. A saved project list contains
neither credentials nor event content.

Claude Code inspection is separate from Codex inspection. It checks a
bounded local session tail for the selected tool identifier and can expose
a command or file path in private detail. Turning it off restarts the shared
collector and clears the live in-memory record. Saved summaries omit those
inputs.

Choosing **Pi** under project sources allows bounded local reads of matching
session tails while Watch is open. These files can contain sensitive text.
The reader keeps tool names, outcomes, timing and correlation evidence,
discards message content and ignores conversation branch links. Pi's own
install and update telemetry preference does not control session saving.

The optional Pi observer sends tool summaries to the authenticated
loopback receiver across projects. Inspection adds bounded command text
and explicit tool-parent IDs. The observer discards partial results,
outputs and prompts. Uncheck live monitoring in **s** and confirm to
remove the owned extension. Reload Pi to unload the previous instance.

[Manage the collector →](plugin-tracing.md#upgrade-roll-back-or-uninstall-the-collector) [Review saved log settings →](log-sources.md#saved-settings-and-limits)
{ .next }
