# Tell-Tail design contract

**Approved December 7, 2026.** [One Tell-Tail](PLAN-ONE-MONITOR.md) defines the
job. Leave the local monitor beside your code, glance at what is moving, and
inspect what needs attention. This document defines the target. The
[source guide](WORKSPACES.md) describes the current entry points. The
[implementation plan](PLAN-MONITOR-IMPLEMENTATION.md) records the migration from 0.6.0.

## Start at 48 × 14

Time strips stay visible in Watch. The terminal reserves the bottom rows for
the focused evidence. The browser puts the same evidence beside the list when
space permits. A source owns its position. Never sort by the latest burst,
push other rows down to reveal detail, or send the user to a different home.

The two approved references each show **48 × 14, 80 × 24, then browser**.
They use the same simulated minute ending at 10:42:43. The sample switch and
size captions belong to the design preview. Real input determines the layout.

### One file or pipe

[View the one-file design at all three sizes](design/monitor-one-file.png)

~~~text
tell-tail   60s                 10:42:43  ● LIVE
  api.log                       Following file
  182 records/s    3 errors        Last 1s ago
  7,240 records in 60s   ·   Avg 120.7/s
────────────────────────────────────────────────
  ▆▄▄▃▄▄▆▇▅▄▃▃▄▆▄▄▂▃▄▆▆▄▅▄▅▆█!!!    2s / mark
  −60s         −30s          now    ! error
────────────────────────────────────────────────
  Three upstream timeouts
› 10:42:42   GET /checkout    HTTP 504   3.00s
  10:42:40   GET /checkout    HTTP 504   3.02s
  10:42:38   GET /checkout    HTTP 504   3.01s
────────────────────────────────────────────────
↑↓ Error   Enter Inspect            Space Freeze
~~~

Rows 1–4 identify the input and its activity. Rows 5–8 hold the strip and
scale. Rows 9–12 hold a finding and up to three newest examples. Rows 13–14
separate the dock and advertise actions. A normal, busy file is a complete
experience. With no errors, show the observed count, coverage and last input.
With no complete records, show what the reader is waiting for. Hide agent
setup, unpopulated columns and the source picker from this first readout.

The synthetic log supplies the route, status, duration, request ID and timeout
message. For an arbitrary file use severity, receipt time and the sanitized
preview. Only show structured fields supported by evidence. A 504 by itself
cannot establish a cause or a classified log error.

### Several sources

[View the four-source design at all three sizes](design/monitor-four-sources.png)

~~~text
tell-tail   60s                 10:42:43  ● LIVE
  Source       Activity    Status           Last
› api.log      182/s       3 errors           1s
  ▆▄▄▃▄▄▆▇▅▄▃▃▄▆▄▄▂▃▄▆▆▄▅▄▅▆█!!!   7,240 records
  worker.log   0/s         Quiet             47s
  ▅█▂▄▃▆▃·······················      62 records
  Codex        8 calls     1 failed           2s
  ·▅···▅···▅··▅·····▅···▅··▅··!·       8 results
  docs MCP     Ready       Recovered         12s
  ···············!·····o··+·····        3 events
──────────────── 2s per mark ───────────────────
  10:42:42  GET /checkout  HTTP 504
  3 timeouts  ·  7,240 records in 60s
↑↓ Focus   Enter Inspect            Space Freeze
~~~

Rows 1–2 hold the clock and column labels. Rows 3–10 fit four two-line
sources. Row 11 gives the scale, rows 12–13 show the focused observation
and context, and row 14 holds the keys. Keep the dock anchored with two or
three sources. For five or more, scroll only the source rows and indicate
position. Retain the selected identity when sources arrive or the pane resizes.
Removing the last peer expands the remaining source in place.

## Add space in this order

| Surface | One source | Several sources |
| --- | --- | --- |
| 48 × 14 | Full pane, strip, three previews | Four visible strips, two lines of focused evidence |
| 80 × 24 | Taller, labeled rate history and more preview fields | Aligned strips beside the names, secondary context, larger bottom dock with three observations |
| Wide browser | Give the focus the full width, including history and evidence | Graphite source rail on the left, expanded focus on the right. Keep every visible strip aligned in time |
| 360 px browser or chat | Stack the same readout, keep actions visible | Compact rows above the focus. Inspect can replace the rows until Back. Keep the chat scope |

Use nearby dimensions to absorb more context. A 79-column pane must remain
usable. Below the minimum, preserve identity, state, activity and safe exit as
space allows. Measure terminal display cells, elide long names unambiguously
and reveal the complete safe label on inspection. Avoid horizontal scrolling
in the actual monitor. Keep diagnostics, exact values, setup and saved evidence
reachable from their relevant source or action.

## Interaction contract

| Intent | Terminal | Browser | Result |
| --- | --- | --- | --- |
| Move focus | ↑ / ↓ | Select a source | Move through sources, or through error previews for one file. Preserve live or frozen state |
| Inspect | Enter | Inspect or select evidence | Pin the displayed data and open the chosen observation. Ingestion and alerts continue |
| Review | ← / → | Prev / Next | Move within the retained evidence. Keep time, source and scope fixed |
| Back | Esc | Back | Restore the frozen Watch position, including the selected item and scroll offset |
| Freeze or resume | Space | Freeze / Go live | Freeze Watch or return explicitly to the latest complete view. Retain focus where possible |

