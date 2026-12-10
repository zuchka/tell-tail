//! Private local IPC over a `0600` Unix Domain Socket (with cross-platform fallback).
//! Eliminates Tell-Tail v0.7's unauthenticated loopback TCP exposure and sandbox escape.

use crate::{
    event::{Event, NewEvent},
    platform,
    store::{Store, StoreHealth},
};
use serde::{Deserialize, Serialize};
use std::{io, path::PathBuf, sync::Arc, time::Duration};
use tokio::sync::watch;

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Request {
    Ping,
    Ingest { event: Box<NewEvent> },
    Subscribe,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Response {
    Pong { health: StoreHealth },
    Ingested { seq: u64 },
    Error { message: String },
}

#[cfg(unix)]
mod unix_ipc {
    use super::*;
    use tokio::{
        io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
        net::{UnixListener, UnixStream},
        sync::Semaphore,
    };

    const MAX_IPC_CONNECTIONS: usize = 64;
    const IPC_READ_TIMEOUT: Duration = Duration::from_secs(5);
    const IPC_WRITE_TIMEOUT: Duration = Duration::from_secs(5);

    async fn try_bind_listener(socket_path: &PathBuf) -> io::Result<(UnixListener, (u64, u64))> {
        if let Some(parent) = socket_path.parent() {
            platform::ensure_private_dir(parent)?;
        }
        // Attempt direct atomic bind first; only probe/remove on AddrInUse to avoid
        // racing another concurrent instance's freshly bound socket!
        let listener = match UnixListener::bind(socket_path) {
            Ok(l) => l,
            Err(e) if e.kind() == io::ErrorKind::AddrInUse => {
                if UnixStream::connect(socket_path).await.is_ok() {
                    return Err(io::Error::new(
                        io::ErrorKind::AddrInUse,
                        format!(
                            "another tt daemon is already listening on {}",
                            socket_path.display()
                        ),
                    ));
                }
                let _ = std::fs::remove_file(socket_path);
                UnixListener::bind(socket_path)?
            }
            Err(e) => return Err(e),
        };
        platform::set_private_file_mode(socket_path)?;
        let bound_id = std::fs::metadata(socket_path)
            .map(|m| platform::file_identity(&m))
            .unwrap_or((0, 0));
        Ok((listener, bound_id))
    }

    async fn run_accept_loop(
        listener: UnixListener,
        bound_id: (u64, u64),
        socket_path: PathBuf,
        store: Arc<Store>,
        mut shutdown: watch::Receiver<bool>,
    ) {
        let permits = Arc::new(Semaphore::new(MAX_IPC_CONNECTIONS));
        loop {
            tokio::select! {
                _ = shutdown.changed() => {
                    if *shutdown.borrow() {
                        break;
                    }
                }
                accepted = listener.accept() => {
                    match accepted {
                        Ok((stream, _)) => {
                            let Ok(permit) = permits.clone().try_acquire_owned() else {
                                continue;
                            };
                            let st = store.clone();
                            let sd = shutdown.clone();
                            tokio::spawn(async move {
                                let _permit = permit;
                                let (r, w) = stream.into_split();
                                let _ = handle_client(r, w, st, sd).await;
                            });
                        }
                        Err(_) => break,
                    }
                }
            }
        }
        // Only unlink if the socket file on disk still matches the inode we bound!
        if std::fs::metadata(&socket_path)
            .map(|m| platform::file_identity(&m))
            .ok()
            == Some(bound_id)
        {
            let _ = std::fs::remove_file(&socket_path);
        }
    }

    #[cfg(test)]
    pub async fn spawn_ipc_server(
        socket_path: PathBuf,
        store: Arc<Store>,
        shutdown: watch::Receiver<bool>,
    ) -> io::Result<tokio::task::JoinHandle<()>> {
        let (listener, bound_id) = try_bind_listener(&socket_path).await?;
        Ok(tokio::spawn(run_accept_loop(
            listener,
            bound_id,
            socket_path,
            store,
            shutdown,
        )))
    }

    /// Resilient primary/secondary UDS loop for `tt watch` / `tt tail`:
    /// tries to bind as primary daemon; if another instance already owns the socket,
    /// subscribes to its live broadcast stream and automatically promotes itself to
    /// primary if the original owner exits.
    /// Returns `(is_primary_rx, handle)` so global passive watchers run on the primary only.
    pub fn spawn_ipc_resilient(
        socket_path: PathBuf,
        store: Arc<Store>,
        mut shutdown: watch::Receiver<bool>,
    ) -> (watch::Receiver<bool>, tokio::task::JoinHandle<()>) {
        let (primary_tx, primary_rx) = watch::channel(false);
        let handle = tokio::spawn(async move {
            loop {
                if *shutdown.borrow() {
                    break;
                }
                match try_bind_listener(&socket_path).await {
                    Ok((listener, bound_id)) => {
                        let _ = primary_tx.send(true);
                        run_accept_loop(
                            listener,
                            bound_id,
                            socket_path.clone(),
                            store.clone(),
                            shutdown.clone(),
                        )
                        .await;
                        break;
                    }
                    Err(e) if e.kind() == io::ErrorKind::AddrInUse => {
                        if let Ok(stream) = UnixStream::connect(&socket_path).await {
                            run_subscriber_stream(stream, &store, &mut shutdown).await;
                        }
                        if *shutdown.borrow() {
                            break;
                        }
                        // Brief backoff before attempting primary promotion or re-subscribing.
                        tokio::select! {
                            _ = shutdown.changed() => {
                                if *shutdown.borrow() { break; }
                            }
                            _ = tokio::time::sleep(Duration::from_millis(80)) => {}
                        }
                    }
                    Err(_) => {
                        // Cannot bind UDS (e.g. restricted sandbox or read-only runtime dir):
                        // fall back to local primary ownership so passive watchers still run.
                        let _ = primary_tx.send(true);
                        tokio::select! {
                            _ = shutdown.changed() => {
                                if *shutdown.borrow() { break; }
                            }
                            _ = tokio::time::sleep(Duration::from_millis(500)) => {}
                        }
                    }
                }
            }
        });
        (primary_rx, handle)
    }

    async fn run_subscriber_stream(
        stream: UnixStream,
        store: &Arc<Store>,
        shutdown: &mut watch::Receiver<bool>,
    ) {
        let (read_half, mut write_half) = stream.into_split();
        if write_json(&mut write_half, &Request::Subscribe)
            .await
            .is_err()
        {
            return;
        }
        let mut reader = BufReader::new(read_half);
        let mut line = String::new();
        loop {
            line.clear();
            tokio::select! {
                _ = shutdown.changed() => {
                    if *shutdown.borrow() {
                        break;
                    }
                }
                res = reader.read_line(&mut line) => {
                    match res {
                        Ok(0) | Err(_) => break,
                        Ok(_) => {
                            if let Ok(ev) = serde_json::from_str::<Event>(line.trim()) {
                                store.notify_external(ev);
                            }
                        }
                    }
                }
            }
        }
    }

    pub(super) async fn handle_client<R, W>(
        read_half: R,
        mut write_half: W,
        store: Arc<Store>,
        mut shutdown: watch::Receiver<bool>,
    ) -> io::Result<()>
    where
        R: tokio::io::AsyncRead + Unpin,
        W: AsyncWriteExt + Unpin,
    {
        let mut reader = BufReader::new(read_half);
        let mut line = String::new();
        const MAX_IPC_LINE: u64 = 2 * 1024 * 1024;

        loop {
            line.clear();
            let n = {
                use tokio::io::AsyncReadExt;
                let mut bounded = (&mut reader).take(MAX_IPC_LINE + 1);
                tokio::select! {
                    _ = shutdown.changed() => {
                        if *shutdown.borrow() {
                            break;
                        }
                        continue;
                    }
                    res = tokio::time::timeout(IPC_READ_TIMEOUT, bounded.read_line(&mut line)) => {
                        match res {
                            Ok(Ok(n)) => n,
                            Ok(Err(e)) => return Err(e),
                            Err(_) => break, // Idle/wedged non-subscribing client
                        }
                    }
                }
            };
            if n == 0 {
                break;
            }
            if line.len() as u64 > MAX_IPC_LINE {
                write_json(
                    &mut write_half,
                    &Response::Error {
                        message: "request too large".into(),
                    },
                )
                .await?;
                break;
            }
            let req: Request = match serde_json::from_str(line.trim()) {
                Ok(r) => r,
                Err(e) => {
                    write_json(
                        &mut write_half,
                        &Response::Error {
                            message: format!("bad request: {e}"),
                        },
                    )
                    .await?;
                    continue;
                }
            };
            match req {
                Request::Ping => {
                    let st = store.clone();
                    match tokio::task::spawn_blocking(move || st.health()).await {
                        Ok(Ok(health)) => {
                            write_json(&mut write_half, &Response::Pong { health }).await?
                        }
                        Ok(Err(e)) => {
                            write_json(
                                &mut write_half,
                                &Response::Error {
                                    message: e.to_string(),
                                },
                            )
                            .await?
                        }
                        Err(e) => {
                            write_json(
                                &mut write_half,
                                &Response::Error {
                                    message: e.to_string(),
                                },
                            )
                            .await?
                        }
                    }
                }
                Request::Ingest { event } => {
                    let st = store.clone();
                    match tokio::task::spawn_blocking(move || st.ingest(*event)).await {
                        Ok(Ok(ev)) => {
                            write_json(&mut write_half, &Response::Ingested { seq: ev.seq }).await?
                        }
                        Ok(Err(e)) => {
                            write_json(
                                &mut write_half,
                                &Response::Error {
                                    message: e.to_string(),
                                },
                            )
                            .await?
                        }
                        Err(e) => {
                            write_json(
                                &mut write_half,
                                &Response::Error {
                                    message: e.to_string(),
                                },
                            )
                            .await?
                        }
                    }
                }
                Request::Subscribe => {
                    let mut rx = store.subscribe();
                    loop {
                        tokio::select! {
                            _ = shutdown.changed() => {
                                if *shutdown.borrow() {
                                    break;
                                }
                            }
                            recv = rx.recv() => {
                                match recv {
                                    Ok(ev) => {
                                        let mut json =
                                            serde_json::to_string(&ev).map_err(io::Error::other)?;
                                        json.push('\n');
                                        let write_ok = tokio::select! {
                                            _ = shutdown.changed() => false,
                                            res = tokio::time::timeout(
                                                IPC_WRITE_TIMEOUT,
                                                write_half.write_all(json.as_bytes()),
                                            ) => matches!(res, Ok(Ok(()))),
                                        };
                                        if !write_ok {
                                            break;
                                        }
                                    }
                                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                                    Err(_) => break,
                                }
                            }
                        }
                    }
                    break;
                }
            }
        }
        Ok(())
    }

    async fn write_json<W: AsyncWriteExt + Unpin, T: Serialize>(
        w: &mut W,
        val: &T,
    ) -> io::Result<()> {
        let mut s = serde_json::to_string(val).map_err(io::Error::other)?;
        s.push('\n');
        w.write_all(s.as_bytes()).await?;
        w.flush().await
    }

    pub async fn send_request(socket_path: &PathBuf, req: &Request) -> io::Result<Response> {
        let stream =
            tokio::time::timeout(Duration::from_millis(200), UnixStream::connect(socket_path))
                .await
                .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "ipc connect timed out"))??;

        let (read_half, mut write_half) = stream.into_split();
        write_json(&mut write_half, req).await?;

        let mut reader = BufReader::new(read_half);
        let mut line = String::new();
        tokio::time::timeout(Duration::from_millis(500), reader.read_line(&mut line))
            .await
            .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "ipc read timed out"))??;

        serde_json::from_str(line.trim()).map_err(|e| {
            io::Error::new(io::ErrorKind::InvalidData, format!("bad ipc response: {e}"))
        })
    }

    /// Synchronous fast-path push for CLI hooks (`tt hook claude`): <2ms on active daemon.
    pub fn send_ingest_sync(socket_path: &PathBuf, event: NewEvent) -> io::Result<u64> {
        use std::io::{BufRead, BufReader, Write};
        use std::os::unix::net::UnixStream as StdUnixStream;

        let mut stream = StdUnixStream::connect(socket_path)?;
        stream.set_read_timeout(Some(Duration::from_millis(100)))?;
        stream.set_write_timeout(Some(Duration::from_millis(100)))?;
        let mut payload = serde_json::to_string(&Request::Ingest {
            event: Box::new(event),
        })
        .map_err(io::Error::other)?;
        payload.push('\n');
        stream.write_all(payload.as_bytes())?;
        stream.flush()?;

        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        reader.read_line(&mut line)?;
        match serde_json::from_str::<Response>(line.trim()) {
            Ok(Response::Ingested { seq }) => Ok(seq),
            Ok(Response::Error { message }) => Err(io::Error::other(message)),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "unexpected ipc reply",
            )),
        }
    }
}

