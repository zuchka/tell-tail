//! A wider list keeps every source on the same receipt-time axis.
use super::*;
use std::path::Path;

fn folder(f: &Frame) -> Option<&str> {
    let mut parents = f
        .rows
        .iter()
        .filter(|r| matches!(r.measure, Measure::Log { .. }))
        .map(|row| Path::new(row.context.first()?).parent());
    let parent = parents.next()??;
    if parents.any(|p| p != Some(parent)) {
        return None;
    }
    parent.file_name()?.to_str()
}

pub(super) fn title(f: &Frame, width: usize) -> String {
    let scope = folder(f)
        .map(|s| format!("{}    /    ", clip(s, width - 64, false)))
        .unwrap_or_default();
    let demo = if f.demo { " DEMO" } else { "" };
    format!("    /    {scope}Last 60s{demo}")
}

fn description(r: &Row) -> &'static str {
    match r.measure {
        Measure::Log { .. } if r.status == "Reading" => "Input · reading",
        Measure::Log { .. } if r.status == "Quiet" => "File · still following",
        Measure::Log { .. } if !r.notes.is_empty() => "File · error previews",
        Measure::Log { .. } => "File · receipt counts",
        Measure::Calls { .. } => "Agent · tool results",
        Measure::Server { .. } if outcomes::startups(r) => "Server · startup events",
        Measure::Server { .. } => "Server · events",
        Measure::Unavailable => "No current measurements",
    }
}

fn coverage(r: &Row, volume: &str) -> String {
    if matches!(r.measure, Measure::Unavailable) {
        return volume.into();
    }
    let seconds: u64 = r.marks.iter().map(|m| u64::from(m.seconds)).sum();
    format!("{volume} / {seconds}s")
}

impl Viewer {
    pub(super) fn visible(&self) -> usize {
        if super::super::standard_size(self.area) {
            VISIBLE + usize::from(self.area.height - 24) / 2
        } else {
            VISIBLE
        }
    }

    pub(super) fn list(&self, f: &Frame, lines: &mut Vec<Line<'static>>) {
        let width = usize::from(self.area.width);
        let height = usize::from(self.area.height);
        let name_room = 13 + (width - 80).min(24);
        let axis = format!(
            "  {:<name_room$}−60s         −30s          now   Activity   Status",
            "Source"
        );
        lines.extend([
            rule(width),
            pair(width, Line::from(dim(axis)), Line::from(dim("Last"))),
        ]);
        let names = names(f, name_room - 1);
        for (i, row) in f
            .rows
            .iter()
            .enumerate()
            .skip(self.start)
            .take(self.visible())
        {
            let selected = i == self.index;
            let (activity, status, volume, color) = readout(row);
            let mut top = Line::from(vec![
                Span::styled(if selected { "› " } else { "  " }, theme::BRAND),
                if selected {
                    bold(names[i].clone())
                } else {
                    Span::raw(names[i].clone())
                },
            ]);
            top.push_span(" ".repeat(2 + name_room - top.width()));
            add_marks(&mut top, row);
            top.push_span("   ");
            top.push_span(super::super::evidence::column(&activity, 11));
            top.push_span(Span::styled(
                clip(&status, width - name_room - 54, false),
                color,
            ));
            let mut top = pair(width, top, Line::from(dim(last(row, f.at_ms))));
            let context = format!(
                "{}{:33}{}",
                " ".repeat(name_room + 2),
                description(row),
                coverage(row, &volume)
            );
            let mut bottom = Line::from(dim(clip(&context, width, false)));
            if selected {
                let style = Style::default().bg(theme::SUBTLE);
                bottom.push_span(" ".repeat(width - bottom.width()));
                top = top.style(style);
                bottom = bottom.style(style);
            }
            lines.extend([top, bottom]);
        }
        lines.resize(height - 13, Line::default());
        let label = if f.rows.len() > self.visible() || f.omitted > 0 {
            let extra = if f.omitted == 0 {
                String::new()
            } else {
                format!(" +{}", f.omitted)
            };
            format!("{}/{}{extra}", self.index + 1, f.rows.len())
        } else {
            "Last receipt".into()
        };
        lines.push(pair(
            width,
            Line::from(vec![
                dim("  2s/mark   "),
                Span::styled("!", theme::INCIDENT),
                dim(" Failure   "),
                Span::styled("+", theme::RECOVERY),
                dim(" Recovery   "),
                Span::styled("o", theme::INFO),
                dim(" Other run   · No input"),
            ]),
            Line::from(dim(clip(&label, width - 62, false))),
        ));
        lines.push(rule(width));
    }
}
