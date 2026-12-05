//! Summary cells and drill pages resolve the same cohort at the same watermark.
use super::{App, boolean, failure, json, time, watermark};
use crate::activity::{
    model::Item,
    reliability::{
        Members,
        mcp::{FailureGroup, Recovery, servers},
        tool_verdict, tools,
    },
};
use axum::{
    extract::{Request, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
mod cohort;
use cohort::{Cohort, Dimensions, Filter, cohorts};
use serde_json::{Value, json};
use std::collections::BTreeMap;

const BASE: &str = "/api/activity/reliability";
const PARAMS: &[&str] = &[
    "epoch",
    "as_of",
    "by",
    "clock",
    "range",
    "since",
    "until",
    "historical",
    "client",
    "group",
    "metric",
    "issue",
    "cursor",
];
type Params = BTreeMap<String, String>;

struct Metrics {
    members: Members,
    issues: BTreeMap<u64, FailureGroup>,
}
impl Metrics {
    fn new(by: &str, g: &Cohort) -> Self {
        if by == "mcp" {
            let m = servers(g.selected.iter().copied());
            Self {
                members: m.members,
                issues: m.groups,
            }
        } else {
            Self {
                members: tools(g.selected.iter().copied()),
                issues: BTreeMap::new(),
            }
        }
    }
}
fn group_metric(metric: &str) -> bool {
    matches!(
        metric,
        "groups" | "recovered" | "no_ready" | "indeterminate"
    )
}
fn cell(metric: &str, n: usize, href: &str, by: &str) -> Value {
    let unit = if group_metric(metric) {
        "failure groups"
    } else if by == "mcp" || matches!(metric, "uncorrelated" | "undated") {
        "observations"
    } else {
        "calls"
    };
    json!({"value":n,"unit":unit,"href":format!("{href}&metric={metric}")})
}

struct Links {
    base: String,
    pin: String,
}
impl Links {
    fn evidence(&self, id: u64) -> String {
        format!("{BASE}/evidence?{}&group={id}", self.base)
    }
    fn item(&self, id: u64) -> String {
        format!("/api/activity/item/{id}?{}", self.pin)
    }
}
fn witness(
    members: &Members,
    percent: usize,
    links: &Links,
    index: &BTreeMap<u64, &Item>,
) -> Option<Value> {
    let (rank, id) = members.percentile(percent)?;
    let item = index[&id];
    Some(json!({
        "rank":rank, "id":id.to_string(), "ms":item.duration_ms, "basis":item.duration_basis, "href":links.item(id)
    }))
}
fn summary_row(
    d: &Dimensions,
    g: &Cohort,
    by: &str,
    links: &Links,
    index: &BTreeMap<u64, &Item>,
) -> Value {
    let m = Metrics::new(by, g);
    let href = links.evidence(g.id);
    let mut cells: BTreeMap<_, _> = m
        .members
        .iter()
        .map(|(key, ids)| (key, cell(key, ids.len(), &href, by)))
        .collect();
    cells.insert("undated", cell("undated", g.undated.len(), &href, by));
    let mut ranks = BTreeMap::new();
    if by != "mcp" {
        for p in [50, 95] {
            let metric = format!("p{p}");
            let witness = witness(&m.members, p, links, index);
            ranks.insert(
                metric.clone(),
                json!({"witness":witness,"href":format!("{href}&metric={metric}")}),
            );
        }
    }
    let rates = if by == "mcp" {
        json!({})
    } else {
        json!({
            "execution":{"numerator":"execution_failed","denominator":"execution_known"},
            "tool_result":{"numerator":"tool_error","denominator":"tool_known"},
            "timing":{"numerator":"timed","denominator":"timing_eligible"}
        })
    };
    json!({"group":g.id.to_string(),"dimensions":d,"metrics":cells,"percentiles":ranks,"rates":rates})
}

// Page only after membership is complete. The byte budget includes per-row links.
fn page<T>(
    rows: impl Iterator<Item = T>,
    offset: usize,
    mut render: impl FnMut(T) -> Value,
) -> Vec<Value> {
    let mut result = Vec::new();
    let mut bytes = 0;
    for row in rows.skip(offset).take(100) {
        let row = render(row);
        bytes += serde_json::to_vec(&row).expect("JSON value").len() + 1;
        if bytes > 48 * 1024 {
            break;
        }
        result.push(row);
    }
    result
}

fn integer(p: &Params, key: &str) -> Result<u64, &'static str> {
    p.get(key)
        .and_then(|v| v.parse().ok())
        .filter(|v| *v > 0)
        .ok_or("Invalid group identity")
}

fn list_row(i: &Item, links: &Links) -> Value {
    json!({"id":i.id.to_string(),"revision":i.revision.to_string(),"href":links.item(i.id),"subject":i.subject,
        "outcome":i.outcome,"occurred_ms":i.occurred_ms,"received_ms":i.received_ms,"duration_ms":i.duration_ms,
        "duration_basis":i.duration_basis,"execution_success":i.execution_success,"tool_error":i.tool_error,
        "reliability_verdict":tool_verdict(i),"exit_code":i.inspection.as_ref().and_then(|c|c.exit_code),"facts":i.facts})
}

fn evidence(
    f: &Filter,
    params: &Params,
    groups: &BTreeMap<Dimensions, Cohort>,
    links: &Links,
    index: &BTreeMap<u64, &Item>,
    offset: usize,
) -> Result<(usize, Vec<Value>, Value), &'static str> {
    let id = integer(params, "group")?;
    let (dims, g) = groups
        .iter()
        .find(|(_, g)| g.id == id)
        .ok_or("Unknown reliability group")?;
    let metric = params
        .get("metric")
        .ok_or("Missing reliability metric")?
        .as_str();
    let m = Metrics::new(f.by, g);
    let mut metadata = json!({"dimensions":dims,"metric":metric,"group":id.to_string()});
    if params.contains_key("issue") != (metric == "group_members") {
        return Err("Unexpected failure group filter");
    }
    let ids = match metric {
        "undated" => &g.undated[..],
        "group_members" => {
            let issue = m
                .issues
                .get(&integer(params, "issue")?)
                .ok_or("Unknown failure group")?;
            &issue.failures
        }
        "p50" | "p95" if f.by != "mcp" => {
            let percent = if metric == "p50" { 50 } else { 95 };
            metadata["witness"] = witness(&m.members, percent, links, index).into();
            m.members.get("timed").expect("tool metric")
        }
        _ => m.members.get(metric).ok_or("Unknown reliability metric")?,
    };
    let rows = page(ids.iter().copied(), offset, |id| {
        if !group_metric(metric) {
            return list_row(index[&id], links);
        }
        let issue = &m.issues[&id];
        let (status, witness) = match issue.recovery {
            Recovery::Ready(w) => (
                "recovered",
                Some(json!({"id":w.to_string(),"href":links.item(w)})),
            ),
            Recovery::Indeterminate => ("indeterminate", None),
            Recovery::NoReadyObserved => ("no_ready", None),
        };
        json!({"id":id.to_string(),"status":status,"witness":witness,"facts":index[&id].facts,
            "scope":index[&id].scope_ref,"count":issue.failures.len(),"href":format!("{}&metric=group_members&issue={id}",links.evidence(g.id))})
    });
    Ok((ids.len(), rows, metadata))
}

