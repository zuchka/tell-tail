//! Summary cells and drill pages resolve the same cohort at the same watermark.
use super::{App, boolean, failure, json, time, watermark};
use crate::activity::{
    model::Item,
    reliability::{
        Members,
        investigation::{Metrics, failure_time},
        mcp::Recovery,
        tool_verdict,
    },
};
use axum::{
    extract::{Request, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
mod cohort;
pub(in crate::web) mod offline;
use cohort::{Cohort, Dimensions, Filter, cohorts, is_mcp};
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
    "project",
    "group",
    "metric",
    "issue",
    "cursor",
    "dataset",
    "floor",
    "anchor",
];
type Params = BTreeMap<String, String>;

fn group_metric(metric: &str) -> bool {
    matches!(
        metric,
        "groups" | "recovered" | "no_ready" | "indeterminate"
    )
}
fn cell(metric: &str, n: usize, href: &str, by: &str) -> Value {
    let unit = if metric == "incident_records" {
        "records"
    } else if group_metric(metric) {
        "failure groups"
    } else if is_mcp(by) || matches!(metric, "uncorrelated" | "undated") {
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
    f: &Filter,
    links: &Links,
    index: &BTreeMap<u64, &Item>,
) -> Value {
    let by = f.by;
    let m = Metrics::ordered(is_mcp(by), &g.selected, f.ready_order);
    let href = links.evidence(g.id);
    let mut cells: BTreeMap<_, _> = m
        .members
        .iter()
        .map(|(key, ids)| (key, cell(key, ids.len(), &href, by)))
        .collect();
    cells.insert("undated", cell("undated", g.undated.len(), &href, by));
    let mut ranks = BTreeMap::new();
    if !is_mcp(by) {
        for p in [50, 95] {
            let metric = format!("p{p}");
            let witness = witness(&m.members, p, links, index);
            ranks.insert(
                metric.clone(),
                json!({"witness":witness,"href":format!("{href}&metric={metric}")}),
            );
        }
    }
    let rates = if is_mcp(by) {
        json!({})
    } else {
        json!({
            "execution":{"numerator":"execution_failed","denominator":"execution_known"},
            "tool_result":{"numerator":"tool_error","denominator":"tool_known"},
            "timing":{"numerator":"timed","denominator":"timing_eligible"}
        })
    };
    json!({"group":g.id.to_string(),"dimensions":d,"investigation_href":format!("{href}&metric=investigation"),"metrics":cells,"percentiles":ranks,"rates":rates})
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

fn page_offset(
    cursor: Option<&str>,
    token: impl Fn(usize) -> Result<String, &'static str>,
) -> Result<usize, &'static str> {
    let Some(v) = cursor else { return Ok(0) };
    let n = v
        .split_once('.')
        .and_then(|(n, _)| n.parse::<usize>().ok())
        .filter(|n| *n > 0)
        .ok_or("Invalid reliability cursor")?;
    if v != token(n)? {
        return Err("Invalid reliability cursor for this query");
    }
    Ok(n)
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
    let m = Metrics::ordered(is_mcp(f.by), &g.selected, f.ready_order);
    let mut metadata = json!({"dimensions":dims,"metric":metric,"group":id.to_string()});
    if params.contains_key("issue") != (metric == "group_members") {
        return Err("Unexpected failure group filter");
    }
    let timeline;
    let ids = match metric {
        "incident_records" => {
            timeline = g.record_ids().into_iter().collect::<Vec<_>>();
            timeline.as_slice()
        }
        "investigation" => {
            metadata["incident_records"] = cell(
                "incident_records",
                g.record_ids().len(),
                &links.evidence(id),
                f.by,
            );
            let h = m.highlights(&g.selected, f.clock == "receipt");
            let record = |id: u64| json!({"id":id.to_string(),"href":links.item(id)});
            let dated = |id: u64, at: Option<i64>| json!({"id":id.to_string(),"href":links.item(id),"at_ms":at});
            metadata["highlights"] = json!({
                "first_failure":h.first_failure.map(|id|dated(id,failure_time(index[&id],f.clock=="receipt"))),
                "undated_failure":h.undated_failure.map(record),"slowest":h.slowest.map(record),
                "first_gap":h.first_gap.map(|id|dated(id,index[&id].gap_observed_ms)),"undated_gap":h.undated_gap.map(record),
                "recovery":h.recovery.map(|r|json!({"ready":record(r.ready),"failures_href":format!("{}&metric=group_members&issue={}",links.evidence(id),r.group)}))});
            timeline = g.selected.iter().map(|i| i.id).collect::<Vec<_>>();
            timeline.as_slice()
        }
        "undated" => &g.undated[..],
        "group_members" => {
            let issue = m
                .issues
                .get(&integer(params, "issue")?)
                .ok_or("Unknown failure group")?;
            &issue.failures
        }
        "p50" | "p95" if !is_mcp(f.by) => {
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

fn archive_error(e: crate::history::Error) -> &'static str {
    use crate::history::Error::*;
    match e {
        Disabled => "Saved history unavailable",
        Expired => "Saved evidence expired",
        Invalid => "Invalid history selection",
        Busy => "History reader busy",
        Storage | Full | Privacy => "History storage error",
    }
}
pub(super) fn selection(p: &Params) -> Result<crate::history::reader::Selection<'_>, &'static str> {
    let number = |key| {
        p.get(key)
            .map(|s| s.parse::<u64>().map_err(|_| "Invalid history pin"))
            .transpose()
    };
    Ok(crate::history::reader::Selection {
        dataset: p.get("dataset").ok_or("Missing history selection")?,
        epoch: p.get("epoch").map(String::as_str),
        at: number("as_of")?,
        floor: number("floor")?,
    })
}
pub(super) fn saved_item(p: &Params, id: u64) -> Result<Item, &'static str> {
    if !p.contains_key("as_of") || p.contains_key("input") {
        return Err("Expected a pinned saved record");
    }
    selection(p)?
        .read("", Some(id), |_| true)
        .map_err(archive_error)?
        .items
        .pop()
        .ok_or("Saved evidence expired")
}
pub(super) fn error_response(e: &'static str) -> Response {
    match e {
        crate::incident::TOO_LARGE => (StatusCode::PAYLOAD_TOO_LARGE, e).into_response(),
        "History reader busy" => (StatusCode::SERVICE_UNAVAILABLE, e).into_response(),
        "Collector unavailable" | "History storage error" => {
            (StatusCode::INTERNAL_SERVER_ERROR, e).into_response()
        }
        _ => failure(e),
    }
}
#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Summary,
    Projects,
    Evidence,
    Preview,
    Download,
}
impl Mode {
    fn exports(self) -> bool {
        matches!(self, Self::Preview | Self::Download)
    }
}
fn export(
    mode: Mode,
    f: &Filter,
    p: &Params,
    groups: &BTreeMap<Dimensions, Cohort>,
    items: &[Item],
    coverage: &Value,
    links: &Links,
) -> Result<Response, &'static str> {
    use crate::incident::{Bundle, Coverage};
    let id = integer(p, "group")?;
    let g = groups
        .values()
        .find(|g| g.id == id)
        .ok_or("Unknown reliability group")?;
    let ids = g.record_ids();
    if ids.len() > crate::incident::record::MAX_ROWS {
        return Err(crate::incident::TOO_LARGE);
    }
    let rows = items
        .iter()
        .filter(|i| ids.contains(&i.id))
        .collect::<Vec<_>>();
    let selection = f.incident(p.get("dataset").map_or("live", String::as_str));
    let b = Bundle::build(selection, Coverage::from_frame(coverage)?, &rows)?;
    let bytes = b.encode()?;
    if mode == Mode::Download {
        use axum::http::header;
        return Ok((
            [
                (header::CONTENT_TYPE, "application/json"),
                (
                    header::CONTENT_DISPOSITION,
                    "attachment; filename=\"tell-tail-incident.json\"",
                ),
            ],
            bytes,
        )
            .into_response());
    }
    let times = rows.iter().filter_map(|i| i.occurred_ms);
    let cli_evidence = rows.iter().any(|i| i.rollout.is_some());
    let workspace_context = rows.iter().any(|i| i.workspace.is_some());
    Ok(json(
        &json!({"selection":b.selection,"source":rows[0].client,"adapter":rows[0].adapter,
        "cli_evidence":cli_evidence,"workspace_context":workspace_context,
        "first_ms":times.clone().min(),"last_ms":times.max(),"records":rows.len(),"records_href":format!("{}&metric=incident_records",links.evidence(id)),"bytes":bytes.len(),
        "download_href":format!("{BASE}/download?{}&group={id}",links.base)}),
        8192,
    ))
}
fn result(app: &App, mut p: Params, mode: Mode) -> Result<Response, &'static str> {
    let drill = mode == Mode::Evidence;
    let cursor = p.remove("cursor");
    let pinned = p.contains_key("epoch") && p.contains_key("as_of");
    if p.contains_key("anchor")
        && (mode != Mode::Summary || !pinned || cursor.is_some() || p.contains_key("dataset"))
    {
        return Err("Expected a pinned live summary for the selected record");
    }
    if p.contains_key("epoch") != p.contains_key("as_of")
        || ((cursor.is_some() || mode != Mode::Summary) && !pinned)
    {
        return Err("Expected a pinned collector epoch and watermark");
    }
    if matches!(mode, Mode::Summary | Mode::Projects)
        && ["metric", "group", "issue"]
            .iter()
            .any(|k| p.contains_key(*k))
    {
        return Err("Unexpected summary filter");
    }
    if mode.exports() && (cursor.is_some() || p.contains_key("metric") || p.contains_key("issue")) {
        return Err("Unexpected incident export filter");
    }
    let f = Filter::parse(&p, pinned)?;
    let (epoch, at, items, coverage, archive_keys, extension) = if p.contains_key("dataset") {
        let select = selection(&p)?;
        let page = select
            .read(if is_mcp(f.by) { "mcp" } else { "tool" }, None, |i| {
                f.source_matches(i) && (f.in_range(i) || i.occurred_ms.is_none())
            })
            .map_err(archive_error)?;
        (
            page.generation,
            page.at,
            page.items,
            page.coverage,
            Some(page.keys),
            format!("&dataset={}&floor={}", select.dataset, page.floor),
        )
    } else {
        if p.contains_key("floor") {
            return Err("Unexpected retention floor");
        }
        let s = app.shared.lock().map_err(|_| "Collector unavailable")?;
        let at = watermark(&s, &p)?;
        let items = s
            .view(at)?
            .into_iter()
            .filter(|i| f.source_matches(i))
            .cloned()
            .collect();
        let sources = s.sources_at(at)?;
        let mut coverage =
            serde_json::to_value(crate::history::storage::Coverage::from_live(&sources))
                .expect("coverage fields");
        coverage["trace"] = sources.trace.status.into();
        coverage["evicted"] = s.has_evicted_items().into();
        (s.epoch.clone(), at, items, coverage, None, String::new())
    };
    let links = Links {
        base: f.base(&epoch, at) + &extension,
        pin: format!("epoch={epoch}&as_of={at}{extension}"),
    };
    if mode.exports() {
        let groups = cohorts(&f, &items);
        return export(mode, &f, &p, &groups, &items, &coverage, &links);
    }
    let sign = |href: &str, offset: usize| -> Result<String, &'static str> {
        if let Some(k) = &archive_keys {
            return Ok(format!(
                "{offset}.{}",
                k.digest(
                    "history-cursor-v1",
                    &[href.as_bytes(), &(offset as u64).to_be_bytes()]
                )
            ));
        }
        Ok(format!(
            "{offset}.{}",
            app.shared
                .lock()
                .map_err(|_| "Collector unavailable")?
                .filter_key((href, offset))
        ))
    };
    let project_page = |cursor: Option<&str>| -> Result<Value, &'static str> {
        let href = format!("{BASE}/projects?{}", links.base);
        let offset = page_offset(cursor, |n| sign(&href, n))?;
        let catalog: BTreeMap<_, _> = items
            .iter()
            .filter_map(|i| i.workspace.as_ref().map(|w| (&w.id, &w.alias)))
            .collect();
        if offset > 0 && offset >= catalog.len() {
            return Err("Invalid workspace page offset");
        }
        let more = catalog.len() > offset + 64;
        let projects: BTreeMap<_, _> = catalog.into_iter().skip(offset).take(64).collect();
        let next = if more {
            Some(format!("{href}&cursor={}", sign(&href, offset + 64)?))
        } else {
            None
        };
        Ok(json!({"projects":projects, "projects_next_href":next}))
    };
    if mode == Mode::Projects {
        return Ok(json(&project_page(cursor.as_deref())?, 16 * 1024));
    }
    let catalog = (mode == Mode::Summary && !p.contains_key("anchor"))
        .then(|| project_page(None))
        .transpose()?;
    let frame = FrozenPage {
        f: &f,
        items: &items,
        links,
        epoch: &epoch,
        at,
        coverage: &coverage,
    };
    let mut data = frame.render(&p, cursor, drill, sign)?;
    if drill && p.get("metric").is_some_and(|v| v == "investigation") {
        data["selection"]["preview_href"] = format!(
            "{BASE}/preview?{}&group={}",
            frame.links.base,
            integer(&p, "group")?
        )
        .into();
    }
    if let Some(Value::Object(fields)) = catalog {
        data.as_object_mut().expect("summary object").extend(fields);
    }
    Ok(json(&data, 64 * 1024))
}

