//! The single-input pane. Keep the clock and dock in fixed rows while the
//! sample changes, with one display cell per two-second interval.
use super::{Review, theme};
use crate::{
    monitor::log::{LogView, Mark, Period},
    output::percent,
    recent::RecentError,
    stats::{Snapshot, State},
};
use ratatui::{
    Frame,
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::Paragraph,
};

mod chart;
mod evidence;
mod inspect;
pub(in crate::tui) mod multi;
mod overview;
mod standard;
#[cfg(test)]
mod tests;
pub(super) use inspect::detail_lines;

pub(super) fn standard_size(area: Rect) -> bool {
    area.width >= 80 && area.height >= 24
}

pub(super) fn fits(area: Rect) -> bool {
    area.width >= 48 && area.height >= 14
}

fn dim(text: impl Into<String>) -> Span<'static> {
    Span::styled(text.into(), theme::MUTED)
}

fn bold(text: impl Into<String>) -> Span<'static> {
    Span::styled(text.into(), Modifier::BOLD)
}

fn pair(width: usize, mut left: Line<'static>, right: Line<'static>) -> Line<'static> {
    left.push_span(" ".repeat(width.saturating_sub(left.width() + right.width())));
    left.spans.extend(right.spans);
    left
}

fn rule(width: usize) -> Line<'static> {
    Line::styled("─".repeat(width), theme::BORDER)
}

// Cut only at grapheme boundaries. A retained prefix may already have lost
// bytes even when it fits in the terminal.
pub(super) fn clip(text: &str, width: usize, truncated: bool) -> String {
    let span = Span::raw(text);
    if !truncated && span.width() <= width {
        return text.into();
    }
    let mut out = String::new();
    let mut cells = 0;
    for g in span.styled_graphemes(Style::default()) {
        cells += Span::raw(g.symbol).width();
        if cells >= width {
            break;
        }
        out.push_str(g.symbol);
    }
    out.push('…');
    out
}

fn clock(seconds: f64) -> String {
    if !seconds.is_finite() || seconds < 0.0 {
        return "--:--:--".into();
    }
    let t = seconds as u64 % 86400;
    format!("{:02}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60)
}

fn receipt(s: &Snapshot, entry: &RecentError, review: &Review) -> String {
    let age = s.elapsed_seconds - entry.elapsed_seconds;
    if review.relative_time {
        format!("{:>7}s", age as u64)
    } else {
        clock(s.observed_at_unix_seconds - age)
    }
}

fn header(area: Rect, s: &Snapshot, frozen: bool, review: &Review) -> Line<'static> {
    let width = usize::from(area.width);
    let state = if frozen {
        dim("Ⅱ FROZEN")
    } else if s.state.is_final() {
        dim("ENDED")
    } else {
        Span::styled("● LIVE", theme::INFO)
    };
    pair(
        width,
        Line::from(vec![
            bold("tell-tail").style(
                Style::default()
                    .fg(theme::BRAND)
                    .add_modifier(Modifier::BOLD),
            ),
            dim(if standard_size(area) {
                standard::title(s, width)
            } else {
                "   60s".into()
            }),
        ]),
        Line::from(vec![
            match review.live_state {
                Some(state) => Span::styled(format!("Now {state:?}  "), theme::state(state)),
                None => dim(format!("{}  ", clock(s.observed_at_unix_seconds))),
            },
            state,
        ]),
    )
}

