use super::{Params, boolean, time};
use crate::activity::model::{Category, Item};
use crate::activity::reliability::mcp::ReadyOrder;

use std::collections::BTreeMap;

pub(super) struct Filter<'a> {
    pub(super) ready_order: ReadyOrder,
    pub(super) by: &'a str,
    pub(super) clock: &'a str,
    bounds: Option<(i64, i64)>,
    historical: Option<bool>,
    client: Option<&'a str>,
    pub(super) project: Option<&'a str>,
}
impl<'a> Filter<'a> {
    pub(super) fn parse(p: &'a Params, pinned: bool) -> Result<Self, &'static str> {
        let by = p.get("by").map_or("tool", String::as_str);
        let clock = p.get("clock").map_or("source", String::as_str);
        let client = p.get("client").map(String::as_str);
        if !matches!(
            by,
            "tool" | "transport" | "mcp" | "execution" | "mcp_execution"
        ) || !matches!(clock, "source" | "receipt")
            || !matches!(
                client,
                None | Some(
                    "codex_exporter"
                        | "claude_code"
                        | "pi"
                        | "cursor_editor"
                        | "cursor_terminal"
                        | "opencode"
                        | "codex_cli"
                        | "synthetic_replay"
                        | "chatgpt_codex_desktop"
                        | "claude_desktop"
                )
            )
        {
            return Err("Invalid reliability dimension or source");
        }
        let project = p.get("project").map(String::as_str);
        if project.is_some_and(|s| s != "unknown" && !crate::history::workspace::valid_id(s)) {
            return Err("Invalid project identity");
        }
        let bounds = match (
            p.get("range").map(String::as_str),
            time(p, "since")?,
            time(p, "until")?,
        ) {
            (Some("all"), None, None) => None,
            (None, Some(a), Some(b)) if a < b => Some((a, b)),
            (None, None, None) if !pinned => {
                let end = crate::mcp::time::now_ms() + 1;
                Some((end - 3_600_000, end))
            }
            _ => return Err("Expected all retained or an absolute half-open time range"),
        };
        Ok(Self {
            ready_order: ReadyOrder::Later,
            by,
            clock,
            bounds,
            historical: boolean(p, "historical")?,
            client,
            project,
        })
    }
    pub(super) fn from_incident(
        s: &'a crate::incident::Selection,
        ready_order: ReadyOrder,
    ) -> Self {
        Self {
            ready_order,
            by: &s.by,
            clock: &s.clock,
            bounds: s.since.zip(s.until),
            client: s.client.as_deref(),
            project: s.project.as_deref(),
            historical: s.historical,
        }
    }
    pub(super) fn incident(&self, dataset: &str) -> crate::incident::Selection {
        crate::incident::Selection {
            by: self.by.into(),
            clock: self.clock.into(),
            since: self.bounds.map(|b| b.0),
            until: self.bounds.map(|b| b.1),
            client: self.client.map(str::to_owned),
            project: self.project.map(str::to_owned),
            historical: self.historical,
            dataset: dataset.into(),
        }
    }
    pub(super) fn base(&self, epoch: &str, at: u64) -> String {
        let mut q = format!(
            "epoch={epoch}&as_of={at}&by={}&clock={}",
            self.by, self.clock
        );
        match self.bounds {
            Some((a, b)) => q.push_str(&format!("&since={a}&until={b}")),
            None => q.push_str("&range=all"),
        }
        if let Some(origin) = self.historical {
            q.push_str(&format!("&historical={origin}"));
        }
        if let Some(project) = self.project {
            q.push_str(&format!("&project={project}"));
        }
        if let Some(client) = self.client {
            q.push_str(&format!("&client={client}"));
        }
        q
    }
    pub(super) fn source_matches(&self, i: &Item) -> bool {
        let category = if is_mcp(self.by) {
            Category::Mcp
        } else {
            Category::Tools
        };
        i.category == category
            && i.facts.is_some()
            && i.matches_evidence(self.client, self.historical)
    }
    pub(super) fn in_range(&self, i: &Item) -> bool {
        let t = if self.clock == "receipt" {
            Some(i.received_ms)
        } else {
            i.occurred_ms
        };
        self.bounds
            .is_none_or(|(a, b)| t.is_some_and(|t| a <= t && t < b))
    }
}

pub(super) use crate::activity::reliability::investigation::{Dimensions, is_mcp};
#[derive(Default)]
pub(super) struct Cohort<'a> {
    pub(super) id: u64,
    pub(super) selected: Vec<&'a Item>,
    pub(super) undated: Vec<u64>,
}
impl Cohort<'_> {
    pub(super) fn record_ids(&self) -> std::collections::BTreeSet<u64> {
        self.selected
            .iter()
            .map(|i| i.id)
            .chain(self.undated.iter().copied())
            .collect()
    }
}
pub(super) fn cohorts<'a>(f: &Filter, items: &'a [Item]) -> BTreeMap<Dimensions<'a>, Cohort<'a>> {
    let mut groups = BTreeMap::<_, Cohort>::new();
    for i in items {
        if !crate::history::workspace::matches(f.project, i.workspace.as_ref()) {
            continue;
        }
        let selected = f.in_range(i);
        // Undated source records cannot be placed in a source-time interval.
        let undated = i.occurred_ms.is_none() && (f.clock == "source" || selected);
        if !selected && !undated {
            continue;
        }
        let key = Dimensions::for_item(f.by, i);
        let g = groups.entry(key).or_default();
        if g.id == 0 || i.id < g.id {
            g.id = i.id;
        }
        if selected {
            g.selected.push(i)
        }
        if undated {
            g.undated.push(i.id)
        }
    }
    groups
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::activity::model::Facts;
    use crate::tool_trace::model::Status;

    #[test]
    fn a_result_can_land_in_watch_and_find_after_its_first_receipt_left_the_minute() {
        use crate::activity::store::query::{Filter as Search, WatchClock};
        use crate::monitor::{fixture, frame::Measure};

        let mut batch = fixture::batch();
        batch.items.truncate(1);
        let call = &mut batch.items[0];
        call.received_ms = 9_999;
        call.terminal_received_ms = Some(10_000);
        call.occurred_ms = Some(10_001);
        let minute = Search {
            watch: Some(WatchClock {
                at_ms: 70_000,
                demo: false,
            }),
            since_ms: Some(10_000),
            until_ms: Some(70_000),
            ..Default::default()
        };
        assert!(minute.matches(call));
        assert_eq!(call.watch_receipt(70_000), 10_000);
        let frame = batch.project(70_000);
        assert_eq!(frame.rows[0].notes[0].mark, Some(0));
        assert!(matches!(
            frame.rows[0].measure,
            Measure::Calls {
                calls: 0,
                results: 1,
                ..
            }
        ));

        let mut params = Params::from([
            ("since".into(), "10000".into()),
            ("until".into(), "70000".into()),
        ]);
        let source = Filter::parse(&params, true).unwrap();
        assert_eq!(cohorts(&source, &batch.items).len(), 1);
        params.insert("clock".into(), "receipt".into());
        let receipt = Filter::parse(&params, true).unwrap();
        assert!(cohorts(&receipt, &batch.items).is_empty());
    }

    #[test]
    fn dimensions_are_exact_and_source_time_never_falls_back_to_receipt() {
        let rows: Vec<_> = [
            (Some("A"), Some("p"), "search", Some(10)),
            (Some("A"), Some("q"), "search", Some(11)),
            (None, Some("p"), "search", Some(12)),
            (Some("B"), Some("p"), "search", Some(19)),
            (Some("A"), Some("p"), "search", Some(20)),
            (Some("A"), Some("p"), "other", None),
        ]
        .into_iter()
        .enumerate()
        .map(|(n, (server, provider, tool, at))| {
            let mut item = Item::observation(Category::Tools, "tool_call", "test");
            item.id = n as u64 + 1;
            item.facts = Some(Facts::Tool {
                call_id: item.id,
                correlated: true,
                status: Status::Completed,
                terminal_phase: None,
            });
            item.subject = tool.into();
            item.server = server.map(str::to_owned);
            item.plugin = provider.map(str::to_owned);
            item.occurred_ms = at;
            item.received_ms = 10 + n as i64;
            item.historical = n % 2 == 0;
            item
        })
        .collect();
        let mut params =
            Params::from([("since".into(), "10".into()), ("until".into(), "20".into())]);
        let by_tool = Filter::parse(&params, true).unwrap();
        let groups = cohorts(&by_tool, &rows);
        assert_eq!(groups.len(), 5);
        let undated = groups.values().find(|g| !g.undated.is_empty()).unwrap();
        assert_eq!(undated.undated, [6]);
        assert!(undated.selected.is_empty());
        params.insert("by".into(), "transport".into());
        let g = cohorts(&Filter::parse(&params, true).unwrap(), &rows);
        assert_eq!(g.len(), 3);
        let server_a = g.iter().find(|(key, _)| key.server == Some("A")).unwrap().1;
        assert_eq!(
            server_a.selected.iter().map(|r| r.id).collect::<Vec<_>>(),
            [1, 2]
        );
        assert_eq!(server_a.undated, [6]);
        params.insert("clock".into(), "receipt".into());
        params.insert("historical".into(), "false".into());
        let f = Filter::parse(&params, true).unwrap();
        let live: Vec<_> = rows.into_iter().filter(|i| f.source_matches(i)).collect();
        let groups = cohorts(&f, &live);
        let server_a = groups
            .iter()
            .find(|(key, _)| key.server == Some("A"))
            .unwrap()
            .1;
        assert_eq!(
            server_a.selected.iter().map(|r| r.id).collect::<Vec<_>>(),
            [2, 6]
        );
        assert_eq!(server_a.undated, [6]);
    }
}
