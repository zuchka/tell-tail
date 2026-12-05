#![cfg(feature = "web")]
use serde_json::Value;
use std::{
    fs,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

struct Collector {
    child: Child,
    web: u16,
    trace: u16,
    key: String,
    home: PathBuf,
}
impl Drop for Collector {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
impl Collector {
    fn start(home: &Path) -> Self {
        let logs = home.join("PRIVATE_LOGS");
        fs::create_dir_all(&logs).unwrap();
        let key = home.join("PRIVATE_KEY");
        let config = home.join("PRIVATE_FRAGMENT");
        let mut child = Command::new(env!("CARGO_BIN_EXE_tell-tail"))
            .env("HOME", home)
            .env(
                "TELL_TAIL_HISTORY_DIR",
                home.join("PRIVATE_COLLECTOR_HISTORY"),
            )
            .args([
                "desktop",
                "--output",
                "web",
                "--source",
                "codex-desktop",
                "--log-dir",
            ])
            .arg(&logs)
            .args(["--trace-port", "0", "--trace-token-file"])
            .arg(&key)
            .arg("--trace-config-out")
            .arg(&config)
            .stderr(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let web = BufReader::new(child.stderr.take().unwrap())
            .lines()
            .map_while(Result::ok)
            .find_map(|s| {
                s.split_once("Desktop web http://127.0.0.1:")?
                    .1
                    .split('/')
                    .next()?
                    .parse()
                    .ok()
            })
            .unwrap();
        let trace = fs::read_to_string(config)
            .unwrap()
            .split_once("http://127.0.0.1:")
            .unwrap()
            .1
            .split('/')
            .next()
            .unwrap()
            .parse()
            .unwrap();
        Self {
            child,
            web,
            trace,
            key: fs::read_to_string(key).unwrap().trim().into(),
            home: home.to_owned(),
        }
    }
    fn doctor(&self, cap: &str) -> (i32, Value) {
        self.doctor_port(cap, self.trace)
    }
    fn doctor_port(&self, cap: &str, trace: u16) -> (i32, Value) {
        let out = Command::new(env!("CARGO_BIN_EXE_tell-tail"))
            .env("HOME", &self.home)
            .env("TELL_TAIL_HISTORY_DIR", self.home.join("PRIVATE_HISTORY"))
            .env("CODEX_HOME", self.home.join("PRIVATE_CODEX"))
            .args([
                "doctor",
                "--json",
                "--web-port",
                &self.web.to_string(),
                "--trace-port",
                &trace.to_string(),
                "--require",
                cap,
            ])
            .output()
            .unwrap();
        let text = String::from_utf8(out.stdout).unwrap();
        assert!(!text.contains("PRIVATE"));
        assert!(!text.contains(&self.key));
        assert!(!text.contains("127.0.0.1"));
        (
            out.status.code().unwrap(),
            serde_json::from_str(&text).unwrap(),
        )
    }
    fn post(&self, body: &[u8]) {
        let agent: ureq::Agent = ureq::Agent::config_builder().proxy(None).build().into();
        assert_eq!(
            agent
                .post(format!("http://127.0.0.1:{}/v1/logs", self.trace))
                .header("Content-Type", "application/x-protobuf")
                .header("x-tell-tail-probe-key", &self.key)
                .send(body)
                .unwrap()
                .status(),
            200
        );
    }
}
fn check<'a>(r: &'a Value, code: &str) -> &'a Value {
    r["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["code"] == code)
        .unwrap()
}
#[test]
fn a_listening_receiver_and_an_empty_batch_do_not_verify_a_tool_result() {
    let tmp = tempfile::tempdir().unwrap();
    let server = Collector::start(tmp.path());
    let (rc, waiting) = server.doctor("tool-results");
    assert_eq!(rc, 1);
    assert_eq!(check(&waiting, "tools.receiver")["status"], "ok");
    assert_eq!(check(&waiting, "tools.result")["status"], "waiting");
    server.post(b"");
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let (rc, report) = server.doctor("receiver");
        assert_eq!(rc, 0);
        if check(&report, "tools.batch")["status"] == "ok" {
            assert!(check(&report, "tools.result")["observed_at_ms"].is_null());
            break;
        }
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(20));
    }
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .proxy(None)
        .http_status_as_error(false)
        .build()
        .into();
    let invalid = agent
        .post(format!("http://127.0.0.1:{}/v1/logs", server.trace))
        .header("Content-Type", "application/x-protobuf")
        .header("x-tell-tail-probe-key", "PRIVATE_WRONG_KEY")
        .send(b"")
        .unwrap();
    assert_eq!(invalid.status(), 403);
    let (rc, rejected) = server.doctor("tool-results");
    assert_eq!(rc, 1);
    assert_eq!(check(&rejected, "tools.result")["status"], "degraded");
    assert!(
        check(&rejected, "tools.batch")["action"]
            .as_str()
            .unwrap()
            .contains("credential")
    );
    server.post(include_bytes!("fixtures/tool-trace/codex-result.pb"));
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let (rc, r) = server.doctor("tool-results");
        if rc == 0 {
            assert_eq!(check(&r, "tools.result")["status"], "ok");
            break;
        }
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn stale_files_unsupported_formats_and_live_receipts_remain_distinct() {
    use std::{io::Write, time::UNIX_EPOCH};
    let tmp = tempfile::tempdir().unwrap();
    let logs = tmp.path().join("PRIVATE_LOGS");
    fs::create_dir(&logs).unwrap();
    let path = logs.join("PRIVATE_FILE.log");
    fs::write(
        &path,
        "2026-11-19T12:00:00Z info [AppServerConnection] future_event PRIVATE_BODY\n",
    )
    .unwrap();
    fs::File::open(&path)
        .unwrap()
        .set_modified(UNIX_EPOCH + Duration::from_secs(86400))
        .unwrap();
    let server = Collector::start(tmp.path());
    let until = |expected: &str| {
        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            let (rc, r) = server.doctor("desktop");
            if check(&r, "desktop.records")["status"] == expected {
                return (rc, r);
            }
            assert!(Instant::now() < deadline, "{r}");
            std::thread::sleep(Duration::from_millis(80));
        }
    };
    let (rc, stale) = until("degraded");
    assert_eq!(rc, 1);
    assert_eq!(check(&stale, "codex.readable")["status"], "quiet");
    assert_eq!(check(&stale, "claude_mcp.records")["status"], "disabled");
    assert!(check(&stale, "desktop.records")["observed_at_ms"].is_null());
    writeln!(
        fs::OpenOptions::new().append(true).open(&path).unwrap(),
        "2026-11-19T12:02:00Z info [electron-message-handler] chatgpt_pubsub_transport_opened"
    )
    .unwrap();
    let (rc, live) = until("ok");
    assert_eq!(rc, 0);
    assert!(check(&live, "desktop.records")["observed_at_ms"].is_i64());
    assert_eq!(check(&live, "codex_mcp.records")["status"], "waiting");
}
type Tree = std::collections::BTreeMap<PathBuf, (u32, std::time::SystemTime, Vec<u8>)>;
fn file_state(root: &Path) -> Tree {
    use std::os::unix::fs::PermissionsExt;
    fn visit(path: &Path, tree: &mut Tree) {
        let m = fs::symlink_metadata(path).unwrap();
        let bytes = if m.is_file() {
            fs::read(path).unwrap()
        } else {
            vec![]
        };
        tree.insert(
            path.to_owned(),
            (m.permissions().mode(), m.modified().unwrap(), bytes),
        );
        if m.is_dir() {
            for f in fs::read_dir(path).unwrap() {
                visit(&f.unwrap().path(), tree);
            }
        }
    }
    let mut tree = Tree::new();
    visit(root, &mut tree);
    tree
}

