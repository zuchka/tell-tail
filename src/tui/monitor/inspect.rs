use super::{LogView, Review, bold, dim, header, label, name, pair, receipt, rule, theme};
use crate::{output::percent, parse::Level, stats::Snapshot, tui::navigation::Inspect};
use ratatui::{
    Frame,
    layout::Rect,
    style::{Color, Style},
    text::{Line, Span},
    widgets::Paragraph,
};

// Lay out retained text by display cells so the last scroll position is
// exact even for long unbroken JSON, non-ASCII paths and narrow panes.
pub(super) fn wrap(lines: &mut Vec<Line<'static>>, text: &str, width: u16, color: Color) {
    let mut row = String::from("  ");
    let mut cells = 2;
    for g in Span::raw(text).styled_graphemes(Style::default()) {
        let size = Span::raw(g.symbol).width();
        if cells + size > usize::from(width) - 2 {
            lines.push(Line::styled(row, color));
            row = String::from("  ");
            cells = 2;
        }
        row.push_str(g.symbol);
        cells += size;
    }
    lines.push(Line::styled(row, color));
}

pub(in crate::tui) fn detail_lines(
    s: &Snapshot,
    review: &Review,
    index: usize,
    area: Rect,
) -> Vec<Line<'static>> {
    let v = LogView::new(s);
    let mut lines = if super::standard_size(area) {
        super::overview::lines(&v, review, index, usize::from(area.width))
    } else {
        vec![]
    };
    let mut add = |text: &str, color| wrap(&mut lines, text, area.width, color);
    if review.expired {
        add("Selection expired · Back then Home", theme::WARNING);
    } else if let Some(e) = review.entries(s).get(index) {
        let time = if review.relative_time {
            format!("Received {:.1}s ago", s.elapsed_seconds - e.elapsed_seconds)
        } else {
            format!("Received {} UTC", receipt(s, e, review))
        };
        add(
            &format!("{time} · {} #{}", e.level.name().to_uppercase(), e.record),
            theme::INCIDENT,
        );
        if e.truncated {
            add("Preview truncated at capture", theme::WARNING);
        }
        add(&e.preview, theme::TEXT);
        add(
            &format!(
                "Age {:.1}s · session +{:.1}s",
                s.elapsed_seconds - e.elapsed_seconds,
                e.elapsed_seconds
            ),
            theme::MUTED,
        );
    } else if review.fatal_only {
        add("No retained fatals", theme::MUTED);
    } else if v.total.errors > 0 {
        add("Error previews unavailable", theme::WARNING);
    }
    add(
        &format!("{} · {}", label(&v), s.source.escape_debug()),
        theme::TEXT,
    );
    let w = &s.window;
    add(
        &format!(
            "Window {}s · {:.1}s observed · {:.1}/s",
            w.configured_seconds, w.observed_seconds, w.records_per_second
        ),
        theme::INFO,
    );
    add(
        &format!(
            "{} · warn {} · error {}",
            super::records(w.counts.records),
            percent(w.warning_ratio),
            percent(w.error_ratio)
        ),
        theme::TEXT,
    );
    add(
        &format!(
            "Session · {} · {} recognized",
            super::records(s.totals.records),
            percent(s.totals.recognized_ratio())
        ),
        theme::INFO,
    );
    add(
        &format!(
            "Unknown {} · parse failures {}",
            s.totals.levels.get(Level::Unknown),
            s.totals.parse_failures
        ),
        theme::TEXT,
    );
    add(
        &format!(
            "Pending {} B · skipped {} B",
            s.pending_bytes, s.skipped_bytes
        ),
        theme::TEXT,
    );
    let backlog = s
        .backlog_bytes
        .map_or_else(|| "unknown".into(), |b| format!("{b} B"));
    add(
        &format!(
            "Backlog {backlog} · discarded partials {}",
            s.discarded_partial_records
        ),
        theme::TEXT,
    );
    add(
        &format!(
            "Read {} B · oversized {}",
            s.bytes_read, s.totals.oversized_records
        ),
        theme::TEXT,
    );
    add(
        &format!(
            "Window {} B · {:.2} MiB/s · session {:.1}s",
            w.bytes_read,
            w.bytes_per_second / 1_048_576.,
            s.elapsed_seconds
        ),
        theme::TEXT,
    );
    if let Some(age) = s.activity.last_error_age_seconds {
        add(&format!("Last error {age:.1}s ago"), theme::MUTED);
    }
    if let Some(age) = s.activity.last_record_age_seconds {
        add(&format!("Last record {age:.1}s ago"), theme::MUTED);
    }
    add(
        &format!(
            "{} retained · {} errors incl. fatal",
            s.recent_errors.len(),
            s.totals.levels.get(Level::Error) + s.totals.levels.get(Level::Fatal)
        ),
        theme::MUTED,
    );
    add(
        &format!(
            "Window · {} recognized",
            percent(w.counts.recognized_ratio())
        ),
        theme::INFO,
    );
    for (scope, n) in [
        ("Session", s.totals.records),
        ("Window", w.counts.records),
        ("Strip", v.total.records),
        ("Last second", v.last_rate.unwrap_or_default()),
    ] {
        if n >= 10_000_000 {
            add(
                &format!("{scope} · {} records", super::exact_count(n)),
                theme::TEXT,
            );
        }
    }
    for level in Level::ALL {
        let in_window = w.counts.levels.get(level);
        let share = (w.counts.records > 0).then(|| in_window as f64 / w.counts.records as f64);
        add(
            &format!(
                "{:<9} {} session · {in_window} window · {}",
                level.name(),
                s.totals.levels.get(level),
                percent(share)
            ),
            theme::severity(level),
        );
    }
    if let Some(parsing) = s.parsing {
        let [text, json, logfmt, profile, apple, syslog] = parsing.recognized;
        add(
            &format!("Recognized this session · text {text} · JSON {json} · logfmt {logfmt}"),
            theme::INFO,
        );
        add(
            &format!("Profile {profile} · Apple {apple} · syslog {syslog}"),
            theme::TEXT,
        );
        if s.totals.levels.get(Level::Unknown) > 0 {
            add(parsing.hint(), theme::WARNING);
        }
    }
    lines
}

