//! Opt-in read-only client. Only the chosen IPv4 loopback port is used.
//! The reader owns no collector, registry, stream subscription or credential.
use crate::{
    monitor::frame::{Frame, MAX_BYTES, MAX_NOTES, MAX_ROWS, VERSION},
    monitor::scope::AgentScope,
    runtime::Signals,
};
use std::{
    collections::HashSet,
    io,
    sync::{Arc, Mutex, mpsc},
    thread,
    time::Duration,
};

fn safe(s: &str, max: usize) -> bool {
    s.len() <= max
        && !s
            .chars()
            .any(|c| c.is_control() || matches!(c,'\u{2028}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
}

fn valid(f: &Frame) -> bool {
    let mut keys = HashSet::new();
    let strings = |lines: &[String]| lines.len() <= 32 && lines.iter().all(|s| safe(s, 8192));
    f.version == VERSION
        && f.at_ms > 0
        && !f.epoch.is_empty()
        && safe(&f.epoch, 128)
        && f.rows.len() <= MAX_ROWS
        && f.rows.iter().all(|r| {
            !r.key.is_empty()
                && safe(&r.key, 512)
                && keys.insert(&r.key)
                && safe(&r.label, 512)
                && safe(&r.revision, 128)
                && safe(&r.status, 128)
                && strings(&r.context)
                && r.marks
                    .iter()
                    .all(|m| m.seconds <= 2 && m.errors <= m.records)
                && r.notes.len() <= MAX_NOTES
                && r.notes
                    .iter()
                    .all(|n| safe(&n.title, 1024) && strings(&n.details))
        })
}

fn fetch(agent: &ureq::Agent, port: u16, scope: Option<AgentScope>) -> io::Result<Frame> {
    let mut request = agent
        .get(format!("http://127.0.0.1:{port}/api/monitor/snapshot"))
        .header("X-Tell-Tail-Monitor", "1");
    if let Some(selected) = scope {
        request = request.header("X-Tell-Tail-Agents", &selected.header());
    }
    let mut response = request
        .call()
        .map_err(|_| io::Error::other("Cannot reach the selected local collector"))?;
    if response.status().as_u16() != 200 {
        return Err(io::Error::other(
            "Collector lacks monitor v1. Upgrade the collector or check the dashboard port.",
        ));
    }
    let bytes = response
        .body_mut()
        .with_config()
        .limit(MAX_BYTES as u64)
        .read_to_vec()
        .map_err(|_| io::Error::other("Invalid or oversized monitor response"))?;
    let mut frame = serde_json::from_slice::<Frame>(&bytes)
        .ok()
        .filter(valid)
        .ok_or_else(|| {
            io::Error::other("Incompatible monitor v1 snapshot. Check the local collector version.")
        })?;
    // Older v1 collectors may ignore the optional source filter.
    if let Some(selected) = scope {
        selected.retain(&mut frame);
    }
    Ok(frame)
}

fn client() -> ureq::Agent {
    ureq::Agent::config_builder()
        .proxy(None)
        .max_redirects(0)
        .http_status_as_error(false)
        .max_response_header_size(8192)
        .timeout_global(Some(Duration::from_millis(750)))
        .build()
        .into()
}

/// Fetch exactly one pinned activity item. Never retry against a newer
/// revision or follow a redirect if the original collector disappeared.
pub(super) fn private_input(port: u16, epoch: &str, generation: u64, id: u64) -> Option<String> {
    if epoch.len() != 32 || !epoch.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut response = client()
        .get(format!("http://127.0.0.1:{port}/api/activity/item/{id}?epoch={epoch}&as_of={generation}&input=1"))
        .header("X-Tell-Tail-Inspect", "local-input")
        .call().ok()?;
    if response.status().as_u16() != 200 {
        return None;
    }
    let bytes = response
        .body_mut()
        .with_config()
        .limit(12 * 1024)
        .read_to_vec()
        .ok()?;
    let value: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    let input = value.get("input")?.as_str()?;
    if input.len() > 1536 {
        return None;
    }
    let preview = input.escape_debug().to_string();
    safe(&preview, 8192).then_some(preview)
}

pub fn attach(port: u16, signals: &Signals) -> io::Result<i32> {
    if !super::available() {
        return Err(io::Error::other(
            "--attach requires terminal stdout and a controlling terminal",
        ));
    }
    with_reader(port, None, |read| {
        super::run_sources(signals, &[], true, read)
    })
}

pub(super) fn with_reader(
    port: u16,
    scope: Option<AgentScope>,
    watch: impl FnOnce(&dyn Fn() -> io::Result<Frame>) -> io::Result<i32>,
) -> io::Result<i32> {
    let agent = client();
    let initial = match fetch(&agent, port, scope) {
        Ok(f) => f,
        Err(_) if scope.is_some() => {
            let mut f = Frame::new("offline".into(), crate::mcp::time::now_ms());
            f.connection = Some("Disconnected");
            f
        }
        Err(e) => return Err(e),
    };
    let epoch = initial.epoch.clone();
    let latest = Arc::new(Mutex::new(initial));
    let slot = latest.clone();
    let (stop, quit) = mpsc::channel::<()>();
    let worker = thread::Builder::new()
        .name("tell-tail-attach".into())
        .spawn(move || {
            while let Err(mpsc::RecvTimeoutError::Timeout) =
                quit.recv_timeout(Duration::from_millis(300))
            {
                let fresh = fetch(&agent, port, scope);
                let mut frame = slot.lock().unwrap();
                match fresh {
                    Ok(f) if f.epoch == epoch => *frame = f,
                    Ok(_) => {
                        frame.connection = Some("Collector changed · reattach");
                        break;
                    }
                    Err(_) => frame.connection = Some("Disconnected"),
                }
            }
        })?;
    let result = watch(&|| {
        latest
            .lock()
            .map(|f| f.clone())
            .map_err(|_| io::Error::other("Monitor reader failed"))
    });
    drop(stop);
    worker
        .join()
        .map_err(|_| io::Error::other("Monitor reader failed"))?;
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn old_dashboards_and_redirects_fail_without_contacting_another_port() {
        use std::io::{BufRead, BufReader, Write};
        use std::net::TcpListener;
        let destination = TcpListener::bind("127.0.0.1:0").unwrap();
        destination.set_nonblocking(true).unwrap();
        let target = destination.local_addr().unwrap();
        for status in ["404 Not Found", "302 Found"] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            let server = thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                for line in BufReader::new(&stream).lines() {
                    if line.unwrap().is_empty() {
                        break;
                    }
                }
                write!(
                    stream,
                    "HTTP/1.1 {status}\r\nLocation: http://{target}/\r\nContent-Length: 0\r\n\r\n"
                )
                .unwrap();
            });
            let error = fetch(&client(), port, None).unwrap_err().to_string();
            server.join().unwrap();
            assert!(error.contains("Upgrade the collector"), "{error}");
            assert_eq!(
                destination.accept().unwrap_err().kind(),
                io::ErrorKind::WouldBlock
            );
        }
    }

    #[test]
    fn input_is_requested_at_exact_publication_and_escaped_for_terminal() {
        use std::io::{BufRead, BufReader, Write};
        use std::net::TcpListener;
        let epoch = "a".repeat(32);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        assert_eq!(private_input(port, "x&input=1", 31, 7), None);
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut lines = BufReader::new(&stream).lines().map(Result::unwrap);
            assert_eq!(
                lines.next().unwrap(),
                format!(
                    "GET /api/activity/item/7?epoch={}&as_of=31&input=1 HTTP/1.1",
                    "a".repeat(32)
                )
            );
            assert!(
                lines
                    .take_while(|v| !v.is_empty())
                    .any(|v| v.eq_ignore_ascii_case("X-Tell-Tail-Inspect: local-input"))
            );
            let body = serde_json::json!({"input":"echo\n\x1b[2J"}).to_string();
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        });
        assert_eq!(
            private_input(port, &epoch, 31, 7).as_deref(),
            Some(r"echo\n\u{1b}[2J")
        );
        server.join().unwrap();
    }

    #[test]
    fn reject_untrusted_control_bytes_duplicate_keys_and_versions() {
        let mut f = crate::monitor::fixture::four();
        assert!(valid(&f));
        f.rows[0].notes[0].title.push('\x1b');
        assert!(!valid(&f));
        f.rows[0].notes[0].title.clear();
        f.rows[0].key = f.rows[1].key.clone();
        assert!(!valid(&f));
        f.rows.remove(0);
        f.version = 99;
        assert!(!valid(&f));
    }
}
