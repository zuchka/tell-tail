use super::{Params, boolean, time};
use crate::activity::model::{Category, Item};
use serde::Serialize;
use std::collections::BTreeMap;

pub(super) struct Filter<'a> {
    pub(super) by: &'a str,
    clock: &'a str,
    bounds: Option<(i64, i64)>,
    historical: Option<bool>,
    client: Option<&'a str>,
}
impl<'a> Filter<'a> {
    pub(super) fn parse(p: &'a Params, pinned: bool) -> Result<Self, &'static str> {
        let by = p.get("by").map_or("tool", String::as_str);
        let clock = p.get("clock").map_or("source", String::as_str);
        let client = p.get("client").map(String::as_str);
        if !matches!(by, "tool" | "transport" | "mcp")
            || !matches!(clock, "source" | "receipt")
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
        let category = if self.by == "mcp" {
            Category::Mcp
        } else {
            Category::Tools
        };
        i.category == category
            && i.facts.is_some()
            && self.historical.is_none_or(|v| v == i.historical)
            && self.client.is_none_or(|v| v == i.client)
    }
    fn in_range(&self, i: &Item) -> bool {
        let t = if self.clock == "receipt" {
            Some(i.received_ms)
        } else {
            i.occurred_ms
        };
        self.bounds
            .is_none_or(|(a, b)| t.is_some_and(|t| a <= t && t < b))
    }
}

#[derive(PartialOrd, Ord, PartialEq, Eq, Serialize)]
pub(super) struct Dimensions<'a> {
    client: &'a str,
    adapter: &'a str,
    server: Option<&'a str>,
    tool: Option<&'a str>,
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
        let key = Dimensions {
            client: i.client,
            adapter: i.adapter,
            server: i.server.as_deref(),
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