fn label(v: &LogView<'_>) -> &'static str {
    match v.snapshot.state {
        State::Waiting => "Waiting for file",
        State::Stopped => "Stopped",
        State::Complete => "Complete",
        State::Failed => "Input failed",
        _ if v.snapshot.pending_bytes != 0 => "Partial line",
        _ if v.quiet() => "Quiet",
        State::Following => "Following file",
        State::Reading => "Reading",
    }
}

fn exact_count(value: u64) -> String {
    let digits = value.to_string();
    let mut out = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

fn count(value: u64) -> String {
    if value >= 10_000_000 {
        format!("{value:.2e}")
    } else {
        exact_count(value)
    }
}

fn error_count(n: u64) -> String {
    format!("{} error{}", count(n), if n == 1 { "" } else { "s" })
}

fn records(n: u64) -> String {
    format!("{} record{}", count(n), if n == 1 { "" } else { "s" })
}

fn age(seconds: Option<f64>) -> String {
    match seconds {
        None => "Last —".into(),
        Some(t) if t < 1.0 => "Last <1s ago".into(),
        Some(t) if t >= 86400.0 => format!("Last {}d ago", (t / 86400.0) as u64),
        Some(t) => format!("Last {}s ago", t as u64),
    }
}

fn name(source: &str, width: usize) -> String {
    let source = source.escape_debug().to_string();
    if Span::raw(&source).width() > width
        && let Some((path, file)) = source.rsplit_once('/')
        && let Some(room) = width.checked_sub(Span::raw(file).width() + 1)
        && room > 1
    {
        return format!("{}/{file}", clip(path, room, true));
    }
    clip(&source, width, false)
}

fn readings(v: &LogView<'_>, width: usize) -> [Line<'static>; 3] {
    let state = label(v);
    let name = name(&v.snapshot.source, width - state.len() - 6);
    let state_color = match v.snapshot.state {
        State::Reading | State::Following => theme::MUTED,
        other => theme::state(other),
    };
    reading_lines(
        width,
        name,
        state,
        state_color,
        v.total,
        v.last_rate,
        v.snapshot.activity.last_record_age_seconds,
    )
}

fn reading_lines(
    width: usize,
    name: String,
    state: &str,
    state_color: Color,
    total: Mark,
    rate: Option<u64>,
    last: Option<f64>,
) -> [Line<'static>; 3] {
    let last = age(last);
    let input = pair(
        width,
        Line::from(vec!["  ".into(), bold(name)]),
        Line::from(vec![
            Span::styled(state.to_owned(), state_color),
            "  ".into(),
        ]),
    );
    let errors = error_count(total.errors);
    let room = width.saturating_sub(errors.len() + last.chars().count() + 5);
    let reading = rate.map_or_else(
        || "Warming up".into(),
        |r| {
            let full = format!("{}/s", records(r));
            if full.len() + 4 <= room {
                full
            } else {
                format!("{}/s", count(r))
            }
        },
    );
    let gap = room.saturating_sub(reading.len()).clamp(1, 4);
    let color = if total.errors == 0 {
        theme::MUTED
    } else {
        theme::INCIDENT
    };
    let stats = pair(
        width,
        Line::from(vec![
            "  ".into(),
            bold(reading),
            " ".repeat(gap).into(),
            Span::styled(errors, color),
        ]),
        Line::from(dim(format!("{last}  "))),
    );
    let summary = match total.rate() {
        None => "  Waiting for first complete second".into(),
        Some(avg) => {
            let avg = if avg >= 1e7 {
                format!("{avg:.2e}")
            } else {
                format!("{avg:.1}")
            };
            format!(
                "  {} in {}s   ·   Avg {avg}/s",
                records(total.records),
                total.seconds
            )
        }
    };
    [input, stats, Line::from(dim(summary))]
}

fn glyph(mark: Mark, scale: f64) -> Span<'static> {
    if mark.errors > 0 {
        return Span::styled("!", theme::INCIDENT);
    }
    match mark.rate() {
        None => " ".into(),
        Some(0.0) => dim("·"),
        Some(rate) => {
            let height = (rate / scale * 8.0).round().clamp(1.0, 8.0) as usize;
            Span::styled(
                ["▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"][height - 1],
                theme::INFO,
            )
        }
    }
}

fn strip(v: &LogView<'_>) -> Line<'static> {
    let scale = chart::scale(&v.strip);
    let mut line = Line::from("  ");
    line.spans.extend(v.strip.iter().map(|&m| glyph(m, scale)));
    line.push_span(dim("    2s / mark"));
    line
}

fn preview(
    v: &LogView<'_>,
    entry: &RecentError,
    width: usize,
    selected: bool,
    review: &Review,
) -> Line<'static> {
    let tag = match v.period(entry.elapsed_seconds) {
        Period::Open => "new",
        Period::Older => "old",
        Period::Covered => "   ",
    };
    let level = entry.level.name().to_ascii_uppercase();
    let body = entry
        .preview
        .strip_prefix(&level)
        .and_then(|tail| tail.strip_prefix(' '))
        .unwrap_or(&entry.preview);
    let mut line = Line::from(vec![
        Span::styled(if selected { "› " } else { "  " }, theme::BRAND),
        dim(receipt(v.snapshot, entry, review)),
        dim(format!(" {tag} ")),
        Span::styled(format!("{level} "), theme::INCIDENT),
    ]);
    line.push_span(clip(
        body,
        width.saturating_sub(line.width()),
        entry.truncated,
    ));
    highlight(line, width, selected)
}

fn highlight(mut line: Line<'static>, width: usize, selected: bool) -> Line<'static> {
    if selected {
        line.push_span(" ".repeat(width.saturating_sub(line.width())));
        line = line.style(Style::default().bg(theme::SUBTLE));
    }
    line
}

fn finding(
    v: &LogView<'_>,
    review: &Review,
    entries: &[&RecentError],
    width: usize,
    capacity: usize,
) -> Line<'static> {
    let retained = v
        .snapshot
        .recent_errors
        .iter()
        .filter(|e| v.period(e.elapsed_seconds) == Period::Covered)
        .count();
    let title = if review.fatal_only {
        format!("Fatal only · {} retained", entries.len())
    } else if v.total.errors > retained as u64 {
        format!(
            "{} in {}s · {retained} retained",
            error_count(v.total.errors),
            v.total.seconds
        )
    } else if v.period(entries[0].elapsed_seconds) == Period::Open {
        "New error · current second".into()
    } else if v.total.errors == 0 {
        "Earlier errors · outside strip".into()
    } else {
        format!("{} in {}s", error_count(v.total.errors), v.total.seconds)
    };
    let pos = if entries.len() > capacity {
        format!("{}/{}  ", review.offset + 1, entries.len())
    } else {
        String::new()
    };
    pair(
        width,
        Line::from(vec!["  ".into(), bold(title)]),
        Line::from(dim(pos)),
    )
}

fn dock(v: &LogView<'_>, review: &Review, width: usize) -> Vec<Line<'static>> {
    let s = v.snapshot;
    let entries = review.entries(s);
    let mut lines = Vec::with_capacity(4);
    if review.expired {
        lines.push(Line::from(bold("  Selection expired · Home for latest")));
        lines.push(Line::from(dim(format!(
            "  {} previews retained",
            entries.len()
        ))));
    } else if entries.is_empty() {
        let message = if s.totals.records == 0 {
            match s.state {
                State::Following if s.pending_bytes == 0 => {
                    "Waiting for lines · --from start for history"
                }
                _ => super::waiting_hint(s),
            }
        } else if review.fatal_only {
            "No retained fatals · f shows all errors"
        } else if v.total.errors > 0 {
            "Error previews unavailable"
        } else {
            "No classified errors"
        };
        lines.push(Line::from(vec!["  ".into(), bold(message)]));
        lines.push(Line::from(dim(format!(
            "  {} this session",
            records(s.totals.records)
        ))));
        lines.push(Line::from(dim(format!(
            "  Severity recognized {} · session",
            percent(s.totals.recognized_ratio())
        ))));
        lines.push(Line::from(dim(format!(
            "  Unknown {}   Parse failures {}",
            count(s.totals.levels.get(crate::parse::Level::Unknown)),
            count(s.totals.parse_failures)
        ))));
    } else {
        let selected = review.offset.min(entries.len() - 1);
        let start = selected.saturating_sub(2);
        if !review.fatal_only
            && entries.len() <= 3
            && let Some((title, _)) = evidence::timeouts(v, &entries)
        {
            lines.push(Line::from(bold(format!("  {title}"))));
        } else {
            lines.push(finding(v, review, &entries, width, 3));
        }
        for (index, entry) in entries.iter().enumerate().skip(start).take(3) {
            lines.push(evidence::compact_preview(
                v,
                entry,
                width,
                index == selected,
                review,
            ));
        }
    }
    lines.resize(4, Line::default());
    lines
}

fn footer(width: usize, frozen: bool) -> Line<'static> {
    pair(
        width,
        Line::from(vec![
            Span::styled("↑↓", theme::BRAND),
            dim(" Error   "),
            Span::styled("Enter", theme::BRAND),
            dim(" Inspect"),
        ]),
        Line::from(vec![
            Span::styled("Space", theme::BRAND),
            dim(if frozen { " Live" } else { " Freeze" }),
        ]),
    )
}

fn watch(frame: &mut Frame, s: &Snapshot, frozen: bool, review: &Review) {
    let area = frame.area();
    let width = usize::from(area.width);
    let v = LogView::new(s);
    let mut lines = vec![header(area, s, frozen, review)];
    lines.extend(readings(&v, width));
    lines.push(rule(width));
    lines.push(strip(&v));
    lines.push(Line::from(vec![
        dim("  −60s         −30s          now    "),
        Span::styled("!", theme::INCIDENT),
        dim(" error"),
    ]));
    lines.resize(usize::from(area.height) - 7, Line::default());
    lines.push(rule(width));
    lines.extend(dock(&v, review, width));
    lines.push(rule(width));
    lines.push(footer(width, frozen));
    let dock_area = Rect::new(area.x, area.bottom() - 6, area.width, 4);
    frame
        .buffer_mut()
        .set_style(dock_area, Style::default().bg(theme::SURFACE));
    frame.render_widget(Paragraph::new(lines), area);
}

pub(super) fn draw(frame: &mut Frame, s: &Snapshot, frozen: bool, help: bool, review: &Review) {
    if help {
        inspect::help(frame, s, frozen, review);
    } else if let Some(detail) = review.controls.inspect {
        inspect::draw(frame, s, review, detail);
    } else if standard_size(frame.area()) {
        standard::watch(frame, s, frozen, review);
    } else {
        watch(frame, s, frozen, review);
    }
    no_color(frame);
}

fn colors_disabled() -> bool {
    std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty())
}

pub(super) fn no_color(frame: &mut Frame) {
    if colors_disabled() {
        for cell in &mut frame.buffer_mut().content {
            cell.fg = Color::Reset;
            cell.bg = Color::Reset;
        }
    }
}
