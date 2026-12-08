//! The local terminal reads a single versioned, bounded projection. It
//! does not acquire a file registry lock, start followers or consume SSE.
pub(super) mod browser;
use crate::{
    log_sources::Manager,
    monitor::{
        collector::Collector,
        frame::{MAX_BYTES, Row},
    },
};
use axum::{
    body::Bytes,
    extract::Request,
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use std::{
    io,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

pub(super) struct Monitor {
    collector: Collector,
    files: Arc<Mutex<Manager>>,
    latest: Option<(Instant, Bytes)>,
}

impl Monitor {
    pub fn new(collector: Collector, files: Arc<Mutex<Manager>>) -> Self {
        Self {
            collector,
            files,
            latest: None,
        }
    }

    fn snapshot(&mut self) -> io::Result<Bytes> {
        if let Some((time, bytes)) = &self.latest
            && time.elapsed() < Duration::from_millis(150)
        {
            return Ok(bytes.clone());
        }
        let at = crate::mcp::time::now_ms();
        let mut frame = self.collector.frame(at)?;
        let sources = self
            .files
            .lock()
            .map_err(|_| io::Error::other("File manager unavailable"))?
            .monitor_inputs();
        let activity = std::mem::take(&mut frame.rows);
        for source in sources {
            let key = format!("managed:{}", source.id);
            frame.push(match source.publication {
                Some(p) => Row::log(key, source.label, &p, at),
                None => Row::empty(
                    key,
                    source.label,
                    if source.paused { "Paused" } else { "Failed" },
                    at,
                ),
            });
        }
        for row in activity {
            frame.push(row);
        }
        // Keep all summaries when a collection of long previews is too big.
        let mut bytes = serde_json::to_vec(&frame)?;
        if bytes.len() > MAX_BYTES {
            for row in &mut frame.rows {
                if row.notes.len() > 3 {
                    row.context.push(format!(
                        "Showing 3 of {} retained previews",
                        row.notes.len()
                    ));
                    row.notes.truncate(3);
                    row.partial = true;
                }
            }
            bytes = serde_json::to_vec(&frame)?;
        }
        if bytes.len() > MAX_BYTES {
            return Err(io::Error::other("Monitor frame exceeds limit"));
        }
        let bytes = Bytes::from(bytes);
        self.latest = Some((Instant::now(), bytes.clone()));
        Ok(bytes)
    }
}

fn forbidden(req: &Request) -> bool {
    let headers = req.headers();
    // The v1 endpoint is explicitly local and collector-wide. Never widen a
    // chat-scoped request or accept query parameters as ambient authority.
    req.uri().query().is_some()
        || headers.contains_key("x-tell-tail-thread")
        || headers.get_all("x-tell-tail-monitor").iter().count() != 1
        || headers.get("x-tell-tail-monitor").is_none_or(|v| v != "1")
}

pub(super) async fn read(monitor: Arc<Mutex<Monitor>>, req: Request) -> Response {
    if forbidden(&req) {
        return StatusCode::FORBIDDEN.into_response();
    }
    match tokio::task::spawn_blocking(move || monitor.lock().ok()?.snapshot().ok()).await {
        Ok(Some(bytes)) => ([(header::CONTENT_TYPE, "application/json")], bytes).into_response(),
        _ => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}