#[cfg(not(unix))]
mod unix_ipc {
    use super::*;

    #[cfg(test)]
    pub async fn spawn_ipc_server(
        _socket_path: PathBuf,
        _store: Arc<Store>,
        mut shutdown: watch::Receiver<bool>,
    ) -> io::Result<tokio::task::JoinHandle<()>> {
        Ok(tokio::spawn(async move {
            let _ = shutdown.changed().await;
        }))
    }

    pub fn spawn_ipc_resilient(
        _socket_path: PathBuf,
        _store: Arc<Store>,
        mut shutdown: watch::Receiver<bool>,
    ) -> (watch::Receiver<bool>, tokio::task::JoinHandle<()>) {
        let (_tx, rx) = watch::channel(true);
        let handle = tokio::spawn(async move {
            let _ = shutdown.changed().await;
        });
        (rx, handle)
    }

    pub async fn send_request(_socket_path: &PathBuf, _req: &Request) -> io::Result<Response> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "uds ipc not available on this platform",
        ))
    }

    pub fn send_ingest_sync(_socket_path: &PathBuf, _event: NewEvent) -> io::Result<u64> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "uds ipc not available on this platform",
        ))
    }
}

#[cfg(test)]
pub use unix_ipc::spawn_ipc_server;
pub use unix_ipc::{send_ingest_sync, send_request, spawn_ipc_resilient};

