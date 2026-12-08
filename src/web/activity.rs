//! A single watermark binds activity rows, bins, source state and inspection.
mod reliability;
use crate::activity::{
    model::Category,
    runtime::Shared,
    store::{
        Store,
        query::{Filter, View, WatchClock},
    },
};
use axum::{
    Router,
    body::Body,
    extract::{Path, Request, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};
use futures_util::stream;
pub(super) use reliability::offline;
use std::{collections::BTreeMap, convert::Infallible, sync::Arc, time::Duration};
use tokio::sync::Semaphore;

#[derive(Clone)]
struct App {
    shared: Shared,
    streams: Arc<Semaphore>,
    archive_readers: Arc<Semaphore>,
}
const QUERY: &[&str] = &[
    "watch_at",
    "epoch",
    "as_of",
    "cursor",
    "view",
    "category",
    "q",
    "plugin",
    "server",
    "source",
    "client",
    "scope",
    "outcome",
    "historical",
    "since",
    "until",
    "diagnostics",
];
fn json(value: &impl serde::Serialize, limit: usize) -> Response {
    match serde_json::to_vec(value) {
        Ok(bytes) if bytes.len() <= limit => {
            ([(header::CONTENT_TYPE, "application/json")], bytes).into_response()
        }
        _ => (
            StatusCode::INTERNAL_SERVER_ERROR,
            "Activity response exceeds limit",
        )
            .into_response(),
    }
}
fn failure(e: &'static str) -> Response {
    (
        if e.contains("expired") || e.contains("unavailable") || e.contains("restarted") {
            StatusCode::GONE
        } else {
            StatusCode::BAD_REQUEST
        },
        e,
    )
        .into_response()
}
fn boolean(p: &BTreeMap<String, String>, key: &str) -> Result<Option<bool>, &'static str> {
    match p.get(key).map(String::as_str) {
        None => Ok(None),
        Some("true") => Ok(Some(true)),
        Some("false") => Ok(Some(false)),
        _ => Err("Invalid boolean filter"),
    }
}
fn time(p: &BTreeMap<String, String>, key: &str) -> Result<Option<i64>, &'static str> {
    p.get(key)
        .map(|v| {
            v.parse::<i64>()
                .ok()
                .filter(|t| (0..=253402300799999).contains(t))
                .ok_or("Invalid time filter")
        })
        .transpose()
}
fn filters(p: &BTreeMap<String, String>) -> Result<Filter, &'static str> {
    let optional = |key| p.get(key).filter(|v| !v.is_empty()).cloned();
    let category = match p.get("category").map(String::as_str) {
        None | Some("") => None,
        Some("tools") => Some(Category::Tools),
        Some("mcp") => Some(Category::Mcp),
        Some("connections") => Some(Category::Connections),
        Some("desktop") => Some(Category::Desktop),
        _ => return Err("Invalid activity category"),
    };
    let view = match p.get("view").map(String::as_str) {
        None | Some("activity") => View::Activity,
        Some("tools") => View::Tools,
        Some("problems") => View::Problems,
        _ => return Err("Invalid activity view"),
    };
    let since_ms = time(p, "since")?;
    let until_ms = time(p, "until")?;
    if since_ms.zip(until_ms).is_some_and(|(a, b)| a >= b) {
        return Err("Invalid activity time range");
    }
    let outcome = optional("outcome");
    if outcome.as_deref().is_some_and(|v| {
        ![
            "observed",
            "opened_observed",
            "closed_observed",
            "retry_scheduled",
            "ready_observed",
            "start_observed",
            "completed",
            "failure_reported",
            "execution_succeeded",
            "execution_failed",
            "command_failed",
            "tool_error",
            "cancelled",
            "denied",
            "incomplete",
            "conflicting_evidence",
        ]
        .contains(&v)
    }) {
        return Err("Invalid outcome filter");
    }
    Ok(Filter {
        watch: None,
        view,
        category,
        search: p.get("q").cloned().unwrap_or_default().to_lowercase(),
        plugin: optional("plugin"),
        server: optional("server"),
        source: optional("source"),
        client: optional("client"),
        scope: optional("scope"),
        outcome,
        historical: boolean(p, "historical")?,
        since_ms,
        until_ms,
        diagnostics: boolean(p, "diagnostics")?.unwrap_or(false),
    })
}
fn watermark(s: &Store, p: &BTreeMap<String, String>) -> Result<u64, &'static str> {
    if p.get("epoch").is_some_and(|v| v != &s.epoch) {
        return Err("Collector restarted; return to live activity");
    }
    let at = p
        .get("as_of")
        .map(|v| v.parse().map_err(|_| "Invalid activity watermark"))
        .transpose()?
        .unwrap_or(s.sequence);
    s.check(at)?;
    Ok(at)
}
async fn snapshot(State(app): State<App>, req: Request) -> Response {
    if let Err(e) = super::trace::query(&req, &[]) {
        return e.into_response();
    }
    match app.shared.lock() {
        Ok(s) => json(&s.snapshot(), 64 * 1024),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}
enum Query {
    Items,
    WatchDetail(u64),
    Bins,
    Problems,
    Sources,
}
fn read(app: &App, req: &Request, kind: Query) -> Response {
    let p = match super::trace::query(req, QUERY) {
        Ok(p) => p,
        Err(e) => return e.into_response(),
    };
    read_query(app, p, kind)
}
fn read_query(app: &App, p: BTreeMap<String, String>, kind: Query) -> Response {
    let mut f = match filters(&p) {
        Ok(f) => f,
        Err(e) => return failure(e),
    };
    let s = match app.shared.lock() {
        Ok(s) => s,
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };
    let at = match watermark(&s, &p) {
        Ok(at) => at,
        Err(e) => return failure(e),
    };
    if p.contains_key("watch_at") {
        let Ok(Some(at_ms)) = time(&p, "watch_at") else {
            return failure("Invalid Watch clock");
        };
        let end = at_ms / 1000 * 1000;
        if !matches!(kind, Query::Items | Query::WatchDetail(_))
            || !p.contains_key("epoch")
            || !p.contains_key("as_of")
            || !matches!((f.since_ms, f.until_ms), (None, None))
                && (f.since_ms, f.until_ms) != (Some(end - 60_000), Some(end))
        {
            return failure("Expected a pinned Watch minute or all retained activity");
        }
        let sources = match s.sources_at(at) {
            Ok(v) => v,
            Err(e) => return failure(e),
        };
        f.watch = Some(WatchClock {
            at_ms,
            demo: sources.demo,
        });
    }
    match kind {
        Query::WatchDetail(id) => match s.watch_detail(&f, at, id) {
            Ok(v) => json(&v, 16 * 1024),
            Err(e) => failure(e),
        },
        Query::Items => match s.page(&f, at, p.get("cursor").map(String::as_str)) {
            Ok(v) => json(&v, 64 * 1024),
            Err(e) => failure(e),
        },
        Query::Bins => match s.bins(&f, at, 60) {
            Ok(v) => json(&v, 64 * 1024),
            Err(e) => failure(e),
        },
        Query::Problems => match s.problems(&f, at) {
            Ok(mut groups) => {
                let matched = groups.len();
                groups.truncate(100);
                while serde_json::to_vec(&groups).is_ok_and(|v| v.len() > 48 * 1024) {
                    groups.pop();
                }
                json(
                    &serde_json::json!({"as_of":at.to_string(),"matched":matched,"omitted":matched.saturating_sub(groups.len()),"groups":groups}),
                    64 * 1024,
                )
            }
            Err(e) => failure(e),
        },
        Query::Sources => match s.sources_at(at) {
            Ok(sources) => json(
                &serde_json::json!({"as_of":at.to_string(),"sources":sources,"host_capabilities":crate::history::capabilities::HOSTS}),
                64 * 1024,
            ),
            Err(e) => failure(e),
        },
    }
}
async fn items(State(app): State<App>, req: Request) -> Response {
    read(&app, &req, Query::Items)
}
async fn bins(State(app): State<App>, req: Request) -> Response {
    read(&app, &req, Query::Bins)
}
async fn problems(State(app): State<App>, req: Request) -> Response {
    read(&app, &req, Query::Problems)
}
async fn sources(State(app): State<App>, req: Request) -> Response {
    read(&app, &req, Query::Sources)
}
fn record_detail(item: &crate::activity::model::Item, limit: usize) -> Response {
    #[derive(serde::Serialize)]
    struct Detail<'a> {
        #[serde(flatten)]
        item: &'a crate::activity::model::Item,
        #[serde(skip_serializing_if = "Option::is_none")]
        reliability_verdict: Option<crate::activity::reliability::ToolVerdict>,
    }
    json(
        &Detail {
            item,
            reliability_verdict: crate::activity::reliability::tool_verdict(item),
        },
        limit,
    )
}
async fn detail(State(app): State<App>, Path(id): Path<u64>, req: Request) -> Response {
    // Find shares the list predicate. Archive and private-input parameters
    // are deliberately outside this allowlist.
    if let Ok(p) = super::trace::query(&req, QUERY)
        && p.contains_key("watch_at")
    {
        if p.contains_key("cursor") {
            return failure("Unexpected detail cursor");
        }
        return read_query(&app, p, Query::WatchDetail(id));
    }
    let p = match super::trace::query(&req, &["epoch", "as_of", "input", "floor", "dataset"]) {
        Ok(p) => p,
        Err(e) => return e.into_response(),
    };
    let item = if p.contains_key("dataset") {
        let Ok(slot) = app.archive_readers.try_acquire_owned() else {
            return reliability::error_response("History reader busy");
        };
        let params = p.clone();
        tokio::task::spawn_blocking(move || {
            let _slot = slot;
            reliability::saved_item(&params, id)
        })
        .await
        .unwrap_or(Err("History storage error"))
    } else {
        if p.contains_key("floor") {
            return failure("Unexpected retention floor");
        }
        match app.shared.lock() {
            Ok(s) => watermark(&s, &p).and_then(|at| s.detail(id, at)),
            Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        }
    };
    match item {
        Ok(item) if p.contains_key("input") => {
            super::trace::private_input(&req, item.inspection.as_deref())
        }
        Ok(item) => record_detail(&item, 16 * 1024),
        Err(e) => reliability::error_response(e),
    }
}
async fn history_status(State(app): State<App>, req: Request) -> Response {
    if let Err(e) = super::trace::query(&req, &[]) {
        return e.into_response();
    }
    let Ok(slot) = app.archive_readers.try_acquire_owned() else {
        return reliability::error_response("History reader busy");
    };
    let answer=tokio::task::spawn_blocking(move||{
        let _slot=slot;
        let mut db=crate::history::Db::open(&crate::history::directory()?,false)?;
        db.maintain(crate::mcp::time::now_ms())?;
        let s=db.status()?;
        Ok::<_,crate::history::Error>(serde_json::json!({"enabled":s.enabled,"generation":s.generation,"watermark":s.watermark.to_string(),"floor":s.floor.to_string(),"days":s.days,"mib":s.mib}))
    }).await;
    match answer {
        Ok(Ok(v)) => json(&v, 4096),
        Ok(Err(crate::history::Error::Disabled)) => json(
            &serde_json::json!({"enabled":false,"generation":null}),
            4096,
        ),
        Ok(Err(crate::history::Error::Busy)) => reliability::error_response("History reader busy"),
        _ => reliability::error_response("History storage error"),
    }
}
async fn events(State(app): State<App>, req: Request) -> Response {
    if let Err(e) = super::trace::query(&req, &[]) {
        return e.into_response();
    }
    let Ok(permit) = app.streams.try_acquire_owned() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let body = stream::unfold(
        (
            app.shared,
            permit,
            String::new(),
            tokio::time::Instant::now(),
        ),
        |(shared, permit, mut last, mut sent)| async move {
            loop {
                let notification = shared.lock().ok().map(|s| serde_json::json!({"collector_epoch":s.epoch,"watermark":s.sequence.to_string(),"oldest_watermark":s.floor.to_string()}).to_string())?;
                if notification != last {
                    last = notification;
                    sent = tokio::time::Instant::now();
                    return Some((
                        Ok::<_, Infallible>(format!(
                            "retry: 1000\nevent: activity\ndata: {last}\n\n"
                        )),
                        (shared, permit, last, sent),
                    ));
                }
                if sent.elapsed() > Duration::from_secs(15) {
                    sent = tokio::time::Instant::now();
                    return Some((Ok(": keep-alive\n\n".into()), (shared, permit, last, sent)));
                }
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        },
    );
    (
        [
            (header::CONTENT_TYPE, "text/event-stream"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        Body::from_stream(body),
    )
        .into_response()
}
pub(super) fn router(shared: Shared) -> Router {
    Router::new()
        .route(
            "/activity/reliability",
            get(|| async { axum::response::Html(include_str!("../../web/reliability.html")) }),
        )
        .route(
            "/reliability.mjs",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript")],
                    include_str!("../../web/reliability.mjs"),
                )
            }),
        )
        .route(
            "/frozen-read.mjs",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript")],
                    include_str!("../../web/frozen-read.mjs"),
                )
            }),
        )
        .route(
            "/history-status.mjs",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript")],
                    include_str!("../../web/history-status.mjs"),
                )
            }),
        )
        .route(
            "/monitor-find.mjs",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript")],
                    include_str!("../../web/monitor-find.mjs"),
                )
            }),
        )
        .route(
            "/monitor-history.mjs",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript")],
                    include_str!("../../web/monitor-history.mjs"),
                )
            }),
        )
        .route(
            "/monitor-reliability.mjs",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript")],
                    include_str!("../../web/monitor-reliability.mjs"),
                )
            }),
        )
        .route(
            "/incident-export.mjs",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript")],
                    include_str!("../../web/incident-export.mjs"),
                )
            }),
        )
        .route(
            "/reliability-render.mjs",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript")],
                    include_str!("../../web/reliability-render.mjs"),
                )
            }),
        )
        .route(
            "/reliability.css",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/css")],
                    include_str!("../../web/reliability.css"),
                )
            }),
        )
        .route(
            "/activity.css",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/css")],
                    include_str!("../../web/activity.css"),
                )
            }),
        )
        .route(
            "/activity.mjs",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript")],
                    include_str!("../../web/activity.mjs"),
                )
            }),
        )
        .route(
            "/activity-format.mjs",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript")],
                    include_str!("../../web/activity-format.mjs"),
                )
            }),
        )
        .route(
            "/activity-feed.mjs",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript")],
                    include_str!("../../web/activity-feed.mjs"),
                )
            }),
        )
        .route(
            "/activity-detail.mjs",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript")],
                    include_str!("../../web/activity-detail.mjs"),
                )
            }),
        )
        .route(
            "/activity-sources.mjs",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript")],
                    include_str!("../../web/activity-sources.mjs"),
                )
            }),
        )
        .route("/api/activity/snapshot", get(snapshot))
        .route(
            "/api/activity/reliability/preview",
            get(reliability::preview),
        )
        .route(
            "/api/activity/reliability/download",
            get(reliability::download),
        )
        .route("/api/activity/reliability", get(reliability::summary))
        .route(
            "/api/activity/reliability/evidence",
            get(reliability::members),
        )
        .route(
            "/api/activity/reliability/projects",
            get(reliability::projects),
        )
        .route("/api/activity/items", get(items))
        .route("/api/activity/bins", get(bins))
        .route("/api/activity/problems", get(problems))
        .route("/api/activity/sources", get(sources))
        .route("/api/activity/item/{id}", get(detail))
        .route("/api/activity/history", get(history_status))
        .route("/api/activity/events", get(events))
        .with_state(App {
            shared,
            archive_readers: Arc::new(Semaphore::new(2)),
            streams: Arc::new(Semaphore::new(super::STREAMS)),
        })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn invalid_filters_and_epochs_fail_explicitly() {
        for (key, value) in [
            ("category", "other"),
            ("view", "other"),
            ("diagnostics", "1"),
            ("since", "-1"),
            ("outcome", "healthy"),
        ] {
            assert!(filters(&BTreeMap::from([(key.into(), value.into())])).is_err());
        }
        assert!(
            filters(&BTreeMap::from([
                ("since".into(), "20".into()),
                ("until".into(), "10".into())
            ]))
            .is_err()
        );
        assert!(
            watermark(
                &Store::default(),
                &BTreeMap::from([("epoch".into(), "old".into())])
            )
            .unwrap_err()
            .contains("restarted")
        );
    }
}
