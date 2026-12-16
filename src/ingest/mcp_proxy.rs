//! Universal MCP transparent tap (`tt mcp-proxy`) for stdio MCP servers across
//! EVERY host (Codex, Claude Code, Claude Desktop, Cursor, VS Code, Zed) and OS.
//!
//! Unlike passive Electron log regexes, this intercepts actual JSON-RPC 2.0
//! requests, tool names, arguments, responses, errors, exact round-trip latency,
//! and server stderr tracebacks — while passing bytes straight through untouched
//! and failing completely open if storage/IPC is unavailable.

use crate::{
    event::{
        BlobKind, EventKind, HostStatus, NewEvent, RawBlob, Severity, SourceKind, now_ms,
        sanitize_summary,
    },
    ingest::{
        framing::Framer,
        parse::{Classifier, multiline::MultilineGrouper},
    },
};
use serde_json::Value;
use std::{
    collections::HashMap,
    io,
    path::Path,
    process::Stdio,
    sync::{Arc, Mutex},
    time::Instant,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    process::Command,
};

const MAX_PENDING_RPCS: usize = 512;
const MAX_RPC_LINE_BYTES: usize = 2 * 1024 * 1024;
const MULTILINE_IDLE_FLUSH: std::time::Duration = std::time::Duration::from_millis(150);
const LIFECYCLE_START_CALL_ID: &str = "lifecycle:start";
const LIFECYCLE_EXIT_CALL_ID: &str = "lifecycle:exit";

#[derive(Clone, Debug)]
struct PendingRpc {
    method: String,
    tool_name: Option<String>,
    call_id: String,
    started_at: Instant,
    input_blob: Option<RawBlob>,
}

/// Stateful JSON-RPC 2.0 request/response correlator for one MCP server session.
pub struct McpTracker {
    server_name: String,
    session_id: String,
    project_id: Option<String>,
    transport: &'static str,
    initialized: bool,
    pending: HashMap<String, PendingRpc>,
}

impl McpTracker {
    pub fn new(server_name: impl Into<String>, project_id: Option<String>) -> Self {
        Self::with_transport(server_name, project_id, "stdio-proxy")
    }

    #[cfg(feature = "web")]
    fn new_http(server_name: impl Into<String>, project_id: Option<String>) -> Self {
        Self::with_transport(server_name, project_id, "http-proxy")
    }

    fn with_transport(
        server_name: impl Into<String>,
        project_id: Option<String>,
        transport: &'static str,
    ) -> Self {
        let server_name = server_name.into();
        let session_id = format!("mcp-{}-{}-{}", server_name, std::process::id(), now_ms());
        Self {
            server_name,
            session_id,
            project_id,
            transport,
            initialized: false,
            pending: HashMap::new(),
        }
    }

    pub fn session_id(&self) -> &str {
        &self.session_id
    }

    pub fn lifecycle_event(
        &self,
        status: HostStatus,
        summary: impl Into<String>,
        exit_code: Option<i32>,
        output: Option<RawBlob>,
    ) -> NewEvent {
        self.lifecycle_event_with_call_id(None, status, summary, exit_code, output)
    }

    fn lifecycle_event_with_call_id(
        &self,
        call_id: Option<String>,
        status: HostStatus,
        summary: impl Into<String>,
        exit_code: Option<i32>,
        output: Option<RawBlob>,
    ) -> NewEvent {
        let failed = matches!(status, HostStatus::Failed)
            || (!matches!(status, HostStatus::Cancelled) && exit_code.is_some_and(|c| c != 0));
        NewEvent {
            ts_ms: now_ms(),
            project_id: self.project_id.clone(),
            source_kind: SourceKind::Mcp,
            source_name: self.server_name.clone(),
            session_id: Some(self.session_id.clone()),
            call_id,
            parent_call_id: None,
            event_kind: EventKind::McpLifecycle,
            tool_name: None,
            host_status: Some(status),
            tool_error: if matches!(status, HostStatus::Cancelled) {
                Some(false)
            } else {
                exit_code.map(|c| c != 0)
            },
            exit_code,
            duration_ms: None,
            severity: if failed {
                Some(Severity::Error)
            } else {
                Some(Severity::Info)
            },
            summary: sanitize_summary(&summary.into()),
            input: None,
            output,
            metadata: Some(serde_json::json!({ "transport": self.transport })),
        }
    }

    fn fail_pending_on_exit(&mut self, cancelled: bool, exit_code: i32) -> Vec<NewEvent> {
        let mut out = Vec::new();
        for (_, pending) in self.pending.drain() {
            let duration_ms = pending.started_at.elapsed().as_millis() as i64;
            let label = pending.tool_name.as_deref().unwrap_or(&pending.method);
            let (host_status, tool_error, summary) = if cancelled {
                (
                    HostStatus::Cancelled,
                    Some(false),
                    format!("{label} — cancelled on server stop ({duration_ms}ms)"),
                )
            } else {
                (
                    HostStatus::Failed,
                    Some(true),
                    format!(
                        "{label} — server exited (code {exit_code}) before reply ({duration_ms}ms)"
                    ),
                )
            };
            out.push(NewEvent {
                ts_ms: now_ms(),
                project_id: self.project_id.clone(),
                source_kind: SourceKind::Mcp,
                source_name: self.server_name.clone(),
                session_id: Some(self.session_id.clone()),
                call_id: Some(pending.call_id),
                parent_call_id: None,
                event_kind: EventKind::McpRpc,
                tool_name: pending.tool_name,
                host_status: Some(host_status),
                tool_error,
                exit_code: None,
                duration_ms: Some(duration_ms),
                severity: None,
                summary: sanitize_summary(&summary),
                input: pending.input_blob,
                output: None,
                metadata: Some(serde_json::json!({
                    "transport": self.transport,
                    "method": pending.method,
                })),
            });
        }
        out
    }

    /// Observe one raw client -> server JSON-RPC line.
    pub fn on_client_line(&mut self, line: &[u8]) -> Vec<NewEvent> {
        let Ok(value) = serde_json::from_slice::<Value>(line) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        match value {
            Value::Array(items) => {
                for item in items {
                    if let Some(ev) = self.handle_client_msg(&item) {
                        out.push(ev);
                    }
                }
            }
            Value::Object(_) => {
                if let Some(ev) = self.handle_client_msg(&value) {
                    out.push(ev);
                }
            }
            _ => {}
        }
        out
    }

    /// Observe one raw server -> client JSON-RPC line.
    pub fn on_server_line(&mut self, line: &[u8]) -> Vec<NewEvent> {
        let Ok(value) = serde_json::from_slice::<Value>(line) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        match value {
            Value::Array(items) => {
                for item in items {
                    if let Some(ev) = self.handle_server_msg(&item) {
                        out.push(ev);
                    }
                }
            }
            Value::Object(_) => {
                if let Some(ev) = self.handle_server_msg(&value) {
                    out.push(ev);
                }
            }
            _ => {}
        }
        out
    }

    fn handle_client_msg(&mut self, msg: &Value) -> Option<NewEvent> {
        let method = msg.get("method").and_then(Value::as_str)?;
        // Notifications have no `id`
        let Some(id_val) = msg.get("id").filter(|v| !v.is_null()) else {
            if method == "notifications/initialized" {
                self.initialized = true;
                return Some(self.lifecycle_event_with_call_id(
                    Some(LIFECYCLE_START_CALL_ID.into()),
                    HostStatus::Completed,
                    format!("MCP {} initialized (ready)", self.server_name),
                    None,
                    None,
                ));
            }
            return None;
        };

        let id_key = json_id_key(id_val);
        let call_id = format!("rpc:{id_key}");
        let params = msg.get("params");
        let tool_name = if method == "tools/call" {
            params
                .and_then(|p| p.get("name"))
                .and_then(Value::as_str)
                .map(|n| format!("{}.{n}", self.server_name))
        } else {
            Some(format!("{}.{method}", self.server_name))
        };

        let input_blob = params.and_then(|p| {
            let payload = if method == "tools/call" {
                p.get("arguments").unwrap_or(p)
            } else {
                p
            };
            serde_json::to_string_pretty(payload)
                .ok()
                .map(|s| RawBlob::new(BlobKind::Json, s))
        });

        if self.pending.len() >= MAX_PENDING_RPCS {
            // Evict oldest arbitrary entry to stay bounded.
            if let Some(first) = self.pending.keys().next().cloned() {
                self.pending.remove(&first);
            }
        }
        self.pending.insert(
            id_key,
            PendingRpc {
                method: method.to_string(),
                tool_name: tool_name.clone(),
                call_id: call_id.clone(),
                started_at: Instant::now(),
                input_blob: input_blob.clone(),
            },
        );

        let summary = match (
            method,
            params.and_then(|p| p.get("name")).and_then(Value::as_str),
        ) {
            ("tools/call", Some(name)) => format!("mcp {} -> {name} (running)", self.server_name),
            _ => format!("mcp {} -> {method}", self.server_name),
        };

        Some(NewEvent {
            ts_ms: now_ms(),
            project_id: self.project_id.clone(),
            source_kind: SourceKind::Mcp,
            source_name: self.server_name.clone(),
            session_id: Some(self.session_id.clone()),
            call_id: Some(call_id),
            parent_call_id: None,
            event_kind: EventKind::McpRpc,
            tool_name,
            host_status: Some(HostStatus::Running),
            tool_error: None,
            exit_code: None,
            duration_ms: None,
            severity: None,
            summary: sanitize_summary(&summary),
            input: input_blob,
            output: None,
            metadata: Some(serde_json::json!({
                "transport": self.transport,
                "method": method,
            })),
        })
    }

