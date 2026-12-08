use super::log::{LogView, MARKS, Mark};
use crate::{parse::Level, snapshots::PublishedSnapshot, stats::State};
use serde::{Deserialize, Serialize};

pub const MAX_BYTES: usize = 512 * 1024;
pub const VERSION: u8 = 1;
pub const MAX_ROWS: usize = 64;
pub const MAX_NOTES: usize = 20;
pub const PRIVATE_INPUT: &str = "Private input available · i Show/hide";

// Paired with Frame::epoch, even when there is no projected activity row.
#[cfg(feature = "web")]
#[derive(Clone, Debug, Serialize)]
pub struct ActivityPin {
    #[serde(serialize_with = "crate::tool_trace::model::decimal")]
    pub as_of: u64,
    pub since_ms: i64,
    pub partial: bool,
    pub tool_status: &'static str,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Frame {
    #[cfg(feature = "web")]
    #[serde(skip)]
    pub activity: Option<ActivityPin>,
    #[serde(skip)]
    pub connection: Option<&'static str>,
    pub version: u8,
    pub epoch: String,
    pub at_ms: i64,
    pub demo: bool,
    pub rows: Vec<Row>,
    pub omitted: usize,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, Eq, PartialEq)]
pub enum Cue {
    #[default]
    None,
    OtherRun,
    Recovery,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub enum Measure {
    Log {
        rate: Option<u64>,
        records: u64,
        errors: u64,
        seconds: u8,
        all_timeouts: bool,
    },
    Calls {
        calls: usize,
        results: usize,
        failed: usize,
    },
    Server {
        events: usize,
        ready: bool,
        recovered: bool,
    },
    Unavailable,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Note {
    #[cfg(feature = "web")]
    #[serde(skip)]
    pub investigation: Option<Box<Investigation>>,
    // The browser can select an interval. Keep its exact projection separate
    // from the v1 terminal wire format and rounded receipt timestamps.
    #[serde(skip)]
    #[allow(dead_code)]
    pub mark: Option<usize>,
    pub id: u64,
    pub received_ms: Option<i64>,
    pub title: String,
    pub truncated: bool,
    pub details: Vec<String>,
    pub fatal: bool,
    pub failed: bool,
}

impl Note {
    pub fn offers_input(&self) -> bool {
        self.details.iter().any(|d| d == PRIVATE_INPUT)
    }
}

// The browser receives only the evidence needed to explain this preview.
// Never include an Item or Inspection, which can carry private call inputs.
#[cfg(feature = "web")]
#[derive(Clone, Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Investigation {
    Tool {
        #[serde(skip_serializing_if = "Option::is_none")]
        plugin: Option<String>,
        host: crate::tool_trace::model::Status,
        verdict: crate::activity::reliability::ToolVerdict,
        first_ms: i64,
        result_ms: Option<i64>,
        duration_ms: Option<String>,
        duration_basis: Option<&'static str>,
        start_observed: bool,
        gap: bool,
        scope: Option<String>,
    },
    Server {
        client: &'static str,
        scope: Option<String>,
        occurred_ms: Option<i64>,
        event: &'static str,
        reason: Option<&'static str>,
        advice: Option<&'static str>,
        recovery: Option<RunEvidence>,
    },
}

#[cfg(feature = "web")]
#[derive(Clone, Debug, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum RunEvidence {
    Matched {
        failure: String,
        failure_ms: i64,
        ready: String,
        ready_ms: i64,
    },
    OtherRun,
    Unresolved,
    Indeterminate,
}

// A complete, already classified preview can supply an HTTP summary. Never
// infer a timeout from the status or reinterpret a log's severity.
#[derive(Deserialize)]
pub struct Request<'a> {
    pub method: &'a str,
    pub path: &'a str,
    pub status: u16,
    error: Option<&'a str>,
}

