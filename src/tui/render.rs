//! Responsive TUI state and layout renderer.
//!
//! - Wide-but-short IDE terminals (e.g. `160x20`) get a full-width 46%/54% split —
//!   NEVER hardcoded 48-column clipping.
//! - Responsive full-width 60s `ACTIVITY` histogram:
//!   - 2-row stacked Unicode bar chart (16 vertical levels) + time axis on desktop (`>= 24` rows, `>= 76` cols).
//!   - Auto-collapses cleanly to 1 full-width compact row on smaller panes (`12..23` rows or `< 76` cols).
//! - Semantic `SourceKind` color chips (`Agents` = Bell Green, `MCP` = Violet, `Logs` = Steel Blue,
//!   `Procs` = Neutral Slate) grouped cleanly in the Sources bar and fixed-width aligned in Stream rows.
//! - Multiline commands preserve real newlines, unified diffs get subtle row tints,
//!   and `[REDACTED:*]` tokens render as Amber chips (all degrading cleanly under `NO_COLOR`).

use crate::{
    event::{Blob, BlobKind, Event, EventDetail, SourceKind, Verdict, now_ms},
    store::SourceSummary,
    tui::theme::Palette,
};
use ratatui::{
    Frame,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Borders, List, ListItem, ListState, Paragraph, Wrap},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InspectorTab {
    All,
    Input,
    Output,
}

impl InspectorTab {
    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Input => "Input/Diff",
            Self::Output => "Output/Err",
        }
    }
}

pub struct AppState {
    pub title: String,
    pub events: Vec<Event>,
    pub sources: Vec<SourceSummary>,
    pub selected_idx: usize,
    pub selected_detail: Option<EventDetail>,
    pub frozen: bool,
    pub failed_only: bool,
    pub all_projects: bool,
    pub has_project_scope: bool,
    pub other_project_events: u64,
    pub discovery_notes: Vec<String>,
    pub source_filter: Option<String>,
    pub search_query: String,
    pub search_editing: bool,
    pub narrow_inspect: bool,
    pub inspector_scroll: u16,
    pub inspector_tab: InspectorTab,
    pub status_flash: Option<String>,
    pub web_url: Option<String>,
    pub palette: Palette,
}

impl AppState {
    pub fn new(title: String, palette: Palette) -> Self {
        Self {
            title,
            events: Vec::new(),
            sources: Vec::new(),
            selected_idx: 0,
            selected_detail: None,
            frozen: false,
            failed_only: false,
            all_projects: false,
            has_project_scope: true,
            other_project_events: 0,
            discovery_notes: Vec::new(),
            source_filter: None,
            search_query: String::new(),
            search_editing: false,
            narrow_inspect: false,
            inspector_scroll: 0,
            inspector_tab: InspectorTab::All,
            status_flash: None,
            web_url: None,
            palette,
        }
    }

    pub fn selected_seq(&self) -> Option<u64> {
        self.events.get(self.selected_idx).map(|e| e.seq)
    }

    pub fn move_up(&mut self) {
        if self.selected_idx > 0 {
            self.selected_idx -= 1;
            self.inspector_scroll = 0;
        }
    }

    pub fn move_down(&mut self) {
        if self.selected_idx + 1 < self.events.len() {
            self.selected_idx += 1;
            self.inspector_scroll = 0;
        }
    }

    pub fn select_seq_or_clamp(&mut self, prev_seq: Option<u64>) {
        if let Some(seq) = prev_seq
            && let Some(pos) = self.events.iter().position(|e| e.seq == seq)
        {
            self.selected_idx = pos;
            return;
        }
        if self.selected_idx >= self.events.len() {
            self.selected_idx = self.events.len().saturating_sub(1);
        }
    }

    pub fn cycle_source_filter(&mut self) {
        if self.sources.is_empty() {
            self.source_filter = None;
            return;
        }
        let names: Vec<String> = self.sources.iter().map(|s| s.source_name.clone()).collect();
        self.source_filter = match &self.source_filter {
            None => names.first().cloned(),
            Some(cur) => {
                let idx = names.iter().position(|n| n == cur);
                match idx {
                    Some(i) if i + 1 < names.len() => Some(names[i + 1].clone()),
                    _ => None,
                }
            }
        };
        self.selected_idx = 0;
        self.inspector_scroll = 0;
    }

    /// Format a clean, secret-scrubbed Markdown report for clipboard copy (`y`).
    pub fn format_copy_report(&self) -> Option<String> {
        let detail = self.selected_detail.as_ref()?;
        let ev = &detail.event;
        let heading = match ev.tool_name.as_deref() {
            Some(tool) if tool == ev.source_name => ev.source_name.clone(),
            Some(tool) => format!("{} — {tool}", ev.source_name),
            None => format!("{} — {}", ev.source_name, ev.event_kind.as_str()),
        };
        let mut out = format!("### [{}] {heading}\n\n", ev.verdict.as_str().to_uppercase(),);
        out.push_str(&format!("- **Summary:** {}\n", ev.summary));
        out.push_str(&format!("- **Seq:** #{}\n", ev.seq));
        if let Some(code) = ev.exit_code {
            out.push_str(&format!("- **Exit code:** {code}\n"));
        }
        if let Some(ms) = ev.duration_ms {
            out.push_str(&format!("- **Duration:** {ms} ms\n"));
        }
        if let Some(inp) = &detail.input {
            let fence = match inp.kind {
                BlobKind::Diff => "diff",
                BlobKind::Json => "json",
                BlobKind::Command => "sh",
                _ => "text",
            };
            out.push_str(&format!(
                "\n#### Input ({})\n```{fence}\n{}\n```\n",
                inp.kind.as_str(),
                inp.content
            ));
        }
        if let Some(o) = &detail.output {
            let fence = if o.kind == BlobKind::Json {
                "json"
            } else {
                "text"
            };
            out.push_str(&format!(
                "\n#### Output ({})\n```{fence}\n{}\n```\n",
                o.kind.as_str(),
                o.content
            ));
        }
        Some(out)
    }
}