Watch and Inspect are the two depths. Live and frozen describe the data.
Collection state is separate. A disconnected or ended source must remain
apparent even while inspecting a frozen view. Preserve help, quit, interrupt,
fatal filtering and longer review in context. When detail is unavailable or
expired, name the missing evidence. Never silently select a newer example.

## Reading the strips

- Default to 60 seconds, oldest on the left, 30 marks of two seconds each.
  Keep the same time range across sizes. The large log chart shows mean
  records/s for each interval. The headline rate uses the last completed
  second. Label the covered duration during warm-up. Leave unobserved time
  blank or explicitly unknown. A dot means an observed interval with no input.
- A bar shows activity within one source. `!` marks trouble, `+` marks a
  confirmed recovery, and `o` identifies a different execution in the example.
  If several events share a mark, preserve failure visibility and expose the
  sequence in Inspect. A mark is an interval, never a count of errors.
- Last is time since receipt. Use the local receipt clock for the strip and
  label source timestamps separately. Quiet, waiting, paused, lost collection
  and unknown coverage have different meanings. A gap cannot prove silence.
- Errors include fatal records. Keep true window totals independent of retained
  examples and identify omissions. Calls, process outcomes and MCP startups
  keep their own units. A completed host call can report exit 1. Only matching
  execution evidence can resolve a startup failure. Adjacent events alone
  cannot prove causation.

## Visual foundation

Keep Tell-Tail's upright-hook cat-tail [mark](../web/logo.svg) and
[favicon](../web/favicon.svg). The generic icon in the mockup is a placeholder.
The terminal uses the lowercase wordmark. Mirror Ding's tokens locally in
[dashboard CSS](../web/style.css) and the [terminal theme](../src/tui/theme.rs).
The values below specify the target roles, including changes to throughput.

| Role | Light | Dark |
| --- | --- | --- |
| Canvas | `#F7F6F2` | `#171C19` |
| Surface | `#FFFFFF` | `#202722` |
| Rail (terminal bars & browser sources) | `#ECEEE8` | `#121713` |
| Subtle surface | `#E8ECE4` | `#29312B` |
| Text | `#1C251F` | `#F0F1E9` |
| Muted text | `#5A665D` | `#ACB6AB` |
| Border | `#CED5C9` | `#3B473C` |
| Brand, links, keyboard focus | `#186A38` | `#7EE787` |
| Confirmed recovery | `#186A38` | `#A2E4A3` |
| Active control surface | `#DEF4E4` | `#2A3C2C` |
| Activity strips, connection, information and unknown | `#634496` | `#C2ADDF` |
| Information surface and selection | `#EFEAF8` | `#332C40` |
| Application logs | `#166086` | `#89C4E1` |
| Application logs surface | `#DFF0F9` | `#1D2E38` |
| Warning | `#9A5B06` | `#EBBC74` |
| Warning surface | `#FEF3D6` | `#362D1E` |
| Error and fatal (Signal Red in light) | `#C72634` | `#F0A398` |
| Error surface | `#FDECEE` | `#3D2826` |

In dark mode, use graphite (`#121713`) for the terminal chrome bars and browser
source rail while keeping the terminal body background transparent. In light
mode, pair an Alabaster canvas (`#F7F6F2`, filled explicitly in the light TUI)
and white focus surface (`#FFFFFF`) with a warm sage-stone rail (`#ECEEE8`) and
Signal Red error tokens (`#C72634` on `#FDECEE`, `>= 4.5:1` WCAG AA across all
surfaces). Preserve theme preferences in the browser (`prefers-color-scheme`,
explicit `--theme light`/`--theme dark` defaults, and session-reload toggle
persistence, with `@media (prefers-color-scheme: light)` preventing first-paint
dark flash) and auto-detect light vs. dark terminal backgrounds in `tt watch` /
`tt demo` via OSC 11 + DA1 (`COLORFGBG` fallback, defaulting to dark),
overridable via `--theme` (`auto`, `dark`, `light`, `catppuccin`, `gruvbox`,
`tokyo-night`, `ansi`), `TT_THEME`, or live `t` cycling. Named dark presets
(`catppuccin`, `gruvbox`, `tokyo-night`) paint their own base canvases
(`#1E1E2E`, `#282828`, `#1A1B26`) and signature accents while `dark` and `ansi`
keep the terminal background transparent. Use original Bell Green (`#7EE787`)
with dark ink (`#17251C` dark / `#132919` light) for primary actions and LIVE
pills. Use a neutral row fill with a focus edge or cursor. Green never implies
general health. Distinguish error and fatal by text. Preserve explicit symbols,
labels and keyboard focus with colors disabled, including non-empty `NO_COLOR`
in the terminal.

### Typography, controls and spacing

Use local system sans-serif for the browser and system monospace for paths,
times and evidence. Use tabular numerals, a 14 px body, 12–13 px supporting
text and a prominent 22–28 px focus rate. The terminal follows the user's
font and cell geometry. Provide legible plain-text fallbacks for symbols.

Use Ding's 4 px grid with 8/12/16/24/32 px steps, 6 px control corners and
12 px outer panel corners. Keep a continuous working surface with quiet
separators. Use a 2 px visible focus ring, a 3 px offset where space permits
and generous touch targets. Provide keyboard access to the same evidence as
pointer interaction. Respect reduced motion and keep essential values visible
without hover. Do not announce every refresh to screen readers.
