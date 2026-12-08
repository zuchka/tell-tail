use super::{super::model::*, Store};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashMap};

#[derive(Clone, Copy, Default, Hash, PartialEq, Eq)]
pub enum View {
    #[default]
    Activity,
    Tools,
    Problems,
}
#[derive(Clone, Copy, Hash)]
pub struct WatchClock {
    pub at_ms: i64,
    pub demo: bool,
}

#[derive(Clone, Default, Hash)]
pub struct Filter {
    pub watch: Option<WatchClock>,
    pub view: View,
    pub category: Option<Category>,
    pub search: String,
    pub plugin: Option<String>,
    pub server: Option<String>,
    pub source: Option<String>,
    pub client: Option<String>,
    pub scope: Option<String>,
    pub outcome: Option<String>,
    pub historical: Option<bool>,
    pub since_ms: Option<i64>,
    pub until_ms: Option<i64>,
    pub diagnostics: bool,
}
impl Filter {
    pub fn matches(&self, i: &Item) -> bool {
        let time = if let Some(clock) = self.watch {
            if self.since_ms.is_some()
                && (i.received_ms > clock.at_ms
                    || (!clock.demo && (i.historical || i.client == "synthetic_replay")))
            {
                return false;
            }
            Some(i.watch_receipt(clock.at_ms))
        } else {
            i.occurred_ms
        };
        (self.view != View::Tools || matches!(i.category, Category::Tools | Category::Mcp))
            && (self.view != View::Problems || i.severity != Severity::Info)
            && self.category.is_none_or(|c| c == i.category)
            && (self.diagnostics || !i.diagnostic)
            && self
                .plugin
                .as_ref()
                .is_none_or(|s| i.plugin.as_ref() == Some(s))
            && self
                .server
                .as_ref()
                .is_none_or(|s| i.server.as_ref() == Some(s))
            && self.source.as_ref().is_none_or(|s| i.source == s)
            && self.client.as_ref().is_none_or(|s| i.client == s)
            && self
                .scope
                .as_ref()
                .is_none_or(|s| i.scope_ref.as_ref() == Some(s))
            && self.outcome.as_ref().is_none_or(|s| i.outcome == s)
            && self.historical.is_none_or(|v| i.historical == v)
            && self.since_ms.is_none_or(|t| time.is_some_and(|v| v >= t))
            && self.until_ms.is_none_or(|t| time.is_some_and(|v| v < t))
            && (self.search.is_empty()
                || format!(
                    "{} {} {} {} {} {} {} {}",
                    i.inspection
                        .as_ref()
                        .and_then(|c| c.chat.as_deref())
                        .unwrap_or(""),
                    i.inspection
                        .as_ref()
                        .and_then(|c| c.operation.as_deref())
                        .unwrap_or(""),
                    i.summary,
                    i.subject,
                    i.plugin.as_deref().unwrap_or(""),
                    i.server.as_deref().unwrap_or(""),
                    i.method.unwrap_or(""),
                    i.scope_ref.as_deref().unwrap_or("")
                )
                .to_lowercase()
                .contains(&self.search.to_lowercase()))
    }
}

