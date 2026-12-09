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
    ipc,
    store::Store,
};
use std::{
    io::{self, Write},
    process::Stdio,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::{io::AsyncReadExt, process::Command};

const ROLLING_TAIL_MAX_BYTES: usize = 32 * 1024;
const LIVE_CHUNK_INTERVAL: Duration = Duration::from_millis(250);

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

pub async fn run_wrapped(
    program: &str,
    args: &[String],
    project_id: Option<String>,
    store: Arc<Store>,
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

    // Spawn BEFORE emitting `HostStatus::Running` so spawn failures never leave ghost Running rows!
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::inherit())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;

    let started = Instant::now();
    ipc::deliver_event_best_effort(
        NewEvent {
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
            metadata: Some(serde_json::json!({ "wrapped": true })),
        },
        Some(&store),
    );

    let mut child_out = child.stdout.take().expect("piped stdout");
    let mut child_err = child.stderr.take().expect("piped stderr");
    let tail = Arc::new(Mutex::new(RollingTail::default()));

    let store_out = store.clone();
    let src_out = source_name.clone();
    let proj_out = project_id.clone();
    let tail_out = tail.clone();
    let out_task = tokio::spawn(async move {
        tap_stream(
            &mut child_out,
            false,
            &src_out,
            proj_out,
            store_out,
            tail_out,
        )
        .await
    });

    let store_err = store.clone();
    let src_err = source_name.clone();
    let proj_err = project_id.clone();
    let tail_err = tail.clone();
    let err_task = tokio::spawn(async move {
        tap_stream(
            &mut child_err,
            true,
            &src_err,
            proj_err,
            store_err,
            tail_err,
        )
        .await
    });

    // Periodically push live rolling output updates onto the active Running call
    // so `tt watch .` shows real-time progress for long-running builds/tests.
    let (done_tx, mut done_rx) = tokio::sync::watch::channel(false);
    let live_tail = tail.clone();
    let live_store = store.clone();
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
                        ipc::deliver_event_best_effort(
                            NewEvent {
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
                            },
                            Some(&live_store),
                        );
                    }
                }
            }
        }
    });

    let status = child.wait().await?;
    let _ = out_task.await;
    let _ = err_task.await;
    let _ = done_tx.send(true);
    let _ = live_task.await;

    let final_output = tail.lock().unwrap().snapshot();
    let code = status.code().unwrap_or(1);
    let duration_ms = started.elapsed().as_millis() as i64;

    ipc::deliver_event_best_effort(
        NewEvent {
            ts_ms: now_ms(),
            project_id,
            source_kind: SourceKind::Process,
            source_name: source_name.clone(),
            session_id: None,
            call_id: Some(call_id),
            parent_call_id: None,
            event_kind: EventKind::ToolCall,
            tool_name: Some(source_name),
            host_status: Some(HostStatus::Completed),
            tool_error: Some(code != 0),
            exit_code: Some(code),
            duration_ms: Some(duration_ms),
            severity: None,
            summary: format!("$ {full_cmd} (exit {code}, {duration_ms}ms)"),
            input: Some(RawBlob::new(BlobKind::Command, full_cmd)),
            output: (!final_output.is_empty())
                .then(|| RawBlob::new(BlobKind::Output, final_output)),
            metadata: Some(serde_json::json!({ "wrapped": true })),
        },
        Some(&store),
    );

    Ok(code)
}

async fn tap_stream<R: AsyncReadExt + Unpin>(
    reader: &mut R,
    is_stderr: bool,
    source_name: &str,
    project_id: Option<String>,
    store: Arc<Store>,
    tail: Arc<Mutex<RollingTail>>,
) {
    let mut buf = [0u8; 8192];
    let mut framer = Framer::new(512 * 1024);
    let classifier = Classifier;
    let mut grouper = MultilineGrouper::default();

    loop {
        let n = match reader.read(&mut buf).await {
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

            let mut sev = classifier.classify(line).level;
            if !grouper.has_pending()
                && is_stderr
                && sev == Severity::Unknown
                && (text.contains("error:") || text.contains("ERROR") || text.contains("panicked"))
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
                            "stream": if is_stderr { "stderr" } else { "stdout" }
                        })),
                    });
                }
            }
        });
        for ev in batch {
            ipc::deliver_event_best_effort(ev, Some(&store));
        }
    }
    let mut eof_batch = Vec::new();
    framer.finish(|line, oversized| {
        if oversized || line.is_empty() {
            return;
        }
        let text = String::from_utf8_lossy(line);
        tail.lock().unwrap().push_line(&text);
        let mut sev = classifier.classify(line).level;
        if !grouper.has_pending()
            && is_stderr
            && sev == Severity::Unknown
            && (text.contains("error:") || text.contains("ERROR") || text.contains("panicked"))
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
                        "stream": if is_stderr { "stderr" } else { "stdout" }
                    })),
                });
            }
        }
    });
    for ev in eof_batch {
        ipc::deliver_event_best_effort(ev, Some(&store));
    }
    if let Some(rec) = grouper.flush() {
        if rec.severity.is_failure() || rec.severity == Severity::Warn {
            ipc::deliver_event_best_effort(
                NewEvent {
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
                        "stream": if is_stderr { "stderr" } else { "stdout" }
                    })),
                },
                Some(&store),
            );
        }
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
                store_for_cmd,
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
}
