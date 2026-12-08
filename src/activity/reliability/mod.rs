//! Reliability metrics are sets of Activity item IDs at one retained watermark.
use super::model::{Facts, Item};
use crate::tool_trace::model::{Phase, Status};
use std::collections::BTreeMap;

#[derive(Default)]
pub struct Members {
    sets: BTreeMap<&'static str, Vec<u64>>,
}
impl Members {
    fn new(metrics: &[&'static str]) -> Self {
        Self {
            sets: metrics.iter().map(|&metric| (metric, Vec::new())).collect(),
        }
    }
    fn add(&mut self, metric: &'static str, id: u64) {
        self.sets
            .get_mut(metric)
            .expect("registered reliability metric")
            .push(id);
    }
    pub fn get(&self, metric: &str) -> Option<&[u64]> {
        self.sets.get(metric).map(Vec::as_slice)
    }
    pub fn iter(&self) -> impl Iterator<Item = (&'static str, &[u64])> {
        self.sets.iter().map(|(&key, ids)| (key, ids.as_slice()))
    }
    pub fn percentile(&self, percent: usize) -> Option<(usize, u64)> {
        let timed = self.get("timed")?;
        if timed.is_empty() || !(1..=100).contains(&percent) {
            return None;
        }
        let rank = (percent * timed.len()).div_ceil(100);
        Some((rank, timed[rank - 1]))
    }
}

const TOOL_METRICS: &[&str] = &[
    "calls",
    "uncorrelated",
    "reported_failure",
    "execution_failed",
    "execution_known",
    "execution_unknown",
    "tool_error",
    "tool_known",
    "tool_unknown",
    "exit_failed",
    "timing_eligible",
    "timed",
    "running",
    "denied",
    "cancelled",
    "incomplete",
    "conflict",
];

/// Usable verdicts for reliability. Raw observations stay available on the item.
#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct ToolVerdict {
    pub(crate) execution: Option<bool>,
    execution_basis: Option<&'static str>,
    pub(crate) tool_error: Option<bool>,
    pub(crate) nonzero_exit: Option<i32>,
}

pub fn tool_verdict(item: &Item) -> Option<ToolVerdict> {
    let Facts::Tool {
        correlated,
        status,
        terminal_phase,
        ..
    } = item.facts?
    else {
        return None;
    };
    if !correlated
        || !item.completion_observed
        || matches!(status, Status::Conflict | Status::Denied)
    {
        return Some(ToolVerdict::default());
    }
    let (execution, execution_basis) = match item.execution_success {
        Some(success) => (Some(success), Some("host_verdict")),
        None if terminal_phase == Some(Phase::Failed) && item.tool_error != Some(true) => {
            (Some(false), Some("failed_terminal_phase"))
        }
        None => (None, None),
    };
    Some(ToolVerdict {
        execution,
        execution_basis,
        tool_error: item.tool_error,
        nonzero_exit: item
            .inspection
            .as_ref()
            .and_then(|ctx| ctx.exit_code)
            .filter(|code| *code != 0),
    })
}

