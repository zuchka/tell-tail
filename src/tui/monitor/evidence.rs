//! The file dock uses only the complete, sanitized errors already retained.
use super::*;
use crate::monitor::frame::Request;

#[derive(serde::Deserialize)]
struct Fields<'a> {
    duration_ms: Option<u64>,
    request_id: Option<&'a str>,
    error: Option<&'a str>,
}

pub(super) struct Http<'a> {
    request: Request<'a>,
    fields: Fields<'a>,
}

impl<'a> Http<'a> {
    fn from_entry(entry: &'a RecentError) -> Option<Self> {
        Self::parse(&entry.preview, entry.truncated)
    }

    pub(super) fn parse(text: &'a str, truncated: bool) -> Option<Self> {
        let request = Request::parse(text, truncated)?;
        let fields: Fields = serde_json::from_str(text).ok()?;
        if fields
            .request_id
            .is_some_and(|id| id.is_empty() || !id.bytes().all(|b| b.is_ascii_graphic()))
        {
            return None;
        }
        Some(Self { request, fields })
    }

    pub(super) fn id(&self) -> &str {
        self.fields.request_id.unwrap_or("—")
    }

    pub(super) fn status(&self) -> String {
        format!("HTTP {}", self.request.status)
    }

    pub(super) fn upstream_timeout(&self) -> bool {
        self.fields.error == Some("upstream timeout")
    }

    pub(super) fn route(&self) -> String {
        format!("{} {}", self.request.method, self.request.path)
    }

    pub(super) fn context(&self) -> String {
        let mut context = Vec::new();
        if let Some(id) = self.fields.request_id {
            context.push(id.to_owned());
        }
        if let Some(reason) = self.fields.error {
            context.push(reason.to_owned());
        }
        if self.fields.duration_ms.is_some() {
            context.push(self.duration());
        }
        context.join("  ")
    }

    pub(super) fn duration(&self) -> String {
        self.fields.duration_ms.map_or_else(
            || "—".into(),
            |ms| {
                if ms < 1000 {
                    format!("{ms}ms")
                } else {
                    format!("{:.2}s", ms as f64 / 1000.)
                }
            },
        )
    }
}

pub(super) fn column(text: &str, width: usize) -> String {
    let mut value = clip(text, width - 1, false);
    value.push_str(&" ".repeat(width.saturating_sub(Span::raw(&value).width())));
    value
}

pub(super) fn request_line(
    time: &str,
    http: &Http<'_>,
    width: usize,
    selected: bool,
) -> Line<'static> {
    let line = Line::from(vec![
        Span::styled(if selected { "› " } else { "  " }, theme::BRAND),
        dim(column(time, 14)),
        column(&http.route(), 22).into(),
        Span::styled(column(&http.status(), 15), theme::INCIDENT),
        column(&http.duration(), 13).into(),
        dim(clip(http.id(), width - 66, false)),
    ]);
    highlight(line, width, selected)
}

pub(super) fn compact_preview(
    v: &LogView<'_>,
    entry: &RecentError,
    width: usize,
    selected: bool,
    review: &Review,
) -> Line<'static> {
    if entry.level != crate::parse::Level::Fatal
        && v.period(entry.elapsed_seconds) == Period::Covered
        && let Some(http) = Http::from_entry(entry)
    {
        let mut line = Line::from(vec![
            Span::styled(if selected { "› " } else { "  " }, theme::BRAND),
            dim(column(&receipt(v.snapshot, entry, review), 11)),
            column(&http.route(), 17).into(),
            Span::styled(column(&http.status(), 11), theme::INCIDENT),
        ]);
        line.push_span(clip(&http.duration(), width - line.width(), false));
        return highlight(line, width, selected);
    }
    preview(v, entry, width, selected, review)
}

// Only label a group when every error in the completed interval is accounted for.
pub(super) fn timeouts(v: &LogView<'_>, entries: &[&RecentError]) -> Option<(String, String)> {
    if v.total.errors == 0 || entries.len() as u64 != v.total.errors {
        return None;
    }
    let mut route = None;
    for e in entries {
        let http = Http::from_entry(e)?;
        if v.period(e.elapsed_seconds) != Period::Covered || !http.upstream_timeout() {
            return None;
        }
        let name = http.route();
        if *route.get_or_insert_with(|| name.clone()) != name {
            return None;
        }
    }
    Some((timeout_title(entries.len()), route?))
}

pub(super) fn timeout_title(n: usize) -> String {
    let count = [
        "Zero", "One", "Two", "Three", "Four", "Five", "Six", "Seven", "Eight", "Nine",
    ]
    .get(n)
    .map_or_else(|| n.to_string(), |s| s.to_string());
    format!("{count} upstream timeout{}", if n == 1 { "" } else { "s" })
}

pub(super) fn lines(
    v: &LogView<'_>,
    review: &Review,
    width: usize,
    capacity: usize,
) -> Vec<Line<'static>> {
    let entries = review.entries(v.snapshot);
    let mut lines = Vec::new();
    if review.expired || entries.is_empty() {
        lines.extend(dock(v, review, width));
    } else {
        let selected = review.offset.min(entries.len() - 1);
        let start = selected.saturating_sub(capacity - 1);
        let visible = &entries[start..(start + capacity).min(entries.len())];
        let requests = visible
            .iter()
            .map(|e| {
                if e.level == crate::parse::Level::Fatal {
                    None
                } else {
                    Http::from_entry(e)
                }
            })
            .collect::<Option<Vec<_>>>();
        let title = if !review.fatal_only
            && let Some((finding, route)) = timeouts(v, &entries)
        {
            pair(
                width,
                Line::from(bold(format!("  {finding}"))),
                Line::from(dim(format!(
                    "{}  ",
                    clip(&route, width - finding.len() - 6, false)
                ))),
            )
        } else {
            finding(v, review, &entries, width, capacity)
        };
        lines.extend([title, Line::default()]);
        let time = if review.relative_time {
            "Age"
        } else {
            "Received"
        };
        let columns = if requests.is_some() {
            format!(
                "  {time:<14}{:<22}{:<15}{:<13}ID",
                "Request", "Status", "Duration"
            )
        } else {
            format!("  {time:<13}Severity and preview")
        };
        lines.push(Line::from(dim(columns)));
        for (i, entry) in visible.iter().enumerate() {
            let current = start + i == selected;
            lines.push(match &requests {
                Some(http) => {
                    let tag = match v.period(entry.elapsed_seconds) {
                        Period::Open => " new",
                        Period::Older => " old",
                        Period::Covered => "",
                    };
                    let time = format!("{}{tag}", receipt(v.snapshot, entry, review));
                    request_line(&time, &http[i], width, current)
                }
                None => preview(v, entry, width, current, review),
            });
        }
    }
    lines.resize(capacity + 4, Line::default());
    let timing = if review.relative_time {
        "Relative ages · clock changed"
    } else {
        "Times show local receipt"
    };
    lines.push(Line::from(dim(format!(
        "  Error previews only   ·   {timing}"
    ))));
    lines
}

// (Observation, result, context) for the selected record and its neighbors.
// Inspect always makes the original sanitized preview available below this summary.
pub(super) fn describe(entry: &RecentError) -> (String, String, String) {
    if entry.level != crate::parse::Level::Fatal
        && let Some(http) = Http::from_entry(entry)
    {
        return (http.route(), http.status(), http.context());
    }
    let level = entry.level.name().to_ascii_uppercase();
    (
        entry.preview.to_string(),
        format!("{level} #{}", entry.record),
        if entry.truncated {
            "Preview truncated at capture".into()
        } else {
            String::new()
        },
    )
}