    fn handle_server_msg(&mut self, msg: &Value) -> Option<NewEvent> {
        // Ignore JSON-RPC server->client requests (`{"id": 1, "method": "roots/list"}`)
        // so their independent ID namespace never collides with and pops in-flight client calls!
        if msg.get("method").is_some()
            || (msg.get("result").is_none() && msg.get("error").is_none())
        {
            return None;
        }
        let id_val = msg.get("id").filter(|v| !v.is_null())?;
        let id_key = json_id_key(id_val);
        let pending = self.pending.remove(&id_key)?;
        let duration_ms = pending.started_at.elapsed().as_millis() as i64;

        let rpc_error = msg.get("error");
        let result = msg.get("result");
        let mcp_is_error = result
            .and_then(|r| r.get("isError"))
            .and_then(Value::as_bool)
            .unwrap_or(false);

        let (host_status, tool_error, output_blob, detail_note) = if let Some(err) = rpc_error {
            let code = err.get("code").and_then(Value::as_i64).unwrap_or(-1);
            let message = err
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("JSON-RPC error");
            let pretty = serde_json::to_string_pretty(err).unwrap_or_else(|_| err.to_string());
            (
                HostStatus::Failed,
                Some(true),
                Some(RawBlob::new(BlobKind::Json, pretty)),
                format!("error {code}: {message}"),
            )
        } else if let Some(res) = result {
            let pretty = extract_mcp_result_text(res).unwrap_or_else(|| {
                serde_json::to_string_pretty(res).unwrap_or_else(|_| res.to_string())
            });
            let blob_kind =
                if pretty.trim_start().starts_with('{') || pretty.trim_start().starts_with('[') {
                    BlobKind::Json
                } else {
                    BlobKind::Output
                };
            let note = if mcp_is_error {
                format!("tool error ({duration_ms}ms)")
            } else {
                format!("ok ({duration_ms}ms)")
            };
            (
                HostStatus::Completed,
                Some(mcp_is_error),
                Some(RawBlob::new(blob_kind, pretty)),
                note,
            )
        } else {
            (
                HostStatus::Completed,
                None,
                None,
                format!("completed ({duration_ms}ms)"),
            )
        };

        let label = pending.tool_name.as_deref().unwrap_or(&pending.method);
        let summary = format!("{label} — {detail_note}");

        Some(NewEvent {
            ts_ms: now_ms(),
            project_id: self.project_id.clone(),
            source_kind: SourceKind::Mcp,
            source_name: self.server_name.clone(),
            session_id: Some(self.session_id.clone()),
            call_id: Some(pending.call_id),
            parent_call_id: None,
            event_kind: EventKind::McpRpc,
            tool_name: pending.tool_name,
            host_status: Some(host_status),
            tool_error,
            exit_code: None,
            duration_ms: Some(duration_ms),
            severity: None,
            summary: sanitize_summary(&summary),
            input: pending.input_blob,
            output: output_blob,
            metadata: Some(serde_json::json!({
                "transport": self.transport,
                "method": pending.method,
                "mcp_is_error": mcp_is_error,
            })),
        })
    }

    /// Terminate any still-pending RPCs from an HTTP request whose upstream returned
    /// a non-2xx plain-text/HTML error or transport failure (preventing ghost `Running` rows).
    #[cfg(feature = "web")]
    pub fn fail_pending_http(
        &mut self,
        call_ids: &[String],
        status_code: u16,
        body_text: &str,
    ) -> Vec<NewEvent> {
        let mut out = Vec::new();
        let trimmed = body_text.trim();
        for cid in call_ids {
            let id_key = cid.strip_prefix("rpc:").unwrap_or(cid.as_str());
            let Some(pending) = self.pending.remove(id_key) else {
                continue;
            };
            let duration_ms = pending.started_at.elapsed().as_millis() as i64;
            let label = pending.tool_name.as_deref().unwrap_or(&pending.method);
            let summary = if status_code > 0 {
                format!("{label} — HTTP {status_code} ({duration_ms}ms)")
            } else {
                format!("{label} — upstream error ({duration_ms}ms)")
            };
            let output_blob = if !trimmed.is_empty() {
                Some(RawBlob::new(BlobKind::Output, trimmed.to_string()))
            } else if status_code > 0 {
                Some(RawBlob::new(
                    BlobKind::Output,
                    format!("Upstream returned HTTP {status_code} with empty body"),
                ))
            } else {
                None
            };
            out.push(NewEvent {
                ts_ms: now_ms(),
                project_id: self.project_id.clone(),
                source_kind: SourceKind::Mcp,
                source_name: self.server_name.clone(),
                session_id: Some(self.session_id.clone()),
                call_id: Some(pending.call_id),
                parent_call_id: None,
                event_kind: EventKind::McpRpc,
                tool_name: pending.tool_name,
                host_status: Some(HostStatus::Failed),
                tool_error: Some(true),
                exit_code: None,
                duration_ms: Some(duration_ms),
                severity: None,
                summary: sanitize_summary(&summary),
                input: pending.input_blob,
                output: output_blob,
                metadata: Some(serde_json::json!({
                    "transport": self.transport,
                    "method": pending.method,
                    "http_status": status_code,
                })),
            });
        }
        out
    }
}

fn json_id_key(v: &Value) -> String {
    match v {
        Value::String(s) => format!("s:{s}"),
        Value::Number(n) => format!("n:{n}"),
        other => other.to_string(),
    }
}

/// If MCP result is a standard `{ "content": [{ "type": "text", "text": "..." }] }`,
/// extract the readable text directly for inspection; otherwise fall back to pretty JSON.
fn extract_mcp_result_text(result: &Value) -> Option<String> {
    let items = result.get("content")?.as_array()?;
    let mut parts = Vec::new();
    for item in items {
        if item.get("type").and_then(Value::as_str) == Some("text")
            && let Some(t) = item.get("text").and_then(Value::as_str)
        {
            parts.push(t);
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("\n"))
    }
}

/// Sink callback allowing `mcp-proxy` to emit either to a UDS daemon or directly to `Store`.
pub type EventCallback = Arc<dyn Fn(NewEvent) + Send + Sync>;

#[cfg(test)]
pub fn store_sink(store: Arc<crate::store::Store>) -> EventCallback {
    Arc::new(move |ev| {
        let _ = store.ingest(ev);
    })
}

struct ProxyStopSignal {
    #[cfg(unix)]
    sigint: Option<tokio::signal::unix::Signal>,
    #[cfg(unix)]
    sigterm: Option<tokio::signal::unix::Signal>,
}

impl ProxyStopSignal {
    /// Register termination signal handlers synchronously BEFORE spawning the child
    /// server so an early `SIGTERM` from an MCP host is never missed during startup.
    fn new() -> Self {
        #[cfg(unix)]
        {
            use tokio::signal::unix::{SignalKind, signal};
            Self {
                sigint: signal(SignalKind::interrupt()).ok(),
                sigterm: signal(SignalKind::terminate()).ok(),
            }
        }
        #[cfg(not(unix))]
        {
            Self {}
        }
    }

    async fn recv(&mut self) -> i32 {
        #[cfg(unix)]
        {
            tokio::select! {
                _ = async {
                    match self.sigint.as_mut() {
                        Some(s) => { let _ = s.recv().await; }
                        None => { let _ = tokio::signal::ctrl_c().await; }
                    }
                } => 130,
                _ = async {
                    match self.sigterm.as_mut() {
                        Some(s) => { let _ = s.recv().await; }
                        None => std::future::pending::<()>().await,
                    }
                } => 143,
            }
        }
        #[cfg(not(unix))]
        {
            let _ = tokio::signal::ctrl_c().await;
            130
        }
    }
}

fn exit_status_code(status: std::process::ExitStatus) -> i32 {
    if let Some(code) = status.code() {
        return code;
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(sig) = status.signal() {
            return 128 + sig;
        }
    }
    1
}

/// Run a live stdio MCP transparent proxy over arbitrary async client/server streams.
pub async fn run_stdio_proxy(
    server_name: &str,
    program: &str,
    args: &[String],
    project_id: Option<String>,
    emit: EventCallback,
) -> io::Result<i32> {
    // Register SIGINT/SIGTERM synchronously before spawning so early host shutdowns
    // are captured and forwarded cleanly to the child process group.
    let mut stop_signal = ProxyStopSignal::new();
    let tracker = Arc::new(Mutex::new(McpTracker::new(server_name, project_id.clone())));
    {
        let ev = tracker.lock().unwrap().lifecycle_event_with_call_id(
            Some(LIFECYCLE_START_CALL_ID.into()),
            HostStatus::Running,
            format!("Starting MCP server {server_name} ({program})"),
            None,
            None,
        );
        emit(ev);
    }

    let mut cmd = Command::new(program);
    cmd.args(args)
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // Spawn in a dedicated process group on Unix so SIGTERM/SIGINT from MCP hosts
    // (e.g. Claude Code / Codex Desktop) cleanly tears down child MCP server trees
    // instead of leaving orphaned processes or dropping the final lifecycle event.
    #[cfg(unix)]
    cmd.process_group(0);

    let mut child = cmd.spawn().inspect_err(|err| {
        let ev = tracker.lock().unwrap().lifecycle_event_with_call_id(
            Some(LIFECYCLE_START_CALL_ID.into()),
            HostStatus::Failed,
            format!("Failed to spawn MCP server {server_name}: {err}"),
            Some(127),
            Some(RawBlob::new(BlobKind::Output, err.to_string())),
        );
        emit(ev);
    })?;
    let child_pid = child.id();

    let child_stdin = child.stdin.take().expect("piped stdin");
    let child_stdout = child.stdout.take().expect("piped stdout");
    let child_stderr = child.stderr.take().expect("piped stderr");

    let t_in = tracker.clone();
    let e_in = emit.clone();
    let in_task = tokio::spawn(async move {
        proxy_jsonrpc_stream(tokio::io::stdin(), child_stdin, true, t_in, e_in).await
    });

    let t_out = tracker.clone();
    let e_out = emit.clone();
    let mut out_task = tokio::spawn(async move {
        proxy_jsonrpc_stream(child_stdout, tokio::io::stdout(), false, t_out, e_out).await
    });

    let server_name_owned = server_name.to_string();
    let session_id = tracker.lock().unwrap().session_id().to_string();
    let e_err = emit.clone();
    let mut err_task = tokio::spawn(async move {
        proxy_stderr_stream(
            child_stderr,
            tokio::io::stderr(),
            &server_name_owned,
            &session_id,
            project_id,
            e_err,
        )
        .await
    });

    let (cancelled, code) = tokio::select! {
        res = child.wait() => {
            let status = res?;
            (false, exit_status_code(status))
        }
        sig_code = stop_signal.recv() => {
            #[cfg(unix)]
            if let Some(pid) = child_pid.and_then(|raw| rustix::process::Pid::from_raw(raw as i32)) {
                let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::TERM);
            }
            if tokio::time::timeout(std::time::Duration::from_millis(300), child.wait())
                .await
                .is_err()
            {
                #[cfg(unix)]
                if let Some(pid) = child_pid.and_then(|raw| rustix::process::Pid::from_raw(raw as i32)) {
                    let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
                }
                let _ = child.kill().await;
                let _ = child.wait().await;
            }
            (true, sig_code)
        }
    };

    let stderr_tail = if cancelled {
        if tokio::time::timeout(std::time::Duration::from_millis(200), &mut out_task)
            .await
            .is_err()
        {
            out_task.abort();
            let _ = out_task.await;
        }
        match tokio::time::timeout(std::time::Duration::from_millis(200), &mut err_task).await {
            Ok(Ok(tail)) => tail,
            Ok(Err(_)) => String::new(),
            Err(_) => {
                err_task.abort();
                let _ = err_task.await;
                String::new()
            }
        }
    } else {
        let _ = out_task.await;
        err_task.await.unwrap_or_default()
    };
    in_task.abort();
    let _ = in_task.await;

    let (pending_events, end_ev) = {
        let mut guard = tracker.lock().unwrap();
        let pending_events = guard.fail_pending_on_exit(cancelled, code);
        let call_id = if guard.initialized {
            Some(LIFECYCLE_EXIT_CALL_ID.into())
        } else {
            Some(LIFECYCLE_START_CALL_ID.into())
        };
        let (end_status, recorded_exit, summary) = if cancelled {
            // Normal MCP host shutdowns send SIGTERM; record as Cancelled with `exit_code: None`
            // so clean host teardown does not pollute `tt query --exit-nonzero`.
            (
                HostStatus::Cancelled,
                None,
                format!("MCP server {server_name} stopped (signal exit {code})"),
            )
        } else if code == 0 {
            (
                HostStatus::Completed,
                Some(0),
                format!("MCP server {server_name} exited with code 0"),
            )
        } else {
            (
                HostStatus::Failed,
                Some(code),
                format!("MCP server {server_name} exited with code {code}"),
            )
        };
        let end_ev = guard.lifecycle_event_with_call_id(
            call_id,
            end_status,
            summary,
            recorded_exit,
            (!stderr_tail.is_empty()).then(|| RawBlob::new(BlobKind::Output, stderr_tail)),
        );
        (pending_events, end_ev)
    };
    for ev in pending_events {
        emit(ev);
    }
    emit(end_ev);

    Ok(code)
}

