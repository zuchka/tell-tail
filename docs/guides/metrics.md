# Understand metrics and errors

Is the app logging more errors, or just logging more? Compare the total number of lines per second with the number of errors over the same period.

```sh
tell-tail --demo --window 5 --output web --open
```

## Read the charts

Choose **Inspect → Measurements and parsing** to freeze the counts. **Live charts and exact totals** opens a second tab that follows the file. In **Rolling window**, check entries and MiB per second. The warning and error percentages cover the last five seconds in this example. **Session totals** include everything since you started the monitor.

![Throughput remains near 80 lines per second while warning and error lines climb](screens/charts.png "Throughput stayed fairly steady. The red error line climbed, so the mix of messages changed.")

Open **View exact chart values** or **View exact severity values** for per-second counts. After a minute, compare the last 30 completed seconds with the preceding 30.

## Find an example

Return to the monitor tab. Choose **Back**, then **Go live**. Select a preview or an error mark. In a terminal press Enter. The synthetic example below shows a checkout request that took three seconds. Check the source and request ID before connecting errors across files.

![Browser Inspect with the timeout, selected interval and frozen parsing counts](screens/inspect-1.png "Request req-614 returned HTTP 504. The selected minute had three errors and 100% severity recognition. These counts stay fixed while new lines arrive.")

Collapse **Measurements and parsing** to keep reading the same error. **Back** returns to the frozen minute. **Go live** shows what arrived since. For a longer list, use the live charts tab.

1. Choose **Freeze display** while errors are coming in. Collection continues.
2. Scroll to **Recent errors**. Read the newest preview or choose **Fatal only**.
3. Compare **Last error or fatal** with **Last record**. If both are old, check whether the app is still writing. Select **Resume display** when done.

![Recent error previews showing upstream timeouts in different log formats](screens/errors.png "Three different formats report the same upstream timeout. The dashboard keeps up to 20 recent error and fatal previews in memory.")

The error ratio divides error and fatal lines by **all** lines, including those with unknown severity. Several lines can describe one failed request. Check parsing coverage before treating a low ratio as good news.

## Use the numbers elsewhere

For a script, use `tell-tail app.log --output json` for newline-delimited snapshots or `--output text` for summaries. To update a Node Exporter textfile, use `tell-tail app.log --output prometheus --metrics-file tell-tail.prom`. Slow displays can skip intermediate updates. [Local HTTP and event stream APIs](web-server.md)

[Check parsing coverage →](parsing.md) [Create an alert →](alerts.md)
{ .next }
