//! Context above the scrollable diagnostics in standard-size Inspect.
use super::*;

pub(super) fn lines(
    v: &LogView<'_>,
    review: &Review,
    index: usize,
    width: usize,
) -> Vec<Line<'static>> {
    let entries = review.entries(v.snapshot);
    let Some(entry) = entries.get(index).filter(|_| !review.expired) else {
        return vec![];
    };
    let s = v.snapshot;
    let mut strip = Line::from("    ");
    let scale = chart::scale(&v.strip);
    strip.spans.extend(v.strip.iter().map(|&m| glyph(m, scale)));
    let rate = v
        .last_rate
        .map_or_else(|| "—".into(), |n| format!("{}/s", count(n)));
    strip.push_span(format!("    {rate}    "));
    strip.push_span(Span::styled(error_count(v.total.errors), theme::INCIDENT));
    let last = format!("    {}", age(s.activity.last_record_age_seconds));
    if strip.width() + last.len() <= width {
        strip.push_span(dim(last));
    }
    let marker = match v.period(entry.elapsed_seconds) {
        Period::Open => "    New · current second".into(),
        Period::Older => "    Earlier · outside strip".into(),
        Period::Covered => {
            let seconds = s.elapsed_seconds.floor() - entry.elapsed_seconds.floor();
            let i = v.strip.len() - (seconds as usize).div_ceil(2);
            format!("{}^", " ".repeat(4 + i))
        }
    };
    let end = s.observed_at_unix_seconds - s.elapsed_seconds.fract();
    let range = if review.relative_time {
        format!("{}s covered   ·   Relative ages", v.total.seconds)
    } else {
        format!(
            "{} – {}   ·   Receipt time (UTC)",
            clock(end - f64::from(v.total.seconds)),
            clock(end)
        )
    };
    let (what, result, context) = evidence::describe(entry);
    let surface = Style::default().bg(theme::SURFACE);
    let mut lines = vec![
        Line::default(),
        strip,
        Line::styled(marker, theme::BRAND),
        Line::from(dim(format!("    2s per mark   ·   {range}"))),
        rule(width),
        Line::from(vec![
            bold(format!("    {}    ", receipt(s, entry, review))),
            Span::styled(result, theme::INCIDENT),
        ]),
        Line::from(format!("    {}", clip(&what, width - 6, entry.truncated))),
        Line::from(format!("    {}", clip(&context, width - 6, false))),
        Line::default(),
        Line::from(dim("    Rate uses the last completed second.")),
    ];
    for line in &mut lines[5..] {
        line.style = surface;
        line.push_span(" ".repeat(width.saturating_sub(line.width())));
    }
    lines.extend([rule(width), Line::from(bold("  Recent evidence"))]);
    let start = index.saturating_sub(1).min(entries.len().saturating_sub(3));
    for i in (start..(start + 3).min(entries.len())).rev() {
        let e = entries[i];
        let (what, result, _) = evidence::describe(e);
        let mut line = Line::from(vec![
            Span::styled(if i == index { "  › " } else { "    " }, theme::BRAND),
            dim(format!("{}   ", receipt(s, e, review))),
            clip(&what, (width - 42).min(22), e.truncated).into(),
        ]);
        line.push_span(" ".repeat(38usize.saturating_sub(line.width()).max(1)));
        line.push_span(Span::styled(result, theme::INCIDENT));
        if i == index {
            line.push_span(" ".repeat(width.saturating_sub(line.width())));
            line = line.style(Style::default().bg(theme::SUBTLE));
        }
        lines.push(line);
    }
    lines.resize(16, Line::default());
    lines.push(Line::from(format!("  {}    Error previews only", label(v))));
    lines.push(Line::from(dim(format!(
        "  {} in {}s",
        records(v.total.records),
        v.total.seconds
    ))));
    lines.push(Line::from(dim(format!(
        "  View frozen at {}   ·   {}",
        clock(s.observed_at_unix_seconds),
        if review.live_state.unwrap_or(s.state).is_final() {
            "Collection ended"
        } else {
            "Collection continues"
        }
    ))));
    lines
}
