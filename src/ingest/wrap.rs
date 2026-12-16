//! Transparent process runner (`tt wrap -- <cmd> [args...]`).
//! Passes stdout and stderr straight through to the user's terminal untouched
//! while streaming bounded live output updates (every 250ms), multiline errors,
//! duration, and exit code into the active UDS daemon (or SQLite WAL fallback).

use crate::{
    event::{BlobKind, EventKind, HostStatus, NewEvent, RawBlob, Severity, SourceKind, now_ms},
    ingest::{
        framing::Framer,
        parse::{Classifier, multiline::MultilineGrouper},
    },
    ipc, platform,
    store::Store,
};
use std::{
    io::{self, Write},
    process::Stdio,
    sync::{Arc, Mutex, mpsc::SyncSender},
    time::{Duration, Instant},
};
use tokio::{io::AsyncReadExt, process::Command};

const ROLLING_TAIL_MAX_BYTES: usize = 32 * 1024;
const LIVE_CHUNK_INTERVAL: Duration = Duration::from_millis(250);
const MULTILINE_IDLE_FLUSH: Duration = Duration::from_millis(150);

#[derive(Default)]
struct RollingTail {
    buf: String,
    dirty: bool,
}

impl RollingTail {
    fn push_line(&mut self, line: &str) {
        if !self.buf.is_empty() {
            self.buf.push('\n');
        }
        self.buf.push_str(line);
        if self.buf.len() > ROLLING_TAIL_MAX_BYTES {
            let mut drop_to = self.buf.len() - ROLLING_TAIL_MAX_BYTES;
            while drop_to < self.buf.len() && !self.buf.is_char_boundary(drop_to) {
                drop_to += 1;
            }
            if let Some(nl) = self.buf[drop_to..].find('\n') {
                drop_to += nl + 1;
            }
            self.buf.drain(..drop_to);
        }
        self.dirty = true;
    }

    fn take_if_dirty(&mut self) -> Option<String> {
        if self.dirty && !self.buf.is_empty() {
            self.dirty = false;
            Some(self.buf.clone())
        } else {
            None
        }
    }

    fn snapshot(&self) -> String {
        self.buf.clone()
    }
}

fn spawn_wrap_delivery_thread(
    explicit_store: Option<Arc<Store>>,
) -> (SyncSender<NewEvent>, std::thread::JoinHandle<()>) {
    let (tx, rx) = std::sync::mpsc::sync_channel::<NewEvent>(1024);
    let handle = std::thread::spawn(move || {
        let mut fallback_store = explicit_store;
        while let Ok(ev) = rx.recv() {
            if !fallback_store.as_deref().is_some_and(Store::is_ephemeral)
                && let Ok(sock) = platform::socket_path()
                && ipc::send_ingest_sync(&sock, ev.clone()).is_ok()
            {
                continue;
            }
            if fallback_store.is_none() {
                fallback_store = Store::open_default(false).ok();
            }
            if let Some(st) = fallback_store.as_deref() {
                let _ = st.ingest(ev);
            }
        }
    });
    (tx, handle)
}

struct WrapStopSignal {
    #[cfg(unix)]
    sigint: Option<tokio::signal::unix::Signal>,
    #[cfg(unix)]
    sigterm: Option<tokio::signal::unix::Signal>,
}

impl WrapStopSignal {
    /// Register termination signal handlers synchronously BEFORE spawning the child
    /// process so an early `SIGINT`/`SIGTERM` is never missed during startup.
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

pub async fn run_wrapped(
    program: &str,
    args: &[String],
    project_id: Option<String>,
    fallback_store: Option<Arc<Store>>,
) -> io::Result<i32> {
    let full_cmd = if args.is_empty() {
        program.to_string()
    } else {
        format!("{program} {}", args.join(" "))
    };
    let call_id = format!("wrap-{}-{}", std::process::id(), now_ms());
    let source_name = std::path::Path::new(program)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| program.to_string());

    // Register SIGINT/SIGTERM synchronously BEFORE spawning so early signals are
    // always captured and forwarded to the child's dedicated process group.
    let mut stop_signal = WrapStopSignal::new();

