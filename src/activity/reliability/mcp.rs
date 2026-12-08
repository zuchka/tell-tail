//! A recovery witness belongs to the same verified client, server and execution.
use super::{Facts, Item, Members};
use crate::mcp::model::{Kind, Reason};
use std::collections::BTreeMap;

pub struct FailureGroup {
    pub failures: Vec<u64>,
    pub recovery: Recovery,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Recovery {
    Indeterminate,
    NoReadyObserved,
    Ready(u64),
}

#[derive(Hash, PartialEq, Eq)]
struct GroupKey<'a> {
    client: &'a str,
    adapter: &'a str,
    server: Option<&'a str>,
    scope: Option<&'a str>,
    unscoped_id: Option<u64>,
    phase: &'a str,
    kind: Kind,
    reason: Option<Reason>,
}

pub struct ServerMetrics {
    pub members: Members,
    pub tied_ready: bool,
    // Group IDs are the smallest retained failure item ID in the frozen cohort.
    pub groups: BTreeMap<u64, FailureGroup>,
}

#[derive(Clone, Copy, PartialEq)]
pub enum ReadyOrder {
    Later,
    // Reproduce the membership of previously saved incidents on read only.
    LegacyAtOrAfter,
}

pub fn servers<'a>(items: impl IntoIterator<Item = &'a Item>) -> ServerMetrics {
    ordered_servers(items, ReadyOrder::Later)
}

