use super::{
    activity::Batch,
    frame::{Frame, Row},
};
use crate::{
    activity::model::{Category, Facts, Item},
    cli::Args,
    engine::Engine,
    mcp::model::Kind,
    snapshots::PublishedSnapshot,
    stats::State,
    tool_trace::{
        inspection::Inspection,
        model::{Phase, Status},
    },
};
use clap::Parser;
use std::time::Duration;

#[derive(serde::Deserialize)]
struct Fixture {
    at_ms: i64,
    api_errors: Vec<serde_json::Value>,
    worker_pairs: Vec<usize>,
    call_ages_ms: Vec<i64>,
    server_events: Vec<(String, Kind, i64)>,
}
fn data() -> Fixture {
    serde_json::from_str(include_str!("../../tests/fixtures/monitor/four.json")).unwrap()
}

pub fn batch() -> Batch {
    let data = data();
    let mut items = vec![];
    for (n, age) in data.call_ages_ms.into_iter().enumerate() {
        let mut i = Item::observation(Category::Tools, "tool_call", "Tool");
        i.id = n as u64 + 1;
        i.facts = Some(Facts::Tool {
            call_id: i.id,
            correlated: true,
            status: Status::Completed,
            terminal_phase: Some(Phase::Completed),
        });
        i.subject = "run_tests".into();
        i.received_ms = data.at_ms - age;
        i.terminal_received_ms = Some(i.received_ms);
        i.completion_observed = true;
        i.execution_success = Some(true);
        if n == 7 {
            i.inspection = Some(
                Inspection {
                    exit_code: Some(1),
                    input: Some("secret command".into()),
                    ..Default::default()
                }
                .into(),
            );
        }
        items.push(i);
    }
    for (name, kind, age) in data.server_events {
        let mut i = Item::observation(Category::Mcp, "mcp", "MCP");
        i.id = items.len() as u64 + 1;
        i.facts = Some(Facts::Mcp {
            event_id: i.id,
            kind,
            phase: kind.phase(),
            reason: None,
        });
        i.scope_ref = Some(name);
        i.server = Some("docs".into());
        i.received_ms = data.at_ms - age;
        i.occurred_ms = Some(i.received_ms);
        items.push(i);
    }
    Batch {
        epoch: "fixture".into(),
        sequence: 12,
        since_ms: data.at_ms - 60_000,
        partial: false,
        demo: false,
        items,
    }
}

pub fn api() -> crate::stats::Snapshot {
    let data = data();
    super::log::tests::minute_with(60, |t| data.api_errors[(t - 55) / 2].to_string())
}

pub fn four() -> Frame {
    let data = data();
    let mut engine = Engine::new(&Args::parse_from([
        "tell-tail",
        "worker.log",
        "--output=tui",
    ]));
    for (i, n) in data.worker_pairs.into_iter().enumerate() {
        engine.feed(
            &b"INFO worker\n".repeat(n),
            Duration::from_secs((2 * i + 1) as u64),
        );
    }
    let mut worker = engine.snapshot(Duration::from_secs(60), State::Following, Some(0));
    worker.observed_at_unix_seconds = data.at_ms as f64 / 1000.;
    let mut f = Frame::new("fixture".into(), data.at_ms);
    for snapshot in [api(), worker] {
        f.push(Row::log(
            snapshot.source.clone(),
            snapshot.source.clone(),
            &PublishedSnapshot {
                generation: 1,
                snapshot,
            },
            data.at_ms,
        ));
    }
    let batch = batch();
    #[cfg(feature = "web")]
    {
        f.activity = Some(super::frame::ActivityPin {
            as_of: batch.sequence,
            since_ms: batch.since_ms,
            partial: batch.partial,
            tool_status: "receiving",
        });
    }
    f.rows.extend(batch.project(data.at_ms).rows);
    f
}

#[test]
fn failure_requires_same_execution_and_strict_ordering() {
    let mut b = batch();
    let now = data().at_ms;
    let f = four();
    let server = &f.rows[3];
    assert_eq!(server.status, "Recovered");
    assert!(server.notes[0].details.iter().any(|s| s.contains("18s")));
    assert_eq!(server.marks[15].errors, 1);
    b.items.last_mut().unwrap().occurred_ms = Some(now - 30_000);
    assert_eq!(b.project(now).rows[1].status, "Unknown");
    b.items.pop();
    assert_eq!(b.project(now).rows[1].status, "Unresolved");
    b.items.last_mut().unwrap().scope_ref = None;
    assert_ne!(b.project(now).rows[1].status, "Recovered");
}

#[test]
fn receipt_cohorts_separate_late_results_and_deduplicate_revised_calls() {
    let mut b = batch();
    let now = data().at_ms;
    b.items[0].historical = true;
    b.items[1].received_ms = now - 90_000;
    b.items[7].tool_error = Some(true);
    b.items[7].occurred_ms = Some(0);
    b.items.push(b.items[7].clone());
    let f = b.project(now);
    assert!(
        !serde_json::to_string(&f)
            .unwrap()
            .contains("secret command")
    );
    let calls = &f.rows[0];
    assert!(matches!(
        calls.measure,
        super::frame::Measure::Calls {
            calls: 6,
            results: 7,
            failed: 1
        }
    ));
    assert!(calls.notes[0].details.iter().any(|s| s == "Process exit 1"));
    assert!(calls.notes[0].details[0].contains("Completed"));
    assert!(matches!(
        b.project(now + 61_000).rows[0].measure,
        super::frame::Measure::Calls {
            calls: 0,
            results: 0,
            failed: 0
        }
    ));
}

#[test]
fn in_flight_calls_and_missing_coverage_stay_distinct() {
    let mut b = batch();
    b.items.truncate(1);
    let i = &mut b.items[0];
    i.completion_observed = false;
    i.terminal_received_ms = None;
    i.execution_success = None;
    i.gap_observed = true;
    i.facts = Some(Facts::Tool {
        call_id: 1,
        correlated: true,
        status: Status::Running,
        terminal_phase: None,
    });
    let f = b.project(data().at_ms);
    let calls = &f.rows[0];
    assert_eq!(calls.status, "Pending");
    assert!(calls.partial);
    assert_eq!(calls.context[0], "1 call · 0 results · 0 failed");
    assert_eq!(calls.context[1], "1 pending · 0 unknown");
}