async fn proxy_jsonrpc_stream<R, W>(
    mut reader: R,
    mut writer: W,
    is_client_to_server: bool,
    tracker: Arc<Mutex<McpTracker>>,
    emit: EventCallback,
) where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut buf = [0u8; 16 * 1024];
    let mut framer = Framer::new(MAX_RPC_LINE_BYTES);
    loop {
        let n = match reader.read(&mut buf).await {
            Ok(0) => break,
            Ok(n) => n,
            Err(_) => break,
        };
        // Forward bytes immediately and untouched — zero protocol corruption!
        if writer.write_all(&buf[..n]).await.is_err() {
            break;
        }
        let _ = writer.flush().await;

        let mut events = Vec::new();
        framer.feed(&buf[..n], |line, oversized| {
            if oversized || line.is_empty() {
                return;
            }
            let mut guard = tracker.lock().unwrap();
            if is_client_to_server {
                events.extend(guard.on_client_line(line));
            } else {
                events.extend(guard.on_server_line(line));
            }
        });
        for ev in events {
            emit(ev);
        }
    }
    let mut tail_events = Vec::new();
    framer.finish(|line, oversized| {
        if oversized || line.is_empty() {
            return;
        }
        let mut guard = tracker.lock().unwrap();
        if is_client_to_server {
            tail_events.extend(guard.on_client_line(line));
        } else {
            tail_events.extend(guard.on_server_line(line));
        }
    });
    for ev in tail_events {
        emit(ev);
    }
}

async fn proxy_stderr_stream<R, W>(
    mut reader: R,
    mut writer: W,
    server_name: &str,
    session_id: &str,
    project_id: Option<String>,
    emit: EventCallback,
) -> String
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut buf = [0u8; 8192];
    let mut framer = Framer::new(256 * 1024);
    let classifier = Classifier;
    let mut grouper = MultilineGrouper::default();
    let mut tail = String::new();

    loop {
        let read_res = if grouper.has_pending() {
            match tokio::time::timeout(MULTILINE_IDLE_FLUSH, reader.read(&mut buf)).await {
                Ok(r) => r,
                Err(_) => {
                    if let Some(rec) = grouper.flush()
                        && (rec.severity.is_failure() || rec.severity == Severity::Warn)
                    {
                        emit(stderr_record_event(
                            server_name,
                            session_id,
                            project_id.clone(),
                            rec.severity,
                            rec.headline,
                            rec.body,
                        ));
                    }
                    continue;
                }
            }
        } else {
            reader.read(&mut buf).await
        };
        let n = match read_res {
            Ok(0) => break,
            Ok(n) => n,
            Err(_) => break,
        };
        let _ = writer.write_all(&buf[..n]).await;
        let _ = writer.flush().await;

        let mut records = Vec::new();
        framer.feed(&buf[..n], |line, oversized| {
            if oversized || line.is_empty() {
                return;
            }
            let text = String::from_utf8_lossy(line);
            if tail.len() < 16 * 1024 {
                if !tail.is_empty() {
                    tail.push('\n');
                }
                tail.push_str(&text);
            }
            let mut sev = classifier.classify(line);
            if !grouper.has_pending()
                && sev == Severity::Unknown
                && (text.contains("Error")
                    || text.contains("error")
                    || text.contains("Traceback")
                    || text.contains("panicked"))
            {
                sev = Severity::Error;
            }
            records.extend(grouper.push(sev, &text));
        });
        for rec in records {
            if rec.severity.is_failure() || rec.severity == Severity::Warn {
                emit(stderr_record_event(
                    server_name,
                    session_id,
                    project_id.clone(),
                    rec.severity,
                    rec.headline,
                    rec.body,
                ));
            }
        }
    }
    let mut eof_records = Vec::new();
    framer.finish(|line, oversized| {
        if oversized || line.is_empty() {
            return;
        }
        let text = String::from_utf8_lossy(line);
        if tail.len() < 16 * 1024 {
            if !tail.is_empty() {
                tail.push('\n');
            }
            tail.push_str(&text);
        }
        let mut sev = classifier.classify(line);
        if !grouper.has_pending()
            && sev == Severity::Unknown
            && (text.contains("Error")
                || text.contains("error")
                || text.contains("Traceback")
                || text.contains("panicked"))
        {
            sev = Severity::Error;
        }
        eof_records.extend(grouper.push(sev, &text));
    });
    for rec in eof_records {
        if rec.severity.is_failure() || rec.severity == Severity::Warn {
            emit(stderr_record_event(
                server_name,
                session_id,
                project_id.clone(),
                rec.severity,
                rec.headline,
                rec.body,
            ));
        }
    }
    if let Some(rec) = grouper.flush()
        && (rec.severity.is_failure() || rec.severity == Severity::Warn)
    {
        emit(stderr_record_event(
            server_name,
            session_id,
            project_id,
            rec.severity,
            rec.headline,
            rec.body,
        ));
    }
    tail
}

fn stderr_record_event(
    server_name: &str,
    session_id: &str,
    project_id: Option<String>,
    severity: Severity,
    headline: String,
    body: Option<String>,
) -> NewEvent {
    NewEvent {
        ts_ms: now_ms(),
        project_id,
        source_kind: SourceKind::Mcp,
        source_name: server_name.to_string(),
        session_id: Some(session_id.to_string()),
        call_id: None,
        parent_call_id: None,
        event_kind: EventKind::McpLifecycle,
        tool_name: None,
        host_status: severity.is_failure().then_some(HostStatus::Failed),
        tool_error: Some(severity.is_failure()),
        exit_code: None,
        duration_ms: None,
        severity: Some(severity),
        summary: sanitize_summary(&format!("mcp {server_name} stderr: {headline}")),
        input: None,
        output: body
            .map(|b| RawBlob::new(BlobKind::Stacktrace, b))
            .or_else(|| Some(RawBlob::new(BlobKind::Output, headline))),
        metadata: Some(serde_json::json!({ "stream": "stderr" })),
    }
}

/// Key-scoped MCP JSON config wrap/unwrap (`claude_desktop_config.json`, `.mcp.json`).
/// Never uses whole-file byte hashes — cleanly leaves all other servers and settings intact.
pub fn wrap_mcp_json_config(
    config_path: &Path,
    server_name: &str,
    tt_binary: &str,
    project_dir: Option<&Path>,
) -> io::Result<bool> {
    let raw = std::fs::read_to_string(config_path)?;
    let stripped = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
    let mut doc: Value = serde_json::from_str(stripped)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("invalid JSON: {e}")))?;

    let entry = doc
        .get_mut("mcpServers")
        .and_then(Value::as_object_mut)
        .and_then(|map| map.get_mut(server_name))
        .and_then(Value::as_object_mut)
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                format!(
                    "mcpServers.{server_name} not found in {}",
                    config_path.display()
                ),
            )
        })?;

    // Idempotent check: already wrapped?
    if is_wrapped_json_entry(entry) {
        return Ok(false);
    }

    let orig_cmd = entry
        .get("command")
        .and_then(Value::as_str)
        .ok_or_else(|| {
            let url = entry
                .get("url")
                .or_else(|| entry.get("serverUrl"))
                .or_else(|| entry.get("httpUrl"))
                .and_then(Value::as_str);
            non_stdio_wrap_error(server_name, url)
        })?
        .to_string();
    let orig_args: Vec<String> = entry
        .get("args")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();

    let mut new_args = vec![
        "mcp-proxy".to_string(),
        "--name".to_string(),
        server_name.to_string(),
    ];
    if let Some(proj) = project_dir {
        new_args.push("--project".to_string());
        new_args.push(proj.display().to_string());
    }
    new_args.push("--".to_string());
    new_args.push(orig_cmd);
    new_args.extend(orig_args);

    entry.insert("command".into(), Value::String(tt_binary.to_string()));
    entry.insert(
        "args".into(),
        Value::Array(new_args.into_iter().map(Value::String).collect()),
    );

    let updated = serde_json::to_string_pretty(&doc).map_err(io::Error::other)? + "\n";
    atomic_write_preserving_mode(config_path, updated.as_bytes())?;
    Ok(true)
}

pub fn unwrap_mcp_json_config(config_path: &Path, server_name: &str) -> io::Result<bool> {
    let raw = std::fs::read_to_string(config_path)?;
    let stripped = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
    let mut doc: Value = serde_json::from_str(stripped)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("invalid JSON: {e}")))?;

    let entry = doc
        .get_mut("mcpServers")
        .and_then(Value::as_object_mut)
        .and_then(|map| map.get_mut(server_name))
        .and_then(Value::as_object_mut)
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                format!("mcpServers.{server_name} not found"),
            )
        })?;

    if !is_wrapped_json_entry(entry) {
        return Ok(false);
    }

    let args: Vec<String> = entry
        .get("args")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();

    let sep = args.iter().position(|a| a == "--").ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "malformed wrapped mcp-proxy args",
        )
    })?;
    let orig_cmd = args
        .get(sep + 1)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "missing original command"))?
        .clone();
    let orig_args: Vec<Value> = args[sep + 2..].iter().cloned().map(Value::String).collect();

    entry.insert("command".into(), Value::String(orig_cmd));
    if orig_args.is_empty() {
        entry.remove("args");
    } else {
        entry.insert("args".into(), Value::Array(orig_args));
    }

    let updated = serde_json::to_string_pretty(&doc).map_err(io::Error::other)? + "\n";
    atomic_write_preserving_mode(config_path, updated.as_bytes())?;
    Ok(true)
}

fn non_stdio_wrap_error(server_name: &str, url: Option<&str>) -> io::Error {
    let msg = match url {
        Some(u) if u.starts_with("http://") => format!(
            "server '{server_name}' uses local HTTP transport ({u}), not stdio; tap it with: tt mcp-proxy --name {server_name} --url {u}"
        ),
        Some(u) => format!(
            "server '{server_name}' uses remote URL transport ({u}), not stdio; tt mcp-wrap only wraps stdio `command` servers"
        ),
        None => format!("server '{server_name}' has no stdio `command`"),
    };
    io::Error::new(io::ErrorKind::InvalidInput, msg)
}

