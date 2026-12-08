//! Bounded observations for the focused source. A measured interval has
//! an end time and a count, never a made-up record or severity.
use super::super::evidence::{Http, column, timeout_title};
use super::*;
use ratatui::style::Stylize;

pub(super) struct Observation {
    pub time: String,
    pub mark: Option<usize>,
    pub detail: String,
    pub what: String,
    pub result: String,
    pub context: String,
    pub tone: Color,
}

pub(super) struct Evidence {
    pub title: String,
    pub detail: String,
    pub coverage: String,
    pub proof: String,
    pub items: Vec<Observation>,
    pub intervals: bool,
    pub grouped: bool,
}

fn receipt(ms: Option<i64>, at: i64) -> String {
    let Some(ms) = ms else { return "—".into() };
    let end = at / 1000 * 1000;
    let tag = if ms >= end {
        " new"
    } else if ms < end - 60_000 {
        " old"
    } else {
        ""
    };
    format!("{}{tag}", clock(ms as f64 / 1000.))
}

pub(super) fn state(row: &Row) -> &str {
    match row.status.as_str() {
        "Following" | "Quiet" if row.context.first().is_some_and(|s| s == "stdin") => "Reading",
        "Following" | "Quiet" => "Following file",
        "Waiting" => "Waiting for file",
        s => s,
    }
}

pub(super) fn request(n: &Note) -> Option<Http<'_>> {
    if n.fatal {
        None
    } else {
        Http::parse(&n.title, n.truncated)
    }
}

fn intervals(row: &Row, at: i64) -> Vec<Observation> {
    row.marks
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, m)| m.seconds > 0 && m.records > 0)
        .map(|(i, m)| Observation {
            mark: Some(i),
            detail: format!("{} in the {}s interval", records(m.records), m.seconds),
            time: clock((at / 1000 - 2 * (29 - i) as i64) as f64),
            what: "Input received".into(),
            result: format!(
                "{} line{}",
                count(m.records),
                if m.records == 1 { "" } else { "s" }
            ),
            context: format!("{}s interval", m.seconds),
            tone: theme::TEXT,
        })
        .collect()
}

impl Viewer {
    pub(super) fn evidence(&self, row: &Row, at: i64) -> Evidence {
        let notes = self.notes(row);
        let items = notes
            .iter()
            .map(|n| {
                let mut item = Observation {
                    time: receipt(n.received_ms, at),
                    mark: n.received_ms.and_then(|ms| {
                        let offset = ms.checked_sub(at / 1000 * 1000 - 60_000)?;
                        let j = usize::try_from(offset).ok()? / 2000;
                        row.marks
                            .get(j)
                            .filter(|m| m.seconds > 0 || m.records > 0)
                            .map(|_| j)
                    }),
                    detail: n.details.first().cloned().unwrap_or_default(),
                    what: n.title.clone(),
                    result: if n.fatal {
                        "FATAL"
                    } else if n.failed {
                        "ERROR"
                    } else {
                        "—"
                    }
                    .into(),
                    context: format!("#{}{}", n.id, if n.truncated { " · truncated" } else { "" }),
                    tone: if n.failed {
                        theme::INCIDENT
                    } else {
                        theme::TEXT
                    },
                };
                if matches!(row.measure, Measure::Log { .. }) {
                    if let Some(http) = request(n) {
                        item.what = http.route();
                        item.result = http.status();
                        item.context = http.id().into();
                        item.detail = http.context();
                    } else if let Some(message) = n
                        .title
                        .strip_prefix(&item.result)
                        .and_then(|s| s.strip_prefix(' '))
                    {
                        item.what = message.into();
                    }
                }
                item
            })
            .collect();
        let mut e = Evidence {
            title: row.status.clone(),
            detail: row.context.first().cloned().unwrap_or_default(),
            coverage: String::new(),
            proof: "No current measurements".into(),
            items,
            intervals: false,
            grouped: false,
        };
        if let Measure::Log {
            records: n,
            errors,
            seconds,
            all_timeouts,
            ..
        } = row.measure
        {
            e.coverage = format!("{} in {seconds}s", records(n));
            e.proof = format!("{}   ·   Error previews only", state(row));
            e.detail = state(row).into();
            e.title = error_count(errors);
            if self.fatal {
                e.title = format!("Fatal only · {} retained", notes.len());
            } else if notes.is_empty() && errors == 0 {
                e.title = if row.status == "Quiet" && row.last_ms.is_some_and(|t| t <= at) {
                    format!("No new lines for {}", last(row, at))
                } else {
                    row.status.clone()
                };
                e.detail = if state(row) == "Following file" {
                    format!("Still following {}", row.label)
                } else {
                    "No classified errors".into()
                };
                e.items = intervals(row, at);
                e.intervals = true;
                e.proof = format!("{}   ·   Receipt counts only", state(row));
            } else if let Some(first) = e.items.first()
                && all_timeouts
                && !row.partial
                && errors == notes.len() as u64
                && notes.iter().all(|n| {
                    request(n).is_some_and(|r| {
                        r.upstream_timeout()
                            && r.route() == first.what
                            && r.status() == first.result
                    })
                })
            {
                e.grouped = true;
                e.title = timeout_title(notes.len());
                e.detail = format!("{} returned {}", first.what, first.result);
            } else if errors > notes.len() as u64 {
                e.title = format!("{} · {} retained", error_count(errors), notes.len());
            } else if errors == 0 {
                e.title = "Errors outside the completed interval".into();
            }
        } else {
            e.outcomes(row, at);
        }
        if row.partial {
            e.proof.insert_str(0, "Partial coverage   ·   ");
        }
        e
    }

    pub(super) fn standard_dock(&self, row: &Row, at: i64, lines: &mut Vec<Line<'static>>) {
        let w = usize::from(self.area.width);
        let e = self.evidence(row, at);
        let label = clip(&row.label, w / 3, false);
        let tone = if self.fatal {
            theme::WARNING
        } else {
            readout(row).3
        };
        let mut title = Line::from(vec![
            "  ".into(),
            bold(label).fg(theme::BRAND),
            "    ".into(),
        ]);
        title.push_span(Span::styled(clip(&e.title, w - title.width(), false), tone));
        let mut summary = format!("  {}", e.detail);
        if !e.coverage.is_empty() {
            summary.push_str(&format!("   ·   {}", e.coverage));
        }
        lines.extend([title, Line::from(clip(&summary, w, false)), Line::default()]);
        let label = if e.intervals { "End (UTC)" } else { "Received" };
        let room = w - 58;
        lines.push(Line::from(dim(format!(
            "  {label:<12}{:<room$}{:<15}Context",
            "Observation", "Result"
        ))));
        for item in e.items.iter().take(3) {
            let t = if item.time.len() > 8 { 13 } else { 12 };
            lines.push(Line::from(vec![
                "  ".into(),
                dim(column(&item.time, t)),
                column(&item.what, room + 12 - t).into(),
                Span::styled(column(&item.result, 15), item.tone),
                dim(clip(&item.context, 29, false)),
            ]));
        }
        lines.resize(usize::from(self.area.height) - 3, Line::default());
        lines.push(Line::from(dim(format!(
            "  {}",
            clip(&e.proof, w - 2, false)
        ))));
    }
}