    // Spawn in a dedicated process group on Unix so `SIGINT`/`SIGTERM` cleans up
    // grandchildren (e.g. `sh -c "sleep 20"`) instead of leaving orphan processes.
    // Spawn BEFORE emitting `HostStatus::Running` so spawn failures never leave ghost rows.
    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(Stdio::inherit())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    cmd.process_group(0);
    let mut child = cmd.spawn()?;
    let child_pid = child.id();

    let (ev_tx, deliver_thread) = spawn_wrap_delivery_thread(fallback_store);
    let cwd_str = std::env::current_dir()
        .ok()
        .map(|p| p.canonicalize().unwrap_or(p).to_string_lossy().into_owned());

    let started = Instant::now();
    let _ = ev_tx.send(NewEvent {
        ts_ms: now_ms(),
        project_id: project_id.clone(),
        source_kind: SourceKind::Process,
        source_name: source_name.clone(),
        session_id: None,
        call_id: Some(call_id.clone()),
        parent_call_id: None,
        event_kind: EventKind::ToolCall,
        tool_name: Some(source_name.clone()),
        host_status: Some(HostStatus::Running),
        tool_error: None,
        exit_code: None,
        duration_ms: None,
        severity: None,
        summary: format!("$ {full_cmd}"),
        input: Some(RawBlob::new(BlobKind::Command, full_cmd.clone())),
        output: None,
        metadata: Some(serde_json::json!({ "wrapped": true, "cwd": cwd_str })),
    });

    let mut child_out = child.stdout.take().expect("piped stdout");
    let mut child_err = child.stderr.take().expect("piped stderr");
    let tail = Arc::new(Mutex::new(RollingTail::default()));

    let tx_out = ev_tx.clone();
    let src_out = source_name.clone();
    let proj_out = project_id.clone();
    let cwd_out = cwd_str.clone();
    let tail_out = tail.clone();
    let out_task = tokio::spawn(async move {
        tap_stream(
            &mut child_out,
            false,
            &src_out,
            proj_out,
            cwd_out,
            tx_out,
            tail_out,
        )
        .await
    });

    let tx_err = ev_tx.clone();
    let src_err = source_name.clone();
    let proj_err = project_id.clone();
    let cwd_err = cwd_str.clone();
    let tail_err = tail.clone();
    let err_task = tokio::spawn(async move {
        tap_stream(
            &mut child_err,
            true,
            &src_err,
            proj_err,
            cwd_err,
            tx_err,
            tail_err,
        )
        .await
    });

