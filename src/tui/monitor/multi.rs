//! Stable source order and a fixed evidence dock, shared by local and attached sessions.
use super::{
    bold, clip, clock, count, dim, error_count, glyph, inspect::wrap, no_color, pair, records,
    rule, theme,
};
use crate::monitor::activity::quantity;
use crate::monitor::frame::{Cue, Frame, Measure, Note, Request, Row};
use crate::tui::navigation::{Action, Controls, Inspect};
use crossterm::event::KeyCode;
use ratatui::{
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Paragraph},
};

mod dock;
mod expanded;
mod inspect;
mod outcomes;
mod standard;
#[cfg(test)]
mod tests;

const VISIBLE: usize = 4;
#[derive(Default)]
pub(in crate::tui) struct Viewer {
    pub pin: Option<Frame>,
    focus: Option<String>,
    area: Rect,
    index: usize,
    start: usize,
    controls: Controls,
    chosen: Option<(String, u64)>,
    fatal: bool,
    pub read_only: bool,
    pub project: bool,
    pub collector: Option<u16>,
    // Kept outside both the live and frozen frames. Clear on navigation.
    preview: Option<String>,
}

impl Viewer {
    fn displayed<'a>(&'a self, live: &'a Frame) -> &'a Frame {
        self.pin.as_ref().unwrap_or(live)
    }

    pub fn focused(&self) -> Option<&str> {
        self.focus.as_deref()
    }

    pub fn set_focus(&mut self, focus: Option<String>) {
        if self.focus != focus {
            self.chosen = None;
            self.fatal = false;
            self.focus = focus;
        }
    }

    fn select(&mut self, index: usize, live: &Frame) {
        let rows = &self.displayed(live).rows;
        let index = index.min(rows.len().saturating_sub(1));
        self.set_focus(rows.get(index).map(|r| r.key.clone()));
        self.index = index;
        self.start = self
            .start
            .min(index)
            .max((index + 1).saturating_sub(self.visible()))
            .min(
                self.displayed(live)
                    .rows
                    .len()
                    .saturating_sub(self.visible()),
            );
    }

    pub fn sync(&mut self, live: &Frame) {
        if live.connection.is_some() || self.pin.as_ref().is_some_and(|p| p.epoch != live.epoch) {
            self.preview = None;
        }
        let index = self
            .displayed(live)
            .rows
            .iter()
            .position(|r| Some(&r.key) == self.focus.as_ref())
            .unwrap_or(self.index);
        self.select(index, live);
    }

    pub fn editing_allowed(&self) -> bool {
        !self.read_only
            && self.pin.is_none()
            && !self.controls.help
            && self.controls.inspect.is_none()
    }