#[derive(Serialize)]
pub struct Row {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub watch_ms: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result_receipt: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inspection: Option<std::sync::Arc<crate::tool_trace::inspection::Inspection>>,
    #[serde(serialize_with = "crate::tool_trace::model::decimal")]
    pub id: u64,
    #[serde(serialize_with = "crate::tool_trace::model::decimal")]
    pub revision: u64,
    pub category: Category,
    pub severity: Severity,
    pub summary: String,
    pub subject: String,
    pub plugin: Option<String>,
    pub server: Option<String>,
    pub client: &'static str,
    pub source: &'static str,
    pub scope: &'static str,
    pub scope_ref: Option<String>,
    pub occurred_ms: Option<i64>,
    pub received_ms: i64,
    pub historical: bool,
    pub diagnostic: bool,
    pub outcome: &'static str,
    pub duration_ms: Option<u64>,
}
impl From<&Item> for Row {
    fn from(i: &Item) -> Self {
        Self {
            watch_ms: None,
            result_receipt: None,
            inspection: i.inspection.clone(),
            id: i.id,
            revision: i.revision,
            category: i.category,
            severity: i.severity,
            summary: i.summary.clone(),
            subject: i.subject.clone(),
            plugin: i.plugin.clone(),
            server: i.server.clone(),
            client: i.client,
            source: i.source,
            scope: i.scope,
            scope_ref: i.scope_ref.clone(),
            occurred_ms: i.occurred_ms,
            received_ms: i.received_ms,
            historical: i.historical,
            diagnostic: i.diagnostic,
            outcome: i.outcome,
            duration_ms: i.duration_ms,
        }
    }
}
impl Row {
    pub(super) fn for_watch(item: &Item, clock: WatchClock) -> Self {
        let mut row = Self::from(item);
        row.watch_ms = Some(item.watch_receipt(clock.at_ms));
        row.result_receipt = Some(item.watch_result(clock.at_ms).is_some());
        row.inspection = None;
        row
    }
}
#[derive(Serialize)]
pub struct Facets {
    pub plugins: Vec<String>,
    pub servers: Vec<String>,
}
#[derive(Serialize)]
pub struct Page {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub strip: Option<[super::watch::Mark; 30]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retained: Option<usize>,
    pub schema_version: u32,
    pub collector_epoch: String,
    #[serde(serialize_with = "crate::tool_trace::model::decimal")]
    pub as_of: u64,
    pub matched: usize,
    pub diagnostics_hidden: usize,
    pub items: Vec<Row>,
    pub next_cursor: Option<String>,
    pub facets: Facets,
}
#[derive(Serialize)]
pub struct Bins {
    #[serde(serialize_with = "crate::tool_trace::model::decimal")]
    pub as_of: u64,
    pub start_ms: Option<i64>,
    pub end_ms: Option<i64>,
    pub unknown_time: usize,
    pub matched: usize,
    pub lanes: Vec<Lane>,
}
#[derive(Serialize)]
pub struct Lane {
    pub category: Category,
    pub counts: Vec<usize>,
    pub failures: Vec<usize>,
}
#[derive(Serialize)]
pub struct Problem {
    pub item: Row,
    pub id: String,
    #[serde(serialize_with = "crate::tool_trace::model::decimal")]
    pub item_id: u64,
    pub summary: String,
    pub subject: String,
    pub observations: usize,
    pub first_ms: Option<i64>,
    pub last_ms: Option<i64>,
    pub recovered_ms: Option<i64>,
    pub scope: &'static str,
    pub advice: Option<&'static str>,
}

