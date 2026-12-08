//! Project accepted domain observations, never raw lines or invocation inputs.
use super::frame::{Cue, Frame, MAX_NOTES, Measure, Note, Row};
#[cfg(feature = "web")]
use super::frame::{Investigation, RunEvidence};
use crate::tool_trace::{agent::Agent, model::Status};
use crate::{
    activity::{
        model::{Facts, Item},
        reliability::{
            self,
            mcp::{Recovery, servers},
        },
    },
    mcp::model::Kind,
};
use std::collections::{BTreeMap, HashMap, HashSet};

pub struct Batch {
    pub epoch: String,
    pub sequence: u64,
    pub since_ms: i64,
    pub partial: bool,
    pub demo: bool,
    pub items: Vec<Item>,
}

fn position(at: i64, received: i64) -> Option<usize> {
    let delta = received.checked_sub(at / 1000 * 1000 - 60_000)?;
    (0..60_000)
        .contains(&delta)
        .then_some((delta / 2000) as usize)
}

impl Batch {
    fn row(&self, key: String, label: String, at: i64) -> Row {
        let mut row = Row::empty(key, label, "Waiting", at);
        row.revision = self.epoch.clone();
        row.generation = self.sequence;
        row.partial = self.partial;
        for (i, mark) in row.marks.iter_mut().enumerate() {
            let end = at / 1000 * 1000 - 58_000 + i as i64 * 2000;
            mark.seconds = ((end - self.since_ms).clamp(0, 2000) / 1000) as u8;
        }
        row
    }

    pub fn project(&self, at: i64) -> Frame {
        let mut f = Frame::new(self.epoch.clone(), at);
        f.demo = self.demo;
        let mut agents = BTreeMap::<Agent, BTreeMap<u64, &Item>>::new();
        let mut groups = BTreeMap::<_, Vec<_>>::new();
        for i in &self.items {
            if (i.historical && !self.demo) || i.received_ms > at {
                continue;
            }
            match i.facts {
                Some(Facts::Tool { call_id, .. }) => {
                    let calls = agents
                        .entry(i.origin.unwrap_or_default().agent)
                        .or_default();
                    if calls
                        .get(&call_id)
                        .is_none_or(|old: &&Item| old.revision < i.revision)
                    {
                        calls.insert(call_id, i);
                    }
                }
                Some(Facts::Mcp { .. }) => {
                    let server = i.server.as_deref().unwrap_or("unknown");
                    groups
                        .entry((i.client, i.adapter, server))
                        .or_default()
                        .push(i);
                }
                _ => (),
            }
        }
        for (agent, calls) in agents {
            f.push(self.tools(agent, calls.into_values().collect(), at));
        }
        for ((client, adapter, server), events) in groups {
            let key = format!("mcp:{client}:{adapter}:{server}");
            f.push(self.server(key, server, events, at));
        }
        f
    }

