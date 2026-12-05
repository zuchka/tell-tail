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
            .env("TELL_TAIL_HISTORY_DIR", home.join("PRIVATE_HISTORY"))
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
                &self.trace.to_string(),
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
