# Monitor your first log

Open one file in a 48 × 14 terminal. The input gets the whole pane. Replace `app.log` with a file that your application writes to.

```sh
tell-tail app.log
```

![A compact terminal with a strip of activity above three recent failures](screens/terminal.png "Synthetic API log. Each mark covers two seconds. Read from left to right, with the newest records on the right.")

## Watch a problem unfold

For a predictable run, use `tell-tail --demo`. The built-in demo uses a mix of log formats. The screenshots show a separate synthetic API log with three timeouts.

| Time in the demo | What to look for |
| --- | --- |
| First seconds | Counts rise. A blank interval precedes collection. A dot in the terminal or a short dash in the browser means an observed interval with no records. |
| 16 seconds | Look for `!` and select an error. Inspect it while the stream continues. |
| 24 seconds | Return to Watch and go live. The rate falls to zero and the last record gets older. The reader is still connected. |
| 30 seconds | New lines arrive. This alone cannot confirm that the failed request succeeded. |

| Action | Terminal | Browser |
| --- | --- | --- |
| Focus while live | ↑/↓ | ↑/↓ |
| Inspect | Enter | Select a preview or a strip mark |
| Return frozen | Esc | **Back** |
| Catch up | Space | **Go live** |
| Stop | q | Ctrl+C in the launching terminal |

## Use your own file

Following starts at the end. Add `--from start` to read existing lines too. An initial spike can measure how fast the file was read. A command can also supply input with `my-app 2>&1 | tell-tail`. Tell-Tail consumes the stream and writes reports to stdout.

Widen the terminal to 80 × 24. Each bar still represents two seconds. The table adds request IDs and durations.

![A wider terminal showing the same API traffic and the request IDs behind three timeouts](screens/terminal-wide.png "The last second had 182 records. The average over the minute was 120.7 per second. The two rates answer different questions.")

For the browser, run `tell-tail app.log --open`. To follow the built-in demo instead, run `tell-tail --demo --output web --open`.

![One file across the whole browser with the 60-second strip above three recent errors](screens/watch-1.png "Select an error, then expand Measurements and parsing to check the counts at that moment.")

On a narrow panel, the same file fills the width. Open the image for a closer look.

![One file in a 360 pixel panel after returning from Inspect](screens/narrow-1.png "After Back the view is still frozen. Go live catches up with the reader.")

## Add several files

To save the files together, run `tell-tail .` in their project directory and choose them in the picker. Use **s** in live project Watch to edit that choice. For temporary additions, press **a** directly in live Watch or use **Sources** in a standalone browser session.

[Watch a project →](sources.md) [Read the numbers →](metrics.md)
{ .next }
