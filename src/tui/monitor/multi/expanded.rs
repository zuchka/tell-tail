//! Reuse the small pane when a collector drops back to a single row.
use super::*;
use crate::{monitor::log::Mark, tui::monitor::reading_lines};

impl Viewer {
    pub(super) fn chosen_index(&self, row: &Row) -> Option<usize> {
        let Some((revision, id)) = &self.chosen else {
            return Some(0);
        };
        self.notes(row)
            .iter()
            .position(|n| n.id == *id && row.revision == *revision)
    }

    pub(super) fn move_note(&mut self, key: KeyCode, live: &Frame) {
        if key == KeyCode::Home {
            self.chosen = None;
            return;
        }
        let row = &self.displayed(live).rows[0];
        let Some(i) = self.chosen_index(row) else {
            return;
        };
        let notes = self.notes(row);
        let last = notes.len().saturating_sub(1);
        let next = match key {
            KeyCode::Down => i + 1,
            KeyCode::Up => i.saturating_sub(1),
            KeyCode::PageDown => i + 3,
            KeyCode::PageUp => i.saturating_sub(3),
            KeyCode::End => last,
            _ => return,
        }
        .min(last);
        self.chosen = (next != 0).then(|| (row.revision.clone(), notes[next].id));
    }

    pub(super) fn expanded(&self, row: &Row, at: i64, lines: &mut Vec<Line<'static>>) {
        let width = usize::from(self.area.width);
        let age = row
            .last_ms
            .filter(|t| *t <= at)
            .map(|t| at.saturating_sub(t) as f64 / 1000.);
        let (title, action) = match row.measure {
            Measure::Log {
                records,
                errors,
                seconds,
                rate,
                ..
            } => {
                let state = match row.status.as_str() {
                    "Following" => "Following file",
                    "Waiting" => "Waiting for file",
                    s => s,
                };
                lines.extend(reading_lines(
                    width,
                    clip(&row.label, 26, false),
                    state,
                    readout(row).3,
                    Mark {
                        records,
                        errors,
                        seconds,
                    },
                    rate,
                    age,
                ));
                let title = if self.fatal {
                    "Fatal only".into()
                } else if row.notes.is_empty() && errors == 0 {
                    "No classified errors".into()
                } else {
                    format!("{} in {seconds}s", error_count(errors))
                };
                (title, " Error   ")
            }
            _ => {
                let (activity, status, count, color) = readout(row);
                lines.push(pair(
                    width,
                    Line::from(vec!["  ".into(), bold(clip(&row.label, 26, false))]),
                    Line::styled(format!("{status}  "), color),
                ));
                lines.push(pair(
                    width,
                    Line::from(bold(format!("  {activity}"))),
                    Line::from(dim(format!("{}  ", super::super::age(age)))),
                ));
                lines.push(Line::from(dim(format!("  {count}"))));
                ("Recent observations".into(), " Review  ")
            }
        };
        lines.push(rule(width));
        let mut chart = strip(row);
        chart.push_span(dim("    2s / mark"));
        lines.push(chart);
        lines.push(Line::from(dim(
            "  −60s         −30s          now    ! error",
        )));
        lines.resize(usize::from(self.area.height) - 7, Line::default());
        lines.push(rule(width));
        let notes = self.notes(row);
        if let Some(i) = self.chosen_index(row) {
            let pos = if notes.len() > 3 {
                format!("{}/{}  ", i + 1, notes.len())
            } else {
                String::new()
            };
            lines.push(pair(
                width,
                Line::from(bold(format!("  {title}"))),
                Line::from(dim(pos)),
            ));
            if notes.is_empty() {
                for s in row.context.iter().take(3) {
                    lines.push(Line::from(dim(format!("  {}", clip(s, 46, false)))));
                }
            }
            for (j, note) in notes.iter().enumerate().skip(i.saturating_sub(2)).take(3) {
                lines.push(self.preview(row, Some(note), at, i == j));
            }
        } else {
            lines.push(Line::from(bold("  Selection expired · Home for latest")));
        }
        lines.resize(usize::from(self.area.height) - 2, Line::default());
        lines.push(rule(width));
        lines.push(self.footer(action, width));
    }
}