    // Periodically push live rolling output updates onto the active Running call
    // so `tt watch .` shows real-time progress for long-running builds/tests.
    let (done_tx, mut done_rx) = tokio::sync::watch::channel(false);
    let live_tail = tail.clone();
    let live_tx = ev_tx.clone();
    let live_src = source_name.clone();
    let live_proj = project_id.clone();
    let live_call_id = call_id.clone();
    let live_cmd = full_cmd.clone();
    let live_task = tokio::spawn(async move {
        let mut ticker = tokio::time::interval(LIVE_CHUNK_INTERVAL);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                _ = done_rx.changed() => {
                    if *done_rx.borrow() {
                        break;
                    }
                }
                _ = ticker.tick() => {
                    let chunk = live_tail.lock().unwrap().take_if_dirty();
                    if let Some(snapshot) = chunk {
                        let elapsed = started.elapsed().as_millis() as i64;
                        let _ = live_tx.try_send(NewEvent {
                            ts_ms: now_ms(),
                            project_id: live_proj.clone(),
                            source_kind: SourceKind::Process,
                            source_name: live_src.clone(),
                            session_id: None,
                            call_id: Some(live_call_id.clone()),
                            parent_call_id: None,
                            event_kind: EventKind::ToolCall,
                            tool_name: Some(live_src.clone()),
                            host_status: Some(HostStatus::Running),
                            tool_error: None,
                            exit_code: None,
                            duration_ms: Some(elapsed),
                            severity: None,
                            summary: format!("$ {live_cmd} (running, {elapsed}ms)"),
                            input: None,
                            output: Some(RawBlob::new(BlobKind::Output, snapshot)),
                            metadata: Some(serde_json::json!({ "wrapped": true, "streaming": true })),
                        });
                    }
                }
            }
        }
    });

    let (cancelled, code) = tokio::select! {
        res = child.wait() => {
            let status = res?;
            (false, exit_status_code(status))
        }
        sig_code = stop_signal.recv() => {
            #[cfg(unix)]
            if let Some(pid) = child_pid.and_then(|raw| rustix::process::Pid::from_raw(raw as i32)) {
                let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
            }
            let _ = child.kill().await;
            let _ = child.wait().await;
            (true, sig_code)
        }
    };

    if cancelled {
        let mut out_task = out_task;
        let mut err_task = err_task;
        if tokio::time::timeout(Duration::from_millis(200), &mut out_task)
            .await
            .is_err()
        {
            out_task.abort();
            let _ = out_task.await;
        }
        if tokio::time::timeout(Duration::from_millis(200), &mut err_task)
            .await
            .is_err()
        {
            err_task.abort();
            let _ = err_task.await;
        }
    } else {
        let _ = out_task.await;
        let _ = err_task.await;
    }
    let _ = done_tx.send(true);
    let _ = live_task.await;

    let final_output = tail.lock().unwrap().snapshot();
    let duration_ms = started.elapsed().as_millis() as i64;
    let (host_status, tool_error, summary) = if cancelled {
        (
            HostStatus::Cancelled,
            Some(false),
            format!("$ {full_cmd} (cancelled, {duration_ms}ms)"),
        )
    } else {
        (
            HostStatus::Completed,
            Some(code != 0),
            format!("$ {full_cmd} (exit {code}, {duration_ms}ms)"),
        )
    };

    let _ = ev_tx.send(NewEvent {
        ts_ms: now_ms(),
        project_id,
        source_kind: SourceKind::Process,
        source_name: source_name.clone(),
        session_id: None,
        call_id: Some(call_id),
        parent_call_id: None,
        event_kind: EventKind::ToolCall,
        tool_name: Some(source_name),
        host_status: Some(host_status),
        tool_error,
        exit_code: Some(code),
        duration_ms: Some(duration_ms),
        severity: None,
        summary,
        input: Some(RawBlob::new(BlobKind::Command, full_cmd)),
        output: (!final_output.is_empty()).then(|| RawBlob::new(BlobKind::Output, final_output)),
        metadata: Some(serde_json::json!({ "wrapped": true, "cwd": cwd_str })),
    });
    drop(ev_tx);
    let _ = deliver_thread.join();

    Ok(code)
}