struct FrozenPage<'a> {
    f: &'a Filter<'a>,
    items: &'a [Item],
    links: Links,
    epoch: &'a str,
    at: u64,
    coverage: &'a Value,
}
impl FrozenPage<'_> {
    fn render(
        &self,
        p: &Params,
        cursor: Option<String>,
        drill: bool,
        sign: impl Fn(&str, usize) -> Result<String, &'static str>,
    ) -> Result<Value, &'static str> {
        let Self {
            f,
            items,
            links,
            epoch,
            at,
            coverage,
        } = self;
        let mut groups = cohorts(f, items);
        let mut href = format!(
            "{BASE}{}?{}",
            if drill { "/evidence" } else { "" },
            links.base
        );
        // Inspect knows an observation ID, not the group's smallest ID.
        // Resolve it against the complete pinned cohort before pagination.
        // Evidence and export links then use the normal canonical group.
        if p.contains_key("anchor") {
            let anchor = integer(p, "anchor")?;
            groups.retain(|_, g| g.selected.iter().any(|i| i.id == anchor));
            href.push_str(&format!("&anchor={anchor}"));
        }
        if drill {
            // Only validated identifiers and fixed metric names enter a returned URL.
            let metric = p.get("metric").ok_or("Missing reliability metric")?;
            href.push_str(&format!("&group={}&metric={metric}", integer(p, "group")?));
            if p.contains_key("issue") {
                href.push_str(&format!("&issue={}", integer(p, "issue")?));
            }
        }
        let token = |offset| sign(&href, offset);
        let offset = page_offset(cursor.as_deref(), token)?;
        let index = items.iter().map(|i| (i.id, i)).collect();
        let (total, rows, mut metadata) = if drill {
            evidence(f, p, &groups, links, &index, offset)?
        } else {
            (
                groups.len(),
                page(groups.iter(), offset, |(d, g)| {
                    let mut row = summary_row(d, g, f, links, &index);
                    if p.contains_key("anchor") || p.contains_key("dataset") {
                        row["preview_href"] =
                            format!("{BASE}/preview?{}&group={}", links.base, g.id).into();
                        row["record_count"] = g.record_ids().len().into();
                    }
                    row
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
        "coverage":coverage}),
        )
    }
}