pub fn draw(frame: &mut Frame<'_>, app: &AppState) {
    let area = frame.area();
    if let Some(canvas) = app.palette.canvas_style() {
        frame.render_widget(Block::default().style(canvas), area);
    }
    if area.width < 32 || area.height < 8 {
        let msg = Paragraph::new("Resize terminal (>= 32x8) · q to quit").style(app.palette.text());
        frame.render_widget(msg, area);
        return;
    }

    // Responsive activity strip height:
    // - Desktop (>= 24 rows, >= 76 cols): 3 rows (2-row 16-level full-width histogram + time axis)
    // - Compact panes (12..23 rows or < 76 cols): 1 full-width row
    // - Tiny (< 12 rows): hidden to preserve Stream/Inspector rows
    let activity_rows: u16 = if area.height >= 24 && area.width >= 76 {
        3
    } else if area.height >= 12 {
        1
    } else {
        0
    };
    let show_sources_bar = area.height >= 16 && !app.sources.is_empty();

    let mut constraints = vec![Constraint::Length(1)];
    if activity_rows > 0 {
        constraints.push(Constraint::Length(activity_rows));
    }
    if show_sources_bar {
        constraints.push(Constraint::Length(1));
    }
    constraints.push(Constraint::Min(4));
    constraints.push(Constraint::Length(1));

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints(constraints)
        .split(area);

    let mut idx = 0;
    draw_header(frame, chunks[idx], app);
    idx += 1;

    if activity_rows > 0 {
        draw_activity_panel(frame, chunks[idx], app, now_ms());
        idx += 1;
    }
    if show_sources_bar {
        draw_sources_bar(frame, chunks[idx], app);
        idx += 1;
    }

    let body_area = chunks[idx];
    let footer_area = chunks[idx + 1];

    // Responsive split: terminals >= 96 columns wide get side-by-side split
    // (including wide-but-short IDE bottom panes like 160x20), while 80-col
    // split panes stay full-width Stream with Enter/Esc full-pane Inspect so
    // Stream summaries are never crushed to ~11 characters.
    if body_area.width >= 96 {
        let panes = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Percentage(46), Constraint::Percentage(54)])
            .split(body_area);
        draw_stream(frame, panes[0], app);
        draw_inspector(frame, panes[1], app);
    } else if app.narrow_inspect {
        draw_inspector(frame, body_area, app);
    } else {
        draw_stream(frame, body_area, app);
    }

    draw_footer(frame, footer_area, app);
}