fn result(app: &App, mut p: Params, drill: bool) -> Result<Value, &'static str> {
    let cursor = p.remove("cursor");
    let pinned = p.contains_key("epoch") && p.contains_key("as_of");
    if p.contains_key("epoch") != p.contains_key("as_of")
        || ((cursor.is_some() || drill) && !pinned)
    {
        return Err("Expected a pinned collector epoch and watermark");
    }
    if !drill
        && ["metric", "group", "issue"]
            .iter()
            .any(|k| p.contains_key(*k))
    {
        return Err("Unexpected summary filter");
    }
    let f = Filter::parse(&p, pinned)?;
    let (epoch, at, items, sources, evicted) = {
        let s = app.shared.lock().map_err(|_| "Collector unavailable")?;
        let at = watermark(&s, &p)?;
        let items: Vec<Item> = s
            .view(at)?
            .into_iter()
            .filter(|i| f.source_matches(i))
            .cloned()
            .collect();
        (
            s.epoch.clone(),
            at,
            items,
            s.sources_at(at)?,
            s.has_evicted_items(),
        )
    };
    let links = Links {
        base: f.base(&epoch, at),
        pin: format!("epoch={epoch}&as_of={at}"),
    };
    let mut href = format!(
        "{BASE}{}?{}",
        if drill { "/evidence" } else { "" },
        links.base
    );
    if drill {
        // Only validated identifiers and fixed metric names enter a returned URL.
        let metric = p.get("metric").ok_or("Missing reliability metric")?;
        href.push_str(&format!("&group={}&metric={metric}", integer(&p, "group")?));
        if p.contains_key("issue") {
            href.push_str(&format!("&issue={}", integer(&p, "issue")?));
        }
    }
    let token = |offset: usize| -> Result<String, &'static str> {
        Ok(format!(
            "{offset}.{}",
            app.shared
                .lock()
                .map_err(|_| "Collector unavailable")?
                .filter_key((&href, offset))
        ))
    };
    let offset = match &cursor {
        Some(v) => {
            let n = v
                .split_once('.')
                .and_then(|(n, _)| n.parse::<usize>().ok())
                .filter(|n| *n > 0)
                .ok_or("Invalid reliability cursor")?;
            if *v != token(n)? {
                return Err("Invalid reliability cursor for this query");
            }
            n
        }
        None => 0,
    };
    let groups = cohorts(&f, &items);
    let index = items.iter().map(|i| (i.id, i)).collect();
    let (total, rows, mut metadata) = if drill {
        evidence(&f, &p, &groups, &links, &index, offset)?
    } else {
        (
            groups.len(),
            page(groups.iter(), offset, |(d, g)| {
                summary_row(d, g, f.by, &links, &index)
            }),
            Value::Null,
        )
    };
    if offset > 0 && offset >= total {
        return Err("Invalid reliability page offset");
    }
    let end = offset + rows.len();
    if let Some(rank) = metadata.pointer("/witness/rank").and_then(Value::as_u64) {
        let pos = rank as usize - 1;
        if !(offset..end).contains(&pos) {
            metadata["witness"]["sample_href"] = if pos == 0 {
                href.clone()
            } else {
                format!("{href}&cursor={}", token(pos)?)
            }
            .into();
        }
    }
    let next = if end < total {
        Some(format!("{href}&cursor={}", token(end)?))
    } else {
        None
    };
    let current = cursor.map_or_else(|| href.clone(), |c| format!("{href}&cursor={c}"));
    Ok(
        json!({"epoch":epoch,"as_of":at.to_string(),"href":current,"summary_href":format!("{BASE}?{}",links.base),
        "total":total,"offset":offset,"rows":rows,"next_href":next,"selection":metadata,
        "coverage":{"demo":sources.demo,"evicted":evicted,"trace_enabled":sources.trace.enabled,"trace":sources.trace.status,"result_only":sources.trace.result_only,"projection_gap":sources.projection_gaps>0,
        "limited_discovery":sources.discovery_limited,"missing_roots":sources.roots.iter().any(|r|r.status!="watching"),
        "limited_history":sources.files.iter().any(|f|f.0.history_omitted_bytes>0),
        "unread_sources":sources.open_failures>0 || sources.rejected_files>0,
        "unsupported":sources.unsupported_records>0 || sources.trace.ignored_records>0,
        "rejected_trace":sources.trace.rejected_batches>0}}),
    )
}

fn read(app: App, req: Request, drill: bool) -> Response {
    let p = match super::super::trace::query(&req, PARAMS) {
        Ok(p) => p,
        Err(e) => return e.into_response(),
    };
    match result(&app, p, drill) {
        Ok(v) => json(&v, 64 * 1024),
        Err("Collector unavailable") => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        Err(e) => failure(e),
    }
}
pub(super) async fn summary(State(app): State<App>, req: Request) -> Response {
    read(app, req, false)
}
pub(super) async fn members(State(app): State<App>, req: Request) -> Response {
    read(app, req, true)
}