impl Viewer {
    // Reuse the direct file chart with the collector's aligned buckets. A
    // read-only attachment has no local Snapshot and starts no extra reader.
    pub(super) fn standard_file(&self, row: &Row, at: i64, lines: &mut Vec<Line<'static>>) -> u16 {
        use super::super::{evidence, highlight, standard::FileHistory};
        let Measure::Log {
            rate,
            records,
            errors,
            seconds,
            ..
        } = row.measure
        else {
            unreachable!()
        };
        let w = usize::from(self.area.width);
        let h = usize::from(self.area.height);
        let capacity = FileHistory {
            file: &row.label,
            state: if row.status == "Quiet" {
                "Quiet"
            } else {
                dock::state(row)
            },
            color: if matches!(row.status.as_str(), "Following" | "Reading") {
                theme::MUTED
            } else {
                readout(row).3
            },
            age: row
                .last_ms
                .filter(|t| *t <= at)
                .map(|t| at.saturating_sub(t) as f64 / 1000.),
            rate,
            total: Mark {
                records,
                errors,
                seconds,
            },
            marks: &row.marks,
        }
        .append(self.area, lines);
        let dock_y = lines.len() as u16;
        let notes = self.notes(row);
        let e = self.evidence(row, at);
        if let Some(selected) = self.chosen_index(row) {
            if notes.is_empty() {
                lines.push(Line::from(bold(if self.fatal {
                    "  No retained fatals · f shows all errors"
                } else if errors > 0 {
                    "  Error previews unavailable"
                } else {
                    "  No classified errors"
                })));
                for detail in row.context.iter().skip(1).take(capacity) {
                    lines.push(Line::from(dim(format!("  {}", clip(detail, w - 4, false)))));
                }
            } else {
                let start = selected.saturating_sub(capacity - 1);
                let visible = &notes[start..(start + capacity).min(notes.len())];
                let requests = visible
                    .iter()
                    .map(|n| dock::request(n))
                    .collect::<Option<Vec<_>>>();
                let context = if notes.len() > capacity {
                    format!("{}/{}  ", selected + 1, notes.len())
                } else if e.grouped {
                    format!("{}  ", clip(&e.items[0].what, w - 45, false))
                } else {
                    String::new()
                };
                lines.push(pair(
                    w,
                    Line::from(bold(format!("  {}", e.title))),
                    Line::from(dim(context)),
                ));
                lines.push(Line::default());
                lines.push(Line::from(dim(if requests.is_some() {
                    "  Received      Request               Status         Duration     ID"
                } else {
                    "  Received     Severity and preview"
                })));
                for (j, n) in visible.iter().enumerate() {
                    let selected = j + start == selected;
                    let item = &e.items[start + j];
                    lines.push(if let Some(http) = &requests {
                        evidence::request_line(&item.time, &http[j], w, selected)
                    } else {
                        let mut line = Line::from(vec![
                            Span::styled(if selected { "› " } else { "  " }, theme::BRAND),
                            dim(evidence::column(&item.time, 13)),
                            Span::styled(format!("{} ", item.result), theme::INCIDENT),
                        ]);
                        let body = n
                            .title
                            .strip_prefix(&format!("{} ", item.result))
                            .unwrap_or(&n.title);
                        line.push_span(clip(body, w - line.width(), n.truncated));
                        highlight(line, w, selected)
                    });
                }
            }
        } else {
            lines.push(Line::from(bold("  Selection expired · Home for latest")));
        }
        lines.resize(h - 3, Line::default());
        let coverage = if row.partial {
            "  Partial coverage   ·   Times show local receipt"
        } else {
            "  Error previews only   ·   Times show local receipt"
        };
        lines.extend([
            Line::from(dim(coverage)),
            rule(w),
            self.footer(" Error   ", w),
        ]);
        dock_y
    }
}