fn draw_header(frame: &mut Frame<'_>, area: Rect, app: &AppState) {
    let p = app.palette;
    let rail = p.rail();

    let mut left_spans = vec![
        Span::styled(" tt ", p.brand_chip()),
        Span::styled(" ", rail),
        Span::styled(&app.title, rail.add_modifier(Modifier::BOLD)),
    ];

    if app.all_projects {
        left_spans.push(Span::styled(" [ALL PROJECTS]", p.accent()));
    }
    if app.failed_only {
        left_spans.push(Span::styled(" [FAILED ONLY]", p.verdict(Verdict::Failed)));
    }
    if let Some(src) = &app.source_filter {
        left_spans.push(Span::styled(format!(" [src:{src}]"), p.accent()));
    }
    if !app.search_query.is_empty() {
        left_spans.push(Span::styled(
            format!(" [/{}]", app.search_query),
            p.accent(),
        ));
    }
    if let Some(url) = &app.web_url {
        // Strip query string (`?t=...`) so the one-time secret launch token
        // is never leaked into the terminal header bar.
        let safe = url
            .split('?')
            .next()
            .unwrap_or(url)
            .strip_prefix("http://")
            .unwrap_or(url)
            .trim_end_matches("/auth");
        left_spans.push(Span::styled(format!("  web:{safe}"), p.muted()));
    }

    let pill_text = if app.frozen {
        format!(" ❚❚ FROZEN · {} ", app.events.len())
    } else {
        format!(" ● LIVE · {} ", app.events.len())
    };
    let pill_style = if app.frozen {
        p.frozen_pill()
    } else {
        p.live_pill()
    };

    let right_w = pill_text.chars().count();
    let total_w = area.width as usize;
    let left_budget = total_w.saturating_sub(right_w + 1);

    // Keep the brand + title + active filter pills within `left_budget` so
    // `● LIVE · N` / `❚❚ FROZEN · N` is never pushed off the right edge on 80-col panes.
    let mut spans: Vec<Span<'_>> = Vec::with_capacity(left_spans.len() + 2);
    let mut left_w = 0usize;
    for span in left_spans {
        let w = span.content.chars().count();
        if left_w + w <= left_budget {
            left_w += w;
            spans.push(span);
        } else {
            let rem = left_budget.saturating_sub(left_w);
            if rem >= 3 {
                spans.push(Span::styled(truncate_chars(&span.content, rem), span.style));
                left_w += rem;
            }
            break;
        }
    }
    if total_w > left_w + right_w {
        spans.push(Span::styled(" ".repeat(total_w - left_w - right_w), rail));
    } else {
        spans.push(Span::styled(" ", rail));
    }
    spans.push(Span::styled(pill_text, pill_style));

    frame.render_widget(Paragraph::new(Line::from(spans)).style(rail), area);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BucketStatus {
    Quiet,
    Ok,
    Error,
    Recovery,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActivityBucket {
    pub count: usize,
    pub status: BucketStatus,
}

#[derive(Debug, PartialEq, Eq)]
pub struct ActivitySummary {
    pub buckets: Vec<ActivityBucket>,
    pub max_count: usize,
    pub window_events: usize,
    pub window_errors: usize,
    pub has_recovery: bool,
}

/// Bucket events into a 60-second rolling time-strip (oldest on left, newest on right),
/// preserving exact per-bucket counts, error spikes, and confirmed recoveries.
pub fn build_activity_summary(
    events: &[Event],
    now_ms_val: i64,
    bucket_count: usize,
) -> ActivitySummary {
    const WINDOW_MS: i64 = 60_000;
    let n = bucket_count.max(1);
    let newest_ts = events.iter().map(|e| e.ts_ms).max();
    let end_ms = match newest_ts {
        Some(ts) if now_ms_val.saturating_sub(ts) > WINDOW_MS => ts,
        Some(ts) => now_ms_val.max(ts),
        None => now_ms_val,
    };
    let start_ms = end_ms - WINDOW_MS;
    let bucket_ms = (WINDOW_MS / n as i64).max(1);

    let mut counts = vec![0usize; n];
    let mut errors = vec![0usize; n];
    let mut oks = vec![0usize; n];
    let mut window_events = 0usize;
    let mut window_errors = 0usize;

    for ev in events {
        if ev.ts_ms < start_ms || ev.ts_ms > end_ms {
            continue;
        }
        window_events += 1;
        let offset = (ev.ts_ms - start_ms).max(0);
        let idx = ((offset / bucket_ms) as usize).min(n - 1);
        counts[idx] += 1;
        match ev.verdict {
            Verdict::Failed | Verdict::Denied => {
                errors[idx] += 1;
                window_errors += 1;
            }
            Verdict::Ok => {
                oks[idx] += 1;
            }
            _ => {}
        }
    }

    let max_count = counts.iter().copied().max().unwrap_or(1).max(1);
    let mut buckets = Vec::with_capacity(n);
    let mut had_error = false;
    let mut has_recovery = false;
    for i in 0..n {
        let status = if errors[i] > 0 {
            had_error = true;
            BucketStatus::Error
        } else if had_error && oks[i] > 0 {
            had_error = false;
            has_recovery = true;
            BucketStatus::Recovery
        } else if counts[i] == 0 {
            BucketStatus::Quiet
        } else {
            BucketStatus::Ok
        };
        buckets.push(ActivityBucket {
            count: counts[i],
            status,
        });
    }

    ActivitySummary {
        buckets,
        max_count,
        window_events,
        window_errors,
        has_recovery,
    }
}

const BLOCK_GLYPHS: [&str; 9] = [" ", "▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"];

fn draw_activity_panel(frame: &mut Frame<'_>, area: Rect, app: &AppState, now_ms_val: i64) {
    let p = app.palette;
    let rail = p.rail();
    let total_w = area.width as usize;

    if area.height >= 3 && total_w >= 76 {
        // Full-width 2-row stacked Unicode histogram (16 vertical levels) + time axis row!
        let left_w = 10usize; // " ACTIVITY "
        let right_w = 18usize; // "  18 in 60s " / "  2 errors  "
        let chart_cols = total_w.saturating_sub(left_w + right_w).max(16);
        // Use 2-char chunky bars on wide panes (>= 72 chart cols) so sparse sessions stay bold & crisp
        let bar_w = if chart_cols >= 72 { 2 } else { 1 };
        let bucket_count = (chart_cols / bar_w).max(12);
        let actual_chart_w = bucket_count * bar_w;
        let pad_after_chart = total_w.saturating_sub(left_w + actual_chart_w + right_w);

        let summary = build_activity_summary(&app.events, now_ms_val, bucket_count);
        // Scale to 16 vertical units (2 rows × 8 eighths); keep sparse single-event buckets
        // nicely legible (at least 6/16 when max_count == 1, proportional when bursts occur).
        let scale_max = summary.max_count.max(2);

        let mut lines: Vec<Line<'static>> = Vec::with_capacity(3);
        for row_from_bottom in [1usize, 0usize] {
            let mut spans = Vec::with_capacity(bucket_count + 4);
            if row_from_bottom == 1 {
                spans.push(Span::styled(" ACTIVITY ", p.muted()));
            } else {
                spans.push(Span::styled(" −60s     ", p.axis()));
            }

            let row_low = row_from_bottom * 8;
            for b in &summary.buckets {
                let units = if b.count == 0 {
                    0
                } else {
                    ((b.count * 16).div_ceil(scale_max)).clamp(2, 16)
                };
                let fill = units.saturating_sub(row_low).min(8);

                let (sym, st) = if row_from_bottom == 0 && b.count == 0 {
                    ("·", p.strip_quiet())
                } else if fill == 0 {
                    (" ", rail)
                } else {
                    let st = match b.status {
                        BucketStatus::Error => p.strip_error(),
                        BucketStatus::Recovery => p.strip_recovery(),
                        BucketStatus::Ok if row_from_bottom == 0 && fill <= 4 => p.strip_mid(),
                        BucketStatus::Ok => p.strip_high(),
                        BucketStatus::Quiet => p.strip_quiet(),
                    };
                    (BLOCK_GLYPHS[fill], st)
                };
                if bar_w == 2 {
                    spans.push(Span::styled(format!("{sym}{sym}"), st));
                } else {
                    spans.push(Span::styled(sym, st));
                }
            }

            if pad_after_chart > 0 {
                spans.push(Span::styled(" ".repeat(pad_after_chart), rail));
            }

            if row_from_bottom == 1 {
                let txt = format!(" {:>4} in 60s ", summary.window_events);
                spans.push(Span::styled(
                    format!("{txt:>right_w$}"),
                    p.text().add_modifier(Modifier::BOLD),
                ));
            } else if summary.window_errors > 0 {
                let err_word = if summary.window_errors == 1 {
                    "error"
                } else {
                    "errors"
                };
                let txt = format!(" {} {err_word} ", summary.window_errors);
                spans.push(Span::styled(format!("{txt:>right_w$}"), p.strip_error()));
            } else if summary.has_recovery {
                let txt = " + recovered ";
                spans.push(Span::styled(format!("{txt:>right_w$}"), p.strip_recovery()));
            } else {
                let txt = " 0 errors ";
                spans.push(Span::styled(format!("{txt:>right_w$}"), p.muted()));
            }
            lines.push(Line::from(spans));
        }

        // Row 3: Clean time axis aligned flush beneath the histogram columns
        let mid_label = " −30s ";
        let end_label = " now";
        let axis_inner = actual_chart_w
            .saturating_sub(1 + mid_label.chars().count() + end_label.chars().count());
        let left_dash = axis_inner / 2;
        let right_dash = axis_inner - left_dash;
        let axis_str = format!(
            "└{}{}{}{}",
            "─".repeat(left_dash),
            mid_label,
            "─".repeat(right_dash),
            end_label
        );
        let right_legend = if summary.window_errors > 0 {
            " ! error · + ok "
        } else {
            " 60s window "
        };
        let mut axis_spans = vec![
            Span::styled(" ".repeat(left_w), rail),
            Span::styled(axis_str, p.axis()),
        ];
        if pad_after_chart > 0 {
            axis_spans.push(Span::styled(" ".repeat(pad_after_chart), rail));
        }
        axis_spans.push(Span::styled(format!("{right_legend:>right_w$}"), p.axis()));
        lines.push(Line::from(axis_spans));

        frame.render_widget(Paragraph::new(lines).style(rail), area);
        return;
    }

    // Compact 1-row full-width fallback for short IDE drawers (e.g. 160x20) or narrow panes (48x14)
    let left_label = " ACTIVITY ";
    let right_preview_w = if total_w >= 64 { 20 } else { 8 };
    let chart_cols = total_w
        .saturating_sub(left_label.chars().count() + right_preview_w)
        .max(10);
    let summary = build_activity_summary(&app.events, now_ms_val, chart_cols);

    let mut spans = vec![Span::styled(left_label, p.muted())];
    for b in &summary.buckets {
        let (sym, st) = match b.status {
            BucketStatus::Quiet => ("·", p.strip_quiet()),
            BucketStatus::Error => ("!", p.strip_error()),
            BucketStatus::Recovery => ("+", p.strip_recovery()),
            BucketStatus::Ok => {
                let lvl = ((b.count * 7).div_ceil(summary.max_count)).clamp(1, 7);
                let st = if lvl <= 3 {
                    p.strip_mid()
                } else {
                    p.strip_high()
                };
                (BLOCK_GLYPHS[lvl + 1], st)
            }
        };
        spans.push(Span::styled(sym, st));
    }

    let mut right_spans = Vec::new();
    if total_w >= 64 {
        right_spans.push(Span::styled(
            format!(" {} in 60s", summary.window_events),
            p.muted(),
        ));
        if summary.window_errors > 0 {
            right_spans.push(Span::styled(" · ", p.muted()));
            right_spans.push(Span::styled(
                format!("{}!", summary.window_errors),
                p.strip_error(),
            ));
        }
        right_spans.push(Span::styled(" ", rail));
    } else if summary.window_errors > 0 {
        right_spans.push(Span::styled(
            format!(" {}! ", summary.window_errors),
            p.strip_error(),
        ));
    } else {
        right_spans.push(Span::styled(" 60s ", p.muted()));
    }

    let left_w: usize = spans.iter().map(|s| s.content.chars().count()).sum();
    let right_w: usize = right_spans.iter().map(|s| s.content.chars().count()).sum();
    if total_w > left_w + right_w {
        spans.push(Span::styled(" ".repeat(total_w - left_w - right_w), rail));
    }
    spans.extend(right_spans);
    frame.render_widget(Paragraph::new(Line::from(spans)).style(rail), area);
}

/// Group sources by semantic `SourceKind` (`Agents │ MCP │ Logs │ Procs`) so the
/// color coding is immediately self-documenting on screen, while stopping cleanly
/// before the right edge without clipping chips mid-word.
fn draw_sources_bar(frame: &mut Frame<'_>, area: Rect, app: &AppState) {
    let p = app.palette;
    let max_w = area.width as usize;
    let groups: &[(SourceKind, &str)] = &[
        (SourceKind::Agent, "Agents"),
        (SourceKind::Mcp, "MCP"),
        (SourceKind::Log, "Logs"),
        (SourceKind::Process, "Procs"),
    ];

    let mut spans = vec![Span::raw(" ")];
    let mut used = 1usize;
    let mut shown = 0usize;
    let mut groups_drawn = 0usize;

    for &(kind, heading) in groups {
        let members: Vec<&SourceSummary> = app
            .sources
            .iter()
            .filter(|s| s.source_kind == kind)
            .collect();
        if members.is_empty() {
            continue;
        }

        let sep = if groups_drawn > 0 { " │ " } else { "" };
        let header_w = sep.chars().count() + heading.chars().count() + 1;
        let first_m = members[0];
        let first_count = if first_m.failed_events > 0 {
            format!(" {}!", first_m.failed_events)
        } else {
            format!(" {}", first_m.total_events)
        };
        let first_w = first_m.source_name.chars().count() + 2 + first_count.chars().count();
        if used + header_w + first_w + 6 > max_w && shown > 0 {
            break;
        }

        if !sep.is_empty() {
            spans.push(Span::styled(sep, p.border_active()));
        }
        spans.push(Span::styled(heading, p.category_label(kind)));
        spans.push(Span::raw(" "));
        used += header_w;
        groups_drawn += 1;

        for (idx, s) in members.iter().enumerate() {
            let count_txt = if s.failed_events > 0 {
                format!(" {}!", s.failed_events)
            } else {
                format!(" {}", s.total_events)
            };
            let chip_txt = format!(" {} ", s.source_name);
            let space_w = usize::from(idx > 0);
            let item_w = space_w + chip_txt.chars().count() + count_txt.chars().count();
            let remaining = app.sources.len().saturating_sub(shown + 1);
            let reserve = if remaining > 0 { 8 } else { 0 };
            if used + item_w + reserve > max_w && shown > 0 {
                break;
            }
            if idx > 0 {
                spans.push(Span::raw(" "));
            }
            let active = app.source_filter.as_deref() == Some(s.source_name.as_str());
            spans.push(Span::styled(chip_txt, p.source_chip(s.source_kind, active)));
            if s.failed_events > 0 {
                spans.push(Span::styled(count_txt, p.verdict(Verdict::Failed)));
            } else {
                spans.push(Span::styled(count_txt, p.muted()));
            }
            used += item_w;
            shown += 1;
        }
    }

    let hidden = app.sources.len().saturating_sub(shown);
    if hidden > 0 {
        let more = format!(" · +{hidden}");
        if used + more.chars().count() <= max_w {
            spans.push(Span::styled(more, p.muted()));
        }
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn draw_stream(frame: &mut Frame<'_>, area: Rect, app: &AppState) {
    let p = app.palette;
    let block = Block::default()
        .title(Span::styled(" Stream ", p.brand()))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(p.border_active());
    let inner = block.inner(area);

    if app.events.is_empty() {
        let mut empty_lines = vec![Line::from(Span::styled(
            if app.all_projects {
                "Waiting for events across all projects…".to_string()
            } else {
                format!("Waiting for events in '{}'…", app.title)
            },
            p.text(),
        ))];
        if !app.all_projects && app.other_project_events > 0 {
            empty_lines.push(Line::from(""));
            empty_lines.push(Line::from(Span::styled(
                format!(
                    "→ {} recent event(s) in other folders",
                    app.other_project_events
                ),
                p.brand(),
            )));
            empty_lines.push(Line::from(Span::styled(
                "  Press 'a' to toggle All Projects",
                p.brand(),
            )));
        }
        if !app.discovery_notes.is_empty() {
            empty_lines.push(Line::from(""));
            for note in &app.discovery_notes {
                empty_lines.push(Line::from(Span::styled(note.clone(), p.muted())));
            }
        }
        empty_lines.push(Line::from(""));
        empty_lines.push(Line::from(Span::styled(
            if app.all_projects {
                "Tip: start a session in Codex, Claude, Antigravity, Cursor, OpenCode, Hermes, or Pi, or run `tt wrap -- <cmd>`."
            } else {
                "Tip: run Codex, Claude Code/Desktop, Antigravity, or Cursor here, `tt wrap -- <cmd>`, or press 'a' for all projects."
            },
            p.muted(),
        )));
        let empty = Paragraph::new(empty_lines)
            .block(block)
            .wrap(Wrap { trim: true });
        frame.render_widget(empty, area);
        return;
    }

    let max_width = inner.width as usize;
    let items: Vec<ListItem<'_>> = app
        .events
        .iter()
        .map(|ev| format_stream_row(ev, max_width, p))
        .collect();

    let highlight_sym = if p.color { "▌ " } else { "› " };
    let list = List::new(items)
        .block(block)
        .highlight_style(p.selected())
        .highlight_symbol(highlight_sym);

    let mut state = ListState::default();
    state.select(Some(
        app.selected_idx.min(app.events.len().saturating_sub(1)),
    ));
    frame.render_stateful_widget(list, area, &mut state);
}

fn format_stream_row(ev: &Event, max_width: usize, p: Palette) -> ListItem<'_> {
    let badge = match ev.verdict {
        Verdict::Ok => "✓",
        Verdict::Failed => "✗",
        Verdict::Denied => "⊘",
        Verdict::Cancelled => "◌",
        Verdict::Running => "●",
        Verdict::Warn => "!",
        Verdict::Unknown => "·",
    };
    let time_s = format_hms(ev.ts_ms);
    let dur_s = ev
        .duration_ms
        .map(|d| format!(" {d}ms"))
        .unwrap_or_default();
    let exit_s = ev
        .exit_code
        .filter(|&c| c != 0)
        .map(|c| format!(" exit={c}"))
        .unwrap_or_default();

    // Fixed-width semantic RGB source chip so summaries align in a clean vertical column
    let chip_width = if max_width >= 54 {
        11
    } else if max_width >= 42 {
        9
    } else {
        7
    };
    let chip_label = pad_center(&truncate_chars(&ev.source_name, chip_width), chip_width);
    let chip_style = p.source_chip(ev.source_kind, false);

    // Reserve exact display width: highlight_symbol(2) + badge(2) + time(9) + chip + space(1) + exit + dur
    let fixed_len = 2 + 2 + time_s.chars().count() + 1 + chip_width + 1;
    let suffix_len = exit_s.chars().count() + dur_s.chars().count();
    let show_suffix = max_width >= fixed_len + suffix_len + 10;
    let summary_budget = if show_suffix {
        max_width.saturating_sub(fixed_len + suffix_len).max(8)
    } else {
        max_width.saturating_sub(fixed_len).max(8)
    };
    let summary = truncate_chars(&ev.summary, summary_budget);

    let mut spans = vec![
        Span::styled(format!("{badge} "), p.verdict(ev.verdict)),
        Span::styled(format!("{time_s} "), p.muted()),
        Span::styled(chip_label, chip_style),
        Span::raw(" "),
        Span::styled(summary, p.text()),
    ];
    if show_suffix {
        if !exit_s.is_empty() {
            spans.push(Span::styled(exit_s, p.verdict(Verdict::Failed)));
        }
        if !dur_s.is_empty() {
            spans.push(Span::styled(dur_s, p.muted()));
        }
    }
    ListItem::new(Line::from(spans))
}

fn draw_inspector(frame: &mut Frame<'_>, area: Rect, app: &AppState) {
    let p = app.palette;
    let title = format!(" Inspect [{}] ", app.inspector_tab.label());
    let block = Block::default()
        .title(Span::styled(title, p.brand()))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(p.border());

    let Some(detail) = &app.selected_detail else {
        let placeholder = Paragraph::new(
            "Select an event to inspect commands, diffs, MCP args, or stack traces.",
        )
        .style(p.muted())
        .block(block)
        .wrap(Wrap { trim: true });
        frame.render_widget(placeholder, area);
        return;
    };

    let lines = build_inspector_lines(detail, app.inspector_tab, p);
    let para = Paragraph::new(lines)
        .block(block)
        .wrap(Wrap { trim: false })
        .scroll((app.inspector_scroll, 0));
    frame.render_widget(para, area);
}

pub fn build_inspector_lines(
    detail: &EventDetail,
    tab: InspectorTab,
    p: Palette,
) -> Vec<Line<'static>> {
    let ev = &detail.event;
    let mut lines: Vec<Line<'static>> = Vec::new();

    // Header verdict pill + semantic source chip + tool + timing — ALWAYS visible on line 1
    let mut header = vec![
        Span::styled(
            format!(" {} ", ev.verdict.as_str().to_uppercase()),
            p.verdict_pill(ev.verdict),
        ),
        Span::raw(" "),
        Span::styled(
            format!(" {} ", ev.source_name),
            p.source_chip(ev.source_kind, false),
        ),
    ];
    if let Some(tool) = &ev.tool_name
        && tool != &ev.source_name
    {
        header.push(Span::styled(format!(" · {tool}"), p.text()));
    }
    if let Some(code) = ev.exit_code {
        let st = if code == 0 {
            p.verdict(Verdict::Ok)
        } else {
            p.verdict(Verdict::Failed)
        };
        header.push(Span::styled(format!(" · exit {code}"), st));
    }
    if let Some(ms) = ev.duration_ms {
        header.push(Span::styled(format!(" · {ms} ms"), p.muted()));
    }
    lines.push(Line::from(header));

    // Compact metadata row
    let mut meta = format!(
        "seq #{} · {} · {}",
        ev.seq,
        format_hms(ev.ts_ms),
        ev.source_kind.as_str()
    );
    if let Some(host) = ev.host_status {
        meta.push_str(&format!(" · host:{}", host.as_str()));
    }
    if let Some(te) = ev.tool_error {
        meta.push_str(&format!(" · tool_error:{te}"));
    }
    if let Some(cid) = &ev.call_id {
        meta.push_str(&format!(" · id:{}", truncate_chars(cid, 20)));
    }
    lines.push(Line::from(Span::styled(meta, p.muted())));
    lines.push(Line::from(highlight_redacted_spans(
        &ev.summary,
        p.text(),
        p,
    )));

    if matches!(tab, InspectorTab::All | InspectorTab::Input)
        && let Some(inp) = &detail.input
    {
        lines.push(Line::from(""));
        lines.push(section_header(
            &format!("INPUT ({})", inp.kind.as_str()),
            inp.truncated,
            p,
        ));
        render_blob_lines(inp, p, &mut lines);
    }

    if matches!(tab, InspectorTab::All | InspectorTab::Output)
        && let Some(out) = &detail.output
    {
        lines.push(Line::from(""));
        lines.push(section_header(
            &format!("OUTPUT ({})", out.kind.as_str()),
            out.truncated,
            p,
        ));
        render_blob_lines(out, p, &mut lines);
    }

    lines
}

fn section_header(label: &str, truncated: bool, p: Palette) -> Line<'static> {
    let suffix = if truncated { " (truncated)" } else { "" };
    Line::from(Span::styled(
        format!("── {label}{suffix} ──"),
        p.accent().add_modifier(Modifier::BOLD),
    ))
}

/// Split any line containing `[REDACTED]` or `[REDACTED:<kind>]` into spans so
/// scrubbed secrets stand out clearly as Amber chips without altering underlying text.
pub fn highlight_redacted_spans(line: &str, base: Style, p: Palette) -> Vec<Span<'static>> {
    if !line.contains("[REDACTED") {
        return vec![Span::styled(line.to_string(), base)];
    }
    let mut spans = Vec::new();
    let mut rest = line;
    while let Some(start) = rest.find("[REDACTED") {
        if start > 0 {
            spans.push(Span::styled(rest[..start].to_string(), base));
        }
        let after = &rest[start..];
        if let Some(end_rel) = after.find(']') {
            let token = &after[..=end_rel];
            spans.push(Span::styled(token.to_string(), p.redacted_chip()));
            rest = &after[end_rel + 1..];
        } else {
            spans.push(Span::styled(after.to_string(), base));
            rest = "";
            break;
        }
    }
    if !rest.is_empty() {
        spans.push(Span::styled(rest.to_string(), base));
    }
    spans
}