    fn notes<'a>(&self, r: &'a Row) -> Vec<&'a Note> {
        r.notes.iter().filter(|n| !self.fatal || n.fatal).collect()
    }

    pub fn key(&mut self, key: KeyCode, live: &Frame) {
        if matches!(
            key,
            KeyCode::Left | KeyCode::Right | KeyCode::Esc | KeyCode::Char(' ' | '?')
        ) {
            self.preview = None;
        }
        let selected = if key == KeyCode::Enter {
            // A list focuses the source and shows its newest evidence. Keep
            // an older choice for when this source fills the pane again.
            match self.displayed(live).rows.as_slice() {
                [] => None,
                [row] => self.chosen_index(row),
                _ => Some(0),
            }
        } else {
            None
        };
        match self.controls.key(key, self.pin.is_some(), selected) {
            Action::Handled => (),
            Action::Pin => self.pin = Some(live.clone()),
            Action::Resume => {
                self.pin = None;
                self.sync(live);
            }
            Action::Detail if key == KeyCode::Char('i') => self.toggle_input(),
            Action::Detail => {
                let Some(row) = self.displayed(live).rows.get(self.index) else {
                    return;
                };
                let (count, body) = self.detail_lines(row);
                if let Some(detail) = &mut self.controls.inspect {
                    detail.navigate(key, self.area, count, body.len());
                }
            }
            Action::Watch => self.watch_key(key, live),
        }
    }

    fn watch_key(&mut self, key: KeyCode, live: &Frame) {
        match key {
            KeyCode::Char('f')
                if self
                    .displayed(live)
                    .rows
                    .get(self.index)
                    .is_some_and(|r| matches!(r.measure, Measure::Log { .. })) =>
            {
                self.chosen = None;
                self.fatal = !self.fatal
            }
            _ if self.displayed(live).rows.len() == 1 => self.move_note(key, live),
            _ => {
                let index = match key {
                    KeyCode::Up => self.index.saturating_sub(1),
                    KeyCode::Down => self.index + 1,
                    KeyCode::PageUp => self.index.saturating_sub(self.visible()),
                    KeyCode::PageDown => self.index + self.visible(),
                    KeyCode::Home => 0,
                    KeyCode::End => usize::MAX,
                    _ => return,
                };
                self.select(index, live);
            }
        }
    }

    fn diagnostics(&self, row: &Row, lines: &mut Vec<Line<'static>>) {
        let mut add = |s: &str, c| wrap(lines, s, self.area.width.max(48), c);
        if let Some(note) = self
            .notes(row)
            .get(self.controls.inspect.map_or(0, |d| d.index))
        {
            if let Some(ms) = note.received_ms {
                add(
                    &format!("Received {} UTC", clock(ms as f64 / 1000.)),
                    theme::MUTED,
                );
            }
            add(
                &note.title,
                if note.failed {
                    theme::INCIDENT
                } else {
                    theme::TEXT
                },
            );
            for s in &note.details {
                add(s, theme::TEXT);
            }
        } else if self.fatal {
            add("No retained fatals", theme::MUTED);
        }
        add(&row.label, theme::INFO);
        if row.partial {
            add("Partial coverage · gaps possible", theme::WARNING);
        }
        for s in &row.context {
            add(s, theme::TEXT);
        }
        add(
            &format!(
                "Publication {} · {}",
                row.generation,
                clock(row.observed_ms as f64 / 1000.)
            ),
            theme::MUTED,
        );
    }

    fn header(&self, live: &Frame, width: usize) -> Line<'static> {
        let f = self.displayed(live);
        let notice = f.rows.get(self.index).and_then(|p| {
            self.pin.as_ref()?;
            if live.epoch != f.epoch {
                return Some("Collector changed");
            }
            match live.rows.iter().find(|r| r.key == p.key) {
                None => Some("Removed"),
                Some(r) if matches!(r.measure, Measure::Unavailable) => Some(r.status.as_str()),
                Some(r) if r.revision != p.revision => Some("Restarted"),
                Some(r)
                    if r.status != p.status
                        && matches!(
                            r.status.as_str(),
                            "Failed" | "Waiting" | "Stopped" | "Stale"
                        ) =>
                {
                    Some(r.status.as_str())
                }
                _ => None,
            }
        });
        let label = if let Some(s) = notice {
            Span::styled(clip(s, 20, false), theme::WARNING)
        } else {
            dim(clock(f.at_ms as f64 / 1000.))
        };
        pair(
            width,
            Line::from(vec![
                Span::styled(
                    "tell-tail",
                    Style::default()
                        .fg(theme::BRAND)
                        .add_modifier(Modifier::BOLD),
                ),
                dim(if super::standard_size(self.area) {
                    standard::title(f, width)
                } else if f.demo {
                    "   60s DEMO".into()
                } else {
                    "   60s".into()
                }),
                if self.project && self.editing_allowed() {
                    Span::styled("  s Settings", theme::BRAND)
                } else {
                    Span::raw("")
                },
            ]),
            Line::from(vec![
                label,
                if self.pin.is_some() {
                    dim("  Ⅱ FROZEN")
                } else {
                    Span::styled("  ● LIVE", theme::INFO)
                },
            ]),
        )
    }

    fn watch(&self, f: &Frame, lines: &mut Vec<Line<'static>>) {
        let width = usize::from(self.area.width);
        lines.push(pair(
            width,
            Line::from(dim("  Source       Activity    Status")),
            Line::from(dim("Last")),
        ));
        let names = names(f, 12);
        for (i, row) in f.rows.iter().enumerate().skip(self.start).take(VISIBLE) {
            let selected = i == self.index;
            let name = names[i].clone();
            let (activity, status, volume, color) = readout(row);
            let mut line = Line::from(vec![
                Span::styled(if selected { "› " } else { "  " }, theme::BRAND),
                if selected {
                    bold(name)
                } else {
                    Span::raw(name)
                },
            ]);
            line.push_span(" ".repeat(15 - line.width()));
            line.push_span(clip(&activity, 11, false));
            line.push_span(" ".repeat(27 - line.width()));
            line.push_span(Span::styled(clip(&status, 14, false), color));
            let mut top = pair(width, line, Line::from(dim(last(row, f.at_ms))));
            let mut bottom = pair(
                width,
                strip(row),
                Line::from(dim(clip(&volume, width - 33, false))),
            );
            if selected {
                let style = Style::default().bg(theme::SUBTLE);
                top = top.style(style);
                bottom = bottom.style(style);
            }
            lines.extend([top, bottom]);
        }
        lines.resize(usize::from(self.area.height) - 4, Line::default());
        let tail = if f.rows.len() > VISIBLE || f.omitted > 0 {
            let position = format!(
                " {}/{}{} ",
                self.index + 1,
                f.rows.len(),
                if f.omitted > 0 {
                    format!(" +{}", f.omitted)
                } else {
                    String::new()
                }
            );
            format!(
                "{}{}",
                "─".repeat((width - 29).saturating_sub(position.len())),
                position
            )
        } else {
            "─".repeat(width - 29)
        };
        lines.push(Line::from(vec![
            Span::styled("─".repeat(16), theme::BORDER),
            dim(" 2s per mark "),
            Span::styled(tail, theme::BORDER),
        ]));
        if let Some(r) = f.rows.get(self.index) {
            lines.extend(self.dock(r, f.at_ms));
        } else {
            lines.extend([
                Line::from(bold("  Waiting for sources")),
                Line::from(dim("  ? Help · q Quit")),
            ]);
        }
        lines.push(self.footer(" Focus   ", width));
    }

    fn footer(&self, action: &'static str, width: usize) -> Line<'static> {
        pair(
            width,
            Line::from(vec![
                Span::styled("↑↓", theme::BRAND),
                dim(action),
                Span::styled("Enter", theme::BRAND),
                dim(" Inspect"),
            ]),
            Line::from(vec![
                Span::styled("Space", theme::BRAND),
                dim(if self.pin.is_some() {
                    " Live"
                } else {
                    " Freeze"
                }),
            ]),
        )
    }

    fn dock(&self, row: &Row, at: i64) -> [Line<'static>; 2] {
        let top = self.preview(row, self.notes(row).first().copied(), at, false);
        let context = match row.measure {
            Measure::Log {
                records: n,
                errors,
                seconds,
                all_timeouts,
                ..
            } => {
                let finding = if all_timeouts {
                    format!("{errors} timeout{}", if errors == 1 { "" } else { "s" })
                } else {
                    error_count(errors)
                };
                format!("{finding}  ·  {} in {seconds}s", records(n))
            }
            Measure::Calls { .. } | Measure::Server { .. } => row
                .notes
                .first()
                .and_then(|n| {
                    n.details
                        .iter()
                        .find(|d| d.contains("Process exit") || d.contains("Recovered after"))
                })
                .or_else(|| row.context.first())
                .cloned()
                .unwrap_or_default(),
            Measure::Unavailable => row.status.clone(),
        };
        [
            top,
            Line::from(dim(format!("  {}", clip(&context, 46, false)))),
        ]
    }

    fn preview(&self, row: &Row, note: Option<&Note>, at: i64, selected: bool) -> Line<'static> {
        let mut top = Line::from(Span::styled(
            if selected { "› " } else { "  " },
            theme::BRAND,
        ));
        if let Some(note) = note {
            if let Some(ms) = note.received_ms {
                top.push_span(dim(format!("{}  ", clock(ms as f64 / 1000.))));
                let end = at / 1000 * 1000;
                if ms >= end {
                    top.push_span(dim("new "));
                } else if ms < end - 60_000 {
                    top.push_span(dim("old "));
                }
            }
            if matches!(row.measure, Measure::Log { .. })
                && let Some(request) = Request::parse(&note.title, note.truncated)
            {
                let path = format!("{} {}", request.method, request.path);
                top.push_span(clip(&path, 48 - top.width() - 10, false));
                top.push_span(Span::styled(
                    format!("  HTTP {}", request.status),
                    theme::INCIDENT,
                ));
            } else {
                top.push_span(Span::styled(
                    clip(&note.title, 48 - top.width(), note.truncated),
                    if note.failed {
                        theme::INCIDENT
                    } else {
                        theme::TEXT
                    },
                ));
            }
        } else if self.fatal {
            top.push_span("No retained fatals · f shows all");
        } else {
            top.push_span(clip(&format!("{} · {}", row.label, row.status), 46, false));
        }
        top
    }

    pub fn draw(&mut self, frame: &mut ratatui::Frame, live: &Frame) {
        let area = frame.area();
        frame.render_widget(
            Block::default().style(Style::default().bg(theme::CANVAS).fg(theme::TEXT)),
            area,
        );
        self.area = area;
        self.sync(live);
        let width = usize::from(area.width);
        let height = usize::from(area.height);
        let f = self.displayed(live);
        let mut lines = vec![self.header(live, width)];
        if area.width < 48 || area.height < 14 {
            lines.extend([
                Line::from(dim(format!("  {} sources", f.rows.len()))),
                "  Resize to 48 × 14 · q Quit".into(),
            ]);
        } else if self.controls.help {
            lines.extend(
                [
                    "  Keys · ingestion continues while frozen",
                    "  ↑↓ Focus   PgUp/PgDn   Home/End",
                    "  Enter Inspect   ← Older   → Newer",
                    "  ↑↓ Scroll details   Esc Back",
                    "  Space Freeze / Live   f Fatal previews",
                    "  ! Failure   + Recovered   o Other run",
                    "  Blank unseen · dot idle · UTC receipt",
                    "  ~ Partial coverage · gaps possible",
                    if self.read_only {
                        "  Read-only attachment · q Detach"
                    } else {
                        "  a Add file   p Pause/resume session file"
                    },
                    if self.read_only {
                        "  Collection continues after detach"
                    } else {
                        "  r Rename     d Remove session file"
                    },
                    if self.project {
                        "  s Settings in live Watch   q Quit"
                    } else {
                        "  q Quit   Ctrl-C Interrupt"
                    },
                    "  Esc Close help",
                ]
                .map(Line::from),
            );
            let footer = lines.pop().unwrap();
            lines.resize(height - 1, Line::default());
            lines.push(footer);
        } else if let Some(detail) = self.controls.inspect
            && let Some(row) = f.rows.get(self.index)
        {
            self.inspect(row, detail, &mut lines);
        } else if let [row] = f.rows.as_slice()
            && super::standard_size(area)
            && matches!(row.measure, Measure::Log { .. })
        {
            let top = area.y + self.standard_file(row, f.at_ms, &mut lines);
            frame.buffer_mut().set_style(
                Rect::new(area.x, top, area.width, area.bottom() - top - 2),
                Style::default().bg(theme::SURFACE),
            );
        } else if let [row] = f.rows.as_slice() {
            self.expanded(row, f.at_ms, &mut lines);
            frame.buffer_mut().set_style(
                Rect::new(area.x, area.bottom() - 6, area.width, 4),
                Style::default().bg(theme::SURFACE),
            );
        } else if super::standard_size(area) {
            self.list(f, &mut lines);
            if let Some(row) = f.rows.get(self.index) {
                self.standard_dock(row, f.at_ms, &mut lines);
            } else {
                lines.push(Line::from(bold("  Waiting for sources")));
            }
            lines.resize(height - 2, Line::default());
            lines.extend([rule(width), self.footer(" Focus   ", width)]);
            frame.buffer_mut().set_style(
                Rect::new(area.x, area.bottom() - 11, area.width, 9),
                Style::default().bg(theme::SURFACE),
            );
        } else {
            self.watch(f, &mut lines);
            frame.buffer_mut().set_style(
                Rect::new(area.x, area.bottom() - 3, area.width, 2),
                Style::default().bg(theme::SURFACE),
            );
        }
        if let Some(status) = live.connection {
            let frozen = if self.pin.is_some() {
                "  Ⅱ FROZEN"
            } else {
                ""
            };
            lines[0] = pair(
                width,
                // Leave the full frozen indicator visible alongside the
                // reattach instruction, even at 48 columns.
                Line::styled(format!("tell-tail {status}"), theme::WARNING),
                Line::from(dim(frozen)),
            );
        }
        frame.render_widget(Paragraph::new(lines), area);
        no_color(frame);
    }
}

