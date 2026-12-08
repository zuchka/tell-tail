//! The local terminal reads a single versioned, bounded projection. It
//! does not acquire a file registry lock, start followers or consume SSE.
mod browser;
use crate::{
    log_sources::Manager,
    monitor::{
        collector::Collector,
        frame::{Frame, MAX_BYTES, Row},
    },
    snapshots::SnapshotReader,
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

enum Input {
    Activity(Box<Collector>),
    Standalone(SnapshotReader, bool),
}

pub(super) struct Monitor {
    input: Input,
    browser: browser::Cache,
    files: Arc<Mutex<Manager>>,
    latest: Option<(Instant, Bytes)>,
}

impl Monitor {
    pub fn new(collector: Collector, files: Arc<Mutex<Manager>>) -> Self {
        Self {
            input: Input::Activity(Box::new(collector)),
            browser: browser::Cache::default(),
            files,
            latest: None,
        }
    }

    pub fn standalone(reader: SnapshotReader, demo: bool, files: Arc<Mutex<Manager>>) -> Self {
        Self {
            input: Input::Standalone(reader, demo),
            files,
            browser: browser::Cache::default(),
            latest: None,
        }
    }

    fn project(&mut self) -> io::Result<Frame> {
        let sources = self
            .files
            .lock()
            .map_err(|_| io::Error::other("File manager unavailable"))?
            .monitor_inputs();
        let at = crate::mcp::time::now_ms();
        let (mut frame, activity) = match &mut self.input {
            Input::Activity(collector) => {
                let mut frame = collector.frame(at)?;
                let rows = std::mem::take(&mut frame.rows);
                (frame, rows)
            }
            Input::Standalone(reader, demo) => {
                let p = reader.latest();
                let label = crate::monitor::files::label(std::path::Path::new(&p.snapshot.source));
                let mut frame = Frame::new(p.snapshot.session_id.clone(), at);
                frame.demo = *demo;
                if sources.is_empty() {
                    let row = Row::single(label, &p);
                    frame.at_ms = row.observed_ms;
                    frame.push(row);
                } else {
                    frame.push(Row::log("primary".into(), label, &p, at));
                }
                (frame, vec![])
            }
        };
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
        Ok(frame)
    }

    fn browser_snapshot(&mut self) -> io::Result<Bytes> {
        if let Some(bytes) = self.browser.recent() {
            return Ok(bytes);
        }
        let frame = self.project()?;
        self.browser.publish(&frame)
    }

    fn snapshot(&mut self) -> io::Result<Bytes> {
        if let Some((time, bytes)) = &self.latest
            && time.elapsed() < Duration::from_millis(150)
        {
            return Ok(bytes.clone());
        }
        let mut frame = self.project()?;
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
    respond(monitor, req, Monitor::snapshot).await
}

pub(super) async fn browser(monitor: Arc<Mutex<Monitor>>, req: Request) -> Response {
    respond(monitor, req, Monitor::browser_snapshot).await
}

async fn respond(
    monitor: Arc<Mutex<Monitor>>,
    req: Request,
    encode: fn(&mut Monitor) -> io::Result<Bytes>,
) -> Response {
    if forbidden(&req) {
        return StatusCode::FORBIDDEN.into_response();
    }
    match tokio::task::spawn_blocking(move || encode(&mut *monitor.lock().ok()?).ok()).await {
        Ok(Some(bytes)) => ([(header::CONTENT_TYPE, "application/json")], bytes).into_response(),
        _ => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}
