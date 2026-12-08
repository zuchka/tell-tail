//! Receipt-time evidence across a complete filtered view, before cursor paging.
use super::{
    Store,
    query::{Filter, Row, WatchClock},
};
use crate::activity::{
    model::{Category, Item, Severity},
    reliability::{
        mcp::{Recovery, servers},
        tool_verdict,
    },
};
use serde::Serialize;
use std::collections::HashMap;

#[derive(Serialize)]
pub struct WatchDetail {
    #[serde(flatten)]
    item: Item,
    watch_ms: i64,
    result_receipt: bool,
    reliability_verdict: Option<crate::activity::reliability::ToolVerdict>,
    nearby: Vec<Row>,
}

impl Store {
    /// Look on both sides of the selected receipt, including other pages.
    /// Matching the filter again keeps follow-up reads in the same scope.
    pub fn watch_detail(
        &self,
        filter: &Filter,
        at: u64,
        id: u64,
    ) -> Result<WatchDetail, &'static str> {
        let clock = filter.watch.ok_or("Missing Watch clock")?;
        let all = self.view(at)?;
        let mut item = all
            .iter()
            .copied()
            .find(|i| i.id == id && filter.matches(i))
            .ok_or("Activity item unavailable in this view")?
            .clone();
        let watch_ms = item.watch_receipt(clock.at_ms);
        let distance = |i: &Item| watch_ms.abs_diff(i.watch_receipt(clock.at_ms));
        let mut peers: Vec<_> = all
            .into_iter()
            .filter(|i| {
                i.id != id
                    && i.category == item.category
                    && distance(i) <= 5000
                    && filter.matches(i)
            })
            .collect();
        peers.sort_unstable_by_key(|i| (distance(i), i.ordinal.abs_diff(item.ordinal), i.id));
        let nearby = peers
            .into_iter()
            .take(2)
            .map(|i| Row::for_watch(i, clock))
            .collect();
        let reliability_verdict = tool_verdict(&item);
        // Preserve the authorized verdict without shipping inspection context.
        item.inspection = None;
        let result_receipt = item.watch_result(clock.at_ms).is_some();
        Ok(WatchDetail {
            item,
            watch_ms,
            result_receipt,
            reliability_verdict,
            nearby,
        })
    }
}

#[derive(Default, Serialize)]
pub struct Mark {
    count: usize,
    failure: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    recovery: Option<Witness>,
}

#[derive(Serialize)]
struct Witness {
    failure: String,
    ready: String,
}

