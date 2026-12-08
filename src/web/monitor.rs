//! The local terminal reads a single versioned, bounded projection. It
//! does not acquire a file registry lock, start followers or consume SSE.
mod browser;
use crate::{
    log_sources::Manager,
    monitor::{
        collector::Collector,
        frame::{Frame, MAX_BYTES, Row},
        scope::AgentScope,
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
    Activity(Box<Collector>, crate::mcp::log_metrics::Shared),
    Standalone(SnapshotReader, bool),
}

pub(super) struct Monitor {
    input: Input,
    browser: browser::Cache,
    files: Arc<Mutex<Manager>>,
    latest: Option<(Instant, Bytes)>,
}

impl Monitor {
    pub fn new(
        collector: Collector,
        logs: crate::mcp::log_metrics::Shared,
        files: Arc<Mutex<Manager>>,
    ) -> Self {
        Self {
            input: Input::Activity(Box::new(collector), logs),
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
            Input::Activity(collector, _) => {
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
        let mut frame = self.project()?;
        // A passive collector may be following files before any tool or MCP
        // observation arrives. Reuse its body-free aggregate, never a second
        // reader. It is a fallback, not another count of the same events.
        if frame.rows.is_empty()
            && let Input::Activity(_, logs) = &self.input
        {
            let snapshot = logs
                .lock()
                .map_err(|_| io::Error::other("Log metrics unavailable"))?
                .snapshot();
            if !snapshot.state.is_final() {
                let publication = crate::snapshots::PublishedSnapshot {
                    generation: (snapshot.elapsed_seconds * 1000.) as u64,
                    snapshot,
                };
                let mut row = Row::log(
                    "desktop".into(),
                    "Desktop logs".into(),
                    &publication,
                    frame.at_ms,
                );
                row.context
                    .push("Aggregate counts only · no log bodies retained".into());
                frame.push(row);
            }
        }
        self.browser.publish(&frame)
    }

    fn snapshot(&mut self) -> io::Result<Bytes> {
        if let Some((time, bytes)) = &self.latest
            && time.elapsed() < Duration::from_millis(150)
        {
            return Ok(bytes.clone());
        }
        let bytes = Self::encode(self.project()?)?;
        self.latest = Some((Instant::now(), bytes.clone()));
        Ok(bytes)
    }

    fn agents(&mut self, scope: AgentScope) -> io::Result<Bytes> {
        let Input::Activity(collector, _) = &mut self.input else {
            return Err(io::Error::other("No desktop activity on this collector"));
        };
        let mut frame = collector.frame(crate::mcp::time::now_ms())?;
        scope.retain(&mut frame);
        Self::encode(frame)
    }

    fn encode(mut frame: Frame) -> io::Result<Bytes> {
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
        Ok(Bytes::from(bytes))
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
    let mut scopes = req.headers().get_all("x-tell-tail-agents").iter();
    if let Some(value) = scopes.next() {
        let Some(scope) = value.to_str().ok().and_then(AgentScope::parse) else {
            return StatusCode::BAD_REQUEST.into_response();
        };
        if scopes.next().is_some() {
            return StatusCode::BAD_REQUEST.into_response();
        }
        return respond(monitor, req, move |m| m.agents(scope)).await;
    }
    respond(monitor, req, Monitor::snapshot).await
}

pub(super) async fn browser(monitor: Arc<Mutex<Monitor>>, req: Request) -> Response {
    respond(monitor, req, Monitor::browser_snapshot).await
}

async fn respond(
    monitor: Arc<Mutex<Monitor>>,
    req: Request,
    encode: impl FnOnce(&mut Monitor) -> io::Result<Bytes> + Send + 'static,
) -> Response {
    if forbidden(&req) {
        return StatusCode::FORBIDDEN.into_response();
    }
    match tokio::task::spawn_blocking(move || encode(&mut *monitor.lock().ok()?).ok()).await {
        Ok(Some(bytes)) => ([(header::CONTENT_TYPE, "application/json")], bytes).into_response(),
        _ => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}