pub(super) fn draw(frame: &mut Frame, s: &Snapshot, review: &Review, detail: Inspect) {
    let area = frame.area();
    let width = usize::from(area.width);
    let page = usize::from(area.height) - 5;
    let body = detail_lines(s, review, detail.index, area);
    let offset = detail.scroll.min(body.len().saturating_sub(page));
    let count = review.entries(s).len();
    let pos = if count == 0 || review.expired {
        String::new()
    } else {
        format!("{}/{}  ", detail.index + 1, count)
    };
    let title = pair(
        width,
        Line::from(vec![bold("  Inspect  "), dim(name(&s.source, width - 20))]),
        Line::from(dim(pos)),
    );
    let mut lines = vec![header(area, s, true, review)];
    if super::standard_size(area) {
        lines.extend([rule(width), title]);
    } else {
        lines.extend([title, rule(width)]);
    }
    let range = format!(
        "↑↓ {}–{}/{}",
        offset + 1,
        (offset + page).min(body.len()),
        body.len()
    );
    lines.extend(body.into_iter().skip(offset).take(page));
    lines.resize(page + 3, Line::default());
    lines.push(rule(width));
    let steps = if count > 1 && !review.expired {
        "  ← Prev → Next"
    } else {
        ""
    };
    lines.push(pair(
        width,
        Line::styled(format!("Esc Back{steps}  {range}"), theme::BRAND),
        Line::styled("Space Live", theme::BRAND),
    ));
    frame.render_widget(Paragraph::new(lines), area);
}

pub(super) fn help(frame: &mut Frame, s: &Snapshot, frozen: bool, review: &Review) {
    let area = frame.area();
    let width = usize::from(area.width);
    let mut lines = vec![
        header(area, s, frozen, review),
        Line::from(bold("  Keys · ingestion continues while frozen")),
        rule(width),
        "  ↑↓  PgUp/PgDn  Home/End   Move or scroll".into(),
        "  Enter   Inspect selected error or input".into(),
        "  ← / →   Older / newer in Inspect".into(),
        "  Esc     Close help or return frozen".into(),
        "  Space   Freeze or return live".into(),
        "  f Fatal only    a Add session file".into(),
        "  q       Quit     Ctrl-C   Interrupt".into(),
        Line::from(dim("  UTC receipt · new / old outside strip")),
        Line::from(dim("  Blank unseen · dot idle · ! error or fatal")),
    ];
    lines.resize(usize::from(area.height) - 2, Line::default());
    lines.push(rule(width));
    lines.push(Line::styled("Esc Close help", theme::BRAND));
    frame.render_widget(Paragraph::new(lines), area);
}