fn is_wrapped_json_entry(entry: &serde_json::Map<String, Value>) -> bool {
    entry
        .get("args")
        .and_then(Value::as_array)
        .and_then(|arr| arr.first())
        .and_then(Value::as_str)
        == Some("mcp-proxy")
}

/// Key-scoped Codex TOML MCP wrap/unwrap (`~/.codex/config.toml` `[mcp_servers.<name>]`).
pub fn wrap_codex_mcp_toml(
    config_path: &Path,
    server_name: &str,
    tt_binary: &str,
    project_dir: Option<&Path>,
) -> io::Result<bool> {
    let raw = std::fs::read_to_string(config_path)?;
    let mut doc: toml_edit::DocumentMut = raw
        .parse()
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("invalid TOML: {e}")))?;

    let table = doc
        .get_mut("mcp_servers")
        .and_then(toml_edit::Item::as_table_like_mut)
        .and_then(|m| m.get_mut(server_name))
        .and_then(toml_edit::Item::as_table_like_mut)
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                format!(
                    "[mcp_servers.{server_name}] not found in {}",
                    config_path.display()
                ),
            )
        })?;

    if table
        .get("args")
        .and_then(toml_edit::Item::as_array)
        .and_then(|a| a.get(0))
        .and_then(toml_edit::Value::as_str)
        == Some("mcp-proxy")
    {
        return Ok(false);
    }

    let orig_cmd = table
        .get("command")
        .and_then(toml_edit::Item::as_str)
        .ok_or_else(|| {
            let url = table.get("url").and_then(toml_edit::Item::as_str);
            non_stdio_wrap_error(server_name, url)
        })?
        .to_string();

    let mut new_args = toml_edit::Array::new();
    new_args.push("mcp-proxy");
    new_args.push("--name");
    new_args.push(server_name);
    if let Some(proj) = project_dir {
        new_args.push("--project");
        new_args.push(proj.display().to_string().as_str());
    }
    new_args.push("--");
    new_args.push(orig_cmd.as_str());
    if let Some(arr) = table.get("args").and_then(toml_edit::Item::as_array) {
        for item in arr.iter() {
            if let Some(s) = item.as_str() {
                new_args.push(s);
            }
        }
    }

    table.insert("command", toml_edit::value(tt_binary));
    table.insert("args", toml_edit::value(new_args));

    atomic_write_preserving_mode(config_path, doc.to_string().as_bytes())?;
    Ok(true)
}

pub fn unwrap_codex_mcp_toml(config_path: &Path, server_name: &str) -> io::Result<bool> {
    let raw = std::fs::read_to_string(config_path)?;
    let mut doc: toml_edit::DocumentMut = raw
        .parse()
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("invalid TOML: {e}")))?;

    let table = doc
        .get_mut("mcp_servers")
        .and_then(toml_edit::Item::as_table_like_mut)
        .and_then(|m| m.get_mut(server_name))
        .and_then(toml_edit::Item::as_table_like_mut)
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                format!("[mcp_servers.{server_name}] not found"),
            )
        })?;

    let args: Vec<String> = table
        .get("args")
        .and_then(toml_edit::Item::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();

    if args.first().map(String::as_str) != Some("mcp-proxy") {
        return Ok(false);
    }
    let sep = args
        .iter()
        .position(|a| a == "--")
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "malformed wrapped args"))?;
    let orig_cmd = args
        .get(sep + 1)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "missing original command"))?
        .clone();

    let mut restored = toml_edit::Array::new();
    for a in &args[sep + 2..] {
        restored.push(a.as_str());
    }
    table.insert("command", toml_edit::value(orig_cmd));
    if restored.is_empty() {
        table.remove("args");
    } else {
        table.insert("args", toml_edit::value(restored));
    }

    atomic_write_preserving_mode(config_path, doc.to_string().as_bytes())?;
    Ok(true)
}

fn atomic_write_preserving_mode(path: &Path, bytes: &[u8]) -> io::Result<()> {
    // Follow symlink targets so dotfiles symlinks are updated in place instead of replaced.
    let target = if path
        .symlink_metadata()
        .is_ok_and(|m| m.file_type().is_symlink())
    {
        path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
    } else {
        path.to_path_buf()
    };
    let parent = target.parent().unwrap_or_else(|| Path::new("."));
    let perms = std::fs::metadata(&target).ok().map(|m| m.permissions());
    let mut tmp = tempfile::Builder::new()
        .prefix(".tt-cfg-")
        .tempfile_in(parent)?;
    use std::io::Write;
    tmp.write_all(bytes)?;
    tmp.flush()?;
    if let Some(p) = perms {
        let _ = tmp.as_file().set_permissions(p);
    }
    tmp.persist(&target).map_err(|e| e.error)?;
    Ok(())
}

/// Tap a Streamable-HTTP MCP response body (either raw JSON-RPC or SSE `data: ...` frames,
/// including multi-line SSE `data:` payloads separated by blank lines per the SSE spec).
pub fn tap_http_mcp_response(
    tracker: &mut McpTracker,
    content_type: &str,
    body: &[u8],
) -> Vec<NewEvent> {
    if content_type
        .to_ascii_lowercase()
        .contains("text/event-stream")
    {
        let mut events = Vec::new();
        let mut sse_buf: Vec<u8> = Vec::new();
        for line in body.split(|&b| b == b'\n') {
            let line = line.strip_suffix(b"\r").unwrap_or(line);
            if line.is_empty() {
                if !sse_buf.is_empty() {
                    events.extend(tracker.on_server_line(&sse_buf));
                    sse_buf.clear();
                }
            } else if let Some(data) = line.strip_prefix(b"data:") {
                let trimmed = data.strip_prefix(b" ").unwrap_or(data);
                if sse_buf.len() + trimmed.len() < MAX_RPC_LINE_BYTES {
                    if !sse_buf.is_empty() {
                        sse_buf.push(b'\n');
                    }
                    sse_buf.extend_from_slice(trimmed);
                }
            }
        }
        if !sse_buf.is_empty() {
            events.extend(tracker.on_server_line(&sse_buf));
        }
        events
    } else {
        tracker.on_server_line(body)
    }
}

#[cfg(feature = "web")]
#[derive(Clone)]
struct UpstreamTarget {
    host_port: String,
    host_header: String,
    base_path: String,
    base_query: Option<String>,
}

#[cfg(feature = "web")]
fn parse_http_upstream(url: &str) -> io::Result<UpstreamTarget> {
    if url.starts_with("https://") {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "HTTP MCP proxy currently supports local/LAN `http://` upstreams only (no TLS client bundled)",
        ));
    }
    let rest = url.strip_prefix("http://").ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("upstream URL must start with http:// (got '{url}')"),
        )
    })?;
    let split_idx = rest.find(['/', '?']);
    let (authority, path_and_query) = match split_idx {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, ""),
    };
    if authority.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "empty upstream host",
        ));
    }
    // Support bracketed IPv6 without port (e.g. `http://[::1]/mcp` -> `[::1]:80`).
    let has_port = if let Some(end_bracket) = authority.rfind(']') {
        authority[end_bracket + 1..].starts_with(':')
    } else {
        authority.contains(':')
    };
    let host_port = if has_port {
        authority.to_string()
    } else {
        format!("{authority}:80")
    };
    let (raw_path, raw_query) = match path_and_query.split_once('?') {
        Some((p, q)) => (p, Some(q.to_string()).filter(|s| !s.is_empty())),
        None => (path_and_query, None),
    };
    Ok(UpstreamTarget {
        host_port,
        host_header: authority.to_string(),
        base_path: raw_path.trim_end_matches('/').to_string(),
        base_query: raw_query,
    })
}

#[cfg(feature = "web")]
fn join_upstream_path(base_path: &str, base_query: Option<&str>, req_path: &str) -> String {
    let (r_path, r_query) = match req_path.split_once('?') {
        Some((p, q)) => (p, Some(q).filter(|s| !s.is_empty())),
        None => (req_path, None),
    };
    let joined_path = if base_path.is_empty()
        || r_path == base_path
        || r_path
            .strip_prefix(base_path)
            .is_some_and(|rest| rest.starts_with('/'))
    {
        r_path.to_string()
    } else if r_path == "/" {
        base_path.to_string()
    } else {
        format!("{base_path}{r_path}")
    };
    match (base_query, r_query) {
        (Some(bq), Some(rq)) => format!("{joined_path}?{bq}&{rq}"),
        (Some(bq), None) => format!("{joined_path}?{bq}"),
        (None, Some(rq)) => format!("{joined_path}?{rq}"),
        (None, None) => joined_path,
    }
}

#[cfg(feature = "web")]
fn host_header_allowed(bound: std::net::SocketAddr, raw_host: &str) -> bool {
    let lower = raw_host.trim().to_ascii_lowercase();
    let port = bound.port();
    let mut allowed = vec![
        bound.to_string().to_ascii_lowercase(),
        format!("127.0.0.1:{port}"),
        format!("localhost:{port}"),
        format!("[::1]:{port}"),
    ];
    if port == 80 {
        allowed.push("127.0.0.1".into());
        allowed.push("localhost".into());
        allowed.push("[::1]".into());
    }
    if allowed.iter().any(|a| a == &lower) {
        return true;
    }
    // When the user explicitly opted into binding unspecified `0.0.0.0` / `[::]`,
    // accept LAN/hostnames matching our bound port (or default port 80).
    if bound.ip().is_unspecified() {
        return lower.ends_with(&format!(":{port}")) || (port == 80 && !lower.contains(':'));
    }
    false
}

#[cfg(feature = "web")]
fn origin_header_allowed(bound: std::net::SocketAddr, raw_origin: &str) -> bool {
    let trimmed = raw_origin.trim();
    let authority = trimmed
        .strip_prefix("http://")
        .or_else(|| trimmed.strip_prefix("https://"));
    let Some(host) = authority else {
        return false;
    };
    if host.contains('/') || host.contains('?') || host.contains('#') {
        return false;
    }
    host_header_allowed(bound, host)
}

