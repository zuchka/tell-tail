//! A single validated selection, with no collector or history handle.
use super::{Filter, FrozenPage, Links, error_response, json};
use crate::{
    activity::{
        model::Item,
        reliability::mcp::{ReadyOrder, servers},
    },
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
use ring::digest::{SHA256, digest};
use serde_json::Value;
use std::sync::Arc;

struct Snapshot {
    order: ReadyOrder,
    items: Vec<Item>,
    selection: Selection,
    coverage: Value,
    fingerprint: String,
}
fn fingerprint(bytes: &[u8]) -> String {
    digest(&SHA256, bytes)
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
pub(in crate::web) fn routes(b: Bundle) -> Result<Router, &'static str> {
    let order = b.ready_order();
    let fingerprint = fingerprint(&b.encode()?);
    let items = b.items()?;
    let mut coverage =
        serde_json::json!({"trace":b.coverage.trace,"last_gap_ms":b.coverage.last_gap_ms});
    if order == ReadyOrder::LegacyAtOrAfter && super::is_mcp(&b.selection.by) {
        let filter = Filter::from_incident(&b.selection, order);
        if servers(items.iter().filter(|i| filter.in_range(i))).tied_ready {
            coverage["legacy_tie"] = true.into();
        }
    }
    for flag in b.coverage.flags {
        coverage[flag] = true.into();
    }
    let s = Arc::new(Snapshot {
        order,
        items,
        selection: b.selection,
        coverage,
        fingerprint,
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
    if (drill || !p.is_empty()) && p.get("bundle") != Some(&s.fingerprint) {
        return (
            StatusCode::GONE,
            "This link belongs to a different incident",
        )
            .into_response();
    }
    if !drill && p.keys().any(|k| k != "bundle") {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let cursor = p.remove("cursor");
    let frame = FrozenPage {
        f: &Filter::from_incident(&s.selection, s.order),
        items: &s.items,
        links: Links {
            base: format!("bundle={}", s.fingerprint),
            pin: format!("bundle={}", s.fingerprint),
        },
        epoch: &s.fingerprint,
        at: 1,
        coverage: &s.coverage,
    };
    match frame.render(&p, cursor, drill, |href, n| {
        Ok(format!(
            "{n}.{}",
            fingerprint(format!("{href}#offset={n}").as_bytes())
        ))
    }) {
        Ok(mut data) => {
            data["incident"] = serde_json::to_value(&s.selection).expect("typed selection");
            json(&data, 64 * 1024)
        }
        Err(e) => error_response(e),
    }
}
async fn record(State(s): State<Arc<Snapshot>>, Path(id): Path<u64>, req: Request) -> Response {
    match query(&req, &["bundle"]) {
        Err(e) => return e.into_response(),
        Ok(p) if p.get("bundle") != Some(&s.fingerprint) => {
            return StatusCode::GONE.into_response();
        }
        _ => {}
    }
    match s.items.iter().find(|i| i.id == id) {
        Some(i) => super::super::record_detail(i, 2 * crate::incident::MAX_BYTES),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}
