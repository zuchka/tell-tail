//! Highlights refer only to members of the frozen selection.
use super::{
    Item, Members,
    mcp::{FailureGroup, Recovery, servers},
    tools,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub struct Metrics {
    pub members: Members,
    pub issues: BTreeMap<u64, FailureGroup>,
}
impl Metrics {
    pub fn new(mcp: bool, rows: &[&Item]) -> Self {
        if mcp {
            let m = servers(rows.iter().copied());
            Self {
                members: m.members,
                issues: m.groups,
            }
        } else {
            Self {
                members: tools(rows.iter().copied()),
                issues: BTreeMap::new(),
            }
        }
    }
    pub fn highlights(&self, rows: &[&Item], receipt: bool) -> Highlights {
        let index: BTreeMap<_, _> = rows.iter().map(|i| (i.id, *i)).collect();
        let clock = |i: &Item| {
            if receipt {
                Some(i.received_ms)
            } else {
                i.occurred_ms
            }
        };
        let failures = self
            .members
            .get("reported_failure")
            .or_else(|| self.members.get("failures"))
            .unwrap_or_default();
        let first_failure = failures
            .iter()
            .filter_map(|id| Some((clock(index[id])?, *id)))
            .min()
            .map(|(_, id)| id);
        let undated_failure = failures
            .iter()
            .copied()
            .filter(|id| clock(index[id]).is_none())
            .min();
        // The timed selector orders by (duration, id), including ties.
        let slowest = self.members.get("timed").and_then(|v| v.last()).copied();
        let gaps = rows.iter().filter(|i| i.gap_observed);
        let first_gap = gaps
            .clone()
            .filter_map(|i| Some((i.gap_observed_ms?, i.id)))
            .min()
            .map(|(_, id)| id);
        let undated_gap = gaps
            .filter(|i| i.gap_observed_ms.is_none())
            .map(|i| i.id)
            .min();
        let recovery = self
            .issues
            .iter()
            .filter_map(|(&group, g)| {
                let Recovery::Ready(ready) = g.recovery else {
                    return None;
                };
                Some((index[&ready].occurred_ms?, ready, group))
            })
            .min()
            .map(|(_, ready, group)| RecoveryWitness { group, ready });
        Highlights {
            first_failure,
            undated_failure,
            slowest,
            first_gap,
            undated_gap,
            recovery,
        }
    }
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Highlights {
    pub first_failure: Option<u64>,
    pub undated_failure: Option<u64>,
    pub slowest: Option<u64>,
    pub first_gap: Option<u64>,
    pub undated_gap: Option<u64>,
    pub recovery: Option<RecoveryWitness>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecoveryWitness {
    pub group: u64,
    pub ready: u64,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        activity::model::{Category, Facts},
        tool_trace::model::{Phase, Status},
    };
    #[test]
    fn clocks_ties_conflicts_and_missing_gap_times() {
        let rows: Vec<_> = [
            (3, None, 10, Some(4)),
            (2, Some(3), 1, None),
            (8, Some(1), 0, None),
        ]
        .into_iter()
        .map(|(id, time, receipt, gap)| {
            let mut i = Item::observation(Category::Tools, "tool_call", "test");
            i.id = id;
            i.occurred_ms = time;
            i.received_ms = receipt;
            i.duration_ms = Some(20);
            i.duration_basis = Some("source_reported");
            i.completion_observed = true;
            i.execution_success = Some(false);
            i.gap_observed = id != 8;
            i.gap_observed_ms = gap;
            i.facts = Some(Facts::Tool {
                call_id: id,
                correlated: true,
                status: if id == 8 {
                    Status::Conflict
                } else {
                    Status::Failed
                },
                terminal_phase: Some(Phase::Failed),
            });
            i
        })
        .collect();
        let refs = rows.iter().collect::<Vec<_>>();
        let m = Metrics::new(false, &refs);
        let h = m.highlights(&refs, false);
        assert_eq!(
            (
                h.first_failure,
                h.undated_failure,
                h.slowest,
                h.first_gap,
                h.undated_gap
            ),
            (Some(2), Some(3), Some(3), Some(3), Some(2))
        );
        assert_eq!(m.highlights(&refs, true).undated_failure, None);
    }
}