    fn tools(&self, agent: Agent, mut items: Vec<&Item>, at: i64) -> Row {
        let mut row = self.row(agent.key().into(), agent.label().into(), at);
        let receipt = |i: &&Item| i.watch_receipt(at);
        items.sort_by_key(|i| std::cmp::Reverse((receipt(i), i.id)));
        row.last_ms = items.first().map(receipt);
        let members = reliability::tools(items.iter().copied());
        let failures: HashSet<_> = members
            .get("reported_failure")
            .unwrap()
            .iter()
            .copied()
            .collect();
        let (mut calls, mut results, mut failed, mut unknown, mut pending) = (0, 0, 0, 0, 0);
        let (mut denied, mut cancelled) = (0, 0);
        for i in items {
            let Some(Facts::Tool {
                correlated, status, ..
            }) = i.facts
            else {
                continue;
            };
            let first = position(at, i.received_ms);
            let terminal = i
                .terminal_received_ms
                .or_else(|| i.completion_observed.then_some(i.received_ms));
            let result = terminal.and_then(|t| position(at, t));
            let timestamp = receipt(&i);
            if first.is_none() && result.is_none() && timestamp < at / 1000 * 1000 {
                continue;
            }
            if !correlated {
                unknown += 1;
                continue;
            }
            calls += usize::from(first.is_some());
            let failure = failures.contains(&i.id);
            if let Some(n) = result {
                results += 1;
                failed += usize::from(failure);
                denied += usize::from(status == Status::Denied);
                cancelled += usize::from(status == Status::Cancelled);
                row.marks[n].records += 1;
                row.marks[n].errors += u64::from(failure);
            } else if terminal.is_none() {
                pending += 1;
            }
            let verdict = reliability::tool_verdict(i).unwrap();
            row.partial |= i.gap_observed;
            if terminal.is_some()
                && !matches!(status, Status::Denied | Status::Cancelled)
                && verdict.execution.is_none()
                && verdict.tool_error.is_none()
                && !failure
            {
                unknown += 1;
            }
            if row.notes.len() < MAX_NOTES {
                let mut details = vec![
                    format!(
                        "Host {status:?} · call #{} · {}",
                        i.id,
                        i.duration_ms
                            .map_or_else(|| "Duration unknown".into(), |ms| format!("{ms} ms"))
                    ),
                    format!(
                        "Execution {} · tool error {}",
                        known(verdict.execution),
                        known(verdict.tool_error)
                    ),
                    format!("First receipt {}", crate::mcp::time::utc(i.received_ms)),
                ];
                if matches!(
                    i.facts,
                    Some(Facts::Tool {
                        terminal_phase: Some(crate::tool_trace::model::Phase::TimedOut),
                        ..
                    })
                ) {
                    details.push("Tool timed out".into())
                }
                if let Some(code) = verdict.nonzero_exit {
                    details.push(format!("Process exit {code}"));
                }
                if first.is_none() {
                    details.push("First receipt outside strip".into());
                }
                if i.gap_observed {
                    details.push("Missing observations".into());
                }
                row.notes.push(Note {
                    #[cfg(feature = "web")]
                    investigation: Some(Box::new(Investigation::Tool {
                        plugin: i.plugin.clone(),
                        host: status,
                        verdict,
                        first_ms: i.received_ms,
                        result_ms: terminal,
                        duration_ms: i.duration_ms.map(|n| n.to_string()),
                        duration_basis: i.duration_basis,
                        start_observed: i.start_observed,
                        gap: i.gap_observed,
                        scope: i.scope_ref.clone(),
                    })),
                    id: i.id,
                    mark: result,
                    received_ms: Some(timestamp),
                    title: i.subject.clone(),
                    details,
                    fatal: false,
                    truncated: false,
                    failed: failure,
                });
            }
        }
        row.status = if failed > 0 {
            format!("{failed} failed")
        } else if denied > 0 {
            format!("{denied} denied")
        } else if cancelled > 0 {
            format!("{cancelled} cancelled")
        } else if unknown > 0 {
            "Unknown".into()
        } else if pending > 0 {
            "Pending".into()
        } else if results == 0 {
            "No results".into()
        } else {
            "Completed".into()
        };
        row.measure = Measure::Calls {
            calls,
            results,
            failed,
        };
        row.context = vec![
            format!(
                "{} · {} · {failed} failed",
                quantity(calls, "call"),
                quantity(results, "result")
            ),
            format!("{pending} pending · {unknown} unknown"),
            "Bars count received results".into(),
        ];
        if denied + cancelled > 0 {
            row.context
                .push(format!("{denied} denied · {cancelled} cancelled"));
        }
        row
    }