impl Store {
    pub fn page(
        &self,
        filter: &Filter,
        as_of: u64,
        cursor: Option<&str>,
    ) -> Result<Page, &'static str> {
        let key = self.filter_key(filter);
        let before = if let Some(cursor) = cursor {
            let parts: Vec<_> = cursor.split('.').collect();
            if parts.len() != 4
                || parts[0] != self.epoch
                || parts[1] != as_of.to_string()
                || parts[3] != key
            {
                return Err("Cursor does not match this activity view");
            }
            Some(
                parts[2]
                    .parse::<u64>()
                    .map_err(|_| "Invalid activity cursor")?,
            )
        } else {
            None
        };
        let all = self.view(as_of)?;
        // Find has no provider or server pickers. Leave room for its strip
        // inside the existing response limit and omit unrelated facet names.
        let facet_items = if filter.watch.is_none() {
            all.as_slice()
        } else {
            &[]
        };
        let facets = Facets {
            plugins: facet_items
                .iter()
                .filter_map(|i| i.plugin.clone())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .take(128)
                .collect(),
            servers: facet_items
                .iter()
                .filter_map(|i| i.server.clone())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .take(128)
                .collect(),
        };
        let matches: Vec<_> = all.iter().copied().filter(|i| filter.matches(i)).collect();
        let diagnostics = Filter {
            diagnostics: true,
            ..filter.clone()
        };
        let diagnostics_hidden = if filter.diagnostics {
            0
        } else {
            all.iter()
                .filter(|i| i.diagnostic && diagnostics.matches(i))
                .count()
        };
        let mut rows = Vec::new();
        let mut bytes = 0;
        let mut last = None;
        let mut more = false;
        for i in matches
            .iter()
            .filter(|i| before.is_none_or(|b| i.ordinal < b))
        {
            let row = match filter.watch {
                Some(clock) => Row::for_watch(i, clock),
                None => Row::from(*i),
            };
            let size = serde_json::to_vec(&row)
                .map_err(|_| "Invalid activity row")?
                .len();
            if rows.len() >= 100 || bytes + size > 48 * 1024 {
                more = true;
                break;
            }
            bytes += size;
            rows.push(row);
            last = Some(i.ordinal);
        }
        Ok(Page {
            strip: filter
                .watch
                .zip(filter.since_ms)
                .map(|(clock, start)| super::watch::strip(&all, &matches, clock, start)),
            retained: filter.watch.map(|_| all.len()),
            schema_version: SCHEMA_VERSION,
            collector_epoch: self.epoch.clone(),
            as_of,
            matched: matches.len(),
            diagnostics_hidden,
            items: rows,
            next_cursor: last
                .filter(|_| more)
                .map(|last| format!("{}.{as_of}.{last}.{key}", self.epoch)),
            facets,
        })
    }
    pub fn bins(&self, filter: &Filter, as_of: u64, buckets: usize) -> Result<Bins, &'static str> {
        if !(1..=120).contains(&buckets) {
            return Err("Invalid activity bucket count");
        }
        let items: Vec<_> = self
            .view(as_of)?
            .into_iter()
            .filter(|i| filter.matches(i))
            .collect();
        let start = filter
            .since_ms
            .or_else(|| items.iter().filter_map(|i| i.occurred_ms).min());
        let end = filter.until_ms.or_else(|| {
            items
                .iter()
                .filter_map(|i| i.occurred_ms)
                .max()
                .and_then(|v| v.checked_add(1))
        });
        let mut lanes: Vec<_> = [
            Category::Tools,
            Category::Mcp,
            Category::Connections,
            Category::Desktop,
        ]
        .into_iter()
        .map(|category| Lane {
            category,
            counts: vec![0; buckets],
            failures: vec![0; buckets],
        })
        .collect();
        if let (Some(start), Some(end)) = (start, end) {
            let span = (i128::from(end) - i128::from(start)).max(1);
            for item in &items {
                if let Some(t) = item.occurred_ms {
                    let index = (((i128::from(t) - i128::from(start)).max(0) * buckets as i128)
                        / span)
                        .min((buckets - 1) as i128) as usize;
                    let lane = lanes
                        .iter_mut()
                        .find(|l| l.category == item.category)
                        .unwrap();
                    lane.counts[index] += 1;
                    lane.failures[index] += usize::from(item.severity == Severity::Error);
                }
            }
        }
        Ok(Bins {
            as_of,
            start_ms: start,
            end_ms: end,
            unknown_time: items.iter().filter(|i| i.occurred_ms.is_none()).count(),
            matched: items.len(),
            lanes,
        })
    }
    pub fn problems(&self, filter: &Filter, as_of: u64) -> Result<Vec<Problem>, &'static str> {
        use crate::activity::reliability::mcp::{Recovery, servers};

        let all = self.view(as_of)?;
        // Check the complete pinned view before filtering. A hidden later
        // failure still invalidates an earlier Ready for the same run.
        let ready_times: HashMap<_, _> = all
            .iter()
            .filter(|i| {
                matches!(
                    i.facts,
                    Some(Facts::Mcp {
                        kind: crate::mcp::model::Kind::Ready,
                        ..
                    })
                )
            })
            .filter_map(|i| Some((i.id, i.occurred_ms?)))
            .collect();
        let mut recovered = HashMap::new();
        if !ready_times.is_empty() {
            for group in servers(all.iter().copied()).groups.into_values() {
                if let Recovery::Ready(id) = group.recovery {
                    recovered.extend(
                        group
                            .failures
                            .into_iter()
                            .map(|failure| (failure, ready_times[&id])),
                    );
                }
            }
        }
        let mut groups: BTreeMap<String, Problem> = BTreeMap::new();
        for item in all
            .iter()
            .copied()
            .filter(|i| i.severity != Severity::Info && filter.matches(i))
        {
            let scope = item
                .scope_ref
                .clone()
                .unwrap_or_else(|| format!("unscoped-{}", item.id));
            let key =
                self.filter_key((item.client, &item.subject, item.kind, &item.summary, scope));
            let recovered_ms = recovered.get(&item.id).copied();
            if let Some(group) = groups.get_mut(&key) {
                // Every observation in a displayed problem needs a witness.
                group.recovered_ms = group.recovered_ms.zip(recovered_ms).map(|(a, b)| a.max(b));
                group.observations += 1;
                group.first_ms = group.first_ms.into_iter().chain(item.occurred_ms).min();
                group.last_ms = group.last_ms.into_iter().chain(item.occurred_ms).max();
            } else {
                groups.insert(
                    key.clone(),
                    Problem {
                        item: Row::from(item),
                        id: key,
                        item_id: item.id,
                        summary: item.summary.clone(),
                        subject: item.subject.clone(),
                        observations: 1,
                        first_ms: item.occurred_ms,
                        last_ms: item.occurred_ms,
                        recovered_ms,
                        scope: item.scope,
                        advice: item.advice,
                    },
                );
            }
        }
        let mut groups: Vec<_> = groups.into_values().collect();
        groups.sort_by_key(|g| std::cmp::Reverse(g.item_id));
        Ok(groups)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn watch_minute_uses_pinned_result_receipts_and_accepts_undated_events() {
        let mut s = Store::default();
        let f = Filter {
            watch: Some(WatchClock {
                at_ms: 70_500,
                demo: false,
            }),
            since_ms: Some(10_000),
            until_ms: Some(70_000),
            ..Default::default()
        };
        let mut call = Item::observation(Category::Tools, "tool", "Delayed result");
        call.occurred_ms = Some(1);
        call.received_ms = 2;
        call.terminal_received_ms = Some(10_000);
        s.accept("call".into(), call.clone()).unwrap();
        for (n, ms) in [9_999, 10_000, 69_999, 70_000, 10_001, 10_002, 10_003]
            .into_iter()
            .enumerate()
        {
            let mut event = Item::observation(Category::Connections, "close", "Closed");
            event.received_ms = ms;
            event.historical = n == 4;
            if n == 5 {
                event.client = "synthetic_replay";
            }
            event.diagnostic = n == 6;
            s.accept(n.to_string(), event).unwrap();
        }
        let pin = s.sequence;
        call.terminal_received_ms = Some(70_000);
        s.accept("call".into(), call).unwrap();
        let page = s.page(&f, pin, None).unwrap();
        assert_eq!(
            (page.matched, page.retained, page.diagnostics_hidden),
            (3, Some(8), 1)
        );
        assert_eq!(page.items[2].watch_ms, Some(10_000));
        assert_eq!(page.items[2].result_receipt, Some(true));
        assert_eq!(s.page(&f, s.sequence, None).unwrap().matched, 2);
        let source = Filter {
            watch: None,
            ..f.clone()
        };
        assert_eq!(s.page(&source, pin, None).unwrap().matched, 0);
        let retained = Filter {
            since_ms: None,
            until_ms: None,
            ..f
        };
        assert_eq!(s.page(&retained, pin, None).unwrap().matched, 7);
    }

    #[test]
    fn watch_search_and_its_cursor_cover_the_entire_filtered_snapshot() {
        let mut s = Store::default();
        for n in 0..120 {
            let mut item = Item::observation(Category::Desktop, "demo", "Event");
            if n == 0 {
                item.subject = "needle".into();
            }
            s.accept(n.to_string(), item).unwrap();
        }
        let f = Filter {
            watch: Some(WatchClock {
                at_ms: 70_000,
                demo: false,
            }),
            ..Default::default()
        };
        let page = s.page(&f, s.sequence, None).unwrap();
        let cursor = Some(page.next_cursor.as_deref().unwrap());
        assert!(s.page(&Filter::default(), s.sequence, cursor).is_err());
        let minute = Filter {
            since_ms: Some(10_000),
            until_ms: Some(70_000),
            ..f.clone()
        };
        assert!(s.page(&minute, s.sequence, cursor).is_err());
        let search = Filter {
            search: "needle".into(),
            ..f
        };
        assert_eq!(s.page(&search, s.sequence, None).unwrap().matched, 1);
    }

    #[test]
    fn filters_bins_and_paging_share_a_frozen_view() {
        let mut s = Store::default();
        for n in 0..205 {
            let mut item = Item::observation(Category::Desktop, "test", "Test event");
            item.occurred_ms = Some(n);
            item.diagnostic = n % 2 == 0;
            s.accept(n.to_string(), item).unwrap();
        }
        let f = Filter::default();
        let frozen = s.sequence;
        let first = s.page(&f, frozen, None).unwrap();
        assert_eq!(first.matched, 102);
        assert_eq!(first.diagnostics_hidden, 103);
        let second = s.page(&f, frozen, first.next_cursor.as_deref()).unwrap();
        assert_eq!(first.items.len() + second.items.len(), 102);
        assert!(
            first
                .items
                .iter()
                .all(|a| second.items.iter().all(|b| a.id != b.id))
        );
        let bins = s.bins(&f, frozen, 60).unwrap();
        assert_eq!(
            bins.lanes.iter().flat_map(|l| &l.counts).sum::<usize>(),
            102
        );
        let changed = Filter {
            search: "other".into(),
            ..f.clone()
        };
        assert!(
            s.page(&changed, frozen, first.next_cursor.as_deref())
                .is_err()
        );
        assert!(
            s.page(&f, frozen - 1, first.next_cursor.as_deref())
                .is_err()
        );
    }
    #[test]
    fn failure_groups_count_all_retained_evidence_before_response_truncation() {
        let mut s = Store::default();
        for n in 0..1100 {
            let category = if n % 2 == 0 {
                Category::Tools
            } else {
                Category::Mcp
            };
            let mut item = Item::observation(category, "failure", "Failed");
            item.severity = Severity::Error;
            s.accept(n.to_string(), item).unwrap();
        }
        assert_eq!(
            s.problems(&Filter::default(), s.sequence).unwrap().len(),
            1100
        );
    }
    #[test]
    fn recovery_requires_matching_scope_and_affirmative_evidence() {
        use crate::mcp::model::Kind;
        let facts = |kind: Kind| {
            Some(Facts::Mcp {
                event_id: 1,
                kind,
                phase: kind.phase(),
                reason: None,
            })
        };
        let mut s = Store::default();
        let mut failure = Item::observation(Category::Mcp, "mcp_startup_failed", "Startup failed");
        failure.facts = facts(Kind::Failed);
        failure.severity = Severity::Error;
        failure.scope_ref = Some("scope-a".into());
        failure.occurred_ms = Some(10);
        s.accept("failed".into(), failure.clone()).unwrap();
        let frozen = s.sequence;
        let mut ready = Item::observation(Category::Mcp, "mcp_ready", "Ready");
        ready.facts = facts(Kind::Ready);
        ready.scope_ref = Some("scope-b".into());
        ready.occurred_ms = Some(20);
        s.accept("unrelated".into(), ready.clone()).unwrap();
        assert_eq!(
            s.problems(&Filter::default(), s.sequence).unwrap()[0].recovered_ms,
            None
        );
        ready.scope_ref = Some("scope-a".into());
        ready.occurred_ms = Some(10);
        s.accept("tie".into(), ready.clone()).unwrap();
        assert_eq!(
            s.problems(&Filter::default(), s.sequence).unwrap()[0].recovered_ms,
            None
        );
        ready.occurred_ms = Some(20);
        s.accept("related".into(), ready.clone()).unwrap();
        ready.occurred_ms = Some(25);
        s.accept("again".into(), ready).unwrap();
        assert_eq!(
            s.problems(&Filter::default(), s.sequence).unwrap()[0].recovered_ms,
            Some(20)
        );
        // A time filter must not hide a later failure and invent recovery.
        failure.occurred_ms = Some(30);
        s.accept("reopened".into(), failure).unwrap();
        let early = Filter {
            until_ms: Some(15),
            ..Default::default()
        };
        assert_eq!(
            s.problems(&early, s.sequence).unwrap()[0].recovered_ms,
            None
        );
        assert_eq!(
            s.problems(&Filter::default(), frozen).unwrap()[0].recovered_ms,
            None
        );
    }
}
