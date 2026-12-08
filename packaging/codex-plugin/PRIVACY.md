# Tell-Tail desktop plugin privacy policy

This policy covers the Tell-Tail desktop plugin maintained by Matt Abrams. The bundled collector runs on your Mac. Installing the plugin puts the executable and setup instructions on your machine. Collection starts when you open a local session or enable persistent capture. For project source lists, other coding agents and local history, see the [privacy and storage guide](https://tell-tail.dev/docs/privacy/).

## What the collector reads

- **Desktop activity.** Tell-Tail reads supported records from the Codex desktop logs and, if present, Claude Desktop MCP logs. It uses them to show connection health, errors, counts, and event times. Its activity history contains selected diagnostic fields such as server names and event types.
- **Tool-call tracing.** If you enable persistent capture, Codex sends telemetry across local chats and projects to an authenticated receiver on your Mac. The panel filters the results to the adjacent chat by default. The dashboard shows available tool and provider names, timing, outcomes, and temporary identifiers that group related results. Incoming records can contain tool inputs or outputs. Default tracing discards those fields before storing observations. The setup turns off prompt logging in the exporter it configures.
- **Optional local call inspection.** If you enable call inspection, Tell-Tail can retain a chat title, operation details, and up to 1,536 bytes of a recognized command or script in memory. Opening a call can read its matching local Codex history to display the user request, related tool calls, exit codes, and an excerpt of failure output. These details can contain private paths, credentials, or personal information. Copied diagnostic summaries omit inspection details.
- **Application logs you add.** Tell-Tail reads the files you select to calculate metrics and show recent errors. A preview can contain up to 512 bytes of original log text, including personal information or secrets written by the application. The path and name you assign to a source are visible in your local dashboard.

## Who can see the data

The collector serves the dashboard on your Mac's loopback interface. It does not send logs, traces, or usage analytics to Matt Abrams or a Tell-Tail server. No Tell-Tail account is required. Other processes on the Mac that can reach the dashboard can read its displayed data.

Opening the Tell-Tail conversation panel shows recent tool names, reported outcomes, timestamps, and durations for the adjacent chat. Codex supplies the chat ID, which the collector matches locally. Turning on **All desktop activity** includes tool results across local Codex chats. The panel reads from the local collector through the bundled MCP server. Commands, chat titles, user messages, and failure excerpts are excluded from panel responses even when local call inspection is enabled.

When you ask ChatGPT or Codex to inspect Tell-Tail, the results it reads for you can become part of that conversation and are handled under that service's data settings. Copying a diagnostic summary, sharing a screenshot, or posting a support request also shares the information you choose to include with its recipients.

## Retention and removal

The collector keeps a limited history of observations, metrics, and previews in memory. Older entries expire as the buffers fill, and stopping the collector clears its memory. A later session can read records still present in the original logs.

In collector versions with `tell-tail history`, you can opt in to a local SQLite archive of reliability metadata. The default limits are seven days and 100 MiB. It saves tool, provider and server labels, outcome evidence, times, durations, optional numeric exit codes, coverage, and keyed references to calls and source records. Inspection content stays out of the archive. Local file permissions restrict access to your OS user. Use `tell-tail history preview` to see the fields, `tell-tail history disable` to stop saving, and `tell-tail history purge` to erase the archive and rotate its private identity. You can preview a selected diagnostic fixture, OTLP logs file or supported Codex CLI rollout before importing it into an enabled archive.

Workspace attribution requires registering a recorded directory and choosing a display alias. The archive stores a keyed directory fingerprint, a local project ID, the alias and any supported checkout metadata. A CLI rollout import can retain the recorded branch or revision, a keyed turn reference, and byte offsets into the selected file revision. It discards the raw working directory, remote URL, prompt, command arguments and output bodies. Removing a registration stops future attribution from that root. Purging history also removes its workspace registrations.

Saving an incident writes a separate file you can reopen offline or give to someone else. Its preview discloses the evidence included. A recipient can see the selected records, tool and server labels, outcomes, timings, source offsets and any included workspace aliases, branch names or revisions. Record, project, source and turn references are local to the bundle. A downloaded incident remains available until you delete your copy.

Persistent setup installs a per-user login service, writes exporter settings to Codex, and keeps a local receiver credential and a private backup of the pre-setup Codex configuration. The managed collector also saves the names, paths, and settings of application log sources you add in `~/Library/Application Support/Tell-Tail/log-sources.json`.

- To stop persistent capture and keep your setup for later, ask Tell-Tail to **disable tracing**, then restart Codex.
- To remove the service, its owned exporter settings, credential, and setup backup, ask Tell-Tail to **uninstall the collector** before removing the plugin in the desktop app. Restart Codex to unload the exporter.
- To forget a saved log source, remove it in the collector’s browser under **Sources** in Watch. On 0.6.0, use **Logs → Manage sources**. After uninstall, you can delete the saved `log-sources.json` file if it remains. Your original application and desktop logs stay under your control.

For privacy questions, contact Matt Abrams through [Tell-Tail support](https://github.com/zuchka/tell-tail/issues). Issues are public. Describe the question without attaching logs, credentials, or configuration backups.
