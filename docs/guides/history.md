# Explore past sessions

Keep a local record of tool results and MCP events so you can reopen an investigation after restarting Tell-Tail. Saved history is off by default.

## Save future activity

On macOS, run `tell-tail .` and press **s** if Watch opens. Check **Remember activity for 7 days**, press **Enter** and confirm with **y**. A running desktop collector picks up this change without a restart. Select **Monitor tool calls and timing** as well if you want new Codex results and collection is off.

The default limits are seven days and 100 MiB. The picker preserves your custom limits and shows the configured number of days. The archive keeps tool and MCP summaries across projects. It excludes prompts, commands, outputs, chat titles and application log lines. Your [project source list](workspaces.md#where-are-the-choices-saved) is saved independently.

For a field preview, custom limits or scripted setup, see the [history commands](desktop-activity.md#saved-reliability-history).

When you first enable history with a managed collector, the picker waits
up to two seconds for the archive writer to start. If the writer stays
unavailable, the setting remains on. You can keep watching with **Enter**.
Calls received before the writer starts may be missing.

## Revisit a count

In the browser monitor on an agent collector, open **Last 60s → Saved history**. You can do this even when the current source is missing. The monitor shows the capture setting, retention limits and saved snapshot. Opening it leaves capture unchanged.

![Two saved tool groups with four identified calls for docs.search and two reported failures](screens/saved-groups.png "Capture has stopped. The four calls are still available within the archive limits.")

Select a tool or switch **Tools** to **MCP servers**. Choose a count to see the contributing records. **Last hour** narrows the interval. **First receipt** uses the time the collector saw each record. The snapshot stays fixed until you choose **Refresh**.

**Back** or Esc restores the frozen minute, including any open investigation. **Go live** catches up with the collector.

## Add one Codex CLI session

Choosing a project in the picker never imports prior CLI sessions. To add one explicitly, run this from the project you want to recognize. Replace `backend` with a name you’ll remember. Replace `rollout.jsonl` with the path to one Codex CLI session file.

```sh
tell-tail history workspace --path "$PWD" --alias backend
tell-tail history import --format codex-rollout --file rollout.jsonl --dry-run
```

Check the selected calls, interrupted turns and unfinished calls. To import that file, repeat with `--apply`. Interrupted imports resume at the last committed checkpoint.

```sh
tell-tail history import --format codex-rollout --file rollout.jsonl --apply
```

In **Saved history**, open **Source and workspace filters**. Choose **Codex CLI rollout** and the workspace, then **Apply filters**. Bookmark the resulting page to reopen the same revision at the same dashboard address. If retention or a purge removes it, the bookmark reports that it expired.

![Reliability filtered to saved Codex CLI results for the backend workspace](screens/history.png "Select Codex CLI rollout and the registered workspace. This project has one saved shell call.")

Choose **Calls** and open a record. Check its branch or revision when available. Under **Codex CLI rollout evidence**, each offset points to a location in the original file.

![Request, result and output markers with different byte offsets in one session file](screens/offsets.png "The request starts at byte 690. The result and output marker follow in the same file.")

## Check an unmatched import

A verified match with a live exporter result counts once under **All sources**. In the monitor’s time selector, choose **Unmatched imports** to review ambiguous records separately. Select **Uncorrelated observations** to open a result without a reliable call identity.

![One unmatched observation with no source timestamp in a narrow browser](screens/unmatched.png "Both counts refer to the same record. The export preview covers one record.")

[Worktrees and import options](desktop-activity.md#workspace-context-and-codex-cli-history)

Uncheck **Remember activity** in the picker and confirm to stop saving new records. Existing history remains subject to retention.

## What the project readers keep

The single history preference covers summaries received by the shared
collector. The file followers and OpenCode reader keep their evidence
in memory. Choosing a directory never archives its log lines, imported
transcripts or OpenCode commands.

**Pi saved sessions** belong to Pi. Watch labels previously saved results
historical and counts only newly observed results in the live strip. The
project reader keeps offsets and summaries in memory and never starts
another history writer. Closing Watch leaves Pi's own session files alone.

With Pi live monitoring and **Remember activity** enabled, the shared
collector can retain summaries from the extension. This never imports
older Pi transcripts into the archive.

When both Pi paths are selected and a live grant exists, Watch forwards
only newly observed, project-matched results to the same local receiver.
The receiver matches the session and tool call, even if the message was
saved later. A fork with a different session ID stays separate. A missing
execution duration stays unknown. A branch parent never establishes a
tool relationship.

The history and incident formats retain agent and capture method. Older
tool summaries without agent metadata still read as Codex. The same
native ID in another agent or session remains a different call. Restarting
a receiver does not change a live call's archive key. Stored identities
are keyed locally, and incident exports replace them with bundle-local
references. The diagnostics capability list describes possible sources.
It does not mean any particular client is sending results.

[Save an offline investigation →](incidents.md) [Review storage and privacy →](privacy.md)
{ .next }
