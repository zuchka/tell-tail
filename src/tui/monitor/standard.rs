//! One file or pipe at 80 × 24 and above.
use super::*;
use std::path::Path;

pub(super) fn title(s: &Snapshot, width: usize) -> String {
    let parent = Path::new(&s.source).parent().and_then(Path::file_name);
    match parent.and_then(|n| n.to_str()) {
        Some(folder) => format!("    /    {}    /    Last 60s", name(folder, width - 60)),
        None => "    /    Last 60s".into(),
    }
}

pub(super) struct FileHistory<'a> {
    pub file: &'a str,
    pub state: &'a str,
    pub color: Color,
    pub age: Option<f64>,
    pub rate: Option<u64>,
    pub total: Mark,
    pub marks: &'a [Mark; crate::monitor::log::MARKS],
}

impl FileHistory<'_> {
    fn summary(&self, width: usize) -> [Line<'static>; 2] {
        let last = age(self.age).replacen("Last", "Last input", 1);
        let state = clip(self.state, width / 3, false);
        let file_room = width - Span::raw(&state).width() - last.len() - 10;
        let input = pair(
            width,
            Line::from(vec![
                "  ".into(),
                bold(clip(self.file, file_room, false)),
                "    ".into(),
                Span::styled(state, self.color),
            ]),
            Line::from(dim(format!("{last}  "))),
        );
        let Some(avg) = self.total.rate() else {
            return [
                input,
                Line::from(dim("  Warming up   ·   Waiting for first complete second")),
            ];
        };
        let average = if avg >= 1e7 {
            format!("{avg:.2e}")
        } else {
            format!("{avg:.1}")
        };
        let rate = self
            .rate
            .map_or_else(|| "—".into(), |n| format!("{}/s", records(n)));
        let total = format!("{} in {}s", records(self.total.records), self.total.seconds);
        let errors = error_count(self.total.errors);
        let avg = format!("Avg {average}/s");
        let used = rate.len() + total.len() + errors.len() + avg.len() + 2;
        let gap = " ".repeat((width.saturating_sub(used) / 3).clamp(1, 6));
        let color = if self.total.errors > 0 {
            theme::INCIDENT
        } else {
            theme::MUTED
        };
        let stats = Line::from(vec![
            "  ".into(),
            bold(rate),
            gap.clone().into(),
            dim(total),
            gap.clone().into(),
            Span::styled(errors, color),
            gap.into(),
            dim(avg),
        ]);
        [input, stats]
    }

    // Returns the number of previews that fit below the history.
    pub(super) fn append(&self, area: Rect, lines: &mut Vec<Line<'static>>) -> usize {
        let width = usize::from(area.width);
        let extra = usize::from(area.height) - 24;
        let chart_rows = 6 + 2 * (extra / 4);
        let capacity = 3 + extra - (chart_rows - 6);
        let plain = colors_disabled();
        lines.push(rule(width));
        lines.extend(self.summary(width));
        lines.push(Line::default());
        lines.push(pair(
            width,
            Line::from(dim("  Records/s   ·   2s averages")),
            Line::from(vec![
                Span::styled(if plain { "!" } else { "■" }, theme::INCIDENT),
                dim(" Error in interval  "),
            ]),
        ));
        lines.extend(chart::history(self.marks, width, chart_rows, plain));
        lines.push(rule(width));
        capacity
    }
}

pub(super) fn watch(frame: &mut Frame, s: &Snapshot, frozen: bool, review: &Review) {
    let area = frame.area();
    let width = usize::from(area.width);
    let v = LogView::new(s);
    let file = Path::new(&s.source)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(&s.source)
        .escape_debug()
        .to_string();
    let mut lines = vec![header(area, s, frozen, review)];
    let capacity = FileHistory {
        file: &file,
        state: label(&v),
        color: match s.state {
            State::Following | State::Reading => theme::MUTED,
            other => theme::state(other),
        },
        age: s.activity.last_record_age_seconds,
        rate: v.last_rate,
        total: v.total,
        marks: &v.strip,
    }
    .append(area, &mut lines);
    let dock_y = area.y + lines.len() as u16;
    lines.extend(evidence::lines(&v, review, width, capacity));
    lines.push(rule(width));
    lines.push(footer(width, frozen));
    debug_assert_eq!(lines.len(), usize::from(area.height));
    frame.buffer_mut().set_style(
        Rect::new(area.x, dock_y, area.width, area.bottom() - dock_y - 2),
        Style::default().bg(theme::SURFACE),
    );
    frame.render_widget(Paragraph::new(lines), area);
}
