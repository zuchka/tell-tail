//! Responsive TUI state and layout renderer.
//!
//! Solves every TUI regression from Tell-Tail v0.7:
//! - Wide-but-short IDE terminals (e.g. `160x20`) get a full-width 45%/55% split —
//!   NEVER hardcoded 48-column clipping!
//! - Multiline commands preserve real newlines (NEVER `escape_debug()`!).
//! - Unified diffs get green/coral syntax highlighting.
//! - Freeze (`Space`) holds the list stably while ingestion continues (zero 410s).

use crate::{
    event::{Blob, BlobKind, Event, EventDetail, SourceKind, Verdict},
    store::SourceSummary,
    tui::theme::Palette,
};
use ratatui::{
    Frame,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, List, ListItem, ListState, Paragraph, Wrap},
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
        if let Some(seq) = prev_seq {
            if let Some(pos) = self.events.iter().position(|e| e.seq == seq) {
                self.selected_idx = pos;
                return;
            }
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
        let mut out = format!(
            "### [{}] {} — {}\n\n",
            ev.verdict.as_str().to_uppercase(),
            ev.source_name,
            ev.tool_name.as_deref().unwrap_or(ev.event_kind.as_str())
        );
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
    if area.width < 32 || area.height < 8 {
        let msg = Paragraph::new("Resize terminal (>= 32x8) · q to quit");
        frame.render_widget(msg, area);
        return;
    }

    // Header (1) + optional source bar (1 if height >= 16) + Body + Footer (1)
    let show_sources_bar = area.height >= 16 && !app.sources.is_empty();
    let constraints = if show_sources_bar {
        vec![
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(4),
            Constraint::Length(1),
        ]
    } else {
        vec![
            Constraint::Length(1),
            Constraint::Min(4),
            Constraint::Length(1),
        ]
    };

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints(constraints)
        .split(area);

    draw_header(frame, chunks[0], app);

    let (body_area, footer_area) = if show_sources_bar {
        draw_sources_bar(frame, chunks[1], app);
        (chunks[2], chunks[3])
    } else {
        (chunks[1], chunks[2])
    };

    // Responsive split: ANY terminal >= 80 columns wide gets side-by-side split,
    // including wide-but-short IDE bottom panes like 160x20!
    if body_area.width >= 80 {
        let panes = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Percentage(45), Constraint::Percentage(55)])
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
    let mode_badge = if app.frozen {
        Span::styled(" ⏸ FROZEN ", p.verdict(Verdict::Warn))
    } else {
        Span::styled(" ● LIVE ", p.verdict(Verdict::Ok))
    };

    let mut spans = vec![
        Span::styled(" tt ", p.brand()),
        Span::styled(&app.title, p.text()),
        Span::raw("  "),
        mode_badge,
    ];

    if app.all_projects {
        spans.push(Span::styled(" [ALL PROJECTS]", p.accent()));
    }
    if app.failed_only {
        spans.push(Span::styled(" [FAILED ONLY]", p.verdict(Verdict::Failed)));
    }
    if let Some(src) = &app.source_filter {
        spans.push(Span::styled(format!(" [src:{src}]"), p.accent()));
    }
    if !app.search_query.is_empty() {
        spans.push(Span::styled(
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
        spans.push(Span::styled(format!("  web:{safe}"), p.muted()));
    }
    spans.push(Span::styled(
        format!("  ({} events)", app.events.len()),
        p.muted(),
    ));

    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn draw_sources_bar(frame: &mut Frame<'_>, area: Rect, app: &AppState) {
    let p = app.palette;
    let mut spans = vec![Span::styled(" Sources: ", p.muted())];
    for (idx, s) in app.sources.iter().take(6).enumerate() {
        if idx > 0 {
            spans.push(Span::styled(" · ", p.muted()));
        }
        let active = app.source_filter.as_deref() == Some(s.source_name.as_str());
        let name_style = if active { p.brand() } else { p.text() };
        let icon = match s.source_kind {
            SourceKind::Agent => "⚡",
            SourceKind::Mcp => "🔌",
            SourceKind::Log => "📄",
            SourceKind::Process => "⚙",
        };
        spans.push(Span::styled(format!("{icon}{}", s.source_name), name_style));
        if s.failed_events > 0 {
            spans.push(Span::styled(
                format!("({}!)", s.failed_events),
                p.verdict(Verdict::Failed),
            ));
        } else {
            spans.push(Span::styled(format!("({})", s.total_events), p.muted()));
        }
    }
    if app.sources.len() > 6 {
        spans.push(Span::styled(
            format!(" · +{} more", app.sources.len() - 6),
            p.muted(),
        ));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn draw_stream(frame: &mut Frame<'_>, area: Rect, app: &AppState) {
    let p = app.palette;
    let block = Block::default()
        .title(Span::styled(" Stream ", p.brand()))
        .borders(Borders::ALL)
        .border_style(p.border());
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
            "Tip: run Codex, Claude Code/Desktop, Antigravity, or Cursor here, `tt wrap -- <cmd>`, or press 'a' for all projects.",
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

    let list = List::new(items)
        .block(block)
        .highlight_style(p.selected())
        .highlight_symbol("› ");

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

    let src_tag = truncate_chars(&ev.source_name, 14);
    let prefix_len = 2 + time_s.len() + 1 + 2 + src_tag.len() + 1 + dur_s.len() + exit_s.len();
    let summary_budget = max_width.saturating_sub(prefix_len + 2).max(12);
    let summary = truncate_chars(&ev.summary, summary_budget);

    let line = Line::from(vec![
        Span::styled(format!("{badge} "), p.verdict(ev.verdict)),
        Span::styled(format!("{time_s} "), p.muted()),
        Span::styled(format!("{src_tag} "), p.accent()),
        Span::styled(summary, p.text()),
        Span::styled(exit_s, p.verdict(Verdict::Failed)),
        Span::styled(dur_s, p.muted()),
    ]);
    ListItem::new(line)
}

fn draw_inspector(frame: &mut Frame<'_>, area: Rect, app: &AppState) {
    let p = app.palette;
    let title = format!(" Inspect [{}] ", app.inspector_tab.label());
    let block = Block::default()
        .title(Span::styled(title, p.brand()))
        .borders(Borders::ALL)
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

    // Header verdict + source + tool + timing — ALWAYS visible on line 1 (never pushed below fold!)
    let mut header = vec![
        Span::styled(
            format!("[{}] ", ev.verdict.as_str().to_uppercase()),
            p.verdict(ev.verdict),
        ),
        Span::styled(ev.source_name.clone(), p.brand()),
    ];
    if let Some(tool) = &ev.tool_name {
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
    let mut meta = format!("seq #{} · {}", ev.seq, format_hms(ev.ts_ms));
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
    lines.push(Line::from(Span::styled(ev.summary.clone(), p.text())));

    if matches!(tab, InspectorTab::All | InspectorTab::Input) {
        if let Some(inp) = &detail.input {
            lines.push(Line::from(""));
            lines.push(section_header(
                &format!("INPUT ({})", inp.kind.as_str()),
                inp.truncated,
                p,
            ));
            render_blob_lines(inp, p, &mut lines);
        }
    }

    if matches!(tab, InspectorTab::All | InspectorTab::Output) {
        if let Some(out) = &detail.output {
            lines.push(Line::from(""));
            lines.push(section_header(
                &format!("OUTPUT ({})", out.kind.as_str()),
                out.truncated,
                p,
            ));
            render_blob_lines(out, p, &mut lines);
        }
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

/// Renders multiline blobs preserving REAL newlines, colored unified diffs,
/// formatted commands, and highlighted stack-trace error frames.
fn render_blob_lines(blob: &Blob, p: Palette, out: &mut Vec<Line<'static>>) {
    for raw_line in blob.content.lines() {
        let line_str = raw_line.to_string();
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
        out.push(Line::from(Span::styled(line_str, style)));
    }
}

fn draw_footer(frame: &mut Frame<'_>, area: Rect, app: &AppState) {
    let p = app.palette;
    if app.search_editing {
        let line = Line::from(vec![
            Span::styled(" /", p.brand()),
            Span::styled(app.search_query.clone(), p.text()),
            Span::styled("█  ", p.brand()),
            Span::styled("Enter apply · Esc cancel", p.muted()),
        ]);
        frame.render_widget(Paragraph::new(line), area);
        return;
    }

    if let Some(flash) = &app.status_flash {
        frame.render_widget(
            Paragraph::new(Span::styled(format!(" {flash}"), p.brand())),
            area,
        );
        return;
    }

    let help = if area.width < 80 {
        if app.narrow_inspect {
            " Esc Back · J/K Scroll · Tab View · y Copy · q Quit"
        } else {
            " ↑↓ Move · Enter Inspect · / Search · f Fail · a All · Space Freeze · q Quit"
        }
    } else {
        " ↑↓/jk Select · J/K Scroll · Tab View · / Search · f Failed · s Source · a All · Space Freeze · y Copy · q Quit"
    };
    frame.render_widget(Paragraph::new(Span::styled(help, p.muted())), area);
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
            if let Ok(out) = std::process::Command::new("date").arg("+%z").output() {
                if let Ok(s) = std::str::from_utf8(&out.stdout) {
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
    fn wide_short_ide_terminal_160x20_renders_split_view_with_multiline_command_and_diff() {
        let detail = sample_detail();
        let mut app = AppState::new("my-repo".into(), Palette::plain());
        app.events.push(detail.event.clone());
        app.selected_detail = Some(detail);

        let screen = render_text(160, 20, &app);
        // Both Stream and Inspect must be side-by-side in 160x20 (NO 48-col fallback!)
        assert!(screen.contains("Stream"));
        assert!(screen.contains("Inspect [All]"));
        // Real multiline command — NEVER escape_debug() literal `\n`!
        assert!(screen.contains("set -euo pipefail"));
        assert!(screen.contains("cargo test --lib"));
        assert!(!screen.contains("\\n"));
        // Diff content visible right away (never pushed below fold!)
        assert!(screen.contains("+let ok = true;"));
        assert!(screen.contains("exit 101"));
    }

    #[test]
    fn narrow_48x14_renders_clean_stream_and_full_pane_inspect() {
        let detail = sample_detail();
        let mut app = AppState::new("api".into(), Palette::plain());
        app.events.push(detail.event.clone());
        app.selected_detail = Some(detail);

        let stream_screen = render_text(48, 14, &app);
        assert!(stream_screen.contains("Stream"));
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
}
