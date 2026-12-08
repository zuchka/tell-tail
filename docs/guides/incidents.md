# Save and share investigations

Keep the calls behind a failure rate or slow percentile. Open them again after the collector stops, even if the source logs are gone.

## Pick the evidence

In an [agent session](watch.md), select a tool call or server event. Expand **Reliability and export** in Inspect. Pick the group and time range you want to save. Select a count to check its records.

In the [failed status example](reliability.md#start-with-one-failed-call), choose **This execution**. Only one call failed. **The file contains all four calls** so the failure rate and timing samples can be checked offline. To save only the status check, switch back to **This tool**.

![Incident preview on a narrow screen with four records and the fields included and omitted](screens/inspect-export.png "Select the record count to review every record in the file. Changing the selection clears this preview.")

## Start from the full reader

For a replay, follow the [search example](reliability.md#compare-calls-from-a-replay). On a live agent collector, choose **Find activity → Full timeline (live, new tab) → Tools & MCP → Reliability**. This works even when the source is missing from Watch.

1. Filter by workspace, time or server. Choose **Tool execution** to follow one run across servers, or **MCP server execution** for a single server run.
2. Select **Investigate** on the row you want. **Highlights** links to the first failure, slowest call, observed gap and confirmed recovery when available.
3. Open a record to check it, then return to the investigation.

![Investigation highlights with the first failure and slowest timed call both pointing to Record 2](screens/highlights.png "Record 2 explains both the failure and the slowest timing. Five records include four identified calls and one observation with no call ID.")

## Review before sharing

In either view, choose **Preview incident export**. Confirm the date range, number of records and fields. Choose **Save selected incident** only after checking the preview.

![Export preview listing included evidence and omitted private fields above Save selected incident](screens/export.png "The export omits requests, commands, output and paths. Tool names, server labels, workspace aliases and branch details may still identify your project.")

The file stays on your computer until you share it. To keep fewer records, narrow the filters and preview again.

## Reopen offline

From the download directory, run the following command. The offline viewer opens locally and needs no running collector or archive.

```sh
tell-tail incident open tell-tail-incident.json
```

![Offline incident showing the same four calls, two reported failures and 240 ms p95](screens/offline.png "Open p95 again. The saved file still points to the same 240 ms call.")

[Explore past sessions →](history.md) [Read export limits →](desktop-activity.md#save-and-reopen-a-frozen-incident)
{ .next }