/// Renders multiline blobs preserving REAL newlines, tinted unified diffs,
/// formatted commands, highlighted `[REDACTED:*]` chips, and stack-trace error frames.
fn render_blob_lines(blob: &Blob, p: Palette, out: &mut Vec<Line<'static>>) {
    for raw_line in blob.content.lines() {
        let style: Style = match blob.kind {
            BlobKind::Diff => {
                if raw_line.starts_with('+') && !raw_line.starts_with("+++") {
                    p.diff_add()
                } else if raw_line.starts_with('-') && !raw_line.starts_with("---") {
                    p.diff_del()
                } else if raw_line.starts_with("@@")
                    || raw_line.starts_with("***")
                    || raw_line.starts_with("---")
                    || raw_line.starts_with("+++")
                {
                    p.diff_hunk()
                } else {
                    p.text()
                }
            }
            BlobKind::Command => p.brand(),
            BlobKind::Stacktrace | BlobKind::Output => {
                let t = raw_line.trim_start();
                if t.starts_with("Caused by:")
                    || t.starts_with("FAILED")
                    || t.starts_with("Error:")
                    || t.starts_with("ERROR")
                    || t.starts_with("AssertionError")
                    || t.starts_with("ValueError")
                    || t.contains("panicked at")
                {
                    p.verdict(Verdict::Failed)
                } else if t.starts_with("at ") || t.starts_with("File \"") {
                    p.muted()
                } else {
                    p.text()
                }
            }
            BlobKind::Json => p.text(),
        };
        out.push(Line::from(highlight_redacted_spans(raw_line, style, p)));
    }
}

