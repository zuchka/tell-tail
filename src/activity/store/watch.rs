//! Receipt-time evidence across a complete filtered view, before cursor paging.
use super::query::WatchClock;
use crate::activity::{
    model::{Category, Item, Severity},
    reliability::{
        mcp::{Recovery, servers},
        tool_verdict,
    },
};
use serde::Serialize;
use std::collections::HashMap;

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