pub(super) fn strip(all: &[&Item], matches: &[&Item], clock: WatchClock, start: i64) -> [Mark; 30] {
    let mut marks: [Mark; 30] = Default::default();
    let mut positions = HashMap::new();
    for &item in matches {
        let Some(delta) = item.watch_receipt(clock.at_ms).checked_sub(start) else {
            continue;
        };
        if !(0..60_000).contains(&delta) {
            continue;
        }
        let pos = (delta / 2000) as usize;
        let mark = &mut marks[pos];
        mark.count += 1;
        mark.failure |= match item.category {
            Category::Tools => tool_verdict(item).is_some_and(|v| {
                v.execution == Some(false) || v.tool_error == Some(true) || v.nonzero_exit.is_some()
            }),
            Category::Mcp => item.severity == Severity::Error,
            // An app-wide close or log warning supplies no execution verdict.
            _ => false,
        };
        if item.category == Category::Mcp {
            positions.insert(item.id, pos);
        }
    }
    if positions.is_empty() {
        return marks;
    }
    // A text filter must never hide a later failure and manufacture a recovery.
    let metrics = servers(all.iter().copied().filter(|i| {
        i.received_ms <= clock.at_ms
            && (clock.demo || !i.historical && i.client != "synthetic_replay")
    }));
    for group in metrics.groups.values() {
        let Recovery::Ready(ready) = group.recovery else {
            continue;
        };
        let Some(&pos) = positions.get(&ready) else {
            continue;
        };
        if let Some(failure) = group.failures.iter().find(|id| positions.contains_key(id)) {
            marks[pos].recovery = Some(Witness {
                failure: failure.to_string(),
                ready: ready.to_string(),
            });
        }
    }
    marks
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::activity::store::{Store, query::Filter};

    #[test]
    fn nearby_uses_filtered_receipts_across_pages_without_private_inputs() {
        let mut s = Store::default();
        let mut item = crate::monitor::fixture::batch().items.pop().unwrap();
        item.subject = "docs".into();
        item.received_ms = 40_000;
        let id = s.accept("selected".into(), item.clone()).unwrap();
        for n in 0..120 {
            let mut unrelated = Item::observation(Category::Connections, "close", "Closed");
            unrelated.received_ms = 40_001;
            s.accept(n.to_string(), unrelated).unwrap();
        }
        for (n, ms) in [35_000, 45_000, 45_001, 40_000, 40_001]
            .into_iter()
            .enumerate()
        {
            let mut peer = item.clone();
            peer.received_ms = ms;
            peer.occurred_ms = None;
            peer.diagnostic = n == 3;
            if n == 4 {
                peer.subject = "other".into();
                peer.server = Some("other".into());
            }
            s.accept(format!("peer-{n}"), peer).unwrap();
        }
        let f = Filter {
            watch: Some(WatchClock {
                at_ms: 70_000,
                demo: false,
            }),
            search: "docs".into(),
            ..Default::default()
        };
        let at = s.sequence;
        s.accept("later".into(), item).unwrap();
        let detail = s.watch_detail(&f, at, id).unwrap();
        assert_eq!(
            detail.nearby.iter().map(|r| r.watch_ms).collect::<Vec<_>>(),
            [Some(35_000), Some(45_000)]
        );
        let tool = crate::monitor::fixture::batch().items[7].clone();
        let id = s.accept("tool".into(), tool).unwrap();
        assert!(s.watch_detail(&f, s.sequence, id).is_err());
        let detail = s
            .watch_detail(
                &Filter {
                    search: String::new(),
                    ..f
                },
                s.sequence,
                id,
            )
            .unwrap();
        assert!(detail.item.inspection.is_none());
        assert_eq!(detail.reliability_verdict.unwrap().nonzero_exit, Some(1));
    }

    #[test]
    fn a_tied_ready_or_a_filtered_out_failure_supplies_no_recovery_cue() {
        let mut b = crate::monitor::fixture::batch();
        let clock = WatchClock {
            at_ms: b.since_ms + 60_000,
            demo: false,
        };
        {
            let all: Vec<_> = b.items.iter().collect();
            assert!(
                strip(&all, &all[9..], clock, b.since_ms)
                    .iter()
                    .all(|m| m.recovery.is_none())
            );
        }
        b.items[10].occurred_ms = b.items[8].occurred_ms;
        let all: Vec<_> = b.items.iter().collect();
        assert!(
            strip(&all, &all, clock, b.since_ms)
                .iter()
                .all(|m| m.recovery.is_none())
        );
    }

    #[test]
    fn filtered_marks_use_both_witnesses_and_every_page() {
        let b = crate::monitor::fixture::batch();
        let end = b.since_ms + 60_000;
        let mut s = Store::default();
        for item in b.items {
            s.accept(item.id.to_string(), item).unwrap();
        }
        for n in 0..130 {
            let mut i = Item::observation(Category::Connections, "close", "Closed");
            i.received_ms = end - 1;
            i.severity = Severity::Warning;
            s.accept(format!("close-{n}"), i).unwrap();
        }
        let f = Filter {
            watch: Some(WatchClock {
                at_ms: end,
                demo: false,
            }),
            since_ms: Some(b.since_ms),
            until_ms: Some(end),
            ..Default::default()
        };
        let first = s.page(&f, s.sequence, None).unwrap();
        let second = s
            .page(&f, s.sequence, first.next_cursor.as_deref())
            .unwrap();
        let marks = first.strip.unwrap();
        assert_eq!(
            serde_json::to_value(&marks).unwrap(),
            serde_json::to_value(second.strip).unwrap()
        );
        assert_eq!(marks.iter().map(|m| m.count).sum::<usize>(), first.matched);
        assert!(marks.iter().any(|m| m.failure));
        assert!(marks[21].recovery.is_none());
        let witness = marks[24].recovery.as_ref().unwrap();
        assert_eq!((&*witness.failure, &*witness.ready), ("9", "11"));
        let connections = Filter {
            category: Some(Category::Connections),
            ..f.clone()
        };
        let last = s
            .page(&connections, s.sequence, None)
            .unwrap()
            .strip
            .unwrap();
        assert_eq!(last[29].count, 130);
        assert!(!last[29].failure);
        let retained = Filter {
            since_ms: None,
            until_ms: None,
            ..f
        };
        assert!(s.page(&retained, s.sequence, None).unwrap().strip.is_none());
    }
}