fn draw_footer(frame: &mut Frame<'_>, area: Rect, app: &AppState) {
    let p = app.palette;
    let rail = p.rail();
    if app.search_editing {
        let line = Line::from(vec![
            Span::styled(" /", p.brand()),
            Span::styled(app.search_query.clone(), p.text()),
            Span::styled("█  ", p.brand()),
            Span::styled("Enter apply · Esc cancel", p.muted()),
        ]);
        frame.render_widget(Paragraph::new(line).style(rail), area);
        return;
    }

    if let Some(flash) = &app.status_flash {
        frame.render_widget(
            Paragraph::new(Span::styled(format!(" ✓ {flash}"), p.brand())).style(rail),
            area,
        );
        return;
    }

    let candidates: Vec<(&str, &str)> = if area.width < 96 {
        if app.narrow_inspect {
            vec![
                ("Esc", "Back"),
                ("J/K", "Scroll"),
                ("Tab", "View"),
                ("y", "Copy"),
            ]
        } else {
            let mut list = vec![
                ("↑↓", "Select"),
                ("↵", "Inspect"),
                ("/", "Search"),
                ("f", "Failed"),
                ("s", "Source"),
                ("Space", "Freeze"),
            ];
            if app.has_project_scope {
                list.push(("a", "All"));
            }
            if p.color {
                list.push(("t", "Theme"));
            }
            list
        }
    } else {
        let mut p_list = vec![
            ("↑↓", "Select"),
            ("Space", "Freeze"),
            ("/", "Search"),
            ("f", "Failed"),
            ("s", "Source"),
        ];
        if app.has_project_scope {
            p_list.push(("a", "All"));
        }
        p_list.push(("Tab", "View"));
        if area.width >= 108 && p.color {
            p_list.push(("t", "Theme"));
        }
        p_list.push(("y", "Copy"));
        p_list
    };

    // Always reserve space for `q Quit` so it is never clipped off the right edge.
    let quit_pair = ("q", "Quit");
    let pair_width = |(k, l): (&str, &str)| k.chars().count() + 2 + l.chars().count() + 3;
    let max_w = area.width as usize;
    let quit_w = pair_width(quit_pair);
    let mut used = 1usize; // leading space
    let mut shown: Vec<(&str, &str)> = Vec::new();
    for pair in candidates {
        let w = pair_width(pair);
        if used + w + quit_w <= max_w {
            shown.push(pair);
            used += w;
        }
    }
    if used + quit_w <= max_w || shown.is_empty() {
        shown.push(quit_pair);
    }

    let mut spans = vec![Span::styled(" ", rail)];
    for (key, label) in shown {
        spans.push(Span::styled(format!(" {key} "), p.keycap()));
        spans.push(Span::styled(format!(" {label}  "), p.muted()));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)).style(rail), area);
}