#[test]
fn support_report_matches_golden_without_changing_settings_sources_or_archive() {
    use std::{net::TcpListener, time::UNIX_EPOCH};
    let t = tempfile::tempdir().unwrap();
    let home = t.path();
    let logs = home.join("PRIVATE_LOGS");
    fs::create_dir(&logs).unwrap();
    let log = logs.join("PRIVATE_SOURCE.log");
    fs::write(&log, include_str!("fixtures/desktop-activity.log")).unwrap();
    fs::File::open(&log)
        .unwrap()
        .set_modified(UNIX_EPOCH + Duration::from_secs(86_400))
        .unwrap();
    let trap = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    trap.set_nonblocking(true).unwrap();
    let config = home.join("PRIVATE_CODEX");
    fs::create_dir(&config).unwrap();
    fs::write(
        config.join("config.toml"),
        format!(
            "[otel]\nexporter='http://{}/PRIVATE_CREDENTIAL'\n",
            trap.local_addr().unwrap()
        ),
    )
    .unwrap();
    let agents = home.join("Library/LaunchAgents");
    fs::create_dir_all(&agents).unwrap();
    fs::write(
        agents.join("ing.ding.tell-tail.tracing.plist"),
        b"PRIVATE_LAUNCH_ARGUMENTS",
    )
    .unwrap();
    let archive = home.join("PRIVATE_HISTORY");
    let enable = Command::new(env!("CARGO_BIN_EXE_tell-tail"))
        .args(["history", "enable", "--dir"])
        .arg(&archive)
        .output()
        .unwrap();
    assert!(enable.status.success());
    let db = rusqlite::Connection::open(archive.join("history.sqlite3")).unwrap();
    db.execute_batch("INSERT INTO records(id,identity,lane) VALUES(1,'PRIVATE_EXECUTION','saved');
        INSERT INTO versions VALUES(1,1,100,X'00'); UPDATE state SET gaps=2,gap_start=70,gap_end=80;").unwrap();
    drop(db);
    let c = Collector::start(home);
    c.post(include_bytes!("fixtures/tool-trace/codex-result.pb"));
    let receiver_state = || {
        let agent: ureq::Agent = ureq::Agent::config_builder().proxy(None).build().into();
        let text = agent
            .get(format!("http://127.0.0.1:{}/api/traces/snapshot", c.web))
            .call()
            .unwrap()
            .body_mut()
            .read_to_string()
            .unwrap();
        serde_json::from_str::<Value>(&text).unwrap()
    };
    let original = file_state(home);
    let deadline = Instant::now() + Duration::from_secs(6);
    let receiver = loop {
        let snapshot = receiver_state();
        if snapshot["last_result_ms"].is_i64() {
            break snapshot;
        }
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(20));
    };
    let deadline = Instant::now() + Duration::from_secs(6);
    loop {
        let (_, r) = c.doctor("desktop");
        if check(&r, "tools.result")["status"] == "ok"
            && check(&r, "desktop.records")["status"] == "quiet"
        {
            break;
        }
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(50));
    }
    let (rc, mut r) = c.doctor("history");
    assert_eq!(rc, 0);
    let human = Command::new(env!("CARGO_BIN_EXE_tell-tail"))
        .env("HOME", home)
        .env("CODEX_HOME", config)
        .env("TELL_TAIL_HISTORY_DIR", &archive)
        .args([
            "doctor",
            "--web-port",
            &c.web.to_string(),
            "--trace-port",
            &c.trace.to_string(),
        ])
        .output()
        .unwrap();
    assert!(human.status.success());
    assert!(human.stderr.is_empty());
    let text = String::from_utf8(human.stdout).unwrap();
    assert!(!text.contains("PRIVATE"));
    assert!(!text.contains(&c.key));
    assert!(!text.contains("127.0.0.1"));
    assert!(text.contains("1970-01-01T00:00:00.070Z"));
    assert_eq!(file_state(home), original);
    assert_eq!(receiver_state(), receiver);
    assert_eq!(
        trap.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    // Preserve the distinction between current, historic, and never observed.
    // Only wall time varies between runs. Verify real ages before normalization.
    let now = r["checked_at_ms"].as_i64().unwrap();
    const FIXED: i64 = 172_800_000;
    r["checked_at_ms"] = FIXED.into();
    for row in r["checks"].as_array_mut().unwrap() {
        if let Some(at) = row["observed_at_ms"].as_i64() {
            assert_eq!(row["age_ms"], (now - at).max(0));
            let at = at.min(FIXED);
            row["observed_at_ms"] = at.into();
            row["age_ms"] = (FIXED - at).into();
        } else {
            assert!(row["age_ms"].is_null());
        }
    }
    let mut expected: Value =
        serde_json::from_str(include_str!("fixtures/doctor/report-v1.json")).unwrap();
    if !cfg!(target_os = "macos") {
        for row in &mut expected["checks"].as_array_mut().unwrap()[..3] {
            *row = serde_json::json!({"code":row["code"],"status":"unsupported","source":"managed_setup",
                "observed_at_ms":null,"age_ms":null,"finding":"Managed tracing inspection requires macOS and the web feature.",
                "action":"Select a manual collector with --web-port."});
        }
    }
    assert_eq!(r, expected);
}

#[test]
fn mismatched_receiver_port_is_diagnosed_without_contacting_it() {
    let tmp = tempfile::tempdir().unwrap();
    let c = Collector::start(tmp.path());
    let other = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    other.set_nonblocking(true).unwrap();
    let (rc, r) = c.doctor_port("receiver", other.local_addr().unwrap().port());
    assert_eq!(rc, 1);
    assert_eq!(check(&r, "tools.receiver")["status"], "broken");
    assert_eq!(
        other.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}
