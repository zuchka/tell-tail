//! Authenticated loopback OTLP HTTP/protobuf intake; no raw payload storage.
use super::{
    agent::Agent,
    bridge::{self, Grant},
    live::Shared,
    otlp::{self, Batch},
};
use axum::{
    Router,
    body::to_bytes,
    extract::{Request, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::post,
};
use hyper::server::conn::http1;
use hyper_util::{
    rt::{TokioIo, TokioTimer},
    service::TowerToHyperService,
};
use std::{
    fs::{File, OpenOptions},
    io::{self, Read, Write},
    net::{Ipv4Addr, TcpListener},
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
        mpsc::{self, SyncSender},
    },
    thread::{self, JoinHandle},
    time::Duration,
};
use tokio::{sync::Semaphore, task::JoinSet};
const TIMEOUT: Duration = Duration::from_secs(2);
#[derive(Clone)]
struct App {
    shared: Shared,
    host: String,
    token: String,
    grants: std::path::PathBuf,
    epoch: String,
    inspect: bool,
    queue: SyncSender<Batch>,
    queued_events: Arc<AtomicUsize>,
}
pub struct Running {
    worker: Option<JoinHandle<()>>,
    stop: Arc<AtomicUsize>,
    pub port: u16,
}
pub(super) fn token(path: &Path) -> io::Result<String> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let mut file = match OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
    {
        Ok(mut f) => {
            let mut bytes = [0; 32];
            File::open("/dev/urandom")?.read_exact(&mut bytes)?;
            let key: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
            writeln!(f, "{key}")?;
            return Ok(key);
        }
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => crate::platform::open_regular(path)?,
        Err(e) => return Err(e),
    };
    if file.metadata()?.permissions().mode() & 0o077 != 0 {
        return Err(io::Error::other(
            "Trace credential file must be private (chmod 600)",
        ));
    }
    let mut bytes = Vec::new();
    (&mut file).take(66).read_to_end(&mut bytes)?;
    let key = std::str::from_utf8(&bytes)
        .map_err(|_| io::Error::other("Invalid trace credential file"))?
        .trim();
    if key.len() != 64 || !key.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(io::Error::other("Invalid trace credential file"));
    }
    Ok(key.to_owned())
}
impl Running {
    pub fn start(
        port: u16,
        key_path: &Path,
        config_out: Option<&Path>,
        chat_index: Option<&Path>,
        shared: Shared,
        stop: Arc<AtomicUsize>,
    ) -> io::Result<Self> {
        use std::os::unix::fs::OpenOptionsExt;
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))?;
        listener.set_nonblocking(true)?;
        let host = listener.local_addr()?.to_string();
        let port = listener.local_addr()?.port();
        let token = token(key_path)?;
        if let Some(path) = config_out {
            let mut f = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(path)?;
            f.write_all(
                super::setup_config::fragment(port, &token, chat_index.is_some()).as_bytes(),
            )?;
        }
        let inspect = chat_index.is_some();
        let mut names = chat_index.map(|p| super::chat_names::Names::new(p.to_owned()));
        let (tx, rx) = mpsc::sync_channel::<Batch>(4);
        let queue_state = shared.clone();
        let queued_events = Arc::new(AtomicUsize::new(0));
        let consumer_events = queued_events.clone();
        let grants = key_path.with_extension("agents");
        let consumer = thread::Builder::new()
            .name("tell-tail-trace-store".into())
            .spawn(move || {
                while let Ok(mut batch) = rx.recv() {
                    if let Some(names) = names.as_mut().filter(|_| !batch.observations.is_empty()) {
                        names.refresh();
                        for observation in &mut batch.observations {
                            if observation.origin.agent == Agent::Codex
                                && let Some(context) = &mut observation.inspection
                            {
                                Arc::make_mut(context).chat = names.get(&observation.execution_id);
                            }
                        }
                    }
                    if batch
                        .observations
                        .first()
                        .is_some_and(|o| o.origin.agent == Agent::ClaudeCode)
                        && let Ok(grant) = Grant::read(&grants, Agent::ClaudeCode)
                        && grant.inspect
                        && let Some(root) = grant.projects
                    {
                        for o in batch.observations.iter_mut().take(16) {
                            super::claude_inspect::enrich(&root, o);
                        }
                    }
                    let count = batch.observations.len() + batch.links.len();
                    let Ok(mut s) = queue_state.lock() else { break };
                    s.accepted_batches += 1;
                    s.ignored_records += batch.ignored as u64;
                    let now = crate::mcp::time::now_ms();
                    s.last_received_ms = Some(now);
                    for link in batch.links {
                        s.links.push(link);
                    }
                    for o in batch.observations {
                        match s.store.accept(o, now, false) {
                            Ok(Some(c))
                                if c.completion_observed && c.terminal_received_ms == Some(now) =>
                            {
                                s.results.insert(c.origin.agent, now);
                                if c.origin.agent == Agent::Codex {
                                    s.last_result_ms = Some(now)
                                }
                            }
                            Ok(_) => (),
                            Err(_) => {
                                s.rejected_records += 1;
                                s.last_rejection = Some("invalid_observation");
                                s.last_rejected_ms = Some(now);
                            }
                        }
                    }
                    consumer_events.fetch_sub(count, Ordering::Relaxed);
                }
            })?;
        let epoch = shared
            .lock()
            .map_err(|_| io::Error::other("Trace state failed"))?
            .store
            .snapshot()
            .collector_epoch;
        let app = App {
            shared: shared.clone(),
            host: host.clone(),
            token,
            grants: key_path.with_extension("agents"),
            epoch,
            inspect,
            queue: tx,
            queued_events,
        };
        let cancel = stop.clone();
        {
            let mut s = shared
                .lock()
                .map_err(|_| io::Error::other("Trace state failed"))?;
            s.inspecting = inspect;
            s.turn_root = chat_index.and_then(Path::parent).map(Path::to_path_buf);
            s.receiver_port = Some(port);
            s.enabled = true;
            s.running = true;
        }
        let worker = thread::Builder::new()
            .name("tell-tail-trace-http".into())
            .spawn(move || {
                let result = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .and_then(|rt| rt.block_on(serve(listener, app, cancel)));
                let _ = consumer.join();
                if let Ok(mut s) = shared.lock() {
                    s.running = false;
                    if result.is_err() {
                        s.rejected_batches += 1;
                        s.last_rejected_ms = Some(crate::mcp::time::now_ms());
                    }
                }
            })?;
        crate::writer::diagnostic(&format!(
            "tell-tail: trace intake http://{host}/v1/logs · result-only · in-memory\n"
        ));
        Ok(Self {
            worker: Some(worker),
            stop,
            port,
        })
    }
    pub fn join(&mut self) -> io::Result<()> {
        self.worker.take().map_or(Ok(()), |w| {
            w.join()
                .map_err(|_| io::Error::other("Trace receiver failed"))
        })
    }
}
impl Drop for Running {
    fn drop(&mut self) {
        let _ = self
            .stop
            .compare_exchange(0, 1, Ordering::Relaxed, Ordering::Relaxed);
        let _ = self.join();
    }
}
fn request_status(req: &Request, app: &App, grant: Option<&Grant>) -> Option<StatusCode> {
    let h = req.headers();
    if req.uri().authority().is_some()
        || req.uri().scheme().is_some()
        || req.uri().query().is_some()
    {
        return Some(StatusCode::BAD_REQUEST);
    }
    if h.contains_key(header::ORIGIN) {
        return Some(StatusCode::FORBIDDEN);
    }
    // Older local Claude runtimes stream protobuf without a length. Hyper
    // handles framing. Keep the same byte cap and absolute deadline.
    let chunked = req.uri().path() == "/v1/agents/claude_code/logs"
        && !h.contains_key(header::CONTENT_LENGTH)
        && h.get_all(header::TRANSFER_ENCODING).iter().count() == 1
        && h[header::TRANSFER_ENCODING] == "chunked";
    for name in [
        "host",
        "content-length",
        "content-type",
        "x-tell-tail-probe-key",
    ] {
        if !(chunked && name == "content-length") && h.get_all(name).iter().count() != 1 {
            return Some(StatusCode::BAD_REQUEST);
        }
    }
    if h[header::HOST] != app.host {
        return Some(StatusCode::FORBIDDEN);
    }
    let supplied = h["x-tell-tail-probe-key"].as_bytes();
    let expected = grant.map_or(&app.token, |g| &g.token).as_bytes();
    if supplied.len() != expected.len()
        || supplied
            .iter()
            .zip(expected)
            .fold(0u8, |a, (b, c)| a | (b ^ c))
            != 0
    {
        return Some(StatusCode::FORBIDDEN);
    }
    if (!chunked && h.contains_key(header::TRANSFER_ENCODING))
        || h.contains_key(header::CONTENT_ENCODING)
        || h[header::CONTENT_TYPE]
            != if grant.is_some() && req.uri().path() != "/v1/agents/claude_code/logs" {
                "application/json"
            } else {
                "application/x-protobuf"
            }
    {
        return Some(StatusCode::UNSUPPORTED_MEDIA_TYPE);
    }
    if chunked {
        return None;
    }
    let length = h[header::CONTENT_LENGTH]
        .to_str()
        .ok()
        .and_then(|s| s.parse::<usize>().ok());
    if length.is_none() {
        return Some(StatusCode::BAD_REQUEST);
    }
    if length.is_some_and(|n| n > otlp::MAX_BODY) {
        return Some(StatusCode::PAYLOAD_TOO_LARGE);
    }
    None
}
async fn intake(State(app): State<App>, req: Request) -> Response {
    let result = async {
        let grant = if let Some(name) = req.uri().path().strip_prefix("/v1/agents/") {
            let name = name
                .strip_suffix("/check")
                .or_else(|| name.strip_suffix("/logs"))
                .or_else(|| name.strip_suffix("/session"))
                .unwrap_or(name);
            let Some(agent) = Agent::ALL
                .into_iter()
                .find(|a| *a != Agent::Codex && a.client() == name)
            else {
                return StatusCode::FORBIDDEN;
            };
            let Ok(grant) = Grant::read(&app.grants, agent) else {
                return StatusCode::FORBIDDEN;
            };
            if app.host != format!("127.0.0.1:{}", grant.port) {
                return StatusCode::FORBIDDEN;
            }
            Some(grant)
        } else {
            None
        };
        if grant.is_none() && app.grants.with_file_name("receiver-only").is_file() {
            return StatusCode::FORBIDDEN;
        }
        if let Some(status) = request_status(&req, &app, grant.as_ref()) {
            if let Ok(mut s) = app.shared.lock() {
                s.last_rejection = Some(match status {
                    StatusCode::PAYLOAD_TOO_LARGE => "body_limit",
                    StatusCode::FORBIDDEN => "access_denied",
                    StatusCode::UNSUPPORTED_MEDIA_TYPE => "unsupported_encoding",
                    _ => "request_headers",
                });
            }
            return status;
        }
        if req.uri().path().ends_with("/check") {
            return if req.headers()[header::CONTENT_LENGTH] == "0" {
                StatusCode::OK
            } else {
                StatusCode::BAD_REQUEST
            };
        }
        let saved = req.uri().path() == "/v1/agents/pi/session";
        let claude = req.uri().path() == "/v1/agents/claude_code/logs";
        let spans = req.uri().path() == "/v1/traces";
        let body =
            match tokio::time::timeout(TIMEOUT, to_bytes(req.into_body(), otlp::MAX_BODY)).await {
                Ok(Ok(b)) => b,
                _ => return StatusCode::BAD_REQUEST,
            };
        let decoded = if claude {
            otlp::claude::decode(&body, &app.epoch)
        } else if let Some(grant) = &grant {
            bridge::decode(&body, grant, &app.epoch).map(|mut batch| {
                if saved {
                    for o in &mut batch.observations {
                        o.origin.method = super::agent::Method::Session;
                        o.inspection = None;
                        o.parent_call_id = None;
                    }
                }
                batch
            })
        } else if spans {
            otlp::decode_links(&body)
        } else {
            otlp::decode_inspected(&body, &app.epoch, app.inspect)
        };
        let batch = match decoded {
            Ok(b) => b,
            Err(e) => {
                if let Ok(mut s) = app.shared.lock() {
                    s.last_rejection = Some(e.0);
                }
                return StatusCode::BAD_REQUEST;
            }
        };
        let count = batch.observations.len() + batch.links.len();
        if app
            .queued_events
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                n.checked_add(count).filter(|n| *n <= 1024)
            })
            .is_err()
        {
            if let Ok(mut s) = app.shared.lock() {
                s.last_rejection = Some("queue_full");
            }
            return StatusCode::SERVICE_UNAVAILABLE;
        }
        if app.queue.try_send(batch).is_err() {
            app.queued_events.fetch_sub(count, Ordering::Relaxed);
            if let Ok(mut s) = app.shared.lock() {
                s.last_rejection = Some("queue_full");
            }
            return StatusCode::SERVICE_UNAVAILABLE;
        }
        StatusCode::OK
    }
    .await;
    if result != StatusCode::OK
        && let Ok(mut s) = app.shared.lock()
    {
        s.rejected_batches += 1;
        s.last_rejected_ms = Some(crate::mcp::time::now_ms());
    }
    (
        result,
        [
            (header::CONTENT_TYPE, "application/x-protobuf"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        "",
    )
        .into_response()
}
async fn serve(listener: TcpListener, app: App, stop: Arc<AtomicUsize>) -> io::Result<()> {
    let listener = tokio::net::TcpListener::from_std(listener)?;
    let mut router = Router::new()
        .route("/v1/logs", post(intake))
        .route("/v1/check", post(intake))
        .route("/v1/agents/pi/session", post(intake))
        .route("/v1/agents/claude_code/logs", post(intake))
        .route("/v1/agents/{agent}/check", post(intake))
        .route("/v1/agents/{agent}", post(intake));
    if app.inspect {
        router = router.route("/v1/traces", post(intake));
    }
    let router = router.with_state(app);
    let slots = Arc::new(Semaphore::new(4));
    let mut tasks = JoinSet::new();
    let mut tick = tokio::time::interval(Duration::from_millis(100));
    while stop.load(Ordering::Relaxed) == 0 {
        tokio::select! {
            _=tick.tick()=>(),
            _=tasks.join_next(),if !tasks.is_empty()=>(),
            result=listener.accept()=>{let(socket,_)=result?;let Ok(permit)=slots.clone().try_acquire_owned()else{continue};let service=TowerToHyperService::new(router.clone());tasks.spawn(async move{let _permit=permit;let conn=http1::Builder::new().timer(TokioTimer::new()).keep_alive(false).max_headers(32).max_buf_size(8192).header_read_timeout(TIMEOUT).serve_connection(TokioIo::new(socket),service);let _=tokio::time::timeout(TIMEOUT,conn).await;});}
        }
    }
    tasks.abort_all();
    while tasks.join_next().await.is_some() {}
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{net::TcpStream, sync::Mutex};
    fn send(port: u16, key: &str, body: &[u8], extra: &str) -> String {
        let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        write!(s,"POST /v1/logs HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Length: {}\r\nContent-Type: application/x-protobuf\r\nx-tell-tail-probe-key: {key}\r\n{extra}\r\n",body.len()).unwrap();
        s.write_all(body).unwrap();
        let mut bytes = Vec::new();
        s.read_to_end(&mut bytes).unwrap();
        String::from_utf8(bytes).unwrap()
    }
    #[test]
    fn real_receiver_enforces_access_and_ingests_metadata() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("key");
        let config = dir.path().join("otel.toml");
        let state = Arc::new(Mutex::new(super::super::live::State::default()));
        let stop = Arc::new(AtomicUsize::new(0));
        let mut running =
            Running::start(0, &path, Some(&config), None, state.clone(), stop.clone()).unwrap();
        let key = std::fs::read_to_string(&path).unwrap();
        let key = key.trim();
        for (extra, credential, status) in [
            ("Origin: http://127.0.0.1\r\n", key, "403"),
            ("", "wrong", "403"),
            ("Content-Encoding: gzip\r\n", key, "415"),
        ] {
            assert!(
                send(running.port, credential, b"", extra)
                    .starts_with(&format!("HTTP/1.1 {status}"))
            );
        }
        assert!(send(running.port, key, b"", "").starts_with("HTTP/1.1 200"));
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while state.lock().unwrap().accepted_batches == 0 && std::time::Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        {
            let s = state.lock().unwrap();
            assert!(s.last_received_ms.is_some());
            assert!(s.last_rejected_ms.is_some());
            assert!(s.last_result_ms.is_none());
        }
        let body = include_bytes!("../../tests/fixtures/tool-trace/codex-result.pb");
        assert!(send(running.port, key, body, "").starts_with("HTTP/1.1 200"));
        assert!(send(running.port, key, body, "").starts_with("HTTP/1.1 200"));
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while state.lock().unwrap().accepted_batches < 3 && std::time::Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        let s = state.lock().unwrap();
        assert_eq!(s.store.snapshot().retained_calls, 1);
        assert_eq!(s.accepted_batches, 3);
        assert!(s.last_result_ms.is_some());
        assert_eq!(s.rejected_batches, 3);
        let page = s.store.page(&Default::default(), None, None).unwrap();
        let json = serde_json::to_string(&page).unwrap();
        assert!(json.contains("railway"));
        assert!(!json.contains("PRIVATE"));
        drop(s);
        stop.store(1, Ordering::Relaxed);
        running.join().unwrap();
        assert!(!state.lock().unwrap().running);
        assert!(config.exists());
    }
}