pub fn format_hms(ts_ms: i64) -> String {
    format_hms_with_offset(ts_ms, local_utc_offset_secs())
}

pub fn format_hms_with_offset(ts_ms: i64, offset_secs: i64) -> String {
    let secs = ts_ms.div_euclid(1000).saturating_add(offset_secs);
    let rem = secs.rem_euclid(86_400);
    let h = rem / 3600;
    let m = (rem % 3600) / 60;
    let s = rem % 60;
    format!("{h:02}:{m:02}:{s:02}")
}

fn local_utc_offset_secs() -> i64 {
    static OFFSET: std::sync::OnceLock<i64> = std::sync::OnceLock::new();
    *OFFSET.get_or_init(|| {
        #[cfg(unix)]
        {
            if let Ok(out) = std::process::Command::new("date").arg("+%z").output()
                && let Ok(s) = std::str::from_utf8(&out.stdout)
            {
                let s = s.trim();
                if s.len() == 5 {
                    let sign = match &s[0..1] {
                        "+" => 1i64,
                        "-" => -1i64,
                        _ => return 0,
                    };
                    if let (Ok(hh), Ok(mm)) = (s[1..3].parse::<i64>(), s[3..5].parse::<i64>()) {
                        return sign * (hh * 3600 + mm * 60);
                    }
                }
            }
        }
        0
    })
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars {
        s.to_string()
    } else if max_chars <= 1 {
        "…".into()
    } else {
        let mut out: String = s.chars().take(max_chars - 1).collect();
        out.push('…');
        out
    }
}

