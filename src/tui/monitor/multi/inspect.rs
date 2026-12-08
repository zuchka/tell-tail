//! A frozen source, its selected interval and its neighboring observations.
//! Raw retained details and diagnostics remain scrollable below the overview.
use super::super::{evidence::column, highlight};
use super::dock::Evidence;
use super::*;

impl Viewer {
    pub(super) fn toggle_input(&mut self) {
        let (Some(port), Some(pin), Some(detail)) =
            (self.collector, &self.pin, &mut self.controls.inspect)
        else {
            return;
        };
        let Some(row) = pin.rows.get(self.index) else {
            return;
        };
        // Project-owned readers also have numeric IDs. Only resolve an
        // activity row from this exact collector publication.
        if row.revision != pin.epoch || !matches!(row.measure, Measure::Calls { .. }) {
            return;
        }
        let Some(note) = row.notes.get(detail.index).filter(|n| n.offers_input()) else {
            return;
        };
        detail.scroll = 0;
        if self.preview.take().is_none() {
            let input =
                crate::tui::attach::private_input(port, &pin.epoch, row.generation, note.id);
            self.preview = Some(input.map_or_else(
                || "Private input unavailable".into(),
                |s| format!("Private input · {s}"),
            ));
        }
    }

    pub(super) fn detail_lines(&self, row: &Row) -> (usize, Vec<Line<'static>>) {
        let at = self.pin.as_ref().map_or(row.observed_ms, |p| p.at_ms);
        let e = self.evidence(row, at);
        let i = self.controls.inspect.map_or(0, |d| d.index);
        let mut lines = vec![];
        if super::super::standard_size(self.area) && i < e.items.len() {
            lines = overview(row, at, &e, i, usize::from(self.area.width));
        } else if e.intervals
            && let Some(item) = e.items.get(i)
        {
            lines.push(Line::from(dim(format!(
                "  Interval ending {} UTC",
                item.time
            ))));
            lines.push(Line::from(format!(
                "  {}   ·   {}",
                item.result, item.context
            )));
        }
        if let Some(preview) = &self.preview {
            let mut private = vec![];
            wrap(&mut private, preview, self.area.width.max(48), theme::TEXT);
            private.push(Line::from(dim("  i Hide private input")));
            private.append(&mut lines);
            lines = private;
        }
        self.diagnostics(row, &mut lines);
        (e.items.len(), lines)
    }

    pub(super) fn inspect(&self, row: &Row, detail: Inspect, lines: &mut Vec<Line<'static>>) {
        let i = detail.index;
        let width = usize::from(self.area.width);
        let height = usize::from(self.area.height);
        let page = height - 5;
        let (count, body) = self.detail_lines(row);
        let pos = if count > 0 {
            format!("{}/{}  ", i + 1, count)
        } else {
            String::new()
        };
        let title = pair(
            width,
            Line::from(vec![
                bold("  Inspect  "),
                dim(clip(&row.label, width - 22, false)),
            ]),
            Line::from(dim(pos)),
        );
        if super::super::standard_size(self.area) {
            lines.extend([rule(width), title]);
        } else {
            lines.extend([title, rule(width)]);
        }
        let len = body.len();
        let offset = detail.scroll.min(len.saturating_sub(page));
        lines.extend(body.into_iter().skip(offset).take(page));
        lines.resize(height - 2, Line::default());
        lines.push(rule(width));
        let step = if count < 2 {
            ""
        } else if width >= 80 {
            "  ← Prev  → Next"
        } else {
            "  ← →"
        };
        lines.push(pair(
            width,
            Line::styled(
                format!(
                    "Esc Back{step}  ↑↓ {}–{}/{}",
                    offset + 1,
                    (offset + page).min(len),
                    len
                ),
                theme::BRAND,
            ),
            Line::styled("Space Live", theme::BRAND),
        ));
    }
}

fn overview(row: &Row, at: i64, e: &Evidence, i: usize, w: usize) -> Vec<Line<'static>> {
    let item = &e.items[i];
    let (activity, status, _, tone) = readout(row);
    let mut strip = Line::from("    ");
    add_marks(&mut strip, row);
    let age = last(row, at);
    strip.push_span(format!("    {}    ", clip(&activity, 11, false)));
    strip.push_span(Span::styled(clip(&status, 13, false), tone));
    let age = if age == "—" {
        "    Last —".into()
    } else {
        format!("    Last {age} ago")
    };
    if strip.width() + age.len() <= w {
        strip.push_span(dim(age));
    }
    let marker = match item.mark {
        Some(mark) => format!("{}^", " ".repeat(4 + mark)),
        None if item.time.ends_with("new") => "    New · current second".into(),
        None => "    Outside the observed strip".into(),
    };
    let end = (at / 1000) as f64;
    let axis = format!(
        "    2s per mark   ·   {} – {}   ·   Receipt time (UTC)",
        clock(end - 60.),
        clock(end)
    );
    let hint = match row.measure {
        Measure::Log { .. } if e.intervals => "Counts cover observed intervals only.",
        Measure::Log { .. } => "Rate uses the last completed second.",
        Measure::Calls { .. } if row.notes.get(i).is_some_and(Note::offers_input) => {
            crate::monitor::frame::PRIVATE_INPUT
        }
        Measure::Calls { .. } => "Host completion and process outcome are separate.",
        Measure::Server { .. } => "Only the same execution can resolve a failure.",
        _ => "No current measurements.",
    };
    let mut lines = vec![
        Line::default(),
        strip,
        Line::styled(marker, theme::BRAND),
        Line::from(dim(axis)),
        rule(w),
        Line::from(vec![
            bold(format!(
                "    {}{}    ",
                if e.intervals { "Interval ending " } else { "" },
                item.time
            )),
            Span::styled(clip(&item.result, w - 39, false), item.tone),
        ]),
        Line::from(format!("    {}", clip(&item.what, w - 6, false))),
        Line::from(format!("    {}", clip(&item.detail, w - 6, false))),
        Line::default(),
        Line::from(dim(format!("    {hint}"))),
        rule(w),
        Line::from(bold("  Recent evidence")),
    ];
    for line in &mut lines[5..10] {
        line.push_span(" ".repeat(w.saturating_sub(line.width())));
        line.style = Style::default().bg(theme::SURFACE);
    }
    let start = i.saturating_sub(1).min(e.items.len().saturating_sub(3));
    for n in (start..(start + 3).min(e.items.len())).rev() {
        let obs = &e.items[n];
        let mut line = Line::from(vec![
            Span::styled(if n == i { "  › " } else { "    " }, theme::BRAND),
            dim(format!("{}   ", obs.time)),
        ]);
        let room = w - 42 - line.width();
        line.push_span(column(&obs.what, room));
        line.push_span(Span::styled(clip(&obs.result, 40, false), obs.tone));
        lines.push(highlight(line, w, n == i));
    }
    lines.resize(16, Line::default());
    lines.extend([
        Line::from(format!("  {}", clip(&e.proof, w - 4, false))),
        Line::from(dim(format!("  {}", clip(&e.coverage, w - 4, false)))),
        Line::from(dim(format!(
            "  View frozen at {}   ·   Space for live view",
            clock(at as f64 / 1000.)
        ))),
    ]);
    lines
}
