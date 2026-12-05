use super::{Params, boolean, time};
use crate::activity::model::{Category, Item};
use serde::Serialize;
use std::collections::BTreeMap;

pub(super) struct Filter<'a> {
    pub(super) by: &'a str,
    pub(super) clock: &'a str,
    bounds: Option<(i64, i64)>,
    historical: Option<bool>,
    client: Option<&'a str>,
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
                        | "synthetic_replay"
                        | "chatgpt_codex_desktop"
                        | "claude_desktop"
                )
            )
        {
            return Err("Invalid reliability dimension or source");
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
            by,
            clock,
            bounds,
            historical: boolean(p, "historical")?,
            client,
        })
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
            && self.historical.is_none_or(|v| v == i.historical)
            && self.client.is_none_or(|v| v == i.client)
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

pub(super) fn is_mcp(by: &str) -> bool {
    matches!(by, "mcp" | "mcp_execution")
}
fn optional_id<S: serde::Serializer>(id: &Option<u64>, s: S) -> Result<S::Ok, S::Error> {
    id.map(|v| v.to_string()).serialize(s)
}
#[derive(PartialOrd, Ord, PartialEq, Eq, Serialize)]
pub(super) struct Dimensions<'a> {
    client: &'a str,
    adapter: &'a str,
    server: Option<&'a str>,
    tool: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    scope: Option<&'a str>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "optional_id"
    )]
    unscoped_record: Option<u64>,
    provider: Option<&'a str>,
}
#[derive(Default)]
pub(super) struct Cohort<'a> {
    pub(super) id: u64,
    pub(super) selected: Vec<&'a Item>,
    pub(super) undated: Vec<u64>,
}
pub(super) fn cohorts<'a>(f: &Filter, items: &'a [Item]) -> BTreeMap<Dimensions<'a>, Cohort<'a>> {
    let mut groups = BTreeMap::<_, Cohort>::new();
    for i in items {
        let selected = f.in_range(i);
        // Undated source records cannot be placed in a source-time interval.
        let undated = i.occurred_ms.is_none() && (f.clock == "source" || selected);
        if !selected && !undated {
            continue;
        }
        let execution = matches!(f.by, "execution" | "mcp_execution");
        let key = Dimensions {
            client: i.client,
            adapter: i.adapter,
            server: if f.by == "execution" {
                None
            } else {
                i.server.as_deref()
            },
            scope: if execution {
                i.scope_ref.as_deref()
            } else {
                None
            },
            unscoped_record: (execution && i.scope_ref.is_none()).then_some(i.id),
            tool: (f.by == "tool").then_some(i.subject.as_str()),
            provider: if f.by == "tool" {
                i.plugin.as_deref()
            } else {
                None
            },
        };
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
