//! Read only the collector's bounded v1 verdicts. Tool names and raw log
//! messages never supply process outcomes or recovery relationships.
use super::dock::Evidence;
use super::*;

fn field<'a>(note: &'a Note, prefix: &str) -> Option<&'a str> {
    note.details.iter().find_map(|d| d.strip_prefix(prefix))
}

fn exit(note: &Note) -> Option<i32> {
    field(note, "Process exit ")?.parse().ok()
}

fn host(note: &Note) -> &str {
    field(note, "Host ")
        .and_then(|s| s.split_once(" · call #"))
        .map_or("unknown", |(s, _)| s)
}

fn run(note: &Note) -> &str {
    field(note, "Run ").unwrap_or("unknown")
}

// Shorten only the collector's opaque IDs, and only when the suffix
// identifies a single execution in the retained evidence.
fn short_run(row: &Row, note: &Note) -> String {
    let id = run(note);
    if let Some(hash) = id.strip_prefix("mcp-")
        && hash.len() > 8
        && hash.bytes().all(|c| c.is_ascii_hexdigit())
    {
        let suffix = &hash[hash.len() - 6..];
        if row
            .notes
            .iter()
            .all(|n| run(n) == id || !run(n).ends_with(suffix))
        {
            return format!("…{suffix}");
        }
    }
    id.into()
}

fn recovery(note: &Note) -> Option<(u64, u64)> {
    let (delay, id) = field(note, "Recovered after ")?.split_once("s · same run #")?;
    Some((delay.parse().ok()?, id.parse().ok()?))
}

pub(super) fn startups(row: &Row) -> bool {
    !row.notes.is_empty()
        && row
            .notes
            .iter()
            .all(|note| field(note, "startup · event #").is_some())
}

impl Evidence {
    pub(super) fn outcomes(&mut self, row: &Row, at: i64) {
        let end = at / 1000 * 1000;
        let covered = |n: &Note| {
            n.received_ms
                .is_some_and(|ms| (end - 60_000..end).contains(&ms))
        };
        let seconds: u64 = row.marks.iter().map(|m| u64::from(m.seconds)).sum();
        match row.measure {
            Measure::Calls {
                calls,
                results,
                failed,
            } => {
                for (item, n) in self.items.iter_mut().zip(&row.notes) {
                    let status = host(n);
                    if let Some(name) = n.title.strip_prefix("functions.")
                        && !row.notes.iter().any(|other| other.title == name)
                    {
                        item.what = name.into();
                    }
                    item.context = format!("Host {}", status.to_ascii_lowercase());
                    item.detail = format!("Host {status} · call #{}", n.id);
                    item.result = if matches!(status, "Denied" | "Cancelled") {
                        status.into()
                    } else if let Some(code) = exit(n) {
                        format!("Exit {code}")
                    } else if n.failed {
                        "Failed".into()
                    } else if field(n, "Execution ").is_some_and(|s| s.starts_with("yes ·")) {
                        "Completed".into()
                    } else if status == "Running" {
                        "Pending".into()
                    } else {
                        "Unknown".into()
                    };
                }
                let coverage = if row.notes.iter().any(|n| field(n, "Command · ").is_some()) {
                    "Commands in Inspect"
                } else if row.notes.iter().any(Note::offers_input) {
                    "Private input on request"
                } else {
                    "Result metadata only"
                };
                self.proof = format!("{}   ·   {coverage}", quantity(results, "result"));
                self.coverage = format!(
                    "{} · {failed} failed in {seconds}s",
                    quantity(calls, "call")
                );
                self.detail = row.context.get(1).cloned().unwrap_or_default();
                if let Some(note) = row.notes.iter().find(|n| n.failed && covered(n))
                    && let Some(code) = exit(note)
                {
                    self.title = format!("Process exited with code {code}");
                    self.detail = if host(note) == "Completed" {
                        format!("{} completed on the host", note.title)
                    } else {
                        format!("{} · Host {}", note.title, host(note))
                    };
                }
            }
            Measure::Server {
                events, recovered, ..
            } => {
                let current: Vec<_> = row.notes.iter().filter(|n| covered(n)).collect();
                let matches: Vec<_> = current
                    .iter()
                    .filter_map(|n| Some((*n, recovery(n)?)))
                    .collect();
                for (item, n) in self.items.iter_mut().zip(&row.notes) {
                    let kind = n.title.rsplit_once(" · ").map_or("Event", |(_, kind)| kind);
                    let phase = n
                        .details
                        .first()
                        .and_then(|d| d.split_once(" · event #"))
                        .map_or("event", |(phase, _)| phase);
                    item.what = format!(
                        "Run {} {}",
                        short_run(row, n),
                        if kind == "Ready" { "ready" } else { phase }
                    );
                    item.result = kind.into();
                    item.context = format!("Event #{}", n.id);
                    item.detail = format!("Run {} · event #{}", run(n), n.id);
                    if let Some((delay, _)) = recovery(n) {
                        item.detail = format!("Recovered after {delay}s · same execution");
                        item.result = "Recovered".into();
                        item.context = "Same execution".into();
                        item.tone = theme::RECOVERY;
                    } else if field(n, "Other run · ").is_some() {
                        item.detail = "Other run · no recovery evidence".into();
                        item.result = "Other run".into();
                        item.context = "Different execution".into();
                        item.tone = theme::INFO;
                    } else if matches.iter().any(|(_, (_, id))| *id == n.id) {
                        item.context = "Same execution".into();
                    }
                }
                self.coverage = format!("{} in {seconds}s", quantity(events, "event"));
                self.detail = "Readiness is an observation".into();
                self.proof = "Server events only".into();
                if recovered && let Some((ready, (delay, prior))) = matches.first() {
                    self.title = format!("Run {} recovered after {delay}s", short_run(row, ready));
                    if startups(row) && row.notes.iter().any(|n| n.id == *prior && n.failed) {
                        self.detail = "Ready matched the failed startup".into();
                        self.proof = "Execution IDs matched   ·   Startup events only".into();
                    } else {
                        self.detail = "Ready matched the failure in the same run".into();
                        self.proof = "Execution IDs matched   ·   Server events only".into();
                    }
                    if !row.partial
                        && current.len() == events
                        && current.iter().all(|n| run(n) != "unknown")
                    {
                        let runs = current
                            .iter()
                            .map(|n| run(n))
                            .collect::<std::collections::HashSet<_>>();
                        let recoveries = matches.len();
                        let unit = if recoveries == 1 {
                            "recovery"
                        } else {
                            "recoveries"
                        };
                        self.coverage = format!(
                            "{}, {recoveries} {unit} in {seconds}s",
                            quantity(runs.len(), "run")
                        );
                    }
                } else if row.status == "Unresolved" {
                    self.detail = "No matching ready event for the failed run".into();
                }
            }
            _ => (),
        }
    }
}
