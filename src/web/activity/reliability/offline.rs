//! A single validated selection, with no collector or history handle.
use super::{Filter, FrozenPage, Links, error_response, json};
use crate::{
    activity::model::Item,
    incident::{Bundle, Selection},
    web::trace::query,
};
use axum::{
    Router,
    extract::{Path, Request, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::get,
};
use serde_json::Value;
use std::{collections::hash_map::RandomState, hash::BuildHasher, sync::Arc};

struct Snapshot {
    items: Vec<Item>,
    selection: Selection,
    coverage: Value,
    cursor_key: RandomState,
}
pub(in crate::web) fn routes(b: Bundle) -> Result<Router, &'static str> {
    let items = b.items()?;
    let mut coverage =
        serde_json::json!({"trace":b.coverage.trace,"last_gap_ms":b.coverage.last_gap_ms});
    for flag in b.coverage.flags {
        coverage[flag] = true.into();
    }
    let s = Arc::new(Snapshot {
        items,
        selection: b.selection,
        coverage,
        cursor_key: RandomState::new(),
    });
    Ok(Router::new()
        .route(super::BASE, get(page))
        .route("/api/activity/reliability/evidence", get(page))
        .route("/api/activity/item/{id}", get(record))
        .with_state(s))
}
async fn page(State(s): State<Arc<Snapshot>>, req: Request) -> Response {
    let drill = req.uri().path().ends_with("/evidence");
    let mut p = match query(&req, &["bundle", "group", "metric", "issue", "cursor"]) {
        Ok(v) => v,
        Err(status) => return status.into_response(),
    };
    if p.get("bundle").is_some_and(|v| v != "1") || (!drill && p.keys().any(|k| k != "bundle")) {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let cursor = p.remove("cursor");
    let frame = FrozenPage {
        f: &Filter::from_incident(&s.selection),
        items: &s.items,
        links: Links {
            base: "bundle=1".into(),
            pin: "bundle=1".into(),
        },
        epoch: "incident",
        at: 1,
        coverage: &s.coverage,
    };
    match frame.render(&p, cursor, drill, |href, n| {
        Ok(format!("{n}.{}", s.cursor_key.hash_one((href, n))))
    }) {
        Ok(mut data) => {
            data["incident"] = serde_json::to_value(&s.selection).expect("typed selection");
            json(&data, 64 * 1024)
        }
        Err(e) => error_response(e),
    }
}
async fn record(State(s): State<Arc<Snapshot>>, Path(id): Path<u64>, req: Request) -> Response {
    if query(&req, &["bundle"]).is_err() {
        return StatusCode::BAD_REQUEST.into_response();
    }
    match s.items.iter().find(|i| i.id == id) {
        Some(i) => super::super::record_detail(i, 2 * crate::incident::MAX_BYTES),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}