fn pad_center(s: &str, width: usize) -> String {
    let len = s.chars().count();
    if len >= width {
        return s.to_string();
    }
    let total = width - len;
    let left = total / 2;
    let right = total - left;
    format!("{}{}{}", " ".repeat(left), s, " ".repeat(right))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::{EventKind, HostStatus, compute_verdict};
    use ratatui::{Terminal, backend::TestBackend};

    fn sample_detail() -> EventDetail {
        let ev = Event {
            seq: 7,
            ts_ms: 1_733_700_000_000,
            received_ms: 1_733_700_000_000,
            project_id: Some("proj_1".into()),
            source_kind: SourceKind::Agent,
            source_name: "codex".into(),
            session_id: Some("sess_1".into()),
            call_id: Some("call_7".into()),
            parent_call_id: None,
            event_kind: EventKind::ToolCall,
            tool_name: Some("exec_command".into()),
            host_status: Some(HostStatus::Completed),
            tool_error: Some(true),
            exit_code: Some(101),
            duration_ms: Some(412),
            severity: None,
            verdict: compute_verdict(Some(HostStatus::Completed), Some(true), Some(101), None),
            summary: "exec_command: cargo test --lib (exit 101)".into(),
            input_blob_id: Some("b1".into()),
            output_blob_id: Some("b2".into()),
            metadata: None,
        };
        EventDetail {
            event: ev,
            input: Some(Blob {
                id: "b1".into(),
                kind: BlobKind::Command,
                content: "set -euo pipefail\ncargo test --lib".into(),
                truncated: false,
                bytes_original: 34,
            }),
            output: Some(Blob {
                id: "b2".into(),
                kind: BlobKind::Diff,
                content: "--- a/src/auth.rs\n+++ b/src/auth.rs\n@@ -1 +1 @@\n-let ok = false;\n+let ok = true;".into(),
                truncated: false,
                bytes_original: 80,
            }),
        }
    }

    fn render_text(width: u16, height: u16, app: &AppState) -> String {
        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|f| draw(f, app)).unwrap();
        let buf = terminal.backend().buffer();
        let mut lines = Vec::new();
        for y in 0..height {
            let mut row = String::new();
            for x in 0..width {
                row.push_str(buf[(x, y)].symbol());
            }
            lines.push(row);
        }
        lines.join("\n")
    }

    #[test]
    fn wide_short_ide_terminal_160x20_renders_split_view_with_compact_1row_activity() {
        let detail = sample_detail();
        let mut app = AppState::new("my-repo".into(), Palette::plain());
        app.events.push(detail.event.clone());
        app.selected_detail = Some(detail);

        let screen = render_text(160, 20, &app);
        // Both Stream and Inspect must be side-by-side in 160x20 (NO 48-col fallback!)
        assert!(screen.contains("Stream"));
        assert!(screen.contains("Inspect [All]"));
        // Compact 1-row ACTIVITY strip on short (<24 row) IDE panes (no −30s axis taking extra rows)
        assert!(screen.contains("ACTIVITY"));
        assert!(!screen.contains("−30s"));
        // Real multiline command — NEVER escape_debug() literal `\n`!
        assert!(screen.contains("set -euo pipefail"));
        assert!(screen.contains("cargo test --lib"));
        assert!(!screen.contains("\\n"));
        // Diff content visible right away (never pushed below fold!)
        assert!(screen.contains("+let ok = true;"));
        assert!(screen.contains("exit 101"));
    }

    #[test]
    fn desktop_124x28_renders_2row_histogram_time_axis_and_grouped_sources() {
        let detail = sample_detail();
        let mut app = AppState::new("acme-api".into(), Palette::plain());
        app.events.push(detail.event.clone());
        app.selected_detail = Some(detail);
        app.sources = vec![
            SourceSummary {
                source_name: "codex".into(),
                source_kind: SourceKind::Agent,
                total_events: 4,
                failed_events: 1,
            },
            SourceSummary {
                source_name: "postgres".into(),
                source_kind: SourceKind::Mcp,
                total_events: 2,
                failed_events: 0,
            },
            SourceSummary {
                source_name: "api.log".into(),
                source_kind: SourceKind::Log,
                total_events: 3,
                failed_events: 0,
            },
        ];

        let screen = render_text(124, 28, &app);
        assert!(screen.contains("ACTIVITY"));
        assert!(screen.contains("−60s"));
        assert!(screen.contains("−30s"));
        assert!(screen.contains("now"));
        assert!(screen.contains("Agents"));
        assert!(screen.contains("MCP"));
        assert!(screen.contains("Logs"));
    }

    #[test]
    fn narrow_48x14_renders_clean_stream_and_full_pane_inspect() {
        let detail = sample_detail();
        let mut app = AppState::new("api".into(), Palette::plain());
        app.events.push(detail.event.clone());
        app.selected_detail = Some(detail);

        let stream_screen = render_text(48, 14, &app);
        assert!(stream_screen.contains("Stream"));
        assert!(stream_screen.contains("ACTIVITY"));
        assert!(stream_screen.contains("codex"));

        app.narrow_inspect = true;
        let inspect_screen = render_text(48, 14, &app);
        assert!(inspect_screen.contains("Inspect [All]"));
        assert!(inspect_screen.contains("exit 101"));
        assert!(inspect_screen.contains("set -euo pipefail"));
    }

    #[test]
    fn empty_state_surfaces_discovery_notes_and_other_project_hint() {
        let mut app = AppState::new("tell-tail-teardown".into(), Palette::plain());
        app.other_project_events = 14;
        app.discovery_notes = vec![
            "Logs: 0 .log files in project".into(),
            "Agents: Codex (~/.codex/sessions) · Claude Code (~/.claude/projects)".into(),
        ];
        let screen = render_text(100, 18, &app);
        assert!(screen.contains("14 recent event(s) in other folders"));
        assert!(screen.contains("Press 'a' to toggle All Projects"));
        assert!(screen.contains("Logs: 0 .log files"));
    }

    #[test]
    fn activity_strip_marks_failures_and_confirmed_recoveries() {
        let base_ts = 1_733_700_060_000i64;
        let mut ev_ok_early = sample_detail().event;
        ev_ok_early.ts_ms = base_ts - 40_000;
        ev_ok_early.verdict = Verdict::Ok;

        let mut ev_fail = sample_detail().event;
        ev_fail.ts_ms = base_ts - 10_000;
        ev_fail.verdict = Verdict::Failed;

        let mut ev_recover = sample_detail().event;
        ev_recover.ts_ms = base_ts - 2_000;
        ev_recover.verdict = Verdict::Ok;

        let summary = build_activity_summary(&[ev_recover, ev_fail, ev_ok_early], base_ts, 30);
        assert_eq!(summary.buckets.len(), 30);
        assert_eq!(summary.window_events, 3);
        assert_eq!(summary.window_errors, 1);
        assert!(summary.has_recovery);
        assert!(
            summary
                .buckets
                .iter()
                .any(|b| b.status == BucketStatus::Error)
        );
        assert!(
            summary
                .buckets
                .iter()
                .any(|b| b.status == BucketStatus::Recovery)
        );
    }

    #[test]
    fn semantic_source_chip_groups_all_agents_mcps_and_logs_consistently() {
        let p = Palette::for_theme(crate::tui::theme::Theme::Dark);
        assert_eq!(
            p.source_chip(SourceKind::Agent, false),
            p.source_chip(SourceKind::Agent, false)
        );
        assert_ne!(
            p.source_chip(SourceKind::Agent, false),
            p.source_chip(SourceKind::Mcp, false)
        );
        assert_ne!(
            p.source_chip(SourceKind::Mcp, false),
            p.source_chip(SourceKind::Log, false)
        );
        assert_ne!(
            p.source_chip(SourceKind::Agent, false),
            p.source_chip(SourceKind::Log, false)
        );
    }

    #[test]
    fn redacted_tokens_highlight_as_distinct_spans() {
        let p = Palette::for_theme(crate::tui::theme::Theme::Dark);
        let spans = highlight_redacted_spans(
            "Authorization: Bearer [REDACTED:openai] and [REDACTED:secret]",
            p.text(),
            p,
        );
        assert_eq!(spans.len(), 4);
        assert_eq!(spans[1].content, "[REDACTED:openai]");
        assert_eq!(spans[1].style, p.redacted_chip());
        assert_eq!(spans[3].content, "[REDACTED:secret]");
        assert_eq!(spans[3].style, p.redacted_chip());
    }

    #[test]
    fn light_theme_fills_alabaster_canvas_while_dark_themes_stay_transparent() {
        use crate::tui::theme::Theme;
        use ratatui::style::Color;

        let detail = sample_detail();
        for theme in Theme::ALL {
            let mut app = AppState::new("acme-api".into(), Palette::for_theme(theme));
            app.events.push(detail.event.clone());
            app.selected_detail = Some(detail.clone());

            let backend = TestBackend::new(124, 28);
            let mut terminal = Terminal::new(backend).unwrap();
            terminal.draw(|f| draw(f, &app)).unwrap();
            let buf = terminal.backend().buffer();

            // Interior empty cell inside the Stream pane (bottom-left empty area)
            let body_cell = &buf[(4, 24)];
            // Header rail cell on row 0
            let rail_cell = &buf[(60, 0)];

            if theme == Theme::Light {
                assert_eq!(
                    body_cell.bg,
                    Color::Rgb(247, 246, 242),
                    "Light theme must paint explicit Alabaster #F7F6F2 canvas"
                );
                assert_eq!(
                    rail_cell.bg,
                    Color::Rgb(236, 238, 232),
                    "Light theme must paint Warm Sage-Stone #ECEEE8 rail"
                );
            } else if theme == Theme::Catppuccin {
                assert_eq!(body_cell.bg, Color::Rgb(30, 30, 46));
                assert_eq!(rail_cell.bg, Color::Rgb(17, 17, 27));
            } else if theme == Theme::Gruvbox {
                assert_eq!(body_cell.bg, Color::Rgb(40, 40, 40));
                assert_eq!(rail_cell.bg, Color::Rgb(29, 32, 33));
            } else if theme == Theme::TokyoNight {
                assert_eq!(body_cell.bg, Color::Rgb(26, 27, 38));
                assert_eq!(rail_cell.bg, Color::Rgb(19, 20, 28));
            } else {
                assert_eq!(
                    body_cell.bg,
                    Color::Reset,
                    "{theme:?} must keep terminal body background transparent"
                );
            }
        }

        // Wide color pane advertises `t Theme`, and broad-dir mode (`has_project_scope = false`) hides `a All`.
        let mut wide = AppState::new("~".into(), Palette::for_theme(Theme::Dark));
        wide.has_project_scope = false;
        let screen = render_text(124, 28, &wide);
        assert!(screen.contains("Theme"));
        assert!(!screen.contains(" All  "));
    }

    #[test]
    fn eighty_col_pane_keeps_readable_stream_shows_quit_and_omits_duplicate_tool_name() {
        let mut detail = sample_detail();
        detail.event.source_kind = SourceKind::Process;
        detail.event.source_name = "sh".into();
        detail.event.tool_name = Some("sh".into());
        detail.event.summary = "$ sh -c cargo test --locked cli::tests (exit 0, 120ms)".into();
        detail.event.exit_code = Some(0);
        detail.event.verdict = Verdict::Ok;

        let mut app = AppState::new("tell-tail".into(), Palette::plain());
        app.events.push(detail.event.clone());
        app.selected_detail = Some(detail);

        // At 80x24, Stream takes full width so summaries stay readable and `q Quit` is never clipped.
        let stream_screen = render_text(80, 24, &app);
        assert!(stream_screen.contains("Stream"));
        assert!(!stream_screen.contains("Inspect [All]"));
        assert!(
            stream_screen.contains("cargo test --locked"),
            "80-col stream summary should stay readable, got:\n{stream_screen}"
        );
        assert!(
            stream_screen.contains("Quit"),
            "footer must never clip `q Quit` at 80 cols, got:\n{stream_screen}"
        );

        // Switching to Inspect omits redundant `sh · sh` in header and `sh — sh` in copy report.
        app.narrow_inspect = true;
        let inspect_screen = render_text(80, 24, &app);
        assert!(inspect_screen.contains("Inspect [All]"));
        assert!(!inspect_screen.contains("sh  · sh") && !inspect_screen.contains("sh · sh"));
        assert!(inspect_screen.contains("Quit"));

        let report = app.format_copy_report().unwrap();
        assert!(report.starts_with("### [OK] sh\n"));
        assert!(!report.contains("sh — sh"));
    }
}