#[cfg(test)]
mod saturation_tests {
    use super::*;
    #[tokio::test]
    async fn saturated_event_budget_rejects_without_acknowledging_or_growing_queue() {
        let shared = Arc::new(std::sync::Mutex::new(super::super::live::State::default()));
        let (queue, _rx) = mpsc::sync_channel(4);
        let budget = Arc::new(AtomicUsize::new(1024));
        let app = App {
            shared: shared.clone(),
            host: "127.0.0.1:4318".into(),
            token: "a".repeat(64),
            grants: Default::default(),
            epoch: "epoch".into(),
            inspect: false,
            queue,
            queued_events: budget.clone(),
        };
        let body = include_bytes!("../../tests/fixtures/tool-trace/codex-result.pb");
        let req = Request::builder()
            .method("POST")
            .uri("/v1/logs")
            .header("host", "127.0.0.1:4318")
            .header("content-type", "application/x-protobuf")
            .header("content-length", body.len())
            .header("x-tell-tail-probe-key", "a".repeat(64))
            .body(axum::body::Body::from(body.as_slice()))
            .unwrap();
        assert_eq!(
            intake(State(app), req).await.status(),
            StatusCode::SERVICE_UNAVAILABLE
        );
        assert_eq!(budget.load(Ordering::Relaxed), 1024);
        assert_eq!(shared.lock().unwrap().accepted_batches, 0);
        assert_eq!(shared.lock().unwrap().rejected_batches, 1);
    }
}

