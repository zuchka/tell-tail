# Application log sources in Tell-Tail

Run [`tell-tail .`](WORKSPACES.md#watch-a-project) to remember a list of
files per project. Or [add a worker](WORKSPACES.md#add-a-worker) to a file,
pipe or running collector.

| Where you choose files | How long the choice lasts |
| --- | --- |
| Project picker, including **s** in live project Watch | **Enter** saves the list privately for this directory. **w** uses it once. |
| **a** directly in live terminal Watch or `--add-source` | This session. The saved project list stays the same. |
| Browser **Sources** | The browser says whether the collector saves its own file registry. |

A project opens its own file readers. Selecting Codex tools only adds the
chosen agent activity from the managed collector. Files registered in that
collector's browser stay out of the terminal project unless you select them
there too.

## Add and inspect a file

The following steps apply to the browser.

1. In 0.7.0, choose **Sources** in Watch. On a 0.6.0
   installation, use **Logs → Manage sources** or **AI Activity → Sources → Application logs**.
2. Choose **Add log file** and paste its absolute local path. Tell-Tail 0.7.0
   uses the filename unless you supply a name. On 0.6.0 enter a name too.
   On macOS, Finder's Option → Copy as Pathname supplies this path. This is a
   local file follower, not a browser upload or remote file picker.
3. Choose **New entries only** (the default) or **Beginning of file**. Missing
   files remain in a waiting state until they appear. Only regular files are
   supported; directories, devices, sockets and named pipes are rejected.
4. Set a format or expand **Parsing and limits** when needed, then save.
5. Select the file in Watch. Choose **Inspect → Measurements and parsing**.
   **Live charts and exact totals** opens a new tab. Close it to return to
   the frozen selection.

Each file uses the original engine: byte/record accounting, rotation and truncation
handling, throughput and severity history, parsing coverage, exact values,
recent error/fatal previews, ingestion diagnostics, and display freezing. Profiles
include Pino, Python, OpenTelemetry and Serilog; Docker/CRI envelopes, custom fields
and nested JSON severity paths are available. Invalid combinations leave the form
and existing source unchanged. Terminal, stdin, Prometheus and webhook capabilities
remain available through their existing CLI commands; this is not a new alert editor.

Find desktop counts under **Sources → Desktop log counts**. Its metadata-only metrics
and counting semantics are unchanged. Application log bodies do not enter the AI
Activity store, filters, timeline, or tool-call tracing pipeline. Selecting a file updates the focus in place. The diagnostics URL carries the
file ID so **Open live monitor** can return to that file.

## Control monitoring

- **Freeze** in Watch and **Freeze display** in diagnostics preserve the visible metrics while collection continues.
- **Sources** shows the current intake state across tabs. The launch input
  belongs to the command that started Tell-Tail. Stop that process to close it.
- **Pause source** stops an added file's follower for every tab. In Inspect,
  **Check for retained totals** opens its last snapshot if available.
- **Resume source** starts a new metrics session. Editing a running file
  also starts a new session, even for a name change. Editing a paused file
  clears its retained totals and keeps it paused. Restarting the collector
  also clears the totals.
- The chosen read position applies on every start, resume, or collector restart.
  **New entries only** skips existing data at that time; **Beginning of file**
  rereads the file. There are no persisted offsets or exactly-once ingestion claims.
- **Remove** asks for confirmation, stops the follower, and removes its saved
  configuration. It never deletes, truncates, or changes the original log file.

Open views refresh when a source is changed from another tab. Removed sources or
paused sources without retained metrics show an explicit unavailable state rather
than continuing to display another source's metrics. Source-list polling leaves
unchanged keyboard controls in place.

## Saved settings and limits

Managed plugin collectors automatically use `log-sources.json` beside their trace
credential, normally in the private Tell-Tail application-support directory. Enabled
sources restart automatically; paused sources stay paused. Source configuration is
stored locally with private file permissions and atomic replacement. Invalid
registries fail explicitly and are preserved. A lock prevents two collectors from
writing the same registry concurrently. A failed save leaves active sources unchanged.

Tell-Tail 0.7.0 checks for duplicate files on add, edit, resume and collector
restart. A hard link or symlink to a monitored file counts as the same file.
Paused entries keep their paths reserved. If two saved paths point to the same
file at restart, the earlier entry keeps the path. A later enabled entry stays
visible under **Sources** as **Needs attention**. Choose **Edit** to give it a
distinct path, or **Remove** to forget that entry. Neither action changes the log.

Standalone file, pipe and system log sessions keep additions until exit.
Standalone `ai` or `mcp` web sessions also keep sources only for that process unless
a registry is selected explicitly:

```sh
tell-tail ai --open --sources-file "$HOME/.config/tell-tail/log-sources.json"
```

The UI identifies whether settings persist. Demo/custom test collectors have no
implicit shared registry. Managed upgrades retain the registry; current uninstall
also leaves saved source settings in place, alongside other preserved user data.
Delete the registry explicitly after stopping/uninstalling the collector to forget
those settings. User log files are always left untouched.

At most **16** application sources can be configured, including paused sources.
At the limit, **Sources** explains how to free a slot. If Tell-Tail cannot
load file settings, it hides the affected actions and retries automatically.
Each has the original bounded parser, 60 completed seconds of chart history, and
at most 20 recent error/fatal previews capped at 512 bytes each. The record limit
defaults to 1 MiB per source (maximum 16 MiB); the rolling window defaults to 60
seconds (1–3600). Source settings are capped at 128 KiB and mutation bodies at 8 KiB.
Per-file streams share the desktop aggregate's four-stream connection budget.

## Local API and privacy

Read-only list and metrics endpoints:

- `GET /api/log-sources`
- `GET /api/log-sources/{id}/snapshot`
- `GET /api/log-sources/{id}/events`

Management endpoints:

- `POST /api/log-sources` — create a configured follower.
- `PUT /api/log-sources/{id}` — replace its configuration.
- `POST /api/log-sources/{id}` — `{"action":"pause"}` or `{"action":"resume"}`.
- `DELETE /api/log-sources/{id}` — remove the follower and saved configuration.

The listener stays on loopback. Host and Origin checks protect all endpoints;
mutations additionally require the exact dashboard Origin and
`X-Tell-Tail-Action: manage-sources`, with JSON bodies for POST/PUT. There is no CORS
opt-in, directory listing, arbitrary byte-download endpoint, or shell execution.
The API grants the local dashboard authority to follow explicitly supplied paths;
this is broader than the original read-only desktop API. Existing APIs remain
read-only and retain their original contracts.

Names and paths are visible locally in Sources and saved settings. Unlike automatic
AI capture, manually added logs intentionally expose original error previews in
Logs. The add form discloses this distinction. Previews and metrics remain in memory;
only source settings persist. No beta packaging or release is part of this feature.

See the [validation record](VALIDATION-LOG-SOURCES.md) for browser, lifecycle,
visual and installed-collector checks.