async fn read(app: App, req: Request, mode: Mode) -> Response {
    let p = match super::super::trace::query(&req, PARAMS) {
        Ok(p) => p,
        Err(e) => return e.into_response(),
    };
    let response = if mode.exports() || p.contains_key("dataset") {
        let Ok(slot) = app.archive_readers.clone().try_acquire_owned() else {
            return error_response("History reader busy");
        };
        tokio::task::spawn_blocking(move || {
            let _slot = slot;
            result(&app, p, mode)
        })
        .await
        .unwrap_or(Err("History storage error"))
    } else {
        result(&app, p, mode)
    };
    match response {
        Ok(v) => v,
        Err(e) => error_response(e),
    }
}
pub(super) async fn summary(State(app): State<App>, req: Request) -> Response {
    read(app, req, Mode::Summary).await
}
pub(super) async fn projects(State(app): State<App>, req: Request) -> Response {
    read(app, req, Mode::Projects).await
}
pub(super) async fn members(State(app): State<App>, req: Request) -> Response {
    read(app, req, Mode::Evidence).await
}

pub(super) async fn preview(State(app): State<App>, req: Request) -> Response {
    read(app, req, Mode::Preview).await
}
pub(super) async fn download(State(app): State<App>, req: Request) -> Response {
    read(app, req, Mode::Download).await
}