pub fn tools<'a>(items: impl IntoIterator<Item = &'a Item>) -> Members {
    let mut members = Members::new(TOOL_METRICS);
    let mut timed = Vec::new();
    for item in items {
        let Some(Facts::Tool {
            correlated, status, ..
        }) = item.facts
        else {
            continue;
        };
        let id = item.id;
        if !correlated {
            members.add("uncorrelated", id);
            continue;
        }
        members.add("calls", id);
        let executed = matches!(status, Status::Completed | Status::Failed);
        match status {
            Status::Running => members.add("running", id),
            Status::Denied => members.add("denied", id),
            Status::Cancelled => members.add("cancelled", id),
            Status::Incomplete => members.add("incomplete", id),
            Status::Conflict => members.add("conflict", id),
            Status::Completed | Status::Failed => members.add("timing_eligible", id),
        }
        let verdict = tool_verdict(item).expect("tool facts");
        let execution = verdict.execution;
        let tool_error = verdict.tool_error;
        let exit_failed = verdict.nonzero_exit.is_some();
        members.add(
            if execution.is_some() {
                "execution_known"
            } else {
                "execution_unknown"
            },
            id,
        );
        members.add(
            if tool_error.is_some() {
                "tool_known"
            } else {
                "tool_unknown"
            },
            id,
        );
        if execution == Some(false) {
            members.add("execution_failed", id);
        }
        if tool_error == Some(true) {
            members.add("tool_error", id);
        }
        if exit_failed {
            members.add("exit_failed", id);
        }
        if execution == Some(false) || tool_error == Some(true) || exit_failed {
            members.add("reported_failure", id);
        }
        if executed
            && item.duration_basis.is_some()
            && let Some(ms) = item.duration_ms
        {
            timed.push((ms, id));
        }
    }
    timed.sort_unstable();
    for (_, id) in timed {
        members.add("timed", id);
    }
    members
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::activity::project;
    use crate::tool_trace::{model::Observation, store::Store};
    use serde_json::json;

    #[test]
    fn conflict_denial_and_missing_identity_never_inflate_failure_or_timing() {
        let mut items = Vec::new();
        for (id, status, phase) in [
            (3, Status::Failed, Some(Phase::Failed)),
            (1, Status::Completed, Some(Phase::Completed)),
            (2, Status::Conflict, Some(Phase::Failed)),
            (4, Status::Denied, Some(Phase::Denied)),
            (5, Status::Cancelled, Some(Phase::Cancelled)),
            (6, Status::Running, None),
            (7, Status::Incomplete, None),
        ] {
            let mut item =
                Item::observation(crate::activity::model::Category::Tools, "tool_call", "test");
            item.id = id;
            item.facts = Some(Facts::Tool {
                call_id: id,
                status,
                correlated: true,
                terminal_phase: phase,
            });
            item.completion_observed = phase.is_some();
            item.duration_ms = Some(0);
            item.duration_basis = Some("source_reported");
            if status == Status::Conflict {
                item.tool_error = Some(true);
            }
            items.push(item);
        }
        let m = tools(&items);
        for (metric, expected) in [
            ("reported_failure", &[3][..]),
            ("execution_failed", &[3]),
            ("timed", &[1, 3]),
            ("conflict", &[2]),
            ("denied", &[4]),
            ("cancelled", &[5]),
            ("running", &[6]),
            ("incomplete", &[7]),
        ] {
            assert_eq!(m.get(metric), Some(expected), "{metric}");
        }
        assert_eq!(tools(&items[..1]).percentile(95), Some((1, 3)));
    }

    #[test]
    fn failure_union_keeps_each_reason_without_counting_the_call_twice() {
        let mut item =
            Item::observation(crate::activity::model::Category::Tools, "tool_call", "test");
        item.id = 7;
        item.completion_observed = true;
        item.tool_error = Some(true);
        item.facts = Some(Facts::Tool {
            call_id: 7,
            correlated: true,
            status: Status::Failed,
            terminal_phase: Some(Phase::Failed),
        });
        item.inspection = Some(std::sync::Arc::new(
            crate::tool_trace::inspection::Inspection {
                exit_code: Some(7),
                ..Default::default()
            },
        ));
        let m = tools([&item]);
        assert_eq!(m.get("execution_known"), Some(&[][..]));
        assert_eq!(m.get("execution_unknown"), Some(&[7][..]));
        item.execution_success = Some(false);
        let m = tools([&item]);
        for metric in [
            "execution_failed",
            "tool_error",
            "exit_failed",
            "reported_failure",
        ] {
            assert_eq!(m.get(metric), Some(&[7][..]), "{metric}");
        }
    }

    #[test]
    fn tool_counts_resolve_to_the_fixture_identities() {
        let mut store = Store::default();
        let mut items = Vec::new();
        for (index, (call, success, error, ms)) in [
            (Some("C1"), Some(true), Some(false), Some(40)),
            (Some("C2"), Some(true), Some(true), Some(240)),
            (Some("C3"), Some(false), None, Some(90)),
            (Some("C4"), None, None, None),
            (None, None, None, None),
        ]
        .into_iter()
        .enumerate()
        {
            let obs: Observation = serde_json::from_value(json!({"schema_version":1,"source":"test","source_epoch":"test",
                "execution_id":"scope","call_id":call,"event_id":format!("event-{index}"),"tool":"docs.search",
                "phase":"completed","execution_success":success,"tool_error":error,"duration_ms":ms})).unwrap();
            let result = store.accept(obs.clone(), 100, false).unwrap().unwrap();
            assert!(store.accept(obs, 101, false).unwrap().is_none());
            let mut item = project::call(&result, true);
            item.id = index as u64 + 1;
            items.push(item);
        }
        let m = tools(&items);
        for (metric, expected) in [
            ("calls", &[1, 2, 3, 4][..]),
            ("uncorrelated", &[5]),
            ("execution_failed", &[3]),
            ("execution_known", &[1, 2, 3]),
            ("execution_unknown", &[4]),
            ("tool_error", &[2]),
            ("tool_known", &[1, 2]),
            ("tool_unknown", &[3, 4]),
            ("reported_failure", &[2, 3]),
            ("timed", &[1, 3, 2]),
            ("timing_eligible", &[1, 2, 3, 4]),
        ] {
            assert_eq!(m.get(metric), Some(expected), "{metric}");
        }
        assert_eq!(m.percentile(50), Some((2, 3)));
        assert_eq!(m.percentile(95), Some((3, 2)));
        assert_eq!(tools([]).percentile(95), None);
    }
}

pub mod mcp;

pub mod investigation;
