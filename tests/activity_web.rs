#![cfg(feature = "web")]
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpStream},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};
struct Monitor {
    child: Child,
    address: SocketAddr,
}
impl Monitor {
    fn start(dir: &std::path::Path) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_tell-tail"))
            .args(["ai", "--source", "codex-desktop", "--log-dir"])
            .arg(dir)
            .args(["--output", "web"])
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let address = BufReader::new(child.stderr.take().unwrap())
            .lines()
            .map(Result::unwrap)
            .find_map(|line| {
                line.split_once("AI Activity web http://")
                    .and_then(|(_, rest)| rest.split_once('/'))
                    .and_then(|(host, _)| host.parse().ok())
            })
            .expect("collector announced its bound ephemeral port");
        Self { child, address }
    }
    fn request(&self, path: &str, extra: &str) -> std::io::Result<String> {
        let mut socket = TcpStream::connect(self.address)?;
        socket.set_read_timeout(Some(Duration::from_secs(3)))?;
        write!(
            socket,
            "GET {path} HTTP/1.1\r\nHost: {}\r\n{extra}\r\n",
            self.address
        )?;
        let mut response = String::new();
        socket.read_to_string(&mut response)?;
        Ok(response)
    }
    fn json(&self, path: &str) -> serde_json::Value {
        let r = self.request(path, "").unwrap();
        assert!(r.starts_with("HTTP/1.1 200"), "{r}");
        serde_json::from_str(r.split_once("\r\n\r\n").unwrap().1).unwrap()
    }
    fn until(&self, n: u64) -> serde_json::Value {
        let began = Instant::now();
        loop {
            let s = self.json("/api/activity/snapshot");
            if s["retained_items"].as_u64().unwrap() >= n {
                return s;
            }
            assert!(began.elapsed() < Duration::from_secs(5), "{s}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}
impl Drop for Monitor {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn activity_api_preserves_freeze_filter_bins_provenance_and_access_rules() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("desktop.log");
    fs::write(&path, include_str!("fixtures/desktop-activity.log")).unwrap();
    let m = Monitor::start(dir.path());
    let snapshot = m.until(14);
    let at = snapshot["watermark"].as_str().unwrap();
    let epoch = snapshot["collector_epoch"].as_str().unwrap();
    let query = format!("epoch={epoch}&as_of={at}");
    let page = m.json(&format!("/api/activity/items?{query}"));
    assert_eq!(page["matched"], 12);
    assert_eq!(page["diagnostics_hidden"], 2);
    assert!(!page.to_string().contains("PRIVATE"));
    let bins = m.json(&format!("/api/activity/bins?{query}"));
    let count: u64 = bins["lanes"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|v| v["counts"].as_array().unwrap())
        .map(|v| v.as_u64().unwrap())
        .sum();
    assert_eq!(count, 12);
    let groups = m.json(&format!("/api/activity/problems?{query}"));
    assert_eq!(groups["matched"], 1);
    assert!(groups["groups"][0]["recovered_ms"].is_number());
    let id = groups["groups"][0]["item_id"].as_str().unwrap();
    let detail = m.json(&format!("/api/activity/item/{id}?{query}"));
    assert!(detail["evidence"][0]["offset"].is_string());
    assert!(!detail.to_string().contains("PRIVATE"));
    let mut file = fs::OpenOptions::new().append(true).open(&path).unwrap();
    for _ in 0..125 {
        writeln!(
            file,
            "2026-11-19T12:01:00Z info [electron-message-handler] chatgpt_pubsub_transport_opened"
        )
        .unwrap();
    }
    m.until(139);
    assert_eq!(
        m.json(&format!("/api/activity/items?{query}"))["matched"],
        12
    );
    let live = m.json("/api/activity/items?diagnostics=true");
    assert_eq!(live["matched"], 139);
    let cursor = live["next_cursor"].as_str().unwrap();
    let watermark = live["as_of"].as_str().unwrap();
    let next = m.json(&format!(
        "/api/activity/items?diagnostics=true&as_of={watermark}&cursor={cursor}"
    ));
    assert_eq!(
        live["items"].as_array().unwrap().len() + next["items"].as_array().unwrap().len(),
        139
    );
    for path in [
        "/api/activity/items?category=bad",
        "/api/activity/items?q=x&q=y",
        "/api/activity/items?since=-1",
        "/api/activity/snapshot?private=secret",
    ] {
        assert!(m.request(path, "").unwrap().starts_with("HTTP/1.1 400"));
    }
    assert!(
        m.request("/api/activity/items?epoch=old", "")
            .unwrap()
            .starts_with("HTTP/1.1 410")
    );
    assert!(
        m.request(
            "/api/activity/snapshot",
            "Origin: https://untrusted.example\r\n"
        )
        .unwrap()
        .starts_with("HTTP/1.1 403")
    );
    assert!(
        m.request("/api/activity/item/999999", "")
            .unwrap()
            .starts_with("HTTP/1.1 410")
    );
}

#[test]
fn desktop_logs_reuse_real_metrics_and_keep_raw_bodies_private() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("desktop.log");
    fs::write(&path, "INFO ready\nERROR PRIVATE_SECRET\n").unwrap();
    let m = Monitor::start(dir.path());
    let began = Instant::now();
    let snapshot = loop {
        let s = m.json("/api/snapshot");
        if s["metrics"]["totals"]["records"] == "2" {
            break s;
        }
        assert!(began.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(!snapshot.to_string().contains("PRIVATE"));
    assert_eq!(snapshot["metrics"]["totals"]["levels"]["error"], "1");
    let page = m.request("/logs", "").unwrap();
    assert!(page.contains("data-collector=\"desktop\""));
    assert!(page.contains("Throughput"));
    assert!(
        m.request("/api/snapshot", "Origin: https://foreign.example\r\n")
            .unwrap()
            .starts_with("HTTP/1.1 403")
    );
    fs::OpenOptions::new()
        .append(true)
        .open(path)
        .unwrap()
        .write_all(b"WARN next\n")
        .unwrap();
    let began = Instant::now();
    while m.json("/api/snapshot")["metrics"]["totals"]["records"] != "3" {
        assert!(began.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn reliability_pages_resolve_exact_mcp_members_through_arrival_and_expiry() {
    use std::collections::BTreeSet;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("desktop.log");
    let line = |server: &str, status: &str| {
        format!(
            "2026-11-19T12:00:10Z info [AppServerConnection] mcp_server_startup_status_updated server={server} status={status} threadId=PRIVATE_A hostId=local\n"
        )
    };
    fs::write(
        &path,
        // Tied timestamps cannot establish recovery. Only the final
        // Ready has a strictly later source time.
        line("docs", "failed")
            + &line("docs", "ready").repeat(114)
            + &line("docs", "ready").replace(":10Z", ":11Z"),
    )
    .unwrap();
    let m = Monitor::start(dir.path());
    m.until(116);
    let base = "/api/activity/reliability?by=mcp&range=all";
    let summary = m.json(base);
    let row = &summary["rows"][0];
    let pin = format!(
        "epoch={}&as_of={}",
        summary["epoch"].as_str().unwrap(),
        summary["as_of"].as_str().unwrap()
    );
    // Independent list of canonical revisions and IDs from the ordinary Activity feed.
    let mut page = m.json(&format!("/api/activity/items?category=mcp&{pin}"));
    let mut ready = BTreeSet::new();
    let mut failed = BTreeSet::new();
    loop {
        for item in page["items"].as_array().unwrap() {
            let id = item["id"].as_str().unwrap().to_owned();
            if item["outcome"] == "ready_observed" {
                ready.insert(id);
            } else {
                failed.insert(id);
            }
        }
        let Some(c) = page["next_cursor"].as_str() else {
            break;
        };
        page = m.json(&format!(
            "/api/activity/items?category=mcp&{pin}&cursor={c}"
        ));
    }
    assert_eq!((ready.len(), failed.len()), (115, 1));
    let all: BTreeSet<_> = ready.union(&failed).cloned().collect();
    let empty = BTreeSet::new();
    let mut writer = fs::OpenOptions::new().append(true).open(&path).unwrap();
    writer
        .write_all(line("docs", "failed").replace(":10Z", ":12Z").as_bytes())
        .unwrap();
    m.until(117);
    assert_eq!(m.json(summary["href"].as_str().unwrap()), summary);
    let mut cursor_test = None;
    for (metric, cell) in row["metrics"].as_object().unwrap() {
        let expected = match metric.as_str() {
            "observations" => &all,
            "ready" => &ready,
            "failures" | "startup_failed" | "groups" | "recovered" => &failed,
            "undated" | "indeterminate" | "unexpected_close" | "diagnostic_failed"
            | "discovery_failed" | "no_ready" => &empty,
            name => panic!("untested metric {name}"),
        };
        let mut actual = BTreeSet::new();
        let mut href = cell["href"].as_str().unwrap().to_owned();
        loop {
            let drill = m.json(&href);
            assert_eq!(drill["total"], expected.len());
            assert!(serde_json::to_vec(&drill["rows"]).unwrap().len() <= 48 * 1024);
            for r in drill["rows"].as_array().unwrap() {
                assert!(actual.insert(r["id"].as_str().unwrap().to_owned()));
                if metric == "groups" || metric == "recovered" {
                    let failures = m.json(r["href"].as_str().unwrap());
                    assert_eq!(failures["total"], r["count"]);
                    assert_eq!(failures["rows"][0]["id"], r["id"]);
                    let witness = m.json(r["witness"]["href"].as_str().unwrap());
                    assert_eq!(witness["kind"], "mcp_ready");
                    assert_eq!(witness["id"], "116");
                    assert_eq!(witness["id"], r["witness"]["id"]);
                } else {
                    let detail = m.json(r["href"].as_str().unwrap());
                    assert_eq!(detail["id"], r["id"]);
                    assert_eq!(detail["revision"], r["revision"]);
                    assert!(!detail.to_string().contains("PRIVATE"));
                }
            }
            let Some(next) = drill["next_href"].as_str() else {
                break;
            };
            if metric == "ready" {
                cursor_test = Some(next.to_owned());
            }
            href = next.to_owned();
        }
        assert_eq!(actual, *expected, "{metric}");
        assert_eq!(cell["value"], actual.len());
    }
    let cursor = cursor_test.unwrap();
    for invalid in [
        cursor.replace("metric=ready", "metric=observations"),
        cursor.replace("clock=source", "clock=receipt"),
        format!("{cursor}&by=mcp"),
        format!("{base}&cursor=1.bad"),
        "/api/activity/reliability/evidence?metric=calls&group=1".to_owned(),
    ] {
        assert!(
            m.request(&invalid, "").unwrap().starts_with("HTTP/1.1 400"),
            "{invalid}"
        );
    }
    let mut more = String::new();
    for n in 0..880 {
        more.push_str(&line(&format!("srv-{n}"), "ready"))
    }
    writer.write_all(more.as_bytes()).unwrap();
    m.until(997);
    let many = m.json(base);
    assert_eq!(many["total"], 881);
    assert!(many["rows"].as_array().unwrap().len() < 100);
    assert!(many["next_href"].is_string());
    let expected: BTreeSet<_> = std::iter::once("docs".to_owned())
        .chain((0..880).map(|n| format!("srv-{n}")))
        .collect();
    let mut actual = BTreeSet::new();
    let mut group_page = many;
    loop {
        assert_eq!(group_page["offset"], actual.len());
        for group in group_page["rows"].as_array().unwrap() {
            assert!(actual.insert(group["dimensions"]["server"].as_str().unwrap().to_owned()));
        }
        let Some(next) = group_page["next_href"].as_str() else {
            break;
        };
        group_page = m.json(next);
    }
    assert_eq!(actual, expected);
    writer
        .write_all(line("docs", "ready").repeat(10).as_bytes())
        .unwrap();
    m.until(1000);
    for expired in [
        cursor.as_str(),
        summary["href"].as_str().unwrap(),
        &format!("/api/activity/item/1?{pin}"),
    ] {
        assert!(
            m.request(expired, "").unwrap().starts_with("HTTP/1.1 410"),
            "{expired}"
        );
    }
    assert_eq!(m.json(base)["coverage"]["evicted"], true);
}