fn names(f: &Frame, width: usize) -> Vec<String> {
    let labels: Vec<_> = f
        .rows
        .iter()
        .map(|r| clip(&r.label, width, false))
        .collect();
    labels
        .iter()
        .enumerate()
        .map(|(i, label)| {
            if labels.iter().filter(|s| *s == label).count() > 1 {
                format!("{} #{}", clip(label, width - 4, false), i + 1)
            } else {
                label.clone()
            }
        })
        .collect()
}

fn last(row: &Row, at: i64) -> String {
    let Some(t) = row.last_ms.filter(|t| *t <= at) else {
        return "—".into();
    };
    let s = at.saturating_sub(t) / 1000;
    if s >= 86400 {
        clip(&format!("{}d", s / 86400), 6, false)
    } else {
        format!("{s}s")
    }
}

fn readout(row: &Row) -> (String, String, String, Color) {
    let mut status = row.status.clone();
    let mut color = theme::MUTED;
    let (activity, mut total) = match row.measure {
        Measure::Log {
            rate,
            records: n,
            errors,
            ..
        } => {
            if errors > 0 && matches!(status.as_str(), "Reading" | "Following" | "Quiet") {
                status = error_count(errors);
                color = theme::INCIDENT;
            }
            (
                rate.map_or_else(|| "—".into(), |n| format!("{}/s", count(n))),
                records(n),
            )
        }
        Measure::Calls {
            calls,
            results,
            failed,
        } => {
            if failed > 0 {
                color = theme::INCIDENT;
            }
            (quantity(calls, "call"), quantity(results, "result"))
        }
        Measure::Server {
            events,
            ready,
            recovered,
        } => {
            if recovered {
                color = theme::RECOVERY;
            }
            (
                if ready { "Ready".into() } else { "—".into() },
                quantity(events, "event"),
            )
        }
        Measure::Unavailable => ("—".into(), "—".into()),
    };
    if matches!(status.as_str(), "Failed" | "Unresolved") {
        color = theme::INCIDENT;
    }
    if matches!(
        status.as_str(),
        "Waiting" | "Stale" | "Unknown" | "Partial line"
    ) {
        color = theme::WARNING;
    }
    if row.partial {
        total.insert(0, '~');
    }
    (activity, status, total, color)
}

fn strip(row: &Row) -> Line<'static> {
    let mut line = Line::from("  ");
    add_marks(&mut line, row);
    line
}

fn add_marks(line: &mut Line<'static>, row: &Row) {
    let scale = super::chart::scale(&row.marks);
    for (m, cue) in row.marks.iter().zip(row.cues) {
        line.push_span(match (m.errors, cue) {
            (1.., _) => Span::styled("!", theme::INCIDENT),
            (_, Cue::Recovery) => Span::styled("+", theme::RECOVERY),
            (_, Cue::OtherRun) => Span::styled("o", theme::INFO),
            _ if m.records == 1 && matches!(row.measure, Measure::Calls { .. }) => {
                Span::styled("▅", theme::INFO)
            }
            _ if row.partial && m.records == 0 && !matches!(row.measure, Measure::Log { .. }) => {
                " ".into()
            }
            _ => glyph(*m, scale),
        });
    }
}