/// Deliver an event to the active `0600` UDS daemon if running; otherwise fall
/// back cleanly to writing directly to the local SQLite WAL store.
/// Ephemeral (`:memory:`) stores never leak events to a persistent host daemon.
pub fn deliver_event_best_effort(event: NewEvent, fallback_store: Option<&Store>) {
    if !fallback_store.is_some_and(Store::is_ephemeral)
        && let Ok(sock) = platform::socket_path()
        && send_ingest_sync(&sock, event.clone()).is_ok()
    {
        return;
    }
    if let Some(store) = fallback_store {
        let _ = store.ingest(event);
    } else if let Ok(store) = Store::open_default(false) {
        let _ = store.ingest(event);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::{EventKind, HostStatus, SourceKind, now_ms};

    #[cfg(unix)]
    #[tokio::test]
    async fn ipc_protocol_roundtrips_over_duplex_stream() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        let store = Store::ephemeral().unwrap();
        let (client, server) = tokio::io::duplex(16 * 1024);
        let (sr, sw) = tokio::io::split(server);
        let (_stop_tx, stop_rx) = watch::channel(false);
        let srv = tokio::spawn(unix_ipc::handle_client(sr, sw, store.clone(), stop_rx));

        let (cr, mut cw) = tokio::io::split(client);
        let mut reader = BufReader::new(cr);
        let mut line = String::new();

        // Ping
        cw.write_all(b"{\"op\":\"ping\"}\n").await.unwrap();
        cw.flush().await.unwrap();
        reader.read_line(&mut line).await.unwrap();
        assert!(matches!(
            serde_json::from_str::<Response>(line.trim()).unwrap(),
            Response::Pong { .. }
        ));

        // Ingest + Detail
        let req = Request::Ingest {
            event: Box::new(NewEvent {
                ts_ms: now_ms(),
                project_id: None,
                source_kind: SourceKind::Agent,
                source_name: "codex".into(),
                session_id: Some("s1".into()),
                call_id: Some("c1".into()),
                parent_call_id: None,
                event_kind: EventKind::ToolCall,
                tool_name: Some("exec_command".into()),
                host_status: Some(HostStatus::Completed),
                tool_error: Some(false),
                exit_code: Some(0),
                duration_ms: Some(15),
                severity: None,
                summary: "exec_command: echo hi".into(),
                input: None,
                output: None,
                metadata: None,
            }),
        };
        let mut s = serde_json::to_string(&req).unwrap();
        s.push('\n');
        cw.write_all(s.as_bytes()).await.unwrap();
        cw.flush().await.unwrap();
        line.clear();
        reader.read_line(&mut line).await.unwrap();
        assert!(matches!(
            serde_json::from_str::<Response>(line.trim()).unwrap(),
            Response::Ingested { seq: 1 }
        ));

        cw.shutdown().await.unwrap();
        drop(cw);
        drop(reader);
        let _ = srv.await;
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn uds_ipc_enforces_0600_and_roundtrips_ping_ingest_query_and_subscribe() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::tempdir_in("/tmp").unwrap();
        let sock = tmp.path().join("run.sock");
        let store = Store::ephemeral().unwrap();
        let (stop_tx, stop_rx) = watch::channel(false);

        let handle = spawn_ipc_server(sock.clone(), store.clone(), stop_rx)
            .await
            .unwrap();

        let mode = std::fs::metadata(&sock).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "IPC socket must be owner-only 0600");

        let pong = send_request(&sock, &Request::Ping).await.unwrap();
        assert!(matches!(pong, Response::Pong { .. }));

        // Open a real UDS subscriber before ingesting to verify push delivery.
        let sub_stream = tokio::net::UnixStream::connect(&sock).await.unwrap();
        let (sub_r, mut sub_w) = sub_stream.into_split();
        tokio::io::AsyncWriteExt::write_all(&mut sub_w, b"{\"op\":\"subscribe\"}\n")
            .await
            .unwrap();
        tokio::io::AsyncWriteExt::flush(&mut sub_w).await.unwrap();
        let mut sub_reader = tokio::io::BufReader::new(sub_r);
        // Yield briefly so the server registers the broadcast receiver.
        tokio::time::sleep(Duration::from_millis(20)).await;

        let ev = NewEvent {
            ts_ms: now_ms(),
            project_id: None,
            source_kind: SourceKind::Agent,
            source_name: "claude-code".into(),
            session_id: Some("s1".into()),
            call_id: Some("c1".into()),
            parent_call_id: None,
            event_kind: EventKind::ToolCall,
            tool_name: Some("Bash".into()),
            host_status: Some(HostStatus::Completed),
            tool_error: Some(false),
            exit_code: Some(0),
            duration_ms: Some(42),
            severity: None,
            summary: "Bash: echo ok".into(),
            input: None,
            output: None,
            metadata: None,
        };
        let sock_for_sync = sock.clone();
        let seq = tokio::task::spawn_blocking(move || send_ingest_sync(&sock_for_sync, ev))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(seq, 1);

        let mut pushed_line = String::new();
        tokio::time::timeout(
            Duration::from_secs(1),
            tokio::io::AsyncBufReadExt::read_line(&mut sub_reader, &mut pushed_line),
        )
        .await
        .unwrap()
        .unwrap();
        let pushed: Event = serde_json::from_str(pushed_line.trim()).unwrap();
        assert_eq!(pushed.seq, 1);
        assert_eq!(pushed.summary, "Bash: echo ok");
        drop(sub_w);
        drop(sub_reader);

        let events = store.query(&crate::store::QueryFilter::default()).unwrap();
        assert_eq!(events.len(), 1);

        let _ = stop_tx.send(true);
        let _ = handle.await;
        assert!(!sock.exists(), "socket must be cleaned up on shutdown");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn uds_secondary_promotes_when_primary_exits() {
        let tmp = tempfile::tempdir_in("/tmp").unwrap();
        let sock = tmp.path().join("run.sock");
        let store_primary = Store::ephemeral().unwrap();
        let store_secondary = Store::ephemeral().unwrap();
        let mut sub_rx = store_secondary.subscribe();

        let (stop_p_tx, stop_p_rx) = watch::channel(false);
        let (_primary_p_rx, primary) =
            spawn_ipc_resilient(sock.clone(), store_primary.clone(), stop_p_rx);

        // Wait until primary binds the UDS socket.
        let mut ready = false;
        for _ in 0..30 {
            if send_request(&sock, &Request::Ping).await.is_ok() {
                ready = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(ready, "primary UDS daemon failed to bind");

        // Launch secondary watcher: must subscribe to primary and receive live pushes.
        let (stop_s_tx, stop_s_rx) = watch::channel(false);
        let (primary_s_rx, secondary) =
            spawn_ipc_resilient(sock.clone(), store_secondary.clone(), stop_s_rx);
        assert!(!*primary_s_rx.borrow(), "secondary must start non-primary");
        tokio::time::sleep(Duration::from_millis(50)).await;

        let make_ev = |call_id: &str, msg: &str| NewEvent {
            ts_ms: now_ms(),
            project_id: None,
            source_kind: SourceKind::Agent,
            source_name: "claude-code".into(),
            session_id: Some("s1".into()),
            call_id: Some(call_id.into()),
            parent_call_id: None,
            event_kind: EventKind::ToolCall,
            tool_name: Some("Bash".into()),
            host_status: Some(HostStatus::Completed),
            tool_error: Some(false),
            exit_code: Some(0),
            duration_ms: Some(10),
            severity: None,
            summary: msg.into(),
            input: None,
            output: None,
            metadata: None,
        };

        let sock1 = sock.clone();
        let ev1 = make_ev("c1", "before primary exit");
        tokio::task::spawn_blocking(move || send_ingest_sync(&sock1, ev1))
            .await
            .unwrap()
            .unwrap();
        let pushed = tokio::time::timeout(Duration::from_secs(1), sub_rx.recv())
            .await
            .expect("secondary did not receive pushed event from primary")
            .unwrap();
        assert_eq!(pushed.summary, "before primary exit");

        // Shut down primary — secondary MUST automatically promote itself to UDS owner!
        let _ = stop_p_tx.send(true);
        let _ = primary.await;

        let mut promoted = false;
        for _ in 0..40 {
            if send_request(&sock, &Request::Ping).await.is_ok() {
                promoted = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
        assert!(
            promoted,
            "secondary UDS watcher failed to promote after primary exit"
        );
        assert!(
            *primary_s_rx.borrow(),
            "secondary primary_rx must flip to true after promotion"
        );

        let sock2 = sock.clone();
        let ev2 = make_ev("c2", "after secondary promoted");
        tokio::task::spawn_blocking(move || send_ingest_sync(&sock2, ev2))
            .await
            .unwrap()
            .unwrap();

        let secondary_events = store_secondary
            .query(&crate::store::QueryFilter::default())
            .unwrap();
        assert_eq!(secondary_events.len(), 1);
        assert_eq!(secondary_events[0].summary, "after secondary promoted");

        let _ = stop_s_tx.send(true);
        let _ = secondary.await;
        assert!(
            !sock.exists(),
            "promoted secondary must clean up socket on exit"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn ipc_handle_client_exits_promptly_on_shutdown_even_when_client_is_idle() {
        let store = Store::ephemeral().unwrap();
        let (stop_tx, stop_rx) = watch::channel(false);
        let (client, server) = tokio::io::duplex(256);
        let (sr, sw) = tokio::io::split(server);
        let task =
            tokio::spawn(async move { unix_ipc::handle_client(sr, sw, store, stop_rx).await });

        // Hold client open without sending any bytes, then signal shutdown.
        let _keep_client_open = client;
        tokio::time::sleep(Duration::from_millis(30)).await;
        let _ = stop_tx.send(true);
        tokio::time::timeout(Duration::from_secs(1), task)
            .await
            .expect("idle UDS client task must exit promptly on shutdown")
            .unwrap()
            .unwrap();
    }
}