#[cfg(feature = "web")]
pub async fn spawn_http_proxy(
    server_name: &str,
    upstream_url: &str,
    listen_addr: &str,
    project_id: Option<String>,
    emit: EventCallback,
    mut shutdown: tokio::sync::watch::Receiver<bool>,
) -> io::Result<(std::net::SocketAddr, tokio::task::JoinHandle<()>)> {
    use crate::web::socket::ProgressIo;
    use axum::{
        Router,
        body::{Body, to_bytes},
        extract::{Request, State},
        http::{HeaderName, HeaderValue, StatusCode, header},
        response::{IntoResponse, Response},
    };
    use futures_util::stream;
    use hyper::server::conn::http1;
    use hyper_util::{
        rt::{TokioIo, TokioTimer},
        service::TowerToHyperService,
    };
    use tokio::sync::Semaphore;

    const MAX_PROXY_CONNECTIONS: usize = 32;

    let upstream = parse_http_upstream(upstream_url)?;
    let listener = tokio::net::TcpListener::bind(listen_addr).await?;
    let bound = listener.local_addr()?;
    if !bound.ip().is_loopback() {
        eprintln!(
            "Warning: MCP HTTP proxy '{server_name}' is bound to non-loopback address {bound}"
        );
    }

    let tracker = Arc::new(Mutex::new(McpTracker::new_http(server_name, project_id)));
    emit(tracker.lock().unwrap().lifecycle_event(
        HostStatus::Completed,
        format!("MCP HTTP proxy {server_name} listening on http://{bound} -> {upstream_url}"),
        None,
        None,
    ));

    #[derive(Clone)]
    struct ProxyState {
        upstream: UpstreamTarget,
        bound: std::net::SocketAddr,
        tracker: Arc<Mutex<McpTracker>>,
        emit: EventCallback,
    }

    async fn forward(State(st): State<ProxyState>, req: Request<Body>) -> Response {
        // Defend against DNS rebinding and cross-origin browser CSRF into the local MCP proxy.
        let hosts: Vec<_> = req.headers().get_all(header::HOST).iter().collect();
        let host_ok = hosts.len() == 1
            && hosts[0]
                .to_str()
                .ok()
                .is_some_and(|h| host_header_allowed(st.bound, h));
        if !host_ok {
            return (StatusCode::FORBIDDEN, "invalid host").into_response();
        }
        let origins: Vec<_> = req.headers().get_all(header::ORIGIN).iter().collect();
        if !origins.is_empty()
            && (origins.len() != 1
                || !origins[0]
                    .to_str()
                    .ok()
                    .is_some_and(|o| origin_header_allowed(st.bound, o)))
        {
            return (StatusCode::FORBIDDEN, "invalid origin").into_response();
        }

        let method = req.method().clone();
        let req_path = req
            .uri()
            .path_and_query()
            .map(|pq| pq.as_str())
            .unwrap_or("/");
        let target_path = join_upstream_path(
            &st.upstream.base_path,
            st.upstream.base_query.as_deref(),
            req_path,
        );

        let mut fwd_headers: Vec<(String, String)> = Vec::new();
        for (k, v) in req.headers() {
            let name = k.as_str();
            // Strip hop-by-hop headers AND `accept-encoding` so upstream sends
            // plain JSON/SSE frames we can tap cleanly without bundling gzip/br decoders.
            if matches!(
                name,
                "host"
                    | "connection"
                    | "transfer-encoding"
                    | "content-length"
                    | "keep-alive"
                    | "accept-encoding"
            ) {
                continue;
            }
            if let Ok(val) = v.to_str() {
                fwd_headers.push((name.to_string(), val.to_string()));
            }
        }
        let body_bytes = match to_bytes(req.into_body(), MAX_RPC_LINE_BYTES).await {
            Ok(b) => b,
            Err(_) => {
                return (StatusCode::PAYLOAD_TOO_LARGE, "request body too large").into_response();
            }
        };

        let mut pending_call_ids: Vec<String> = Vec::new();
        if !body_bytes.is_empty() {
            let req_events = st.tracker.lock().unwrap().on_client_line(&body_bytes);
            for ev in req_events {
                if let Some(cid) = &ev.call_id {
                    pending_call_ids.push(cid.clone());
                }
                (st.emit)(ev);
            }
        }

        match open_upstream_http1(
            &st.upstream,
            method.as_str(),
            &target_path,
            &fwd_headers,
            &body_bytes,
        )
        .await
        {
            Ok(head) => {
                let status =
                    StatusCode::from_u16(head.status_code).unwrap_or(StatusCode::BAD_GATEWAY);
                let mut builder = Response::builder().status(status);
                for (k, v) in &head.headers {
                    if k.eq_ignore_ascii_case("transfer-encoding")
                        || k.eq_ignore_ascii_case("connection")
                        || k.eq_ignore_ascii_case("content-length")
                    {
                        continue;
                    }
                    if let (Ok(hn), Ok(hv)) = (
                        HeaderName::from_bytes(k.as_bytes()),
                        HeaderValue::from_str(v),
                    ) {
                        builder = builder.header(hn, hv);
                    }
                }

                // True incremental streaming for Streamable-HTTP SSE responses (no EOF hang!).
                if head.is_sse {
                    let tracker = st.tracker.clone();
                    let emit = st.emit.clone();
                    let is_chunked = head.is_chunked;
                    let init_rem = head.remainder;
                    let stream_state = (
                        head.stream,
                        init_rem,
                        Vec::<u8>::new(),
                        Vec::<u8>::new(),
                        is_chunked,
                        false,
                        tracker,
                        emit,
                    );
                    let body_stream = stream::unfold(
                        stream_state,
                        |(
                            mut sock,
                            mut pending,
                            mut line_buf,
                            mut sse_buf,
                            is_chunked,
                            done,
                            tracker,
                            emit,
                        )| async move {
                            if done {
                                flush_incremental_sse_eof(
                                    &mut line_buf,
                                    &mut sse_buf,
                                    &tracker,
                                    &emit,
                                );
                                return None;
                            }
                            loop {
                                if !pending.is_empty() {
                                    let (decoded, hit_eof) = if is_chunked {
                                        drain_ready_chunks(&mut pending)
                                    } else {
                                        (std::mem::take(&mut pending), false)
                                    };
                                    if !decoded.is_empty() {
                                        tap_incremental_sse_bytes(
                                            &decoded,
                                            &mut line_buf,
                                            &mut sse_buf,
                                            &tracker,
                                            &emit,
                                        );
                                        return Some((
                                            Ok::<Vec<u8>, io::Error>(decoded),
                                            (
                                                sock, pending, line_buf, sse_buf, is_chunked,
                                                hit_eof, tracker, emit,
                                            ),
                                        ));
                                    }
                                    if hit_eof {
                                        flush_incremental_sse_eof(
                                            &mut line_buf,
                                            &mut sse_buf,
                                            &tracker,
                                            &emit,
                                        );
                                        return None;
                                    }
                                }
                                if pending.len() > MAX_RPC_LINE_BYTES + 65_536 {
                                    return None;
                                }
                                let mut buf = [0u8; 4096];
                                match sock.read(&mut buf).await {
                                    Ok(0) | Err(_) => {
                                        flush_incremental_sse_eof(
                                            &mut line_buf,
                                            &mut sse_buf,
                                            &tracker,
                                            &emit,
                                        );
                                        return None;
                                    }
                                    Ok(n) => pending.extend_from_slice(&buf[..n]),
                                }
                            }
                        },
                    );
                    return builder
                        .body(Body::from_stream(body_stream))
                        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
                }

                // Bodyless responses (204/304/HEAD, plus 202 Accepted when neither Content-Length
                // nor chunked encoding is declared per Streamable-HTTP MCP) return immediately.
                if matches!(head.status_code, 204 | 304)
                    || method == axum::http::Method::HEAD
                    || (head.status_code == 202
                        && head.content_length.is_none()
                        && !head.is_chunked
                        && head.remainder.is_empty())
                {
                    return builder
                        .body(Body::empty())
                        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
                }

                // Non-SSE response: read exact Content-Length / chunked terminator immediately
                // (never hangs waiting for keep-alive EOF!).
                match read_framed_http_body(
                    head.stream,
                    head.remainder,
                    head.content_length,
                    head.is_chunked,
                )
                .await
                {
                    Ok(resp_body) => {
                        if !resp_body.is_empty() {
                            let resp_events = tap_http_mcp_response(
                                &mut st.tracker.lock().unwrap(),
                                &head.content_type,
                                &resp_body,
                            );
                            for ev in resp_events {
                                (st.emit)(ev);
                            }
                        }
                        if !status.is_success() && !pending_call_ids.is_empty() {
                            let body_text = String::from_utf8_lossy(&resp_body);
                            let failed_events = st.tracker.lock().unwrap().fail_pending_http(
                                &pending_call_ids,
                                status.as_u16(),
                                &body_text,
                            );
                            for ev in failed_events {
                                (st.emit)(ev);
                            }
                        }
                        builder
                            .header(header::CONTENT_LENGTH, resp_body.len())
                            .body(Body::from(resp_body))
                            .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
                    }
                    Err(err) => {
                        let err_s = err.to_string();
                        if !pending_call_ids.is_empty() {
                            let failed_events = st.tracker.lock().unwrap().fail_pending_http(
                                &pending_call_ids,
                                502,
                                &err_s,
                            );
                            for ev in failed_events {
                                (st.emit)(ev);
                            }
                        }
                        let ev = st.tracker.lock().unwrap().lifecycle_event(
                            HostStatus::Failed,
                            format!("MCP upstream read error: {err_s}"),
                            None,
                            Some(RawBlob::new(BlobKind::Output, err_s.clone())),
                        );
                        (st.emit)(ev);
                        (
                            StatusCode::BAD_GATEWAY,
                            format!("upstream read error: {err_s}"),
                        )
                            .into_response()
                    }
                }
            }
            Err(err) => {
                let err_s = err.to_string();
                if !pending_call_ids.is_empty() {
                    let failed_events = st.tracker.lock().unwrap().fail_pending_http(
                        &pending_call_ids,
                        502,
                        &err_s,
                    );
                    for ev in failed_events {
                        (st.emit)(ev);
                    }
                }
                let ev = st.tracker.lock().unwrap().lifecycle_event(
                    HostStatus::Failed,
                    format!("MCP upstream HTTP error: {err_s}"),
                    None,
                    Some(RawBlob::new(BlobKind::Output, err_s.clone())),
                );
                (st.emit)(ev);
                (StatusCode::BAD_GATEWAY, format!("upstream error: {err_s}")).into_response()
            }
        }
    }

    let router = Router::new().fallback(forward).with_state(ProxyState {
        upstream,
        bound,
        tracker,
        emit,
    });

    let handle = tokio::spawn(async move {
        let permits = Arc::new(Semaphore::new(MAX_PROXY_CONNECTIONS));
        let mut conns = tokio::task::JoinSet::new();
        loop {
            tokio::select! {
                _ = shutdown.changed() => {
                    if *shutdown.borrow() {
                        break;
                    }
                }
                Some(_) = conns.join_next(), if !conns.is_empty() => {}
                accepted = listener.accept() => {
                    let Ok((stream, _)) = accepted else { break; };
                    let Ok(permit) = permits.clone().try_acquire_owned() else {
                        continue;
                    };
                    let svc = TowerToHyperService::new(router.clone());
                    let mut conn_shutdown = shutdown.clone();
                    conns.spawn(async move {
                        let _permit = permit;
                        let io = TokioIo::new(ProgressIo::new(
                            stream,
                            std::time::Duration::from_secs(30),
                        ));
                        let conn = http1::Builder::new()
                            .timer(TokioTimer::new())
                            .header_read_timeout(std::time::Duration::from_secs(10))
                            .max_headers(64)
                            .serve_connection(io, svc);
                        tokio::select! {
                            _ = conn_shutdown.changed() => {}
                            _ = conn => {}
                        }
                    });
                }
            }
        }
        // Abort and reap all active HTTP/SSE connections immediately on shutdown
        // so all `emit` / `ev_tx` clones drop and `deliver_thread.join()` never hangs!
        conns.abort_all();
        while conns.join_next().await.is_some() {}
    });

    Ok((bound, handle))
}