    fn server(&self, key: String, server: &str, mut events: Vec<&Item>, at: i64) -> Row {
        let mut row = self.row(key, format!("{server} MCP"), at);
        events.sort_by_key(|i| std::cmp::Reverse((i.received_ms, i.id)));
        row.last_ms = events.first().map(|i| i.received_ms);
        let metrics = servers(events.iter().copied());
        let index: HashMap<_, _> = events.iter().map(|i| (i.id, *i)).collect();
        let mut witnesses = HashMap::new();
        #[cfg(feature = "web")]
        let mut outcomes = HashMap::new();
        let mut unresolved = false;
        let mut uncertain = false;
        let mut failed_scopes = HashSet::new();
        for group in metrics.groups.values() {
            let last = group
                .failures
                .iter()
                .map(|id| index[id])
                .max_by_key(|i| i.occurred_ms)
                .unwrap();
            if let Some(scope) = &last.scope_ref {
                failed_scopes.insert(scope);
            }
            let _recovery = match group.recovery {
                Recovery::Ready(id)
                    if index[&id].occurred_ms > last.occurred_ms
                        && last.server.is_some()
                        && server != "unknown-server" =>
                {
                    witnesses.insert(id, last);
                    Recovery::Ready(id)
                }
                Recovery::NoReadyObserved => {
                    unresolved = true;
                    Recovery::NoReadyObserved
                }
                _ => {
                    uncertain = true;
                    Recovery::Indeterminate
                }
            };
            // Report the collector's group decision on both sides of a match,
            // even if one end falls outside the bounded preview list.
            #[cfg(feature = "web")]
            for id in &group.failures {
                outcomes.insert(*id, (last, _recovery));
            }
        }
        let mut count = 0;
        let mut ready = false;
        let mut recovered = false;
        for (rank, i) in events.into_iter().enumerate() {
            let Some(Facts::Mcp {
                kind,
                phase,
                reason: _reason,
                ..
            }) = i.facts
            else {
                continue;
            };
            let failure = kind.is_failure();
            let witness = witnesses.get(&i.id);
            let other = kind == Kind::Ready
                && !failed_scopes.is_empty()
                && i.scope_ref
                    .as_ref()
                    .is_some_and(|s| !failed_scopes.contains(s));
            if rank == 0 {
                ready = kind == Kind::Ready;
            }
            if let Some(n) = position(at, i.received_ms) {
                count += 1;
                row.marks[n].records += 1;
                row.marks[n].errors += u64::from(failure);
                if witness.is_some() {
                    row.cues[n] = Cue::Recovery;
                    recovered = true;
                } else if other && row.cues[n] == Cue::None {
                    row.cues[n] = Cue::OtherRun;
                }
            }
            if row.notes.len() < MAX_NOTES {
                let mut details = vec![
                    format!("{phase} · event #{}", i.id),
                    format!("Client {}", i.client),
                    format!("Run {}", i.scope_ref.as_deref().unwrap_or("unknown")),
                ];
                if let Some(prior) = witness {
                    let delta = i
                        .occurred_ms
                        .unwrap()
                        .saturating_sub(prior.occurred_ms.unwrap());
                    details.push(format!(
                        "Recovered after {}s · same run #{}",
                        delta / 1000,
                        prior.id
                    ));
                } else if other {
                    details.push("Other run · no recovery evidence".into());
                }
                row.notes.push(Note {
                    #[cfg(feature = "web")]
                    investigation: Some(Box::new(Investigation::Server {
                        client: i.client,
                        scope: i.scope_ref.clone(),
                        occurred_ms: i.occurred_ms,
                        event: kind.label(),
                        reason: _reason.map(|r| r.label()),
                        advice: _reason.map(|r| r.advice()),
                        recovery: match outcomes.get(&i.id) {
                            Some((failed, Recovery::Ready(id))) => Some(matched(failed, index[id])),
                            Some((_, Recovery::NoReadyObserved)) => Some(RunEvidence::Unresolved),
                            Some((_, Recovery::Indeterminate)) => Some(RunEvidence::Indeterminate),
                            None if other => Some(RunEvidence::OtherRun),
                            None => witness.map(|failed| matched(failed, i)),
                        },
                    })),
                    id: i.id,
                    mark: position(at, i.received_ms),
                    received_ms: Some(i.received_ms),
                    title: format!("{server} · {kind:?}"),
                    details,
                    fatal: false,
                    truncated: false,
                    failed: failure,
                });
            }
        }
        recovered &= !unresolved && !uncertain && ready;
        row.status = if uncertain {
            "Unknown"
        } else if unresolved {
            "Unresolved"
        } else if recovered {
            "Recovered"
        } else if ready {
            "Observed"
        } else {
            "Last event"
        }
        .into();
        row.measure = Measure::Server {
            events: count,
            ready,
            recovered,
        };
        row.context = vec![
            format!("{} in strip · {}", quantity(count, "event"), row.status),
            "Ready is an observation, not a probe".into(),
        ];
        row
    }
}

#[cfg(feature = "web")]
fn matched(failure: &Item, ready: &Item) -> RunEvidence {
    RunEvidence::Matched {
        failure: failure.id.to_string(),
        failure_ms: failure.occurred_ms.unwrap(),
        ready: ready.id.to_string(),
        ready_ms: ready.occurred_ms.unwrap(),
    }
}

pub fn quantity(n: usize, unit: &str) -> String {
    format!("{n} {unit}{}", if n == 1 { "" } else { "s" })
}

fn known(value: Option<bool>) -> &'static str {
    match value {
        Some(true) => "yes",
        Some(false) => "no",
        None => "unknown",
    }
}

#[cfg(test)]
mod agent_tests {
    use super::*;
    use crate::tool_trace::{model::Observation, store::Store};

    #[test]
    fn same_tool_and_ids_keep_their_agent_through_watch_and_exports() {
        let mut store = Store::default();
        let mut items = vec![];
        for agent in Agent::ALL {
            let mut o = Observation::parse(br#"{"schema_version":1,"source":"x","source_epoch":"e","execution_id":"PRIVATE","call_id":"PRIVATE","tool":"read","phase":"completed"}"#).unwrap();
            o.origin.agent = agent;
            let c = store.accept(o, 1000, false).unwrap().unwrap();
            let mut item = crate::activity::project::call(&c, false);
            item.id = c.id;
            item.revision = c.revision;
            assert_eq!(item.client, agent.client());
            #[cfg(feature = "web")]
            {
                let rows = crate::incident::record::normalize(&[&item]).unwrap();
                assert_eq!(rows[0].item().unwrap().client, agent.client());
                assert!(!serde_json::to_string(&rows).unwrap().contains("PRIVATE"));
            }
            items.push(item);
        }
        let frame = Batch {
            items,
            epoch: "fixture".into(),
            sequence: 6,
            since_ms: 0,
            partial: false,
            demo: false,
        }
        .project(3000);
        assert_eq!(
            frame
                .rows
                .iter()
                .map(|r| r.key.as_str())
                .collect::<Vec<_>>(),
            Agent::ALL.map(Agent::key)
        );
        assert!(frame.rows.iter().all(|r| r.notes.len() == 1));
    }
}