#[cfg(test)]
mod bridge_tests {
    use super::*;
    use std::{fs, os::unix::fs::PermissionsExt, sync::Mutex};
    #[test]
    fn only_claude_logs_admit_authenticated_chunked_protobuf() {
        let (queue, _rx) = mpsc::sync_channel(1);
        let app = App {
            shared: Default::default(),
            host: "127.0.0.1:4318".into(),
            token: "a".repeat(64),
            grants: Default::default(),
            epoch: "test".into(),
            inspect: false,
            queue,
            queued_events: Default::default(),
        };
        let grant = Grant {
            agent: Agent::ClaudeCode,
            port: 4318,
            token: "b".repeat(64),
            projects: None,
            inspect: false,
        };
        let req = |path: &str| {
            Request::builder()
                .uri(path)
                .header("host", &app.host)
                .header("transfer-encoding", "chunked")
                .header("content-type", "application/x-protobuf")
                .header("x-tell-tail-probe-key", &grant.token)
                .body(axum::body::Body::empty())
                .unwrap()
        };
        assert_eq!(
            request_status(&req("/v1/agents/claude_code/logs"), &app, Some(&grant)),
            None
        );
        assert!(request_status(&req("/v1/logs"), &app, None).is_some());
    }
    #[test]
    fn bridge_is_authenticated_scoped_bounded_and_private() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test key");
        let state = Arc::new(Mutex::new(super::super::live::State::default()));
        let stop = Arc::new(AtomicUsize::new(0));
        let mut running =
            Running::start(0, &path, None, None, state.clone(), stop.clone()).unwrap();
        let grants = path.with_extension("agents");
        fs::create_dir(&grants).unwrap();
        let grant = Grant {
            projects: None,
            agent: Agent::Pi,
            token: "a".repeat(64),
            inspect: false,
            port: running.port,
        };
        let file = Grant::path(&grants, Agent::Pi);
        fs::write(&file, serde_json::to_vec(&grant).unwrap()).unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
        let client: ureq::Agent = ureq::Agent::config_builder()
            .proxy(None)
            .max_redirects(0)
            .http_status_as_error(false)
            .build()
            .into();
        let send = |agent: &str, key: &str, data: &str| {
            client
                .post(format!(
                    "http://127.0.0.1:{}/v1/agents/{agent}",
                    running.port
                ))
                .header("x-tell-tail-probe-key", key)
                .content_type("application/json")
                .send(data)
                .unwrap()
                .status()
                .as_u16()
        };
        let body = r#"{"version":1,"session":"PRIVATE","call":"PRIVATE","phase":"completed","tool":"bash","command":"PRIVATE"}"#;
        assert_eq!(send("pi/check", &grant.token, ""), 200);
        {
            let s = state.lock().unwrap();
            assert!(s.results.is_empty() && s.last_received_ms.is_none());
            assert_eq!(s.accepted_batches, 0);
            assert_eq!(s.store.snapshot().retained_calls, 0);
        }
        assert_eq!(send("pi", "wrong", body), 403);
        assert_eq!(send("cursor_editor", &grant.token, body), 403);
        assert_eq!(send("pi", &grant.token, "[]"), 400);
        assert_eq!(send("pi", &grant.token, &"x".repeat(16385)), 400);
        assert_eq!(send("pi", &grant.token, body), 200);
        for _ in 0..100 {
            if !state.lock().unwrap().results.is_empty() {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        let s = state.lock().unwrap();
        let calls = s.store.updates_after(0);
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].origin.agent, Agent::Pi);
        assert!(calls[0].inspection.is_none() && s.last_result_ms.is_none());
        assert!(!serde_json::to_string(&calls).unwrap().contains("PRIVATE"));
        drop(s);
        stop.store(1, Ordering::Relaxed);
        running.join().unwrap();
    }
}