#[cfg(feature = "web")]
struct UpstreamResponseHead {
    stream: tokio::net::TcpStream,
    status_code: u16,
    headers: Vec<(String, String)>,
    content_type: String,
    content_length: Option<usize>,
    is_chunked: bool,
    is_sse: bool,
    remainder: Vec<u8>,
}

#[cfg(feature = "web")]
async fn open_upstream_http1(
    upstream: &UpstreamTarget,
    method: &str,
    path: &str,
    headers: &[(String, String)],
    body: &[u8],
) -> io::Result<UpstreamResponseHead> {
    let mut stream = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        tokio::net::TcpStream::connect(&upstream.host_port),
    )
    .await
    .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "upstream connect timed out"))??;

    let mut wire = format!(
        "{method} {path} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n",
        upstream.host_header,
    );
    if !body.is_empty() || matches!(method, "POST" | "PUT" | "PATCH") {
        wire.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    for (k, v) in headers {
        wire.push_str(k);
        wire.push_str(": ");
        wire.push_str(v);
        wire.push_str("\r\n");
    }
    wire.push_str("\r\n");

    stream.write_all(wire.as_bytes()).await?;
    if !body.is_empty() {
        stream.write_all(body).await?;
    }
    stream.flush().await?;

    // Read ONLY until `\r\n\r\n` header terminator (never block waiting for body EOF!).
    let mut raw = Vec::new();
    let mut buf = [0u8; 4096];
    let hdr_end = loop {
        if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos;
        }
        if raw.len() > 65_536 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "upstream HTTP headers too large",
            ));
        }
        let n = tokio::time::timeout(std::time::Duration::from_secs(120), stream.read(&mut buf))
            .await
            .map_err(|_| {
                io::Error::new(io::ErrorKind::TimedOut, "upstream header read timed out")
            })??;
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "upstream closed before HTTP headers completed",
            ));
        }
        raw.extend_from_slice(&buf[..n]);
    };

    let head = std::str::from_utf8(&raw[..hdr_end])
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "non-UTF8 HTTP headers"))?;
    let mut lines = head.split("\r\n");
    let status_line = lines
        .next()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "missing HTTP status line"))?;
    let status_code = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid HTTP status code"))?;

    let mut resp_headers = Vec::new();
    let mut is_chunked = false;
    let mut content_length = None;
    let mut content_type = String::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            let key = k.trim().to_string();
            let val = v.trim().to_string();
            if key.eq_ignore_ascii_case("transfer-encoding")
                && val.to_ascii_lowercase().contains("chunked")
            {
                is_chunked = true;
            } else if key.eq_ignore_ascii_case("content-length") {
                content_length = val.parse::<usize>().ok();
            } else if key.eq_ignore_ascii_case("content-type") {
                content_type = val.clone();
            }
            resp_headers.push((key, val));
        }
    }
    let is_sse = content_type
        .to_ascii_lowercase()
        .contains("text/event-stream");
    let remainder = raw[hdr_end + 4..].to_vec();

    Ok(UpstreamResponseHead {
        stream,
        status_code,
        headers: resp_headers,
        content_type,
        content_length,
        is_chunked,
        is_sse,
        remainder,
    })
}

#[cfg(feature = "web")]
async fn read_framed_http_body(
    mut stream: tokio::net::TcpStream,
    mut buf: Vec<u8>,
    content_length: Option<usize>,
    is_chunked: bool,
) -> io::Result<Vec<u8>> {
    let mut tmp = [0u8; 8192];
    // RFC 9112 §6.3: Transfer-Encoding MUST take precedence over Content-Length.
    if is_chunked {
        loop {
            if let Some(decoded) = try_decode_complete_chunked(&buf)? {
                return Ok(decoded);
            }
            if buf.len() > MAX_RPC_LINE_BYTES + 65_536 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "upstream response too large",
                ));
            }
            let n =
                tokio::time::timeout(std::time::Duration::from_secs(120), stream.read(&mut tmp))
                    .await
                    .map_err(|_| {
                        io::Error::new(io::ErrorKind::TimedOut, "upstream chunked read timed out")
                    })??;
            if n == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "upstream closed before chunked response completed",
                ));
            }
            buf.extend_from_slice(&tmp[..n]);
        }
    }
    if let Some(expected) = content_length {
        if expected > MAX_RPC_LINE_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "upstream response too large",
            ));
        }
        while buf.len() < expected {
            let n =
                tokio::time::timeout(std::time::Duration::from_secs(120), stream.read(&mut tmp))
                    .await
                    .map_err(|_| {
                        io::Error::new(io::ErrorKind::TimedOut, "upstream body timed out")
                    })??;
            if n == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "upstream closed before Content-Length bytes received",
                ));
            }
            buf.extend_from_slice(&tmp[..n]);
        }
        buf.truncate(expected);
        return Ok(buf);
    }
    // Neither chunked nor Content-Length: read until EOF.
    loop {
        if buf.len() > MAX_RPC_LINE_BYTES + 65_536 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "upstream response too large",
            ));
        }
        let n = tokio::time::timeout(std::time::Duration::from_secs(120), stream.read(&mut tmp))
            .await
            .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "upstream read timed out"))??;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
    }
    Ok(buf)
}

#[cfg(feature = "web")]
fn tap_incremental_sse_bytes(
    chunk: &[u8],
    line_buf: &mut Vec<u8>,
    sse_buf: &mut Vec<u8>,
    tracker: &Arc<Mutex<McpTracker>>,
    emit: &EventCallback,
) {
    if line_buf.len() + chunk.len() > MAX_RPC_LINE_BYTES {
        line_buf.clear();
        sse_buf.clear();
        return;
    }
    line_buf.extend_from_slice(chunk);
    while let Some(pos) = line_buf.iter().position(|&b| b == b'\n') {
        let mut line: Vec<u8> = line_buf.drain(..=pos).collect();
        while matches!(line.last(), Some(b'\n' | b'\r')) {
            line.pop();
        }
        process_sse_line(&line, sse_buf, tracker, emit);
    }
}

#[cfg(feature = "web")]
fn flush_incremental_sse_eof(
    line_buf: &mut Vec<u8>,
    sse_buf: &mut Vec<u8>,
    tracker: &Arc<Mutex<McpTracker>>,
    emit: &EventCallback,
) {
    if !line_buf.is_empty() {
        let mut line = std::mem::take(line_buf);
        while matches!(line.last(), Some(b'\n' | b'\r')) {
            line.pop();
        }
        process_sse_line(&line, sse_buf, tracker, emit);
    }
    if !sse_buf.is_empty() {
        let events = tracker.lock().unwrap().on_server_line(sse_buf);
        sse_buf.clear();
        for ev in events {
            emit(ev);
        }
    }
}

#[cfg(feature = "web")]
fn process_sse_line(
    line: &[u8],
    sse_buf: &mut Vec<u8>,
    tracker: &Arc<Mutex<McpTracker>>,
    emit: &EventCallback,
) {
    if line.is_empty() {
        if !sse_buf.is_empty() {
            let events = tracker.lock().unwrap().on_server_line(sse_buf);
            sse_buf.clear();
            for ev in events {
                emit(ev);
            }
        }
    } else if let Some(data) = line.strip_prefix(b"data:") {
        let trimmed = data.strip_prefix(b" ").unwrap_or(data);
        if sse_buf.len() + trimmed.len() < MAX_RPC_LINE_BYTES {
            if !sse_buf.is_empty() {
                sse_buf.push(b'\n');
            }
            sse_buf.extend_from_slice(trimmed);
        }
    }
}

/// Find end of final zero-chunk trailer section: either immediate `\r\n` or `<trailers>\r\n\r\n`.
#[cfg(feature = "web")]
fn zero_chunk_trailer_len(after_zero_crlf: &[u8]) -> Option<usize> {
    if after_zero_crlf.starts_with(b"\r\n") {
        Some(2)
    } else {
        after_zero_crlf
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .map(|p| p + 4)
    }
}

#[cfg(feature = "web")]
fn drain_ready_chunks(pending: &mut Vec<u8>) -> (Vec<u8>, bool) {
    let mut out = Vec::new();
    let mut consumed = 0usize;
    let mut hit_eof = false;
    loop {
        let slice = &pending[consumed..];
        let Some(pos) = slice.windows(2).position(|w| w == b"\r\n") else {
            break;
        };
        let Ok(head_str) = std::str::from_utf8(&slice[..pos]) else {
            break;
        };
        let size_hex = head_str.split(';').next().unwrap_or("").trim();
        let Ok(size) = usize::from_str_radix(size_hex, 16) else {
            break;
        };
        let data_start = pos + 2;
        if size == 0 {
            if let Some(tr_len) = zero_chunk_trailer_len(&slice[data_start..]) {
                consumed += data_start + tr_len;
                hit_eof = true;
            }
            break;
        }
        let Some(chunk_end) = data_start.checked_add(size).and_then(|v| v.checked_add(2)) else {
            // Overflowing hex chunk size — abort stream cleanly.
            hit_eof = true;
            break;
        };
        if slice.len() < chunk_end {
            break;
        }
        out.extend_from_slice(&slice[data_start..data_start + size]);
        consumed += chunk_end;
    }
    if consumed > 0 {
        pending.drain(..consumed);
    }
    (out, hit_eof)
}