pub(super) fn ordered_servers<'a>(
    items: impl IntoIterator<Item = &'a Item>,
    order: ReadyOrder,
) -> ServerMetrics {
    let mut members = Members::new(&[
        "observations",
        "ready",
        "failures",
        "startup_failed",
        "discovery_failed",
        "diagnostic_failed",
        "unexpected_close",
        "groups",
        "recovered",
        "no_ready",
        "indeterminate",
    ]);
    let mut failures = std::collections::HashMap::<GroupKey, Vec<&Item>>::new();
    let mut ready = BTreeMap::<_, Vec<(i64, u64)>>::new();
    for i in items {
        let Some(Facts::Mcp {
            kind,
            phase,
            reason,
            ..
        }) = i.facts
        else {
            continue;
        };
        members.add("observations", i.id);
        if kind == Kind::Ready {
            members.add("ready", i.id);
            if let (Some(scope), Some(time)) = (i.scope_ref.as_deref(), i.occurred_ms) {
                ready
                    .entry((i.client, i.adapter, i.server.as_deref(), scope))
                    .or_default()
                    .push((time, i.id));
            }
        }
        let subtype = match kind {
            Kind::Failed => "startup_failed",
            Kind::DiscoveryFailed => "discovery_failed",
            Kind::DiagnosticFailed => "diagnostic_failed",
            Kind::UnexpectedClose => "unexpected_close",
            _ => continue,
        };
        members.add("failures", i.id);
        members.add(subtype, i.id);
        let scope = i.scope_ref.as_deref();
        failures
            .entry(GroupKey {
                client: i.client,
                adapter: i.adapter,
                server: i.server.as_deref(),
                scope,
                unscoped_id: scope.is_none().then_some(i.id),
                phase,
                kind,
                reason,
            })
            .or_default()
            .push(i);
    }
    for times in ready.values_mut() {
        times.sort_unstable();
    }
    let mut groups = BTreeMap::new();
    let mut tied_ready = false;
    for (key, rows) in failures {
        let recovery = match key.scope {
            Some(scope)
                if matches!(key.kind, Kind::Failed | Kind::UnexpectedClose)
                    && rows.iter().all(|r| r.occurred_ms.is_some()) =>
            {
                let latest = rows
                    .iter()
                    .filter_map(|r| r.occurred_ms)
                    .max()
                    .expect("nonempty failure group");
                let times = ready
                    .get(&(key.client, key.adapter, key.server, scope))
                    .map(Vec::as_slice)
                    .unwrap_or_default();
                let candidates = &times[times.partition_point(|(t, _)| *t < latest)..];
                let tied = candidates.first().is_some_and(|&(t, _)| t == latest);
                tied_ready |= tied;
                match candidates
                    .iter()
                    .find(|&&(t, _)| t > latest || order == ReadyOrder::LegacyAtOrAfter)
                {
                    Some(&(_, id)) => Recovery::Ready(id),
                    None if tied => Recovery::Indeterminate,
                    None => Recovery::NoReadyObserved,
                }
            }
            _ => Recovery::Indeterminate,
        };
        let mut ids: Vec<_> = rows.iter().map(|r| r.id).collect();
        ids.sort_unstable();
        groups.insert(
            ids[0],
            FailureGroup {
                failures: ids,
                recovery,
            },
        );
    }
    for (&id, g) in &groups {
        members.add("groups", id);
        members.add(
            match g.recovery {
                Recovery::Ready(_) => "recovered",
                Recovery::NoReadyObserved => "no_ready",
                Recovery::Indeterminate => "indeterminate",
            },
            id,
        );
    }
    ServerMetrics {
        members,
        groups,
        tied_ready,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::activity::model::Category;

    fn event(id: u64, kind: Kind, scope: Option<&str>, time: Option<i64>) -> Item {
        let mut i = Item::observation(Category::Mcp, "test", "test");
        i.id = id;
        i.server = Some("docs-service".into());
        i.occurred_ms = time;
        i.scope_ref = scope.map(str::to_owned);
        i.facts = Some(Facts::Mcp {
            event_id: id,
            kind,
            phase: kind.phase(),
            reason: kind.is_failure().then_some(Reason::Timeout),
        });
        i
    }
    #[test]
    fn tied_ready_is_indeterminate_until_a_later_witness_arrives() {
        let mut rows = vec![
            event(1, Kind::Failed, Some("A"), Some(10)),
            event(2, Kind::Ready, Some("A"), Some(10)),
        ];
        assert_eq!(servers(&rows).groups[&1].recovery, Recovery::Indeterminate);
        rows.push(event(3, Kind::Ready, Some("A"), Some(11)));
        assert_eq!(servers(&rows).groups[&1].recovery, Recovery::Ready(3));
        let old = ordered_servers(&rows, ReadyOrder::LegacyAtOrAfter);
        assert_eq!(old.groups[&1].recovery, Recovery::Ready(2));
    }
    #[test]
    fn recovery_selects_first_qualifying_witness_in_the_exact_scope() {
        let mut rows = vec![
            event(1, Kind::Failed, Some("A"), Some(10)),
            event(2, Kind::Ready, Some("B"), Some(12)),
            event(3, Kind::Ready, Some("A"), Some(20)),
            event(4, Kind::DiscoveryFailed, None, None),
        ];
        let m = servers(&rows);
        assert_eq!(m.members.get("failures"), Some(&[1, 4][..]));
        assert_eq!(m.members.get("groups"), Some(&[1, 4][..]));
        assert_eq!(m.members.get("ready"), Some(&[2, 3][..]));
        assert_eq!(m.members.get("recovered"), Some(&[1][..]));
        assert_eq!(m.groups[&1].recovery, Recovery::Ready(3));
        assert_eq!(m.groups[&4].recovery, Recovery::Indeterminate);
        rows.push(event(5, Kind::Failed, Some("A"), Some(21)));
        let reopened = servers(&rows);
        assert_eq!(reopened.groups[&1].failures, [1, 5]);
        assert_eq!(reopened.groups[&1].recovery, Recovery::NoReadyObserved);
        rows.push(event(6, Kind::Ready, Some("A"), Some(30)));
        rows.push(event(7, Kind::Ready, Some("A"), Some(22)));
        assert_eq!(servers(&rows).groups[&1].recovery, Recovery::Ready(7));
        rows.push(event(8, Kind::Failed, Some("A"), None));
        assert_eq!(servers(&rows).groups[&1].recovery, Recovery::Indeterminate);
    }
}