async fn tap_stream<R: AsyncReadExt + Unpin>(
    reader: &mut R,
    is_stderr: bool,
    source_name: &str,
    project_id: Option<String>,
    cwd: Option<String>,
    ev_tx: SyncSender<NewEvent>,
    tail: Arc<Mutex<RollingTail>>,
) {
    let mut buf = [0u8; 8192];
    let mut framer = Framer::new(512 * 1024);
    let classifier = Classifier;
    let mut grouper = MultilineGrouper::default();

    loop {
        let read_res = if grouper.has_pending() {
            match tokio::time::timeout(MULTILINE_IDLE_FLUSH, reader.read(&mut buf)).await {
                Ok(r) => r,
                Err(_) => {
                    if let Some(rec) = grouper.flush()
                        && (rec.severity.is_failure() || rec.severity == Severity::Warn)
                    {
                        let _ = ev_tx.try_send(NewEvent {
                            ts_ms: now_ms(),
                            project_id: project_id.clone(),
                            source_kind: SourceKind::Process,
                            source_name: source_name.to_string(),
                            session_id: None,
                            call_id: None,
                            parent_call_id: None,
                            event_kind: EventKind::ProcessOutput,
                            tool_name: None,
                            host_status: None,
                            tool_error: None,
                            exit_code: None,
                            duration_ms: None,
                            severity: Some(rec.severity),
                            summary: rec.headline,
                            input: None,
                            output: rec.body.map(|b| RawBlob::new(BlobKind::Stacktrace, b)),
                            metadata: Some(serde_json::json!({
                                "stream": if is_stderr { "stderr" } else { "stdout" },
                                "cwd": cwd.as_deref(),
                            })),
                        });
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
        if is_stderr {
            let _ = io::stderr().write_all(&buf[..n]);
            let _ = io::stderr().flush();
        } else {
            let _ = io::stdout().write_all(&buf[..n]);
            let _ = io::stdout().flush();
        }
        let mut batch = Vec::new();
        framer.feed(&buf[..n], |line, oversized| {
            if oversized || line.is_empty() {
                return;
            }
            let text = String::from_utf8_lossy(line);
            tail.lock().unwrap().push_line(&text);

            let mut sev = classifier.classify(line);
            if !grouper.has_pending()
                && is_stderr
                && sev == Severity::Unknown
                && (text.contains("error:")
                    || text.contains("ERROR")
                    || text.contains("Error")
                    || text.contains("Traceback")
                    || text.contains("panicked"))
            {
                sev = Severity::Error;
            }
            for rec in grouper.push(sev, &text) {
                if rec.severity.is_failure() || rec.severity == Severity::Warn {
                    batch.push(NewEvent {
                        ts_ms: now_ms(),
                        project_id: project_id.clone(),
                        source_kind: SourceKind::Process,
                        source_name: source_name.to_string(),
                        session_id: None,
                        call_id: None,
                        parent_call_id: None,
                        event_kind: EventKind::ProcessOutput,
                        tool_name: None,
                        host_status: None,
                        tool_error: None,
                        exit_code: None,
                        duration_ms: None,
                        severity: Some(rec.severity),
                        summary: rec.headline,
                        input: None,
                        output: rec.body.map(|b| RawBlob::new(BlobKind::Stacktrace, b)),
                        metadata: Some(serde_json::json!({
                            "stream": if is_stderr { "stderr" } else { "stdout" },
                            "cwd": cwd.as_deref(),
                        })),
                    });
                }
            }
        });
        for ev in batch {
            // Non-blocking enqueue so high-volume error bursts never stall child stdio.
            let _ = ev_tx.try_send(ev);
        }
    }
    let mut eof_batch = Vec::new();
    framer.finish(|line, oversized| {
        if oversized || line.is_empty() {
            return;
        }
        let text = String::from_utf8_lossy(line);
        tail.lock().unwrap().push_line(&text);
        let mut sev = classifier.classify(line);
        if !grouper.has_pending()
            && is_stderr
            && sev == Severity::Unknown
            && (text.contains("error:")
                || text.contains("ERROR")
                || text.contains("Error")
                || text.contains("Traceback")
                || text.contains("panicked"))
        {
            sev = Severity::Error;
        }
        for rec in grouper.push(sev, &text) {
            if rec.severity.is_failure() || rec.severity == Severity::Warn {
                eof_batch.push(NewEvent {
                    ts_ms: now_ms(),
                    project_id: project_id.clone(),
                    source_kind: SourceKind::Process,
                    source_name: source_name.to_string(),
                    session_id: None,
                    call_id: None,
                    parent_call_id: None,
                    event_kind: EventKind::ProcessOutput,
                    tool_name: None,
                    host_status: None,
                    tool_error: None,
                    exit_code: None,
                    duration_ms: None,
                    severity: Some(rec.severity),
                    summary: rec.headline,
                    input: None,
                    output: rec.body.map(|b| RawBlob::new(BlobKind::Stacktrace, b)),
                    metadata: Some(serde_json::json!({
                        "stream": if is_stderr { "stderr" } else { "stdout" },
                        "cwd": cwd.as_deref(),
                    })),
                });
            }
        }
    });
    for ev in eof_batch {
        let _ = ev_tx.try_send(ev);
    }
    if let Some(rec) = grouper.flush()
        && (rec.severity.is_failure() || rec.severity == Severity::Warn)
    {
        let _ = ev_tx.try_send(NewEvent {
            ts_ms: now_ms(),
            project_id,
            source_kind: SourceKind::Process,
            source_name: source_name.to_string(),
            session_id: None,
            call_id: None,
            parent_call_id: None,
            event_kind: EventKind::ProcessOutput,
            tool_name: None,
            host_status: None,
            tool_error: None,
            exit_code: None,
            duration_ms: None,
            severity: Some(rec.severity),
            summary: rec.headline,
            input: None,
            output: rec.body.map(|b| RawBlob::new(BlobKind::Stacktrace, b)),
            metadata: Some(serde_json::json!({
                "stream": if is_stderr { "stderr" } else { "stdout" },
                "cwd": cwd.as_deref(),
            })),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::Verdict;

    #[cfg(unix)]
    #[tokio::test]
    async fn streams_live_running_output_chunks_before_command_exits() {
        let store = Store::ephemeral().unwrap();
        let mut rx = store.subscribe();
        let store_for_cmd = store.clone();

        let cmd_handle = tokio::spawn(async move {
            run_wrapped(
                "/bin/sh",
                &[
                    "-c".into(),
                    "echo 'step 1 building'; sleep 0.45; echo 'step 2 done'".into(),
                ],
                Some("p1".into()),
                Some(store_for_cmd),
            )
            .await
            .unwrap()
        });

        let mut saw_running_with_output = false;
        let mut saw_completed = false;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        while tokio::time::Instant::now() < deadline && !saw_completed {
            if let Ok(Ok(ev)) = tokio::time::timeout(Duration::from_millis(500), rx.recv()).await {
                if ev.host_status == Some(HostStatus::Running) && ev.output_blob_id.is_some() {
                    let detail = store.detail(ev.seq).unwrap().unwrap();
                    if detail
                        .output
                        .as_ref()
                        .is_some_and(|b| b.content.contains("step 1 building"))
                    {
                        saw_running_with_output = true;
                    }
                } else if ev.host_status == Some(HostStatus::Completed) {
                    assert_eq!(ev.verdict, Verdict::Ok);
                    let detail = store.detail(ev.seq).unwrap().unwrap();
                    let out = detail.output.unwrap().content;
                    assert!(out.contains("step 1 building") && out.contains("step 2 done"));
                    saw_completed = true;
                }
            }
        }
        assert_eq!(cmd_handle.await.unwrap(), 0);
        assert!(
            saw_running_with_output,
            "expected live Running output chunk before exit"
        );
        assert!(saw_completed);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn flushes_multiline_stderr_traceback_while_command_stays_running() {
        let store = Store::ephemeral().unwrap();
        let mut rx = store.subscribe();
        let store_for_cmd = store.clone();

        // Print a Python traceback to stderr and then stay idle for 1.2s without printing more.
        let cmd_handle = tokio::spawn(async move {
            run_wrapped(
                "/bin/sh",
                &[
                    "-c".into(),
                    "printf 'Traceback (most recent call last):\\n  File \"srv.py\", line 9\\nRuntimeError: live boom\\n' >&2; sleep 1.2".into(),
                ],
                Some("p1".into()),
                Some(store_for_cmd),
            )
            .await
            .unwrap()
        });

        let started = Instant::now();
        let mut flushed_early = false;
        let deadline = tokio::time::Instant::now() + Duration::from_millis(900);
        while tokio::time::Instant::now() < deadline {
            if let Ok(Ok(ev)) = tokio::time::timeout(Duration::from_millis(250), rx.recv()).await
                && ev.event_kind == EventKind::ProcessOutput
                && ev.summary.contains("Traceback")
            {
                let detail = store.detail(ev.seq).unwrap().unwrap();
                let body = detail.output.unwrap().content;
                assert!(body.contains("RuntimeError: live boom"));
                assert!(
                    started.elapsed() < Duration::from_millis(900),
                    "traceback must flush via idle timeout before process exits"
                );
                flushed_early = true;
                break;
            }
        }
        assert!(
            flushed_early,
            "expected multiline traceback to flush while wrapped process is still running"
        );
        assert_eq!(cmd_handle.await.unwrap(), 0);
    }
}