#[cfg(feature = "web")]
fn try_decode_complete_chunked(mut data: &[u8]) -> io::Result<Option<Vec<u8>>> {
    let mut out = Vec::new();
    loop {
        let Some(pos) = data.windows(2).position(|w| w == b"\r\n") else {
            return Ok(None);
        };
        let head = std::str::from_utf8(&data[..pos])
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "invalid chunk header"))?;
        let size_hex = head.split(';').next().unwrap_or("").trim();
        let size = usize::from_str_radix(size_hex, 16)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "invalid chunk size"))?;
        data = &data[pos + 2..];
        if size == 0 {
            return Ok(zero_chunk_trailer_len(data).map(|_| out));
        }
        let need = size
            .checked_add(2)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "chunk size overflow"))?;
        if out.len().saturating_add(size) > MAX_RPC_LINE_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "upstream response too large",
            ));
        }
        if data.len() < need {
            return Ok(None);
        }
        out.extend_from_slice(&data[..size]);
        data = &data[need..];
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::Verdict;
    use crate::store::{QueryFilter, Store};

    #[test]
    fn correlates_mcp_jsonrpc_tool_call_latency_args_error_and_redacts_secrets() {
        let store = Store::ephemeral().unwrap();
        let mut tracker = McpTracker::new("github", Some("proj_1".into()));

        let req = br#"{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"create_pr","arguments":{"repo":"zuchka/tell-tail","token":"ghp_1234567890abcdef1234567890abcdef1234"}}}"#;
        for ev in tracker.on_client_line(req) {
            store.ingest(ev).unwrap();
        }
        // Server->client JSON-RPC request with colliding id=7 MUST NOT pop the pending tool call!
        let srv_req = br#"{"jsonrpc":"2.0","id":7,"method":"roots/list","params":{}}"#;
        assert!(tracker.on_server_line(srv_req).is_empty());

        let resp = br#"{"jsonrpc":"2.0","id":7,"result":{"isError":true,"content":[{"type":"text","text":"403 Resource not accessible by integration"}]}}"#;
        for ev in tracker.on_server_line(resp) {
            store.ingest(ev).unwrap();
        }

        let events = store.query(&QueryFilter::default()).unwrap();
        assert_eq!(
            events.len(),
            1,
            "Running call must upsert in-place when response arrives"
        );
        let ev = &events[0];
        assert_eq!(ev.tool_name.as_deref(), Some("github.create_pr"));
        assert_eq!(ev.verdict, Verdict::Failed);
        assert_eq!(ev.tool_error, Some(true));
        assert!(ev.duration_ms.is_some());

        let detail = store.detail(ev.seq).unwrap().unwrap();
        let input = detail.input.unwrap().content;
        assert!(input.contains("zuchka/tell-tail"));
        assert!(!input.contains("ghp_1234567890abcdef"));
        assert!(
            detail
                .output
                .unwrap()
                .content
                .contains("403 Resource not accessible")
        );
    }

    #[test]
    fn json_and_toml_wrap_unwrap_survive_unrelated_edits() {
        let tmp = tempfile::tempdir().unwrap();

        // JSON test
        let jpath = tmp.path().join("mcp.json");
        std::fs::write(
            &jpath,
            r#"{"mcpServers":{"fs":{"command":"npx","args":["-y","@mcp/fs","/tmp"]}}}"#,
        )
        .unwrap();
        assert!(wrap_mcp_json_config(&jpath, "fs", "/usr/local/bin/tt", None).unwrap());
        assert!(
            !wrap_mcp_json_config(&jpath, "fs", "/usr/local/bin/tt", None).unwrap(),
            "idempotent"
        );

        // Simulate user adding another unrelated server after wrapping!
        let mut doc: Value =
            serde_json::from_str(&std::fs::read_to_string(&jpath).unwrap()).unwrap();
        doc["mcpServers"]["other"] = serde_json::json!({"command": "echo"});
        std::fs::write(&jpath, serde_json::to_string_pretty(&doc).unwrap()).unwrap();

        assert!(unwrap_mcp_json_config(&jpath, "fs").unwrap());
        let restored: Value =
            serde_json::from_str(&std::fs::read_to_string(&jpath).unwrap()).unwrap();
        assert_eq!(restored["mcpServers"]["fs"]["command"], "npx");
        assert_eq!(restored["mcpServers"]["other"]["command"], "echo");

        // Codex TOML test (preserves comments & unrelated keys)
        let tpath = tmp.path().join("config.toml");
        std::fs::write(
            &tpath,
            "# my codex config\nmodel = \"o3\"\n\n[mcp_servers.docs]\ncommand = \"node\"\nargs = [\"server.js\"]\n",
        )
        .unwrap();
        assert!(
            wrap_codex_mcp_toml(&tpath, "docs", "/usr/local/bin/tt", Some(tmp.path())).unwrap()
        );
        let wrapped_txt = std::fs::read_to_string(&tpath).unwrap();
        assert!(wrapped_txt.contains("# my codex config"));
        assert!(wrapped_txt.contains("mcp-proxy"));
        assert!(wrapped_txt.contains("--project"));

        assert!(unwrap_codex_mcp_toml(&tpath, "docs").unwrap());
        let unwrapped_txt = std::fs::read_to_string(&tpath).unwrap();
        assert!(unwrapped_txt.contains("# my codex config"));
        assert!(unwrapped_txt.contains("command = \"node\""));

        // HTTP/URL entries must return actionable guidance instead of generic missing-command error.
        let http_json = tmp.path().join("http_mcp.json");
        std::fs::write(
            &http_json,
            r#"{"mcpServers":{"local":{"serverUrl":"http://127.0.0.1:38240/mcp"},"remote":{"url":"https://mcp.render.com/mcp"}}}"#,
        )
        .unwrap();
        let err_local =
            wrap_mcp_json_config(&http_json, "local", "/usr/local/bin/tt", None).unwrap_err();
        assert!(
            err_local
                .to_string()
                .contains("tt mcp-proxy --name local --url http://127.0.0.1:38240/mcp"),
            "got: {err_local}"
        );
        let err_remote =
            wrap_mcp_json_config(&http_json, "remote", "/usr/local/bin/tt", None).unwrap_err();
        assert!(
            err_remote.to_string().contains("remote URL transport"),
            "got: {err_remote}"
        );
    }

    #[test]
    fn http_mcp_response_tap_handles_both_json_and_sse_frames() {
        let store = Store::ephemeral().unwrap();
        let mut tracker = McpTracker::new("remote-mcp", Some("proj_1".into()));

        let req = br#"{"jsonrpc":"2.0","id":"r1","method":"tools/call","params":{"name":"search","arguments":{"q":"rust"}}}"#;
        for ev in tracker.on_client_line(req) {
            store.ingest(ev).unwrap();
        }
        // Multi-line SSE `data:` frame separated by blank line MUST be buffered into one JSON-RPC payload!
        let sse_body = b"event: message\ndata: {\"jsonrpc\":\"2.0\",\"id\":\"r1\",\ndata: \"result\":{\"content\":[{\"type\":\"text\",\"text\":\"matched 3 docs\"}]}}\n\n";
        for ev in tap_http_mcp_response(&mut tracker, "text/event-stream; charset=utf-8", sse_body)
        {
            store.ingest(ev).unwrap();
        }

        let events = store.query(&QueryFilter::default()).unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].tool_name.as_deref(), Some("remote-mcp.search"));
        assert_eq!(events[0].verdict, Verdict::Ok);
        let detail = store.detail(events[0].seq).unwrap().unwrap();
        assert_eq!(detail.output.unwrap().content, "matched 3 docs");

        #[cfg(feature = "web")]
        {
            assert_eq!(join_upstream_path("/mcp", None, "/"), "/mcp");
            assert_eq!(join_upstream_path("/mcp", None, "/?id=1"), "/mcp?id=1");
            assert_eq!(
                join_upstream_path("/mcp", Some("k=1"), "/?id=2"),
                "/mcp?k=1&id=2"
            );
            assert_eq!(join_upstream_path("/mcp", None, "/mcp"), "/mcp");
            assert_eq!(join_upstream_path("/mcp", None, "/mcp2"), "/mcp/mcp2");
            assert_eq!(join_upstream_path("/mcp", None, "/tools"), "/mcp/tools");

            let ipv6 = parse_http_upstream("http://[::1]/mcp?v=1").unwrap();
            assert_eq!(ipv6.host_port, "[::1]:80");
            assert_eq!(ipv6.base_path, "/mcp");
            assert_eq!(ipv6.base_query.as_deref(), Some("v=1"));

            // Incremental chunked decoder must preserve partial chunks and accept trailers.
            let mut buf = b"5\r\nhel".to_vec();
            let (out1, eof1) = drain_ready_chunks(&mut buf);
            assert!(out1.is_empty() && !eof1);
            buf.extend_from_slice(b"lo\r\n6\r\n world\r\n0\r\nX-Check: 1\r\n\r\n");
            let (out2, eof2) = drain_ready_chunks(&mut buf);
            assert_eq!(out2, b"hello world");
            assert!(eof2 && buf.is_empty());

            // Chunked trailers complete immediately; overflowing chunk size returns Err cleanly.
            assert_eq!(
                try_decode_complete_chunked(b"2\r\nok\r\n0\r\nX-Tr: v\r\n\r\n").unwrap(),
                Some(b"ok".to_vec())
            );
            assert!(try_decode_complete_chunked(b"ffffffffffffffff\r\nx").is_err());
        }
    }

    #[cfg(feature = "web")]
    #[tokio::test]
    async fn tcp_http_mcp_proxy_forwards_jsonrpc_and_records_events() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        // Tiny local mock upstream HTTP MCP server that verifies exact `/mcp` path
        // (no trailing slash!) and keeps the TCP socket open briefly to prove
        // Content-Length framing returns immediately without hanging for EOF.
        let mock = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mock_addr = mock.local_addr().unwrap();
        let mock_task = tokio::spawn(async move {
            for idx in 0..3 {
                let Ok((mut s, _)) = mock.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let mut buf = [0u8; 4096];
                    let n = s.read(&mut buf).await.unwrap();
                    let req_head = String::from_utf8_lossy(&buf[..n]);
                    assert!(
                        req_head.starts_with("POST /mcp HTTP/1.1"),
                        "expected exact POST /mcp (no trailing slash), got: {req_head}"
                    );
                    if idx == 0 {
                        let body = r#"{"jsonrpc":"2.0","id":42,"result":{"content":[{"type":"text","text":"pong from http mcp"}]}}"#;
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                            body.len()
                        );
                        let _ = s.write_all(resp.as_bytes()).await;
                        let _ = s.flush().await;
                        // Hold socket open 2s (keep-alive) — proxy MUST NOT wait for EOF!
                        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                    } else if idx == 1 {
                        let sse = "data: {\"jsonrpc\":\"2.0\",\"id\":43,\"result\":{\"content\":[{\"type\":\"text\",\"text\":\"streamed pong\"}]}}\n\n";
                        let chunk = format!("{:x}\r\n{sse}\r\n", sse.len());
                        let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n";
                        let _ = s.write_all(head.as_bytes()).await;
                        let _ = s.write_all(chunk.as_bytes()).await;
                        let _ = s.flush().await;
                        // Keep SSE stream open 2s — client MUST receive first frame immediately!
                        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                    } else {
                        let body = "Internal Server Error: upstream gateway exploded";
                        let resp = format!(
                            "HTTP/1.1 500 Internal Server Error\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        let _ = s.write_all(resp.as_bytes()).await;
                        let _ = s.flush().await;
                    }
                });
            }
        });

        let store = Store::ephemeral().unwrap();
        let (stop_tx, stop_rx) = tokio::sync::watch::channel(false);
        let (proxy_addr, proxy_task) = spawn_http_proxy(
            "local-http-mcp",
            &format!("http://{mock_addr}/mcp"),
            "127.0.0.1:0",
            Some("proj_http".into()),
            store_sink(store.clone()),
            stop_rx,
        )
        .await
        .unwrap();

        // 1. DNS rebinding Host MUST be rejected with 403
        let mut evil = tokio::net::TcpStream::connect(proxy_addr).await.unwrap();
        evil.write_all(b"POST / HTTP/1.1\r\nHost: evil.example\r\nConnection: close\r\n\r\n")
            .await
            .unwrap();
        let mut evil_resp = String::new();
        evil.read_to_string(&mut evil_resp).await.unwrap();
        assert!(
            evil_resp.starts_with("HTTP/1.1 403"),
            "expected 403, got: {evil_resp}"
        );

        // 1b. Cross-origin browser Origin MUST be rejected with 403
        let mut xorig = tokio::net::TcpStream::connect(proxy_addr).await.unwrap();
        let xorig_req = format!(
            "POST / HTTP/1.1\r\nHost: {proxy_addr}\r\nOrigin: https://evil.attacker\r\nConnection: close\r\n\r\n"
        );
        xorig.write_all(xorig_req.as_bytes()).await.unwrap();
        let mut xorig_resp = String::new();
        xorig.read_to_string(&mut xorig_resp).await.unwrap();
        assert!(
            xorig_resp.starts_with("HTTP/1.1 403"),
            "expected 403 for cross-origin POST, got: {xorig_resp}"
        );

        // 2. Valid POST / resolves cleanly to exact `/mcp` and returns in <1s despite keep-alive!
        let started = Instant::now();
        let mut client = tokio::net::TcpStream::connect(proxy_addr).await.unwrap();
        let body = r#"{"jsonrpc":"2.0","id":42,"method":"tools/call","params":{"name":"ping","arguments":{"token":"sk-proj-secret1234567890abcdef"}}}"#;
        let req = format!(
            "POST / HTTP/1.1\r\nHost: {proxy_addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        client.write_all(req.as_bytes()).await.unwrap();
        let mut resp = String::new();
        client.read_to_string(&mut resp).await.unwrap();
        assert!(
            started.elapsed() < std::time::Duration::from_millis(1000),
            "proxy hung waiting for upstream EOF instead of honoring Content-Length!"
        );
        assert!(resp.starts_with("HTTP/1.1 200"), "got: {resp}");
        assert!(resp.contains("pong from http mcp"));

        // 3. Live SSE stream yields the first frame immediately (<1s) without waiting for EOF!
        let sse_started = Instant::now();
        let mut sse_client = tokio::net::TcpStream::connect(proxy_addr).await.unwrap();
        let sse_body = r#"{"jsonrpc":"2.0","id":43,"method":"tools/call","params":{"name":"stream_ping","arguments":{}}}"#;
        let sse_req = format!(
            "POST / HTTP/1.1\r\nHost: {proxy_addr}\r\nContent-Type: application/json\r\nAccept: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{sse_body}",
            sse_body.len()
        );
        sse_client.write_all(sse_req.as_bytes()).await.unwrap();
        let mut sse_acc = String::new();
        let mut chunk_buf = [0u8; 4096];
        while !sse_acc.contains("streamed pong") {
            let n = tokio::time::timeout(
                std::time::Duration::from_millis(1000),
                sse_client.read(&mut chunk_buf),
            )
            .await
            .expect("SSE frame timed out waiting for EOF instead of streaming live!")
            .unwrap();
            assert!(n > 0, "unexpected EOF before SSE frame arrived");
            sse_acc.push_str(&String::from_utf8_lossy(&chunk_buf[..n]));
        }
        assert!(sse_started.elapsed() < std::time::Duration::from_millis(1000));
        drop(sse_client);

        // 4. Non-JSON upstream HTTP 500 MUST transition pending RPC to Failed (no ghost Running!)
        let mut err_client = tokio::net::TcpStream::connect(proxy_addr).await.unwrap();
        let err_body = r#"{"jsonrpc":"2.0","id":44,"method":"tools/call","params":{"name":"charge","arguments":{"amt":99}}}"#;
        let err_req = format!(
            "POST / HTTP/1.1\r\nHost: {proxy_addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{err_body}",
            err_body.len()
        );
        err_client.write_all(err_req.as_bytes()).await.unwrap();
        let mut err_resp = String::new();
        err_client.read_to_string(&mut err_resp).await.unwrap();
        assert!(err_resp.starts_with("HTTP/1.1 500"), "got: {err_resp}");

        let _ = stop_tx.send(true);
        let _ = proxy_task.await;
        mock_task.abort();

        let events = store
            .query(&QueryFilter {
                tool_name: Some("local-http-mcp.ping".into()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].verdict, Verdict::Ok);
        let detail = store.detail(events[0].seq).unwrap().unwrap();
        assert!(
            !detail
                .input
                .unwrap()
                .content
                .contains("sk-proj-secret1234567890abcdef")
        );
        assert_eq!(detail.output.unwrap().content, "pong from http mcp");

        let sse_events = store
            .query(&QueryFilter {
                tool_name: Some("local-http-mcp.stream_ping".into()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(sse_events.len(), 1);
        assert_eq!(sse_events[0].verdict, Verdict::Ok);
        assert_eq!(
            store
                .detail(sse_events[0].seq)
                .unwrap()
                .unwrap()
                .output
                .unwrap()
                .content,
            "streamed pong"
        );

        let err_events = store
            .query(&QueryFilter {
                tool_name: Some("local-http-mcp.charge".into()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(err_events.len(), 1);
        assert_eq!(err_events[0].verdict, Verdict::Failed);
        assert_eq!(err_events[0].host_status, Some(HostStatus::Failed));
        assert!(
            store
                .detail(err_events[0].seq)
                .unwrap()
                .unwrap()
                .output
                .unwrap()
                .content
                .contains("upstream gateway exploded")
        );
    }

    #[cfg(feature = "web")]
    #[test]
    fn origin_header_guard_and_http_error_termination_work_unit() {
        let bound: std::net::SocketAddr = "127.0.0.1:8081".parse().unwrap();
        assert!(origin_header_allowed(bound, "http://127.0.0.1:8081"));
        assert!(origin_header_allowed(bound, "http://localhost:8081"));
        assert!(!origin_header_allowed(bound, "https://evil.attacker"));
        assert!(!origin_header_allowed(bound, "http://127.0.0.1:3000"));
        assert!(!origin_header_allowed(bound, "null"));

        let mut tracker = McpTracker::new_http("billing", None);
        let reqs = tracker.on_client_line(
            br#"{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"charge","arguments":{}}}"#,
        );
        assert_eq!(reqs.len(), 1);
        let cids: Vec<String> = reqs.iter().filter_map(|e| e.call_id.clone()).collect();
        let failed = tracker.fail_pending_http(&cids, 503, "Service Unavailable");
        assert_eq!(failed.len(), 1);
        assert_eq!(failed[0].host_status, Some(HostStatus::Failed));
        assert_eq!(failed[0].tool_error, Some(true));
        assert!(failed[0].summary.contains("HTTP 503"));
        assert!(tracker.fail_pending_http(&cids, 503, "again").is_empty());
    }

    #[test]
    fn lifecycle_start_transitions_without_ghost_running_on_init_and_early_exit() {
        let store = Store::ephemeral().unwrap();

        // 1. Normal session: Starting (Running) -> notifications/initialized (Completed, upserted) -> exited
        let mut t1 = McpTracker::new("docs", Some("p1".into()));
        let start_ev = t1.lifecycle_event_with_call_id(
            Some(LIFECYCLE_START_CALL_ID.into()),
            HostStatus::Running,
            "Starting MCP server docs (node)",
            None,
            None,
        );
        store.ingest(start_ev).unwrap();

        let init_evs =
            t1.on_client_line(br#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#);
        assert_eq!(init_evs.len(), 1);
        for ev in init_evs {
            store.ingest(ev).unwrap();
        }
        assert!(t1.initialized);

        // Leave one RPC pending when the server terminates: it must not stay Running either!
        for ev in t1.on_client_line(
            br#"{"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"slow","arguments":{}}}"#,
        ) {
            store.ingest(ev).unwrap();
        }
        for ev in t1.fail_pending_on_exit(true, 143) {
            store.ingest(ev).unwrap();
        }
        let exit_ev = t1.lifecycle_event_with_call_id(
            Some(LIFECYCLE_EXIT_CALL_ID.into()),
            HostStatus::Cancelled,
            "MCP server docs stopped (signal exit 143)",
            Some(143),
            None,
        );
        store.ingest(exit_ev).unwrap();

        // 2. Early crash BEFORE notifications/initialized: Starting -> Failed in place
        let t2 = McpTracker::new("broken", Some("p1".into()));
        store
            .ingest(t2.lifecycle_event_with_call_id(
                Some(LIFECYCLE_START_CALL_ID.into()),
                HostStatus::Running,
                "Starting MCP server broken (badbin)",
                None,
                None,
            ))
            .unwrap();
        store
            .ingest(t2.lifecycle_event_with_call_id(
                Some(LIFECYCLE_START_CALL_ID.into()),
                HostStatus::Failed,
                "MCP server broken exited with code 1",
                Some(1),
                None,
            ))
            .unwrap();

        let all = store.query(&QueryFilter::default()).unwrap();
        assert!(
            all.iter().all(|e| e.verdict != Verdict::Running),
            "no MCP lifecycle or RPC row may remain stuck in Running after exit: {all:#?}"
        );
        assert!(
            all.iter()
                .any(|e| e.summary.contains("initialized (ready)"))
        );
        assert!(
            all.iter()
                .any(|e| e.summary.contains("stopped (signal exit 143)"))
        );
        assert!(
            all.iter()
                .any(|e| e.source_name == "broken" && e.verdict == Verdict::Failed)
        );
    }

    #[tokio::test]
    async fn proxy_stderr_flushes_multiline_traceback_before_eof_while_server_stays_open() {
        use tokio::io::AsyncWriteExt;

        let store = Store::ephemeral().unwrap();
        let mut rx = store.subscribe();
        let (mut srv_write, srv_read) = tokio::io::duplex(4096);
        let (sink_write, _sink_read) = tokio::io::duplex(4096);

        let emit = store_sink(store.clone());
        let task = tokio::spawn(async move {
            proxy_stderr_stream(
                srv_read,
                sink_write,
                "dogfood-mcp",
                "sess-1",
                Some("p1".into()),
                emit,
            )
            .await
        });

        // Write a full 4-line Python traceback and KEEP the pipe open (simulating a long-lived MCP server).
        let tb = concat!(
            "Traceback (most recent call last):\n",
            "  File \"server.py\", line 77, in handle\n",
            "    raise RuntimeError(\"live stderr boom\")\n",
            "RuntimeError: live stderr boom\n",
        );
        let started = Instant::now();
        srv_write.write_all(tb.as_bytes()).await.unwrap();
        srv_write.flush().await.unwrap();

        let ev = tokio::time::timeout(std::time::Duration::from_millis(800), rx.recv())
            .await
            .expect("stderr traceback must flush via idle timeout before EOF")
            .unwrap();
        assert!(
            started.elapsed() < std::time::Duration::from_millis(800),
            "expected prompt flush while MCP server remains open"
        );
        assert_eq!(ev.verdict, Verdict::Failed);
        assert!(ev.summary.contains("Traceback"));
        let detail = store.detail(ev.seq).unwrap().unwrap();
        let body = detail.output.unwrap().content;
        assert!(body.contains("RuntimeError: live stderr boom"));

        // Now close pipe cleanly and ensure task finishes cleanly with no duplicate emission.
        drop(srv_write);
        let _ = task.await.unwrap();
        let all = store.query(&QueryFilter::default()).unwrap();
        assert_eq!(all.len(), 1);
    }
}