impl<'a> Request<'a> {
    pub fn parse(preview: &'a str, truncated: bool) -> Option<Self> {
        if truncated || !preview.trim_start().starts_with('{') {
            return None;
        }
        let r: Self = serde_json::from_str(preview).ok()?;
        ((100..=599).contains(&r.status)
            && (1..=12).contains(&r.method.len())
            && r.method.bytes().all(|b| b.is_ascii_uppercase())
            && r.path.starts_with('/')
            && r.path.bytes().all(|b| b.is_ascii_graphic()))
        .then_some(r)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Row {
    pub key: String,
    pub label: String,
    pub revision: String,
    pub generation: u64,
    pub observed_ms: i64,
    pub last_ms: Option<i64>,
    pub status: String,
    pub measure: Measure,
    pub marks: [Mark; MARKS],
    pub cues: [Cue; MARKS],
    pub notes: Vec<Note>,
    pub context: Vec<String>,
    pub partial: bool,
}

impl Frame {
    pub fn new(epoch: String, at_ms: i64) -> Self {
        Self {
            #[cfg(feature = "web")]
            activity: None,
            connection: None,
            version: VERSION,
            epoch,
            at_ms,
            demo: false,
            rows: vec![],
            omitted: 0,
        }
    }

    pub fn push(&mut self, row: Row) {
        if self.rows.len() < MAX_ROWS {
            self.rows.push(row);
        } else {
            self.omitted += 1;
        }
    }
}

impl Row {
    pub fn empty(key: String, label: String, status: &str, at_ms: i64) -> Self {
        Self {
            key,
            label,
            status: status.into(),
            observed_ms: at_ms,
            revision: String::new(),
            generation: 0,
            last_ms: None,
            measure: Measure::Unavailable,
            marks: [Mark::default(); MARKS],
            cues: [Cue::None; MARKS],
            notes: vec![],
            context: vec![],
            partial: false,
        }
    }

    pub fn log(key: String, label: String, p: &PublishedSnapshot, at_ms: i64) -> Self {
        Self::project_log(key, label, p, Some(at_ms))
    }

    #[cfg(feature = "web")]
    pub fn single(label: String, p: &PublishedSnapshot) -> Self {
        Self::project_log("primary".into(), label, p, None)
    }

    fn project_log(key: String, label: String, p: &PublishedSnapshot, at: Option<i64>) -> Self {
        let s = &p.snapshot;
        let observed_ms = (s.observed_at_unix_seconds * 1000.).round() as i64;
        // Retain the reader's own bucket boundaries, rounded to the nearest
        // common second. Never move an old sample to the live edge.
        let end = (s.observed_at_unix_seconds - s.elapsed_seconds.fract()).round() as i64;
        let offset = at.map_or(0, |t| (t / 1000 - end).clamp(-61, 61));
        let v = LogView::aligned(s, offset);
        let stale = at.is_some_and(|t| t.abs_diff(observed_ms) > 1500);
        let status = match s.state {
            State::Waiting => "Waiting",
            State::Stopped => "Stopped",
            State::Complete => "Complete",
            State::Failed => "Failed",
            _ if stale => "Stale",
            _ if s.pending_bytes > 0 => "Partial line",
            _ if v.quiet() => "Quiet",
            State::Following => "Following",
            State::Reading => "Reading",
        };
        let mut row = Self::empty(key, label, status, observed_ms);
        row.revision = s.session_id.clone();
        row.generation = p.generation;
        row.last_ms = s
            .activity
            .last_record_age_seconds
            .map(|age| observed_ms - (age * 1000.).round() as i64);
        row.measure = Measure::Log {
            // A reader may publish its next bucket partway through the
            // display second. Keep its last completed rate until then.
            rate: if stale {
                None
            } else if offset > 0 {
                s.history.last().copied()
            } else {
                v.last_rate
            },
            all_timeouts: v.total.errors > 0
                && offset == 0
                && s.recent_errors
                    .iter()
                    .filter(|e| v.period(e.elapsed_seconds) == super::log::Period::Covered)
                    .filter_map(|e| Request::parse(&e.preview, e.truncated))
                    .filter(|r| matches!(r.error, Some("timeout" | "upstream timeout")))
                    .count() as u64
                    == v.total.errors,
            records: v.total.records,
            errors: v.total.errors,
            seconds: v.total.seconds,
        };
        row.marks = v.strip;
        row.partial = stale || offset != 0;
        row.notes = s
            .recent_errors
            .iter()
            .take(MAX_NOTES)
            .map(|e| Note {
                #[cfg(feature = "web")]
                investigation: None,
                mark: {
                    let age = s.elapsed_seconds.floor() as i64 - e.elapsed_seconds.floor() as i64;
                    let position = age - 1 + offset;
                    (age > 0 && age <= s.history.len() as i64 && (0..60).contains(&position))
                        .then(|| MARKS - 1 - position as usize / 2)
                },
                id: e.record,
                received_ms: Some(
                    observed_ms - ((s.elapsed_seconds - e.elapsed_seconds) * 1000.).round() as i64,
                ),
                title: e.preview.to_string(),
                truncated: e.truncated,
                fatal: e.level == Level::Fatal,
                failed: true,
                details: vec![format!(
                    "{} #{}{}",
                    e.level.name().to_uppercase(),
                    e.record,
                    if e.truncated { " · truncated" } else { "" }
                )],
            })
            .collect();
        let w = &s.window;
        row.context = vec![
            s.source.escape_debug().to_string(),
            format!(
                "{status} · {}s covered · {} errors",
                v.total.seconds, v.total.errors
            ),
            format!(
                "{} records · {} previews retained",
                v.total.records,
                row.notes.len()
            ),
            format!(
                "Window {}s · {:.1}/s · {} recognized",
                w.configured_seconds,
                w.records_per_second,
                crate::output::percent(w.counts.recognized_ratio())
            ),
            format!(
                "Session · {} records · {} unknown",
                s.totals.records,
                s.totals.levels.get(Level::Unknown)
            ),
            format!(
                "{} parse failures · {} oversized",
                s.totals.parse_failures, s.totals.oversized_records
            ),
            format!(
                "Pending {} B · skipped {} B",
                s.pending_bytes, s.skipped_bytes
            ),
            format!(
                "Backlog {} · {} discarded partials",
                s.backlog_bytes
                    .map_or_else(|| "unknown".to_string(), |b| format!("{b} B")),
                s.discarded_partial_records
            ),
        ];
        row
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn frame_limit_reports_omissions() {
        let mut f = Frame::new("test".into(), 1);
        for i in 0..MAX_ROWS + 2 {
            f.push(Row::empty(i.to_string(), "log".into(), "Paused", 1));
        }
        assert_eq!((f.rows.len(), f.omitted), (MAX_ROWS, 2));
    }
    #[test]
    fn independently_started_followers_share_a_cutoff_without_inventing_idle_time() {
        let mut p = PublishedSnapshot {
            generation: 17,
            snapshot: super::super::log::tests::minute(1),
        };
        let row = |p: &PublishedSnapshot, at| Row::log("file:1".into(), "api.log".into(), p, at);
        let live = row(&p, 38_563_000);
        assert_eq!(live.generation, 17);
        assert_eq!(live.last_ms, Some(38_562_000));
        assert!(matches!(
            live.measure,
            Measure::Log {
                rate: Some(182),
                errors: 3,
                records: 7240,
                ..
            }
        ));
        assert_eq!(live.notes[0].id, 7240);
        let between = row(&p, 38_564_010);
        assert!(between.partial);
        assert!(matches!(
            between.measure,
            Measure::Log {
                rate: Some(182),
                seconds: 59,
                ..
            }
        ));
        let stale = row(&p, 38_567_000);
        assert!(matches!(stale.measure, Measure::Log { rate: None, .. }));
        assert_eq!(stale.status, "Stale");
        assert_eq!(stale.marks[29].seconds, 0);
        assert_eq!(stale.marks[27].errors, 1);
        p.snapshot.observed_at_unix_seconds += 3600.;
        assert!(row(&p, 38_563_000).marks.iter().all(|m| m.seconds == 0));
    }
}
