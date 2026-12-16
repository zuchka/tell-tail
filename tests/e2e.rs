//! End-to-end tests exercising the compiled `tt` binary as a real user would.

use serde_json::Value;
use std::{
    io::Write,
    process::{Command, Stdio},
};

fn tt_bin() -> &'static str {
    env!("CARGO_BIN_EXE_tt")
}

#[test]
fn doctor_is_strictly_read_only_and_creates_zero_files() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("fresh-data");

    let out = Command::new(tt_bin())
        .args(["doctor", "--json"])
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", tmp.path().join("no.sock"))
        .output()
        .unwrap();

    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["db_exists"], false);
    assert_eq!(report["daemon_running"], false);
    assert!(!data.exists(), "doctor must never create TT_DATA_DIR");
}

#[test]
fn wrap_query_and_inspect_capture_nonzero_exit_scrub_secrets_and_propagate_status() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");
    let sock = tmp.path().join("no.sock");

    let out = Command::new(tt_bin())
        .args([
            "wrap",
            "--",
            "/bin/sh",
            "-c",
            "echo OPENAI_API_KEY=sk-proj-canarysecret1234567890abcd; echo 'ERROR database refused' >&2; exit 42",
        ])
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .output()
        .unwrap();

    assert_eq!(
        out.status.code(),
        Some(42),
        "wrap must preserve exact exit code"
    );
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("OPENAI_API_KEY="),
        "wrap must pass stdout straight through untouched"
    );

    let q = Command::new(tt_bin())
        .args(["query", "--exit-nonzero", "--json"])
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .output()
        .unwrap();
    assert!(q.status.success());
    let qdoc: Value = serde_json::from_slice(&q.stdout).unwrap();
    assert_eq!(qdoc["count"], 1);
    let seq = qdoc["events"][0]["seq"].as_u64().unwrap();
    assert_eq!(qdoc["events"][0]["exit_code"], 42);
    assert_eq!(qdoc["events"][0]["verdict"], "failed");

    let insp = Command::new(tt_bin())
        .args(["inspect", &seq.to_string(), "--json"])
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .output()
        .unwrap();
    assert!(insp.status.success());
    let detail: Value = serde_json::from_slice(&insp.stdout).unwrap();
    let input = detail["input"]["content"].as_str().unwrap();
    assert!(
        !input.contains("sk-proj-canarysecret1234567890abcd"),
        "secret canary leaked into persisted SQLite blob!"
    );
    assert!(
        detail["output"]["content"]
            .as_str()
            .unwrap()
            .contains("ERROR database refused")
    );
}

#[test]
fn mcp_proxy_passes_jsonrpc_verbatim_and_records_tool_name_latency_and_stderr() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");
    let sock = tmp.path().join("no.sock");

    // Tiny real stdio MCP server written in Python
    let server_script = r#"
import sys, json
sys.stderr.write("Traceback (most recent call last):\n  File \"srv.py\", line 9\nRuntimeError: token expired\n")
sys.stderr.flush()
for line in sys.stdin:
    msg = json.loads(line)
    if msg.get("method") == "tools/call":
        resp = {"jsonrpc":"2.0","id":msg["id"],"result":{"isError":True,"content":[{"type":"text","text":"401 unauthorized"}]}}
        sys.stdout.write(json.dumps(resp) + "\n")
        sys.stdout.flush()
"#;

    let mut child = Command::new(tt_bin())
        .args([
            "mcp-proxy",
            "--name",
            "billing-mcp",
            "--",
            "python3",
            "-u",
            "-c",
            server_script,
        ])
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    {
        let mut stdin = child.stdin.take().unwrap();
        writeln!(
            stdin,
            r#"{{"jsonrpc":"2.0","id":9,"method":"tools/call","params":{{"name":"refund","arguments":{{"amount":50,"api_key":"sk-live-secret999999999999999"}}}}}}"#
        )
        .unwrap();
    }

    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    let stdout_s = String::from_utf8_lossy(&out.stdout);
    let resp: Value = serde_json::from_str(stdout_s.trim()).unwrap();
    assert_eq!(resp["id"], 9);
    assert_eq!(resp["result"]["isError"], true);

    // Query recorded MCP RPC + stderr stack trace via `tt query`
    let q = Command::new(tt_bin())
        .args(["query", "--source", "billing-mcp", "--failed", "--json"])
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .output()
        .unwrap();
    assert!(q.status.success());
    let qdoc: Value = serde_json::from_slice(&q.stdout).unwrap();
    let events = qdoc["events"].as_array().unwrap();
    let rpc = events
        .iter()
        .find(|e| e["tool_name"].as_str() == Some("billing-mcp.refund"))
        .expect("expected billing-mcp.refund RPC event");
    assert_eq!(rpc["verdict"], "failed");
    assert!(rpc["duration_ms"].as_i64().is_some());

    let seq = rpc["seq"].as_u64().unwrap();
    let insp = Command::new(tt_bin())
        .args(["inspect", &seq.to_string(), "--json"])
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .output()
        .unwrap();
    let detail: Value = serde_json::from_slice(&insp.stdout).unwrap();
    let args_s = detail["input"]["content"].as_str().unwrap();
    assert!(args_s.contains("\"amount\": 50"));
    assert!(!args_s.contains("sk-live-secret999999999999999"));
    assert!(
        detail["output"]["content"]
            .as_str()
            .unwrap()
            .contains("401 unauthorized")
    );

    // Verify server stderr traceback was also captured!
    let stderr_ev = events
        .iter()
        .find(|e| e["event_kind"].as_str() == Some("mcp_lifecycle"))
        .expect("expected stderr traceback event");
    assert!(stderr_ev["summary"].as_str().unwrap().contains("Traceback"));
}

#[test]
fn claude_hook_is_fail_open_silent_and_persists_to_wal() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");
    let sock = tmp.path().join("no.sock");

    let mut child = Command::new(tt_bin())
        .args(["hook", "claude"])
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    {
        let mut stdin = child.stdin.take().unwrap();
        write!(
            stdin,
            r#"{{"hook_event_name":"PostToolUseFailure","session_id":"cs1","tool_use_id":"tu1","tool_name":"Bash","tool_input":{{"command":"npm test"}},"error":"Exit code 1"}}"#
        )
        .unwrap();
    }
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    assert!(out.stdout.is_empty(), "hook must emit empty stdout");

    let insp = Command::new(tt_bin())
        .args(["inspect", "tu1", "--json"])
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .output()
        .unwrap();
    assert!(insp.status.success());
    let detail: Value = serde_json::from_slice(&insp.stdout).unwrap();
    assert_eq!(detail["event"]["verdict"], "failed");
    assert_eq!(detail["input"]["content"], "npm test");
}

#[test]
fn tail_stdin_groups_multiline_traceback_and_demo_scrubs_secrets() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");

    let mut child = Command::new(tt_bin())
        .args(["tail", "-", "--failed", "--json", "--ephemeral"])
        .env("TT_DATA_DIR", &data)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    {
        let mut stdin = child.stdin.take().unwrap();
        writeln!(stdin, "INFO starting up").unwrap();
        writeln!(stdin, "Traceback (most recent call last):").unwrap();
        writeln!(stdin, "  File \"worker.py\", line 14, in run").unwrap();
        writeln!(stdin, "KeyError: 'session_id'").unwrap();
    }
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    let stdout_s = String::from_utf8_lossy(&out.stdout);
    let lines: Vec<&str> = stdout_s.lines().collect();
    assert_eq!(
        lines.len(),
        1,
        "only the grouped error should pass --failed"
    );
    let ev: Value = serde_json::from_str(lines[0]).unwrap();
    assert_eq!(ev["metadata"]["lines"], 3);

    // Demo non-TTY output must scrub its synthetic OpenAI & GitHub tokens
    let demo = Command::new(tt_bin()).args(["demo"]).output().unwrap();
    assert!(demo.status.success());
    let demo_s = String::from_utf8_lossy(&demo.stdout);
    assert!(demo_s.contains("codex"));
    assert!(demo_s.contains("claude-code"));
    assert!(demo_s.contains("github.create_pull_request"));
    assert!(!demo_s.contains("sk-proj-demo"));
    assert!(!demo_s.contains("ghp_1234567890"));
}

#[cfg(unix)]
#[test]
fn emfile_300_sessions_nongit_scope_and_restart_checkpoints_hold_under_nofile_256() {
    use std::{fs, time::Duration};

    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let data = tmp.path().join("data");
    let sock = tmp.path().join("run.sock");
    // Deliberately a plain non-git directory (regression for ProjectScope walking up to `/`).
    let project = tmp.path().join("plain-project");
    fs::create_dir_all(&project).unwrap();

    let codex_dir = home.join(".codex/sessions/2026/12/08");
    fs::create_dir_all(&codex_dir).unwrap();
    for i in 0..300 {
        let content = format!(
            "{}\n{}\n{}\n",
            serde_json::json!({
                "timestamp": "2026-12-08T01:00:00Z",
                "type": "session_meta",
                "payload": { "id": format!("s{i}"), "cwd": project.display().to_string() }
            }),
            serde_json::json!({
                "timestamp": "2026-12-08T01:00:01Z",
                "type": "response_item",
                "payload": {
                    "type": "function_call",
                    "name": "exec_command",
                    "call_id": format!("c{i}"),
                    "arguments": "{\"cmd\":\"echo ok\"}"
                }
            }),
            serde_json::json!({
                "timestamp": "2026-12-08T01:00:02Z",
                "type": "response_item",
                "payload": {
                    "type": "function_call_output",
                    "call_id": format!("c{i}"),
                    "output": "{\"output\":\"ok\\n\",\"metadata\":{\"exit_code\":0}}"
                }
            })
        );
        fs::write(
            codex_dir.join(format!("rollout-2026-12-08-{i:04}.jsonl")),
            content,
        )
        .unwrap();
    }

    let run_tail_under_nofile_256 = |expect_event: bool| {
        use std::io::{BufRead, BufReader};
        let mut child = Command::new("/bin/sh")
            .args(["-c", "ulimit -n 256 && exec \"$0\" tail --json", tt_bin()])
            .env("HOME", &home)
            .env("TT_DATA_DIR", &data)
            .env("TT_SOCKET", &sock)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let stdout = child.stdout.take().unwrap();
        let (line_tx, line_rx) = std::sync::mpsc::channel();
        let reader_handle = std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            let mut line = String::new();
            while let Ok(n) = reader.read_line(&mut line) {
                if n == 0 {
                    break;
                }
                let _ = line_tx.send(std::mem::take(&mut line));
            }
        });
        if expect_event {
            let _ = line_rx.recv_timeout(Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(350));
        } else {
            std::thread::sleep(Duration::from_millis(700));
        }
        // Must still be alive (no EMFILE sqlite crash!).
        assert!(
            child.try_wait().unwrap().is_none(),
            "tt tail exited early under RLIMIT_NOFILE=256!"
        );
        let _ = Command::new("kill")
            .args(["-INT", &child.id().to_string()])
            .status();
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while std::time::Instant::now() < deadline {
            if child.try_wait().unwrap().is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        if child.try_wait().unwrap().is_none() {
            let _ = child.kill();
        }
        let out = child.wait_with_output().unwrap();
        let _ = reader_handle.join();
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(
            !err.contains("unable to open database file"),
            "EMFILE sqlite error regressed: {err}"
        );
    };

    // Run 1: ingests bounded active sessions under RLIMIT_NOFILE=256 and matches non-git project.
    run_tail_under_nofile_256(true);
    let q1 = Command::new(tt_bin())
        .args([
            "query",
            "--project",
            project.to_str().unwrap(),
            "--limit",
            "100",
            "--json",
        ])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .output()
        .unwrap();
    assert!(
        q1.status.success(),
        "q1 failed: {}",
        String::from_utf8_lossy(&q1.stderr)
    );
    let doc1: Value = serde_json::from_slice(&q1.stdout).unwrap();
    let count1 = doc1["count"].as_u64().unwrap();
    assert!(
        (1..=16).contains(&count1),
        "expected bounded active sessions in non-git project, got {count1}"
    );

    // Run 2: restarting MUST NOT duplicate already-checkpointed events!
    run_tail_under_nofile_256(false);
    let q2 = Command::new(tt_bin())
        .args([
            "query",
            "--project",
            project.to_str().unwrap(),
            "--limit",
            "100",
            "--json",
        ])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .output()
        .unwrap();
    assert!(
        q2.status.success(),
        "q2 failed: {}",
        String::from_utf8_lossy(&q2.stderr)
    );
    let doc2: Value = serde_json::from_slice(&q2.stdout).unwrap();
    assert_eq!(
        doc2["count"].as_u64().unwrap(),
        count1,
        "restart duplicated already-checkpointed session events!"
    );

    // Run 3: appending a brand-new call to the newest rollout adds exactly +1 event.
    let newest = codex_dir.join("rollout-2026-12-08-0299.jsonl");
    {
        let mut f = fs::OpenOptions::new().append(true).open(&newest).unwrap();
        writeln!(
            f,
            "{}",
            serde_json::json!({
                "timestamp": "2026-12-08T01:05:00Z",
                "type": "response_item",
                "payload": {
                    "type": "function_call",
                    "name": "exec_command",
                    "call_id": "call_new_after_restart",
                    "arguments": "{\"cmd\":\"echo appended\"}"
                }
            })
        )
        .unwrap();
        writeln!(
            f,
            "{}",
            serde_json::json!({
                "timestamp": "2026-12-08T01:05:01Z",
                "type": "response_item",
                "payload": {
                    "type": "function_call_output",
                    "call_id": "call_new_after_restart",
                    "output": "{\"output\":\"appended\\n\",\"metadata\":{\"exit_code\":0}}"
                }
            })
        )
        .unwrap();
    }
    run_tail_under_nofile_256(true);
    let q3 = Command::new(tt_bin())
        .args([
            "query",
            "--project",
            project.to_str().unwrap(),
            "--limit",
            "100",
            "--json",
        ])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .output()
        .unwrap();
    assert!(
        q3.status.success(),
        "q3 failed: {}",
        String::from_utf8_lossy(&q3.stderr)
    );
    let doc3: Value = serde_json::from_slice(&q3.stdout).unwrap();
    assert_eq!(
        doc3["count"].as_u64().unwrap(),
        count1 + 1,
        "expected exactly +1 newly appended call after checkpoint resume"
    );
}

#[cfg(feature = "web")]
#[test]
fn tcp_demo_web_serves_one_time_auth_cookie_and_query_json() {
    use std::{
        io::{BufRead, BufReader, Read},
        net::TcpStream,
    };

    let mut child = Command::new(tt_bin())
        .args(["demo", "--web"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    let stdout = child.stdout.take().unwrap();
    let mut reader = BufReader::new(stdout);
    let mut first_line = String::new();
    reader.read_line(&mut first_line).unwrap();
    let url = first_line
        .trim()
        .strip_prefix("Tell-Tail Demo Web UI: ")
        .unwrap_or_else(|| panic!("unexpected demo --web output: {first_line:?}"));
    let stripped = url.strip_prefix("http://").unwrap();
    let (host, rest) = stripped.split_once('/').unwrap();
    let auth_path = format!("/{rest}");

    // 1. First /auth?t=... succeeds with 200 same-origin refresh + HttpOnly cookie (no hyper timer panic!)
    let mut s1 = TcpStream::connect(host).unwrap();
    write!(
        s1,
        "GET {auth_path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut resp1 = String::new();
    s1.read_to_string(&mut resp1).unwrap();
    assert!(
        resp1.starts_with("HTTP/1.1 200"),
        "expected 200, got: {resp1}"
    );
    assert!(resp1.contains("http-equiv=\"refresh\""));
    let cookie_line = resp1
        .lines()
        .find(|l| l.to_ascii_lowercase().starts_with("set-cookie:"))
        .expect("missing set-cookie header");
    let cookie_val = cookie_line
        .split(':')
        .nth(1)
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .trim()
        .to_string();

    // 2. Reusing the one-time token MUST return 401
    let mut s2 = TcpStream::connect(host).unwrap();
    write!(
        s2,
        "GET {auth_path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut resp2 = String::new();
    s2.read_to_string(&mut resp2).unwrap();
    assert!(
        resp2.starts_with("HTTP/1.1 401"),
        "token replay must 401, got: {resp2}"
    );

    // 3. Authenticated /api/query returns 200 with demo events
    let mut s3 = TcpStream::connect(host).unwrap();
    write!(
        s3,
        "GET /api/query HTTP/1.1\r\nHost: {host}\r\nCookie: {cookie_val}\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut resp3 = String::new();
    s3.read_to_string(&mut resp3).unwrap();
    assert!(
        resp3.starts_with("HTTP/1.1 200"),
        "expected 200, got: {resp3}"
    );
    assert!(resp3.contains("github.create_pull_request"));

    let _ = child.kill();
    let out = child.wait_with_output().unwrap();
    let stderr_s = String::from_utf8_lossy(&out.stderr);
    assert!(
        !stderr_s.contains("panicked"),
        "web server panicked on real TCP traffic: {stderr_s}"
    );
}

#[test]
fn round4_regressions_utf8_since_tail_dir_grep_body_and_wrap_eof_spawn_fail() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");
    let sock = tmp.path().join("run.sock");

    // 1. Multi-byte UTF-8 `--since` must exit non-zero cleanly (no Rust panic!).
    let r_utf8 = Command::new(tt_bin())
        .args(["query", "--since", "5秒"])
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .output()
        .unwrap();
    assert!(!r_utf8.status.success());
    assert!(
        !String::from_utf8_lossy(&r_utf8.stderr).contains("panicked"),
        "UTF-8 --since panicked: {}",
        String::from_utf8_lossy(&r_utf8.stderr)
    );

    // 2. `tt tail <directory>` must fail immediately with helpful error (never hang!).
    let r_dir = Command::new(tt_bin())
        .args(["tail", tmp.path().to_str().unwrap()])
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .output()
        .unwrap();
    assert!(!r_dir.status.success());
    assert!(
        String::from_utf8_lossy(&r_dir.stderr).contains("is a directory"),
        "unexpected stderr: {}",
        String::from_utf8_lossy(&r_dir.stderr)
    );

    // 3. `tt tail - --grep` must match continuation stacktrace body & handle >1500-line bursts!
    let mut big_stdin = String::new();
    for i in 0..1200 {
        big_stdin.push_str(&format!("2026-12-09T01:00:00Z INFO burst line {i}\n"));
    }
    big_stdin.push_str(
        "2026-12-09T01:00:01Z ERROR payment failed\n    at charge (pay.ts:10)\nCaused by: UNIQUE_STACK_NEEDLE_777\n",
    );
    let mut child = Command::new(tt_bin())
        .args([
            "tail",
            "-",
            "--grep",
            "UNIQUE_STACK_NEEDLE_777",
            "--json",
            "--ephemeral",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(big_stdin.as_bytes())
        .unwrap();
    let out_tail = child.wait_with_output().unwrap();
    assert!(out_tail.status.success());
    let stdout_tail = String::from_utf8_lossy(&out_tail.stdout);
    assert!(
        stdout_tail.contains("payment failed"),
        "expected --grep to match stacktrace body after 1200-line burst, got: {stdout_tail}"
    );

    // 4. `tt wrap` captures unterminated final line AND leaves zero ghost Running row on spawn failure!
    let r_nl = Command::new(tt_bin())
        .args(["wrap", "--", "printf", "NO_NEWLINE_END_CANARY"])
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .output()
        .unwrap();
    assert!(r_nl.status.success());

    let r_bad = Command::new(tt_bin())
        .args(["wrap", "--", "/nonexistent-tt-binary-xyz-999"])
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .output()
        .unwrap();
    assert!(!r_bad.status.success());

    let q = Command::new(tt_bin())
        .args(["query", "--json", "--limit", "10"])
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .output()
        .unwrap();
    let doc: Value = serde_json::from_slice(&q.stdout).unwrap();
    let evs = doc["events"].as_array().unwrap();
    assert_eq!(
        evs.len(),
        1,
        "spawn failure must NOT leave a ghost Running row: {evs:?}"
    );
    let seq = evs[0]["seq"].as_u64().unwrap();
    let ins = Command::new(tt_bin())
        .args(["inspect", &seq.to_string(), "--json"])
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .output()
        .unwrap();
    let det: Value = serde_json::from_slice(&ins.stdout).unwrap();
    assert!(
        det["output"]["content"]
            .as_str()
            .unwrap_or("")
            .contains("NO_NEWLINE_END_CANARY"),
        "tt wrap dropped unterminated final line: {det:?}"
    );
}

#[cfg(unix)]
#[test]
fn multi_agent_ulimit_256_covers_codex_claude_desktop_antigravity_and_cursor() {
    use rusqlite::{Connection, params};
    use std::{collections::HashSet, fs, time::Duration};

    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let data = tmp.path().join("data");
    let sock = tmp.path().join("run.sock");
    let repo = tmp.path().join("unified-app");
    fs::create_dir_all(repo.join(".git/worktrees/desk-wt")).unwrap();
    fs::create_dir_all(repo.join("src")).unwrap();
    let lib_rs = repo.join("src/lib.rs");
    fs::write(&lib_rs, "pub fn ok() {}\n").unwrap();
    let canon_repo = repo.canonicalize().unwrap();

    // 1. 100 Codex sessions
    let codex_dir = home.join(".codex/sessions/2026/12/08");
    fs::create_dir_all(&codex_dir).unwrap();
    for i in 0..100 {
        let content = format!(
            "{}\n{}\n{}\n",
            serde_json::json!({
                "timestamp": "2026-12-08T10:00:00Z",
                "type": "session_meta",
                "payload": { "id": format!("codex-{i}"), "cwd": canon_repo.display().to_string() }
            }),
            serde_json::json!({
                "timestamp": "2026-12-08T10:00:01Z",
                "type": "response_item",
                "payload": {
                    "type": "function_call",
                    "name": "exec_command",
                    "call_id": format!("cx_{i}"),
                    "arguments": "{\"cmd\":\"echo codex\"}"
                }
            }),
            serde_json::json!({
                "timestamp": "2026-12-08T10:00:02Z",
                "type": "response_item",
                "payload": {
                    "type": "function_call_output",
                    "call_id": format!("cx_{i}"),
                    "output": "{\"output\":\"codex\\n\",\"metadata\":{\"exit_code\":0}}"
                }
            })
        );
        fs::write(codex_dir.join(format!("rollout-{i:03}.jsonl")), content).unwrap();
    }

    // 2. 99 older Claude CLI sessions + 1 newest Claude Desktop Code worktree session + manifest
    let older_mtime = std::time::SystemTime::now() - Duration::from_secs(60);
    let claude_proj_cli = home.join(".claude/projects/-unified-app");
    fs::create_dir_all(&claude_proj_cli).unwrap();
    for i in 0..99 {
        let content = format!(
            "{}\n",
            serde_json::json!({
                "type": "assistant",
                "sessionId": format!("cli-sess-{i}"),
                "cwd": canon_repo.display().to_string(),
                "timestamp": "2026-12-08T10:01:00Z",
                "message": {
                    "content": [{
                        "type": "tool_use",
                        "id": format!("tu_cli_{i}"),
                        "name": "Bash",
                        "input": { "command": "echo claude-cli" }
                    }]
                }
            })
        );
        let p = claude_proj_cli.join(format!("cli-{i:03}.jsonl"));
        let mut f = fs::File::create(&p).unwrap();
        f.write_all(content.as_bytes()).unwrap();
        f.set_modified(older_mtime).unwrap();
    }
    let claude_wt = repo.join(".claude/worktrees/desk-wt");
    fs::create_dir_all(&claude_wt).unwrap();
    fs::write(
        claude_wt.join(".git"),
        format!(
            "gitdir: {}\n",
            canon_repo.join(".git/worktrees/desk-wt").display()
        ),
    )
    .unwrap();
    let desktop_manifests = tmp.path().join("claude-code-sessions/acct1/org1");
    fs::create_dir_all(&desktop_manifests).unwrap();
    fs::write(
        desktop_manifests.join("local_desk_99.json"),
        serde_json::json!({
            "cliSessionId": "desk-sess-1",
            "originCwd": canon_repo.display().to_string(),
            "worktreePath": claude_wt.display().to_string(),
            "gitBranch": "feat/desktop-e2e"
        })
        .to_string(),
    )
    .unwrap();
    let claude_proj_wt = home.join(".claude/projects/-unified-app--claude-worktrees-desk-wt");
    fs::create_dir_all(&claude_proj_wt).unwrap();
    fs::write(
        claude_proj_wt.join("desk-sess-1.jsonl"),
        format!(
            "{}\n",
            serde_json::json!({
                "type": "assistant",
                "sessionId": "desk-sess-1",
                "cwd": claude_wt.display().to_string(),
                "timestamp": "2026-12-08T10:02:00Z",
                "message": {
                    "content": [{
                        "type": "tool_use",
                        "id": "tu_desk_1",
                        "name": "Bash",
                        "input": { "command": "cargo test --lib" }
                    }]
                }
            })
        ),
    )
    .unwrap();

    // 3. 50 Antigravity Desktop + 50 `agy` CLI sessions (with steps/, chunks/, and sibling compact transcripts)
    let ag_desk_brain = home.join(".gemini/antigravity/brain");
    let ag_cli_brain = home.join(".gemini/antigravity-cli/brain");
    for i in 0..50 {
        for (brain, tag) in [(&ag_desk_brain, "desk"), (&ag_cli_brain, "cli")] {
            let conv = brain.join(format!("conv-{tag}-{i:03}"));
            let logs = conv.join(".system_generated/logs");
            let chunks = logs.join("chunks");
            let step1 = conv.join(".system_generated/steps/1");
            fs::create_dir_all(&chunks).unwrap();
            fs::create_dir_all(&step1).unwrap();
            let tr = format!(
                "{}\n{}\n{}\n",
                serde_json::json!({
                    "step_index": 1,
                    "type": "PLANNER_RESPONSE",
                    "created_at": "2026-12-08T10:03:00Z",
                    "tool_calls": [
                        { "name": "read_file", "args": { "Path": lib_rs.display().to_string() } },
                        { "name": "run_command", "args": { "CommandLine": format!("echo ag-{tag}-{i}") } }
                    ]
                }),
                serde_json::json!({
                    "step_index": 2,
                    "type": "GENERIC",
                    "status": "DONE",
                    "created_at": "2026-12-08T10:03:01Z",
                    "content": "Created At: 2026-12-08T10:03:00Z\nCompleted At: 2026-12-08T10:03:01Z\npub fn ok() {}"
                }),
                serde_json::json!({
                    "step_index": 3,
                    "type": "GENERIC",
                    "status": "DONE",
                    "created_at": "2026-12-08T10:03:02Z",
                    "content": "Created At: 2026-12-08T10:03:01Z\nCompleted At: 2026-12-08T10:03:02Z\nCommand exited with code 0.\nok"
                })
            );
            fs::write(logs.join("transcript_full.jsonl"), &tr).unwrap();
            // Sibling compact transcript + chunk file must NOT cause duplicate events!
            fs::write(logs.join("transcript.jsonl"), &tr).unwrap();
            fs::write(chunks.join("transcript_full.jsonl"), &tr).unwrap();
            fs::write(step1.join("output.txt"), "noise").unwrap();
        }
    }

    // 4. 100 Cursor IDE transcripts + 2,000-row synthetic `state.vscdb` enriching `tc_merge_1`
    let slug = canon_repo
        .to_string_lossy()
        .trim_start_matches('/')
        .replace('/', "-");
    let cursor_tr_dir = home
        .join(".cursor/projects")
        .join(&slug)
        .join("agent-transcripts");
    fs::create_dir_all(&cursor_tr_dir).unwrap();
    fs::create_dir_all(home.join(".cursor/projects").join(&slug).join("mcps")).unwrap();
    for i in 0..99 {
        let p = cursor_tr_dir.join(format!("old-{i:03}.jsonl"));
        let content = format!(
            "{}\n",
            serde_json::json!({
                "role": "assistant",
                "timestamp": "2026-12-08T10:04:00Z",
                "message": {
                    "content": [{
                        "type": "tool_use",
                        "id": format!("cur_old_{i}"),
                        "name": "Shell",
                        "input": { "command": "echo cursor" }
                    }]
                }
            })
        );
        let mut f = fs::File::create(&p).unwrap();
        f.write_all(content.as_bytes()).unwrap();
        f.set_modified(older_mtime).unwrap();
    }
    fs::write(
        cursor_tr_dir.join("sess-cursor-live.jsonl"),
        format!(
            "{}\n",
            serde_json::json!({
                "role": "assistant",
                "timestamp": "2026-12-08T10:05:00Z",
                "message": {
                    "content": [{
                        "type": "tool_use",
                        "id": "tc_merge_1",
                        "name": "Shell",
                        "input": { "command": "pytest -q" }
                    }]
                }
            })
        ),
    )
    .unwrap();

    let vscdb_dir = tmp.path().join("cursor-global");
    fs::create_dir_all(&vscdb_dir).unwrap();
    let vscdb_path = vscdb_dir.join("state.vscdb");
    {
        let conn = Connection::open(&vscdb_path).unwrap();
        conn.execute_batch(
            "CREATE TABLE cursorDiskKV (key TEXT UNIQUE ON CONFLICT REPLACE, value BLOB);",
        )
        .unwrap();
        let tx = conn.unchecked_transaction().unwrap();
        for i in 0..2000 {
            tx.execute(
                "INSERT INTO cursorDiskKV (key, value) VALUES (?1, ?2)",
                params![
                    format!("bubbleId:ancient:b{i}"),
                    r#"{"type":2,"text":"old"}"#
                ],
            )
            .unwrap();
        }
        tx.execute(
            "INSERT INTO cursorDiskKV (key, value) VALUES (?1, ?2)",
            params![
                "composerData:sess-cursor-live",
                serde_json::json!({
                    "composerId": "sess-cursor-live",
                    "workspacePath": canon_repo.display().to_string()
                })
                .to_string()
            ],
        )
        .unwrap();
        tx.execute(
            "INSERT INTO cursorDiskKV (key, value) VALUES (?1, ?2)",
            params![
                "bubbleId:sess-cursor-live:b1",
                serde_json::json!({
                    "type": 2,
                    "toolFormerData": {
                        "toolCallId": "tc_merge_1",
                        "name": "Shell",
                        "status": "completed",
                        "rawArgs": "{\"command\":\"pytest -q\"}",
                        "result": "{\"exitCode\":2,\"stderr\":\"AssertionError: cursor fail\"}"
                    }
                })
                .to_string()
            ],
        )
        .unwrap();
        tx.commit().unwrap();
    }
    let vscdb_before = fs::read(&vscdb_path).unwrap();

    // 5. OpenCode v2 SQLite DB (`opencode.db`) + JSONC MCP config
    let opencode_data = home.join(".local/share/opencode");
    fs::create_dir_all(&opencode_data).unwrap();
    let opencode_db = opencode_data.join("opencode.db");
    {
        let oc_conn = Connection::open(&opencode_db).unwrap();
        oc_conn
            .execute_batch(
                "CREATE TABLE project (
                   id TEXT PRIMARY KEY,
                   worktree TEXT NOT NULL,
                   time_created INTEGER NOT NULL,
                   time_updated INTEGER NOT NULL
                 );
                 CREATE TABLE session_v2 (
                   id TEXT PRIMARY KEY,
                   project_id TEXT NOT NULL,
                   parent_id TEXT,
                   slug TEXT NOT NULL,
                   directory TEXT NOT NULL,
                   title TEXT,
                   version TEXT NOT NULL,
                   agent TEXT,
                   model TEXT,
                   time_created INTEGER NOT NULL,
                   time_updated INTEGER NOT NULL
                 );
                 CREATE TABLE session_part (
                   message_id TEXT NOT NULL,
                   session_id TEXT NOT NULL,
                   ordinal INTEGER NOT NULL,
                   type TEXT NOT NULL,
                   call_id TEXT,
                   time_created INTEGER NOT NULL,
                   time_updated INTEGER NOT NULL,
                   data TEXT NOT NULL,
                   PRIMARY KEY (message_id, ordinal)
                 );
                 CREATE INDEX session_part_session_message_idx
                   ON session_part (session_id, message_id, ordinal);",
            )
            .unwrap();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64;
        oc_conn
            .execute(
                "INSERT INTO project (id, worktree, time_created, time_updated) VALUES ('oc_p1', ?1, ?2, ?2)",
                params![canon_repo.display().to_string(), now],
            )
            .unwrap();
        oc_conn
            .execute(
                "INSERT INTO session_v2 (id, project_id, parent_id, slug, directory, title, version, agent, model, time_created, time_updated)
                 VALUES ('ses_oc_1', 'oc_p1', NULL, 'unified', ?1, 'OpenCode check', '2.4.0', 'build', '{\"providerID\":\"anthropic\",\"id\":\"claude-sonnet-4\"}', ?2, ?2)",
                params![canon_repo.display().to_string(), now],
            )
            .unwrap();
        let oc_part = serde_json::json!({
            "type": "tool",
            "id": "call_oc_e2e_1",
            "name": "shell",
            "state": {
                "status": "completed",
                "input": { "command": "cargo test --lib" },
                "content": [{ "type": "text", "text": "ok" }],
                "metadata": { "status": "exited", "exit": 0 }
            },
            "time": { "created": now - 50, "ran": now - 40, "completed": now }
        });
        oc_conn
            .execute(
                "INSERT INTO session_part (message_id, session_id, ordinal, type, call_id, time_created, time_updated, data)
                 VALUES ('msg_oc_1', 'ses_oc_1', 0, 'tool', 'call_oc_e2e_1', ?1, ?2, ?3)",
                params![now - 50, now, oc_part.to_string()],
            )
            .unwrap();
    }
    let opencode_before = fs::read(&opencode_db).unwrap();
    let opencode_cfg_dir = home.join(".config/opencode");
    fs::create_dir_all(&opencode_cfg_dir).unwrap();
    fs::write(
        opencode_cfg_dir.join("opencode.jsonc"),
        "{\n  // OpenCode MCP config\n  \"mcp\": { \"github\": { \"type\": \"local\", \"command\": [\"npx\", \"-y\", \"gh\"] } }\n}\n",
    )
    .unwrap();

    // 6. Hermes multi-profile SQLite DBs (`~/.hermes/state.db` + `profiles/work/state.db`) + `config.yaml`
    let hermes_home = home.join(".hermes");
    let hermes_work_dir = hermes_home.join("profiles/work");
    fs::create_dir_all(&hermes_work_dir).unwrap();
    let hermes_db = hermes_home.join("state.db");
    let hermes_work_db = hermes_work_dir.join("state.db");
    let seed_hermes_db = |db: &std::path::Path, sid: &str, call_id: &str, profile: &str| {
        let h_conn = Connection::open(db).unwrap();
        h_conn
            .execute_batch(
                "CREATE TABLE sessions (
                   id TEXT PRIMARY KEY,
                   source TEXT NOT NULL,
                   model TEXT,
                   model_config TEXT,
                   parent_session_id TEXT,
                   started_at REAL NOT NULL,
                   title TEXT,
                   cwd TEXT,
                   git_branch TEXT,
                   git_repo_root TEXT,
                   profile_name TEXT
                 );
                 CREATE TABLE messages (
                   id INTEGER PRIMARY KEY AUTOINCREMENT,
                   session_id TEXT NOT NULL,
                   role TEXT NOT NULL,
                   content TEXT,
                   tool_call_id TEXT,
                   tool_calls TEXT,
                   tool_name TEXT,
                   timestamp REAL NOT NULL,
                   finish_reason TEXT,
                   effect_disposition TEXT
                 );
                 CREATE INDEX idx_messages_session_id ON messages(session_id, id);",
            )
            .unwrap();
        let now_sec = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs_f64();
        h_conn
            .execute(
                "INSERT INTO sessions (id, source, model, started_at, title, cwd, git_branch, profile_name)
                 VALUES (?1, 'cli', 'claude-sonnet-4-6', ?2, 'Hermes check', ?3, 'main', ?4)",
                params![sid, now_sec - 2.0, canon_repo.display().to_string(), profile],
            )
            .unwrap();
        let tc = serde_json::json!([{
            "id": call_id,
            "type": "function",
            "function": {
                "name": "terminal",
                "arguments": "{\"command\":\"cargo check\"}"
            }
        }]);
        h_conn
            .execute(
                "INSERT INTO messages (session_id, role, tool_calls, timestamp)
                 VALUES (?1, 'assistant', ?2, ?3)",
                params![sid, tc.to_string(), now_sec - 1.0],
            )
            .unwrap();
        h_conn
            .execute(
                "INSERT INTO messages (session_id, role, content, tool_call_id, tool_name, timestamp)
                 VALUES (?1, 'tool', '{\"output\":\"Finished\",\"exit_code\":0}', ?2, 'terminal', ?3)",
                params![sid, call_id, now_sec],
            )
            .unwrap();
    };
    seed_hermes_db(
        &hermes_db,
        "hermes_ses_default",
        "call_hermes_e2e_1",
        "default",
    );
    seed_hermes_db(
        &hermes_work_db,
        "hermes_ses_work",
        "call_hermes_e2e_2",
        "work",
    );
    let hermes_before = fs::read(&hermes_db).unwrap();
    let hermes_work_before = fs::read(&hermes_work_db).unwrap();
    fs::write(
        hermes_home.join("config.yaml"),
        "model: claude-sonnet-4-6\nmcp_servers:\n  linear:\n    command: npx\n    args: [\"-y\", \"linear-mcp\"]\n",
    )
    .unwrap();

    // 8. Pi: 25 v3 JSONL sessions under `~/.pi/agent/sessions/--...--/` + global `mcp.json`
    let pi_agent_dir = home.join(".pi/agent");
    let pi_sessions_dir = pi_agent_dir.join("sessions/--tmp-multi-repo--");
    fs::create_dir_all(&pi_sessions_dir).unwrap();
    for i in 0..25 {
        let p = pi_sessions_dir.join(format!("2026-12-13T10-00-{i:02}-000Z_pi-{i}.jsonl"));
        let header = serde_json::json!({
            "type": "session",
            "version": 3,
            "id": format!("pi-{i}"),
            "timestamp": "2026-12-13T10:00:00.000Z",
            "cwd": canon_repo.display().to_string()
        });
        let call = serde_json::json!({
            "type": "message",
            "id": format!("pa-{i}"),
            "parentId": null,
            "timestamp": "2026-12-13T10:00:01.000Z",
            "message": {
                "role": "assistant",
                "model": "claude-sonnet-4-6",
                "provider": "anthropic",
                "timestamp": 1765620001000i64 + i,
                "content": [{
                    "type": "toolCall",
                    "id": format!("pi_tc_{i}"),
                    "name": "bash",
                    "arguments": { "command": format!("echo pi-{i}") }
                }]
            }
        });
        let res = serde_json::json!({
            "type": "message",
            "id": format!("pr-{i}"),
            "parentId": format!("pa-{i}"),
            "timestamp": "2026-12-13T10:00:01.050Z",
            "message": {
                "role": "toolResult",
                "toolCallId": format!("pi_tc_{i}"),
                "toolName": "bash",
                "content": [{ "type": "text", "text": format!("pi-{i}") }],
                "isError": false,
                "durationMs": 12,
                "timestamp": 1765620001050i64 + i
            }
        });
        fs::write(&p, format!("{header}\n{call}\n{res}\n")).unwrap();
    }
    fs::write(
        pi_agent_dir.join("mcp.json"),
        serde_json::json!({
            "autoEnableCodemode": true,
            "mcpServers": {
                "filesystem": {
                    "command": "npx",
                    "args": ["-y", "@modelcontextprotocol/server-filesystem", "."]
                }
            }
        })
        .to_string(),
    )
    .unwrap();

    let run_tail_under_256 = || {
        let mut child = Command::new("/bin/sh")
            .args(["-c", "ulimit -n 256 && exec \"$0\" tail --json", tt_bin()])
            .env("HOME", &home)
            .env("TT_DATA_DIR", &data)
            .env("TT_SOCKET", &sock)
            .env("CLAUDE_DESKTOP_CODE_SESSIONS_DIR", &desktop_manifests)
            .env("CURSOR_STATE_DB", &vscdb_path)
            .env("OPENCODE_DATA", &opencode_data)
            .env("HERMES_HOME", &hermes_home)
            .env("PI_CODING_AGENT_DIR", &pi_agent_dir)
            .env_remove("OPENCODE_DB_PATH")
            .env_remove("HERMES_DB_PATH")
            .env_remove("PI_CODING_AGENT_SESSION_DIR")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        std::thread::sleep(Duration::from_millis(900));
        assert!(
            child.try_wait().unwrap().is_none(),
            "tt tail crashed under ulimit -n 256 with all 8 agent suites!"
        );
        let _ = child.kill();
        let out = child.wait_with_output().unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(
            !err.contains("unable to open database file") && !err.contains("Too many open files"),
            "EMFILE regression under ulimit -n 256: {err}"
        );
    };

    // Run 1: All 7 agent sources ingest cleanly under ulimit -n 256
    run_tail_under_256();
    assert_eq!(
        fs::read(&vscdb_path).unwrap(),
        vscdb_before,
        "tt must NEVER mutate Cursor state.vscdb"
    );
    assert_eq!(
        fs::read(&opencode_db).unwrap(),
        opencode_before,
        "tt must NEVER mutate OpenCode opencode.db"
    );
    assert_eq!(
        fs::read(&hermes_db).unwrap(),
        hermes_before,
        "tt must NEVER mutate Hermes default state.db"
    );
    assert_eq!(
        fs::read(&hermes_work_db).unwrap(),
        hermes_work_before,
        "tt must NEVER mutate Hermes profile state.db"
    );

    let q1 = Command::new(tt_bin())
        .args([
            "query",
            "--project",
            canon_repo.to_str().unwrap(),
            "--limit",
            "500",
            "--json",
        ])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .output()
        .unwrap();
    assert!(q1.status.success());
    let doc1: Value = serde_json::from_slice(&q1.stdout).unwrap();
    let evs1 = doc1["events"].as_array().unwrap();
    let count1 = evs1.len();
    let sources: HashSet<&str> = evs1
        .iter()
        .filter_map(|e| e["source_name"].as_str())
        .collect();
    for expected in [
        "codex",
        "claude-code",
        "claude-desktop",
        "antigravity",
        "cursor",
        "opencode",
        "hermes",
        "pi",
    ] {
        assert!(
            sources.contains(expected),
            "missing expected source '{expected}' in project query; saw: {sources:?}"
        );
    }
    let hermes_calls: HashSet<&str> = evs1
        .iter()
        .filter(|e| e["source_name"].as_str() == Some("hermes"))
        .filter_map(|e| e["call_id"].as_str())
        .collect();
    assert!(
        hermes_calls.contains("call_hermes_e2e_1") && hermes_calls.contains("call_hermes_e2e_2"),
        "both default and named Hermes profile DBs must ingest: {hermes_calls:?}"
    );

    // Verify Cursor Layer 1 + Layer 2 merged `tc_merge_1` into 1 failed event with exit_code=2!
    let cursor_merged: Vec<&Value> = evs1
        .iter()
        .filter(|e| e["call_id"].as_str() == Some("tc_merge_1"))
        .collect();
    assert_eq!(
        cursor_merged.len(),
        1,
        "Layer 1 + Layer 2 must merge without duplicating"
    );
    assert_eq!(cursor_merged[0]["verdict"], "failed");
    assert_eq!(cursor_merged[0]["exit_code"], 2);

    // Run 2: Restart MUST produce zero duplicates!
    run_tail_under_256();
    let q2 = Command::new(tt_bin())
        .args([
            "query",
            "--project",
            canon_repo.to_str().unwrap(),
            "--limit",
            "500",
            "--json",
        ])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .output()
        .unwrap();
    let doc2: Value = serde_json::from_slice(&q2.stdout).unwrap();
    assert_eq!(
        doc2["events"].as_array().unwrap().len(),
        count1,
        "restart duplicated already-checkpointed multi-agent events!"
    );

    // Verify `tt doctor --json` reports all 7 agents cleanly and remains read-only
    let fresh_data = tmp.path().join("doctor-fresh");
    let doc_out = Command::new(tt_bin())
        .args(["doctor", "--json"])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &fresh_data)
        .env("TT_SOCKET", tmp.path().join("no.sock"))
        .env("CLAUDE_DESKTOP_CODE_SESSIONS_DIR", &desktop_manifests)
        .env("CURSOR_STATE_DB", &vscdb_path)
        .env("OPENCODE_DATA", &opencode_data)
        .env("OPENCODE_CONFIG_DIR", &opencode_cfg_dir)
        .env("HERMES_HOME", &hermes_home)
        .env("PI_CODING_AGENT_DIR", &pi_agent_dir)
        .env_remove("OPENCODE_DB_PATH")
        .env_remove("OPENCODE_CONFIG")
        .env_remove("HERMES_DB_PATH")
        .env_remove("PI_CODING_AGENT_SESSION_DIR")
        .output()
        .unwrap();
    assert!(doc_out.status.success());
    let rep: Value = serde_json::from_slice(&doc_out.stdout).unwrap();
    assert_eq!(rep["codex_sessions_found"], 100);
    assert_eq!(rep["claude_sessions_found"], 100);
    assert_eq!(rep["claude_desktop_code_sessions_found"], 1);
    assert_eq!(rep["antigravity_desktop_sessions_found"], 50);
    assert_eq!(rep["antigravity_cli_sessions_found"], 50);
    assert_eq!(rep["cursor_transcripts_found"], 100);
    assert!(rep["cursor_vscdb_bytes"].as_u64().unwrap() > 0);
    assert_eq!(rep["opencode_sessions_found"], 1);
    assert_eq!(rep["opencode_dbs_found"], 1);
    assert!(rep["opencode_db_bytes"].as_u64().unwrap() > 0);
    assert_eq!(rep["hermes_sessions_found"], 2);
    assert_eq!(rep["hermes_dbs_found"], 2);
    assert!(rep["hermes_db_bytes"].as_u64().unwrap() > 0);
    assert_eq!(rep["pi_sessions_found"], 25);
    assert!(
        !opencode_data.join("opencode.db-wal").exists()
            && !opencode_data.join("opencode.db-shm").exists(),
        "tt doctor and read-only OpenCode watch must not create -wal/-shm sidecars on closed DB"
    );
    assert!(
        !hermes_home.join("state.db-wal").exists()
            && !hermes_home.join("state.db-shm").exists()
            && !hermes_work_dir.join("state.db-wal").exists()
            && !hermes_work_dir.join("state.db-shm").exists(),
        "tt doctor and read-only Hermes watch must not create -wal/-shm sidecars on closed DBs"
    );
    let has_oc_mcp = rep["mcp_configs_found"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c["label"] == "OpenCode" && c["servers_total"] == 1 && c["servers_wrapped"] == 0);
    assert!(
        has_oc_mcp,
        "tt doctor should discover OpenCode JSONC MCP config: {rep}"
    );
    let has_hermes_mcp = rep["mcp_configs_found"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c["label"] == "Hermes" && c["servers_total"] == 1 && c["servers_wrapped"] == 0);
    assert!(
        has_hermes_mcp,
        "tt doctor should discover Hermes config.yaml MCP config: {rep}"
    );
    let has_pi_mcp = rep["mcp_configs_found"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c["label"] == "Pi" && c["servers_total"] == 1 && c["servers_wrapped"] == 0);
    assert!(
        has_pi_mcp,
        "tt doctor should discover Pi mcp.json MCP config: {rep}"
    );
    assert!(
        !fresh_data.exists(),
        "tt doctor must remain strictly read-only"
    );
}

#[test]
fn claude_hook_and_passive_desktop_worktree_merge_without_downgrade() {
    use std::{fs, time::Duration};

    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let data = tmp.path().join("data");
    let sock = tmp.path().join("no.sock");
    let repo = tmp.path().join("main-repo");
    fs::create_dir_all(repo.join(".git/worktrees/wt-hook")).unwrap();
    let canon_repo = repo.canonicalize().unwrap();
    let wt = repo.join(".claude/worktrees/wt-hook");
    fs::create_dir_all(&wt).unwrap();
    fs::write(
        wt.join(".git"),
        format!(
            "gitdir: {}\n",
            canon_repo.join(".git/worktrees/wt-hook").display()
        ),
    )
    .unwrap();

    // 1. Fire `tt hook claude` BEFORE Desktop manifest exists on disk (worst-case race!)
    let mut hook_child = Command::new(tt_bin())
        .args(["hook", "claude"])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .env(
            "CLAUDE_DESKTOP_CODE_SESSIONS_DIR",
            tmp.path().join("no-manifests-yet"),
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    {
        let mut stdin = hook_child.stdin.take().unwrap();
        write!(
            stdin,
            "{}",
            serde_json::json!({
                "hook_event_name": "PostToolUse",
                "session_id": "sess-race-1",
                "tool_use_id": "tu_race_1",
                "cwd": wt.display().to_string(),
                "tool_name": "Edit",
                "tool_input": {
                    "file_path": "/src/api.rs",
                    "old_string": "let v = 1;",
                    "new_string": "let v = 2;"
                },
                "tool_response": "ok"
            })
        )
        .unwrap();
    }
    assert!(hook_child.wait().unwrap().success());

    // 2. Now Claude Desktop Code manifest + passive JSONL with error/exitCode arrive!
    let manifests = tmp.path().join("desktop-manifests/a/o");
    fs::create_dir_all(&manifests).unwrap();
    fs::write(
        manifests.join("local_race.json"),
        serde_json::json!({
            "cliSessionId": "sess-race-1",
            "originCwd": canon_repo.display().to_string(),
            "worktreePath": wt.display().to_string(),
            "gitBranch": "feat/race"
        })
        .to_string(),
    )
    .unwrap();
    let proj_dir = home.join(".claude/projects/-main-repo-wt");
    fs::create_dir_all(&proj_dir).unwrap();
    fs::write(
        proj_dir.join("sess-race-1.jsonl"),
        format!(
            "{}\n{}\n",
            serde_json::json!({
                "type": "assistant",
                "sessionId": "sess-race-1",
                "cwd": wt.display().to_string(),
                "timestamp": "2026-12-08T15:00:00Z",
                "message": {
                    "content": [{
                        "type": "tool_use",
                        "id": "tu_race_1",
                        "name": "Edit",
                        "input": {
                            "file_path": "/src/api.rs",
                            "old_string": "let v = 1;",
                            "new_string": "let v = 2;"
                        }
                    }]
                }
            }),
            serde_json::json!({
                "type": "user",
                "sessionId": "sess-race-1",
                "cwd": wt.display().to_string(),
                "timestamp": "2026-12-08T15:00:01Z",
                "toolUseResult": { "stderr": "edit failed", "exitCode": 1 },
                "message": {
                    "content": [{
                        "type": "tool_result",
                        "tool_use_id": "tu_race_1",
                        "is_error": true,
                        "content": "Exit code 1\nedit failed"
                    }]
                }
            })
        ),
    )
    .unwrap();

    let mut tail_child = Command::new(tt_bin())
        .args(["tail", "--json"])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", tmp.path().join("tail.sock"))
        .env("CLAUDE_DESKTOP_CODE_SESSIONS_DIR", &manifests)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    std::thread::sleep(Duration::from_millis(600));
    let _ = tail_child.kill();
    let _ = tail_child.wait_with_output().unwrap();

    let q = Command::new(tt_bin())
        .args(["query", "--project", canon_repo.to_str().unwrap(), "--json"])
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .output()
        .unwrap();
    let doc: Value = serde_json::from_slice(&q.stdout).unwrap();
    let evs = doc["events"].as_array().unwrap();
    assert_eq!(
        evs.len(),
        1,
        "hook + passive Desktop Code event must merge into 1 row: {evs:?}"
    );
    assert_eq!(evs[0]["source_name"], "claude-desktop");
    assert_eq!(evs[0]["verdict"], "failed");
    assert_eq!(evs[0]["exit_code"], 1);

    let ins = Command::new(tt_bin())
        .args(["inspect", "tu_race_1", "--json"])
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .output()
        .unwrap();
    let det: Value = serde_json::from_slice(&ins.stdout).unwrap();
    assert_eq!(
        det["input"]["kind"], "diff",
        "Diff input must survive hook + passive merge"
    );
    assert!(
        det["input"]["content"]
            .as_str()
            .unwrap()
            .contains("+let v = 2;")
    );
}

#[cfg(unix)]
#[test]
fn ephemeral_mode_never_binds_uds_socket_or_swallows_persistent_hook_events() {
    use std::time::Duration;

    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    let data = tmp.path().join("data");
    let sock = tmp.path().join("run.sock");

    let mut eph = Command::new(tt_bin())
        .args(["tail", "--ephemeral", "--json"])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    std::thread::sleep(Duration::from_millis(350));
    assert!(
        !sock.exists(),
        "ephemeral mode must never bind or create the persistent UDS socket on disk"
    );
    assert!(
        !data.exists(),
        "ephemeral mode must never create TT_DATA_DIR on disk"
    );

    // A live Claude Code hook firing while `--ephemeral` is running must still land in SQLite.
    let mut hook = Command::new(tt_bin())
        .args(["hook", "claude"])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    {
        let mut stdin = hook.stdin.take().unwrap();
        write!(
            stdin,
            r#"{{"hook_event_name":"PostToolUseFailure","session_id":"s_eph","tool_use_id":"tu_eph_persist","tool_name":"Bash","tool_input":{{"command":"cargo test"}},"error":"Exit code 1"}}"#
        )
        .unwrap();
    }
    let hook_out = hook.wait_with_output().unwrap();
    assert!(hook_out.status.success());

    let _ = eph.kill();
    let _ = eph.wait();

    let q = Command::new(tt_bin())
        .args(["query", "--json"])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .output()
        .unwrap();
    assert!(q.status.success());
    let doc: Value = serde_json::from_slice(&q.stdout).unwrap();
    assert_eq!(
        doc["count"], 1,
        "hook event must persist to SQLite instead of being swallowed by --ephemeral"
    );
    assert_eq!(doc["events"][0]["call_id"], "tu_eph_persist");
}

#[cfg(unix)]
#[test]
fn concurrent_log_watchers_deduplicate_identical_log_lines() {
    use std::time::Duration;

    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    let data = tmp.path().join("data");
    let sock = tmp.path().join("run.sock");
    let logf = tmp.path().join("app.log");
    std::fs::write(&logf, "INFO boot\n").unwrap();

    let mut p1 = Command::new(tt_bin())
        .args(["tail", logf.to_str().unwrap()])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut p2 = Command::new(tt_bin())
        .args(["tail", logf.to_str().unwrap()])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // Wait until SQLite archive is initialized so both watchers are past startup before appending.
    let db_file = data.join("events.sqlite3");
    let wait_deadline = std::time::Instant::now() + Duration::from_secs(3);
    while !db_file.is_file() && std::time::Instant::now() < wait_deadline {
        std::thread::sleep(Duration::from_millis(25));
    }
    std::thread::sleep(Duration::from_millis(350));

    {
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(&logf)
            .unwrap();
        writeln!(f, "ERROR single_checkout_timeout").unwrap();
    }
    std::thread::sleep(Duration::from_millis(550));

    let _ = Command::new("kill")
        .args(["-INT", &p1.id().to_string(), &p2.id().to_string()])
        .status();
    let stop_deadline = std::time::Instant::now() + Duration::from_secs(3);
    while std::time::Instant::now() < stop_deadline {
        if p1.try_wait().unwrap().is_some() && p2.try_wait().unwrap().is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    let _ = p1.kill();
    let _ = p2.kill();
    let _ = p1.wait();
    let _ = p2.wait();

    let q = Command::new(tt_bin())
        .args(["query", "--json"])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .output()
        .unwrap();
    assert!(q.status.success());
    let doc: Value = serde_json::from_slice(&q.stdout).unwrap();
    assert_eq!(
        doc["count"], 1,
        "two concurrent watchers following the same file must record 1 row, not duplicates: {doc}"
    );
}

#[cfg(unix)]
#[test]
fn wrap_sigint_terminates_cleanly_as_cancelled_without_ghost_running_row() {
    use std::time::Duration;

    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    let data = tmp.path().join("data");
    let sock = tmp.path().join("no.sock");

    let mut child = Command::new(tt_bin())
        .args(["wrap", "--", "/bin/sh", "-c", "echo started; sleep 10"])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    std::thread::sleep(Duration::from_millis(450));
    let sig_sent = std::time::Instant::now();
    let _ = Command::new("kill")
        .args(["-INT", &child.id().to_string()])
        .status();
    let status = child.wait().unwrap();
    assert!(
        sig_sent.elapsed() < Duration::from_secs(3),
        "wrap hung waiting for grandchild pipes after SIGINT ({:?})",
        sig_sent.elapsed()
    );
    assert_eq!(
        status.code(),
        Some(130),
        "wrap should exit 130 on SIGINT, got: {status:?}"
    );

    let q = Command::new(tt_bin())
        .args(["query", "--json"])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .output()
        .unwrap();
    assert!(q.status.success());
    let doc: Value = serde_json::from_slice(&q.stdout).unwrap();
    let evs = doc["events"].as_array().unwrap();
    assert_eq!(evs.len(), 1, "expected 1 terminal wrap event, got: {evs:?}");
    assert_eq!(evs[0]["host_status"], "cancelled");
    assert_eq!(evs[0]["verdict"], "cancelled");
    assert_eq!(evs[0]["exit_code"], 130);
}

#[cfg(unix)]
#[test]
fn doctor_query_inspect_are_strictly_read_only_and_uninstall_unwraps_mcp_configs() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    let data = tmp.path().join("fresh-data");
    let sock = tmp.path().join("no.sock");

    // 1. `tt query` and `tt inspect` on a fresh machine MUST create zero files!
    let q_fresh = Command::new(tt_bin())
        .args(["query", "--json"])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .output()
        .unwrap();
    assert!(q_fresh.status.success());
    let qdoc: Value = serde_json::from_slice(&q_fresh.stdout).unwrap();
    assert_eq!(qdoc["count"], 0);
    assert_eq!(qdoc["store"]["db_exists"], false);
    assert_eq!(qdoc["store"]["daemon_running"], false);
    assert_eq!(qdoc["store"]["latest_seq"], 0);
    assert!(
        !data.exists(),
        "tt query on fresh dir must not create TT_DATA_DIR or events.sqlite3"
    );

    let insp_fresh = Command::new(tt_bin())
        .args(["inspect", "1"])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .output()
        .unwrap();
    assert!(!insp_fresh.status.success());
    assert!(
        !data.exists(),
        "tt inspect on fresh dir must not create TT_DATA_DIR"
    );

    // 2. Seed 3 real events, cleanly checkpoint & remove -wal/-shm, then prove `tt doctor`
    //    creates ZERO sidecars AND still counts all 3 events on a 0500 read-only dir!
    let mut pipe = Command::new(tt_bin())
        .args(["tail", "-", "--json"])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    {
        let mut stdin = pipe.stdin.take().unwrap();
        writeln!(stdin, "ERROR one\nERROR two\nERROR three").unwrap();
    }
    assert!(pipe.wait().unwrap().success());

    let db_path = data.join("events.sqlite3");
    {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
            .unwrap();
    }
    let _ = std::fs::remove_file(data.join("events.sqlite3-wal"));
    let _ = std::fs::remove_file(data.join("events.sqlite3-shm"));

    let doc_out = Command::new(tt_bin())
        .args(["doctor", "--json"])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .output()
        .unwrap();
    assert!(doc_out.status.success());
    let doc: Value = serde_json::from_slice(&doc_out.stdout).unwrap();
    assert_eq!(doc["total_events"], 3);
    assert!(
        !data.join("events.sqlite3-wal").exists() && !data.join("events.sqlite3-shm").exists(),
        "tt doctor must not create -wal or -shm on a checkpointed WAL DB"
    );

    std::fs::set_permissions(&data, std::fs::Permissions::from_mode(0o500)).unwrap();
    let doc_ro_out = Command::new(tt_bin())
        .args(["doctor", "--json"])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .output()
        .unwrap();
    let q_ro_out = Command::new(tt_bin())
        .args(["query", "--json"])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .output()
        .unwrap();
    std::fs::set_permissions(&data, std::fs::Permissions::from_mode(0o700)).unwrap();

    assert!(doc_ro_out.status.success());
    let doc_ro: Value = serde_json::from_slice(&doc_ro_out.stdout).unwrap();
    assert_eq!(
        doc_ro["total_events"], 3,
        "tt doctor on 0500 read-only dir must report exact event count, not 0"
    );
    assert!(q_ro_out.status.success());
    let q_ro: Value = serde_json::from_slice(&q_ro_out.stdout).unwrap();
    assert_eq!(q_ro["count"], 3);

    // 3. `tt uninstall` MUST cleanly unwrap wrapped MCP configs (Codex TOML + Cursor JSON).
    let codex_cfg = home.join(".codex/config.toml");
    std::fs::create_dir_all(codex_cfg.parent().unwrap()).unwrap();
    std::fs::write(
        &codex_cfg,
        "[mcp_servers.github]\ncommand = \"npx\"\nargs = [\"-y\", \"server-github\"]\n",
    )
    .unwrap();
    let cursor_cfg = home.join(".cursor/mcp.json");
    std::fs::create_dir_all(cursor_cfg.parent().unwrap()).unwrap();
    std::fs::write(
        &cursor_cfg,
        r#"{"mcpServers":{"pg":{"command":"node","args":["pg.js"]}}}"#,
    )
    .unwrap();

    assert!(
        Command::new(tt_bin())
            .args([
                "mcp-wrap",
                "--config",
                codex_cfg.to_str().unwrap(),
                "--server",
                "github"
            ])
            .env("HOME", &home)
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new(tt_bin())
            .args([
                "mcp-wrap",
                "--config",
                cursor_cfg.to_str().unwrap(),
                "--server",
                "pg"
            ])
            .env("HOME", &home)
            .status()
            .unwrap()
            .success()
    );
    assert!(
        std::fs::read_to_string(&codex_cfg)
            .unwrap()
            .contains("mcp-proxy")
    );
    assert!(
        std::fs::read_to_string(&cursor_cfg)
            .unwrap()
            .contains("mcp-proxy")
    );

    let uninst = Command::new(tt_bin())
        .args(["uninstall", "--purge"])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .output()
        .unwrap();
    assert!(uninst.status.success());
    let uninst_s = String::from_utf8_lossy(&uninst.stdout);
    assert!(uninst_s.contains("Unwrapped MCP server 'github'"));
    assert!(uninst_s.contains("Unwrapped MCP server 'pg'"));
    assert!(
        !std::fs::read_to_string(&codex_cfg)
            .unwrap()
            .contains("mcp-proxy")
    );
    assert!(
        !std::fs::read_to_string(&cursor_cfg)
            .unwrap()
            .contains("mcp-proxy")
    );
    assert!(!db_path.exists());
}

#[test]
fn non_git_subdirectory_and_custom_claude_worktree_scoping_match_in_query() {
    use tell_tail::{
        ingest::sessions::{
            SessionParser,
            antigravity::{AntigravityParser, AntigravitySurface},
        },
        store::Store,
    };

    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let data = tmp.path().join("data");
    let sock = tmp.path().join("tt.sock");
    std::fs::create_dir_all(&home).unwrap();

    // 1. Non-git directory tree: `plain-proj/src/app.py` and sibling `plain-proj2/src/other.py`.
    let plain = tmp.path().join("plain-proj");
    let plain_sub = plain.join("src");
    let sibling = tmp.path().join("plain-proj2");
    let sibling_sub = sibling.join("src");
    std::fs::create_dir_all(&plain_sub).unwrap();
    std::fs::create_dir_all(&sibling_sub).unwrap();
    let app_py = plain_sub.join("app.py");
    let other_py = sibling_sub.join("other.py");
    std::fs::write(&app_py, "print('hi')\n").unwrap();
    std::fs::write(&other_py, "print('other')\n").unwrap();

    let brain = home.join(".gemini/antigravity/brain");
    let ag_t1 = brain.join("conv-plain/.system_generated/logs/transcript_full.jsonl");
    let ag_t2 = brain.join("conv-sib/.system_generated/logs/transcript_full.jsonl");

    // 2. Custom Claude Desktop Code worktree outside `.claude/worktrees/`.
    let main_repo = tmp.path().join("main-repo");
    let git_wt_dir = main_repo.join(".git/worktrees/outside-wt");
    std::fs::create_dir_all(&git_wt_dir).unwrap();
    let custom_wt = tmp.path().join("outside-wt");
    std::fs::create_dir_all(&custom_wt).unwrap();
    std::fs::write(
        custom_wt.join(".git"),
        format!("gitdir: {}\n", git_wt_dir.display()),
    )
    .unwrap();
    let desktop_root = tmp.path().join("claude-desktop-sessions");
    let manifest_dir = desktop_root.join("acct/org");
    std::fs::create_dir_all(&manifest_dir).unwrap();
    std::fs::write(
        manifest_dir.join("local_outside.json"),
        serde_json::json!({
            "cliSessionId": "sess-outside-wt",
            "originCwd": main_repo.display().to_string(),
            "worktreePath": custom_wt.display().to_string(),
            "gitBranch": "feat/outside"
        })
        .to_string(),
    )
    .unwrap();

    // Ingest events via the real parsers into the SQLite store under `TT_DATA_DIR`.
    let store = Store::open(data.join("events.sqlite3")).unwrap();
    let mut ag = AntigravityParser::with_roots(vec![(AntigravitySurface::Desktop, brain)]);
    for (transcript, file) in [(&ag_t1, &app_py), (&ag_t2, &other_py)] {
        let line = serde_json::json!({
            "step_index": 1,
            "type": "PLANNER_RESPONSE",
            "created_at": "2026-12-09T10:00:00Z",
            "tool_calls": [
                {
                    "name": "edit_file",
                    "args": {
                        "Path": file.display().to_string(),
                        "Target": "hi",
                        "Replacement": "ok"
                    }
                }
            ]
        });
        for ev in ag.parse_line(transcript, line.to_string().as_bytes()) {
            store.ingest(ev).unwrap();
        }
    }

    drop(store);

    // Deliver the custom worktree Claude event via real `tt hook claude` subprocess with env set.
    let hook_payload = serde_json::json!({
        "hook_event_name": "PreToolUse",
        "session_id": "sess-outside-wt",
        "cwd": custom_wt.display().to_string(),
        "tool_use_id": "tu_outside_1",
        "tool_name": "Bash",
        "tool_input": { "command": "cargo check" }
    });
    let mut hook_child = Command::new(tt_bin())
        .args(["hook", "claude"])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .env("CLAUDE_DESKTOP_CODE_SESSIONS_DIR", &desktop_root)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    hook_child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(hook_payload.to_string().as_bytes())
        .unwrap();
    assert!(hook_child.wait().unwrap().success());

    // Querying non-git parent `plain-proj` MUST return the `plain-proj/src/app.py` edit
    // and MUST NOT leak sibling `plain-proj2/src/other.py`!
    let q_plain = Command::new(tt_bin())
        .args(["query", "--project", plain.to_str().unwrap(), "--json"])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .output()
        .unwrap();
    assert!(q_plain.status.success());
    let plain_doc: Value = serde_json::from_slice(&q_plain.stdout).unwrap();
    let plain_evs = plain_doc["events"].as_array().unwrap();
    assert_eq!(
        plain_evs.len(),
        1,
        "non-git parent must include subdir edit and exclude plain-proj2 sibling: {plain_doc}"
    );
    assert!(plain_evs[0]["summary"].as_str().unwrap().contains("app.py"));

    // Querying BOTH `main-repo` AND `outside-wt` must return the Claude Desktop custom worktree call!
    for target in [&main_repo, &custom_wt] {
        let q_wt = Command::new(tt_bin())
            .args(["query", "--project", target.to_str().unwrap(), "--json"])
            .env("HOME", &home)
            .env("TT_DATA_DIR", &data)
            .env("TT_SOCKET", &sock)
            .env("CLAUDE_DESKTOP_CODE_SESSIONS_DIR", &desktop_root)
            .output()
            .unwrap();
        assert!(q_wt.status.success());
        let wt_doc: Value = serde_json::from_slice(&q_wt.stdout).unwrap();
        let wt_evs = wt_doc["events"].as_array().unwrap();
        assert_eq!(
            wt_evs.len(),
            1,
            "querying {} must match custom Claude Desktop worktree event: {wt_doc}",
            target.display()
        );
        assert_eq!(wt_evs[0]["call_id"].as_str(), Some("tu_outside_1"));
    }
}

#[cfg(unix)]
#[test]
fn tail_from_start_never_drops_large_files_and_wrap_reaps_grandchildren_and_scopes_child_output() {
    use std::io::{BufRead, BufReader};
    use std::time::Duration;

    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let data = tmp.path().join("data");
    let sock = tmp.path().join("tt.sock");
    std::fs::create_dir_all(&home).unwrap();

    // 1. `tt tail <2500-line file> --from-start --json` (> 1024 broadcast ring) must emit
    //    all 2,500 lines via SQLite `after_seq` catch-up with ZERO drops and ZERO lag spam.
    let big_log = tmp.path().join("burst.log");
    {
        let mut f = std::fs::File::create(&big_log).unwrap();
        for i in 0..2500 {
            writeln!(f, "2026-12-09T10:00:00Z INFO api req={i} ok").unwrap();
        }
    }
    let mut child = Command::new(tt_bin())
        .args(["tail", big_log.to_str().unwrap(), "--from-start", "--json"])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let stdout = child.stdout.take().unwrap();
    let reader_handle = std::thread::spawn(move || {
        let mut count = 0usize;
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if !line.trim().is_empty() {
                count += 1;
                if count >= 2500 {
                    break;
                }
            }
        }
        count
    });
    let start = std::time::Instant::now();
    while !reader_handle.is_finished() && start.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(30));
    }
    let _ = Command::new("kill")
        .args(["-INT", &child.id().to_string()])
        .status();
    let out = child.wait_with_output().unwrap();
    let printed = reader_handle.join().unwrap();
    let stderr_s = String::from_utf8_lossy(&out.stderr);
    assert_eq!(
        printed, 2500,
        "tt tail --from-start must not drop lines over 1024-slot broadcast ring; stderr={stderr_s}"
    );
    assert!(
        !stderr_s.contains("lagged behind"),
        "caught-up tail must not spam lag warnings: {stderr_s}"
    );

    // 2. `tt wrap` inside a non-Git subdirectory must include `cwd` on child `ProcessOutput`
    //    so `tt query --project <parent>` returns BOTH the tool call AND child stderr error.
    let plain = tmp.path().join("plain-wrap-proj");
    let sub = plain.join("sub");
    std::fs::create_dir_all(&sub).unwrap();
    let data_w = tmp.path().join("data-wrap");
    let sock_w = tmp.path().join("wrap.sock");
    let wrap_st = Command::new(tt_bin())
        .args([
            "wrap",
            "--",
            "/bin/sh",
            "-c",
            "echo 'ERROR child_stderr_scoped_99' >&2; exit 1",
        ])
        .current_dir(&sub)
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data_w)
        .env("TT_SOCKET", &sock_w)
        .status()
        .unwrap();
    assert_eq!(wrap_st.code(), Some(1));
    let q_wrap = Command::new(tt_bin())
        .args(["query", "--project", plain.to_str().unwrap(), "--json"])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data_w)
        .env("TT_SOCKET", &sock_w)
        .output()
        .unwrap();
    assert!(q_wrap.status.success());
    let q_doc: Value = serde_json::from_slice(&q_wrap.stdout).unwrap();
    let evs = q_doc["events"].as_array().unwrap();
    assert!(
        evs.iter().any(|e| e["event_kind"] == "process_output"
            && e["summary"]
                .as_str()
                .is_some_and(|s| s.contains("child_stderr_scoped_99"))),
        "child ProcessOutput must be scoped under non-Git parent dir: {q_doc}"
    );

    // 3. `tt wrap` on SIGINT must kill its entire child process group (no orphan grandchild!).
    let pidfile = tmp.path().join("gc.pid");
    let cmd_str = format!("sleep 20 & echo $! > {}; wait", pidfile.display());
    let mut gc_wrap = Command::new(tt_bin())
        .args(["wrap", "--", "/bin/sh", "-c", &cmd_str])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data_w)
        .env("TT_SOCKET", &sock_w)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    for _ in 0..50 {
        if let Ok(s) = std::fs::read_to_string(&pidfile)
            && !s.trim().is_empty()
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    let gc_pid: i32 = std::fs::read_to_string(&pidfile)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let _ = Command::new("kill")
        .args(["-INT", &gc_wrap.id().to_string()])
        .status();
    let gc_status = gc_wrap.wait().unwrap();
    assert_eq!(gc_status.code(), Some(130));
    std::thread::sleep(Duration::from_millis(150));
    let still_alive = Command::new("kill")
        .args(["-0", &gc_pid.to_string()])
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if still_alive {
        let _ = Command::new("kill")
            .args(["-9", &gc_pid.to_string()])
            .status();
    }
    assert!(
        !still_alive,
        "grandchild pid {gc_pid} must not remain orphaned after tt wrap SIGINT"
    );
}

#[test]
fn opencode_live_wal_in_place_update_streams_and_inspects_cleanly() {
    use rusqlite::{Connection, params};
    use std::{fs, time::Duration};

    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let data = tmp.path().join("tt-data");
    let sock = tmp.path().join("tt.sock");
    let repo = tmp.path().join("oc-app");
    fs::create_dir_all(repo.join(".git")).unwrap();
    fs::create_dir_all(&home).unwrap();
    let canon_repo = repo.canonicalize().unwrap();

    let oc_db = tmp.path().join("opencode.db");
    let conn = Connection::open(&oc_db).unwrap();
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         CREATE TABLE session_v2 (
           id TEXT PRIMARY KEY,
           project_id TEXT NOT NULL,
           parent_id TEXT,
           slug TEXT NOT NULL,
           directory TEXT NOT NULL,
           title TEXT,
           version TEXT NOT NULL,
           agent TEXT,
           model TEXT,
           time_created INTEGER NOT NULL,
           time_updated INTEGER NOT NULL
         );
         CREATE TABLE session_part (
           message_id TEXT NOT NULL,
           session_id TEXT NOT NULL,
           ordinal INTEGER NOT NULL,
           type TEXT NOT NULL,
           call_id TEXT,
           time_created INTEGER NOT NULL,
           time_updated INTEGER NOT NULL,
           data TEXT NOT NULL,
           PRIMARY KEY (message_id, ordinal)
         );
         CREATE INDEX session_part_session_message_idx
           ON session_part (session_id, message_id, ordinal);",
    )
    .unwrap();

    let mut tail = Command::new(tt_bin())
        .args(["tail", "--source", "opencode", "--json"])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .env("OPENCODE_DB_PATH", &oc_db)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    // Give watcher a brief beat to attach WAL watches, then write a `running` call
    // and UPDATE it in place to `completed` with a nonzero exit and secret in command.
    std::thread::sleep(Duration::from_millis(350));
    let t0 = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    conn.execute(
        "INSERT INTO session_v2 (id, project_id, parent_id, slug, directory, title, version, agent, model, time_created, time_updated)
         VALUES ('ses_live', 'p1', NULL, 'oc-app', ?1, 'Live WAL', '2.4.0', 'build', NULL, ?2, ?2)",
        params![canon_repo.display().to_string(), t0],
    )
    .unwrap();
    let running_doc = serde_json::json!({
        "type": "tool",
        "id": "call_live_wal",
        "name": "shell",
        "state": {
            "status": "running",
            "input": { "command": "GH_TOKEN=ghp_1234567890abcdef1234567890abcdef1234 cargo test" },
            "metadata": {}
        },
        "time": { "created": t0, "ran": t0 }
    });
    conn.execute(
        "INSERT INTO session_part (message_id, session_id, ordinal, type, call_id, time_created, time_updated, data)
         VALUES ('msg_live', 'ses_live', 0, 'tool', 'call_live_wal', ?1, ?1, ?2)",
        params![t0, running_doc.to_string()],
    )
    .unwrap();

    std::thread::sleep(Duration::from_millis(350));
    let done_doc = serde_json::json!({
        "type": "tool",
        "id": "call_live_wal",
        "name": "shell",
        "state": {
            "status": "completed",
            "input": { "command": "GH_TOKEN=ghp_1234567890abcdef1234567890abcdef1234 cargo test" },
            "content": [{ "type": "text", "text": "panicked at src/main.rs:42\nExit code: 101" }],
            "metadata": { "status": "exited", "exit": 101 }
        },
        "time": { "created": t0, "ran": t0, "completed": t0 + 250 }
    });
    conn.execute(
        "UPDATE session_part SET time_updated = ?1, data = ?2 WHERE message_id = 'msg_live' AND ordinal = 0",
        params![t0 + 250, done_doc.to_string()],
    )
    .unwrap();
    conn.execute(
        "UPDATE session_v2 SET time_updated = ?1 WHERE id = 'ses_live'",
        params![t0 + 250],
    )
    .unwrap();

    // Wait briefly for instant kqueue WAL wake to settle, then inspect persisted event.
    std::thread::sleep(Duration::from_millis(450));
    let _ = tail.kill();
    let _ = tail.wait_with_output();

    let inspect = Command::new(tt_bin())
        .args(["inspect", "call_live_wal", "--json"])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .output()
        .unwrap();
    assert!(
        inspect.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&inspect.stderr)
    );
    let detail: Value = serde_json::from_slice(&inspect.stdout).unwrap();
    assert_eq!(detail["event"]["source_name"], "opencode");
    assert_eq!(detail["event"]["verdict"], "failed");
    assert_eq!(detail["event"]["exit_code"], 101);
    assert_eq!(detail["event"]["duration_ms"], 250);
    let cmd_text = detail["input"]["content"].as_str().unwrap();
    assert!(!cmd_text.contains("ghp_1234567890"));
    assert!(cmd_text.contains("[REDACTED:"));

    // Query project must contain exactly ONE row for `call_live_wal` (no Running duplicate!).
    let q = Command::new(tt_bin())
        .args([
            "query",
            "--project",
            canon_repo.to_str().unwrap(),
            "--source",
            "opencode",
            "--json",
        ])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .output()
        .unwrap();
    assert!(q.status.success());
    let qdoc: Value = serde_json::from_slice(&q.stdout).unwrap();
    assert_eq!(qdoc["events"].as_array().unwrap().len(), 1);
}

#[test]
fn hermes_live_wal_running_to_terminal_streams_and_inspects_cleanly() {
    use rusqlite::{Connection, params};
    use std::{fs, time::Duration};

    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let data = tmp.path().join("tt-data");
    let sock = tmp.path().join("tt.sock");
    let repo = tmp.path().join("hermes-app");
    fs::create_dir_all(repo.join(".git")).unwrap();
    fs::create_dir_all(&home).unwrap();
    let canon_repo = repo.canonicalize().unwrap();

    let hermes_db = tmp.path().join("state.db");
    let conn = Connection::open(&hermes_db).unwrap();
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         CREATE TABLE sessions (
           id TEXT PRIMARY KEY,
           source TEXT NOT NULL,
           model TEXT,
           model_config TEXT,
           parent_session_id TEXT,
           started_at REAL NOT NULL,
           title TEXT,
           cwd TEXT,
           git_branch TEXT,
           git_repo_root TEXT,
           profile_name TEXT
         );
         CREATE TABLE messages (
           id INTEGER PRIMARY KEY AUTOINCREMENT,
           session_id TEXT NOT NULL,
           role TEXT NOT NULL,
           content TEXT,
           tool_call_id TEXT,
           tool_calls TEXT,
           tool_name TEXT,
           timestamp REAL NOT NULL,
           finish_reason TEXT,
           effect_disposition TEXT
         );
         CREATE INDEX idx_messages_session_id ON messages(session_id, id);",
    )
    .unwrap();

    let mut tail = Command::new(tt_bin())
        .args(["tail", "--source", "hermes", "--json"])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .env("HERMES_DB_PATH", &hermes_db)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    // Give watcher a brief beat to attach WAL watches, then write an assistant
    // `tool_calls` row (`Running`), followed by its `role = 'tool'` failure row.
    std::thread::sleep(Duration::from_millis(350));
    let t0 = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs_f64();
    conn.execute(
        "INSERT INTO sessions (id, source, model, started_at, title, cwd, git_branch, profile_name)
         VALUES ('ses_hermes_live', 'cli', 'claude-sonnet-4-6', ?1, 'Live Hermes WAL', ?2, 'main', 'default')",
        params![t0, canon_repo.display().to_string()],
    )
    .unwrap();
    let tc_doc = serde_json::json!([{
        "id": "call_hermes_live_wal",
        "type": "function",
        "function": {
            "name": "terminal",
            "arguments": serde_json::json!({
                "command": "GH_TOKEN=ghp_1234567890abcdef1234567890abcdef1234 cargo test"
            }).to_string()
        }
    }]);
    conn.execute(
        "INSERT INTO messages (session_id, role, tool_calls, timestamp)
         VALUES ('ses_hermes_live', 'assistant', ?1, ?2)",
        params![tc_doc.to_string(), t0],
    )
    .unwrap();

    std::thread::sleep(Duration::from_millis(350));
    let res_doc = serde_json::json!({
        "output": "panicked at src/main.rs:42\nExit code: 101",
        "exit_code": 101
    });
    conn.execute(
        "INSERT INTO messages (session_id, role, content, tool_call_id, tool_name, timestamp)
         VALUES ('ses_hermes_live', 'tool', ?1, 'call_hermes_live_wal', 'terminal', ?2)",
        params![res_doc.to_string(), t0 + 0.35],
    )
    .unwrap();

    std::thread::sleep(Duration::from_millis(450));
    let _ = tail.kill();
    let _ = tail.wait_with_output();

    let inspect = Command::new(tt_bin())
        .args(["inspect", "call_hermes_live_wal", "--json"])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .output()
        .unwrap();
    assert!(
        inspect.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&inspect.stderr)
    );
    let detail: Value = serde_json::from_slice(&inspect.stdout).unwrap();
    assert_eq!(detail["event"]["source_name"], "hermes");
    assert_eq!(detail["event"]["verdict"], "failed");
    assert_eq!(detail["event"]["exit_code"], 101);
    assert_eq!(detail["event"]["duration_ms"], 350);
    let cmd_text = detail["input"]["content"].as_str().unwrap();
    assert!(!cmd_text.contains("ghp_1234567890"));
    assert!(cmd_text.contains("[REDACTED:"));

    // Query project must contain exactly ONE upserted row for `call_hermes_live_wal`.
    let q = Command::new(tt_bin())
        .args([
            "query",
            "--project",
            canon_repo.to_str().unwrap(),
            "--source",
            "hermes",
            "--json",
        ])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .output()
        .unwrap();
    assert!(q.status.success());
    let qdoc: Value = serde_json::from_slice(&q.stdout).unwrap();
    assert_eq!(qdoc["events"].as_array().unwrap().len(), 1);
}

#[test]
fn hermes_root_worktrees_match_main_repo_and_linked_worktree_without_leaking_siblings() {
    use rusqlite::{Connection, params};
    use std::{collections::HashSet, fs, time::Duration};

    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let data = tmp.path().join("tt-data");
    let sock = tmp.path().join("tt.sock");
    fs::create_dir_all(&home).unwrap();

    let main_repo = tmp.path().join("main-repo");
    let git_wt_lane = main_repo.join(".git/worktrees/lane-z");
    let git_wt_other = main_repo.join(".git/worktrees/other-z");
    fs::create_dir_all(&git_wt_lane).unwrap();
    fs::create_dir_all(&git_wt_other).unwrap();

    let wt_lane = tmp.path().join("wt-lane-z");
    fs::create_dir_all(wt_lane.join("src")).unwrap();
    fs::write(
        wt_lane.join(".git"),
        format!("gitdir: {}\n", git_wt_lane.display()),
    )
    .unwrap();

    let wt_other = tmp.path().join("wt-other-z");
    fs::create_dir_all(&wt_other).unwrap();
    fs::write(
        wt_other.join(".git"),
        format!("gitdir: {}\n", git_wt_other.display()),
    )
    .unwrap();

    let hermes_db = tmp.path().join("state.db");
    {
        let conn = Connection::open(&hermes_db).unwrap();
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             CREATE TABLE sessions (
               id TEXT PRIMARY KEY,
               source TEXT NOT NULL,
               model TEXT,
               model_config TEXT,
               parent_session_id TEXT,
               started_at REAL NOT NULL,
               title TEXT,
               cwd TEXT,
               git_branch TEXT,
               git_repo_root TEXT,
               profile_name TEXT
             );
             CREATE TABLE messages (
               id INTEGER PRIMARY KEY AUTOINCREMENT,
               session_id TEXT NOT NULL,
               role TEXT NOT NULL,
               content TEXT,
               tool_call_id TEXT,
               tool_calls TEXT,
               tool_name TEXT,
               timestamp REAL NOT NULL,
               effect_disposition TEXT
             );
             CREATE INDEX idx_messages_session_id ON messages(session_id, id);",
        )
        .unwrap();
        let t0 = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs_f64();
        let root_cfg = serde_json::json!({
            "_worktrees": [{ "path": wt_lane.display().to_string(), "subagent_id": "sub_z", "branch": "feat/lane-z" }]
        });
        conn.execute(
            "INSERT INTO sessions VALUES ('s_root','cli','sonnet',?1,NULL,?2,'Root',?3,'main',?3,'default')",
            params![root_cfg.to_string(), t0, main_repo.display().to_string()],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO sessions VALUES ('s_sub','subagent','sonnet','{\"_delegate_from\":\"s_root\",\"_subagent_id\":\"sub_z\"}','s_root',?1,'Sub',?2,'main',?2,'default')",
            params![t0 + 0.1, main_repo.display().to_string()],
        )
        .unwrap();
        let tc_root = serde_json::json!([{
            "id": "call_root_only",
            "type": "function",
            "function": { "name": "terminal", "arguments": "{\"command\":\"cargo check\"}" }
        }]);
        conn.execute(
            "INSERT INTO messages (session_id, role, tool_calls, timestamp) VALUES ('s_root','assistant',?1,?2)",
            params![tc_root.to_string(), t0 + 0.2],
        )
        .unwrap();
        let tc_sub = serde_json::json!([{
            "id": "call_sub_wt",
            "type": "function",
            "function": { "name": "terminal", "arguments": "{\"command\":\"git status\"}" }
        }]);
        conn.execute(
            "INSERT INTO messages (session_id, role, tool_calls, timestamp) VALUES ('s_sub','assistant',?1,?2)",
            params![tc_sub.to_string(), t0 + 0.3],
        )
        .unwrap();
    }

    let mut tail = Command::new(tt_bin())
        .args(["tail", "--source", "hermes", "--json"])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .env("HERMES_DB_PATH", &hermes_db)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    std::thread::sleep(Duration::from_millis(650));
    let _ = tail.kill();
    let _ = tail.wait_with_output();

    let query_ids = |dir: &std::path::Path| -> HashSet<String> {
        let out = Command::new(tt_bin())
            .args([
                "query",
                "--project",
                dir.to_str().unwrap(),
                "--source",
                "hermes",
                "--json",
            ])
            .env("HOME", &home)
            .env("TT_DATA_DIR", &data)
            .env("TT_SOCKET", &sock)
            .output()
            .unwrap();
        assert!(out.status.success());
        let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
        doc["events"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|e| e["call_id"].as_str().map(str::to_string))
            .collect()
    };

    // 1. Main repo sees BOTH root and delegated subagent worktree events.
    let main_ids = query_ids(&main_repo);
    assert!(
        main_ids.contains("call_root_only") && main_ids.contains("call_sub_wt"),
        "main repo must see root + subagent worktree events: {main_ids:?}"
    );

    // 2. Linked worktree (and its nested subdir!) sees ONLY its own subagent worktree event
    //    and MUST NOT leak `call_root_only` from main repo.
    for target in [wt_lane.as_path(), wt_lane.join("src").as_path()] {
        let wt_ids = query_ids(target);
        assert_eq!(
            wt_ids,
            HashSet::from(["call_sub_wt".to_string()]),
            "querying {} must match worktree event without leaking main-repo calls: {wt_ids:?}",
            target.display()
        );
    }

    // 3. Unrelated sibling worktree sees zero events (strict isolation).
    let other_ids = query_ids(&wt_other);
    assert!(
        other_ids.is_empty(),
        "unrelated manual worktree must stay isolated: {other_ids:?}"
    );
}

#[test]
fn pi_live_jsonl_running_to_terminal_edit_patch_codemode_fork_and_mcp_wrap() {
    use std::collections::HashSet;
    use std::fs;
    use std::io::Write;
    use std::time::Duration;

    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let data = tmp.path().join("data");
    let sock = tmp.path().join("run.sock");
    let repo = tmp.path().join("hyphenated-pi-repo");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(repo.join(".git")).unwrap();
    let canon_repo = fs::canonicalize(&repo).unwrap();

    let pi_agent_dir = home.join(".pi/agent");
    let pi_sessions_dir = pi_agent_dir.join("sessions/--hyphenated-pi-repo--");
    fs::create_dir_all(&pi_sessions_dir).unwrap();

    // 1. Live session file: starts with Running `edit` + `codemode` calls!
    let live_file = pi_sessions_dir.join("2026-12-13T12-00-00-000Z_pi-live-1.jsonl");
    let header = serde_json::json!({
        "type": "session",
        "version": 3,
        "id": "pi-live-1",
        "timestamp": "2026-12-13T12:00:00.000Z",
        "cwd": canon_repo.display().to_string()
    });
    let assistant = serde_json::json!({
        "type": "message",
        "id": "a1",
        "parentId": null,
        "timestamp": "2026-12-13T12:00:01.000Z",
        "message": {
            "role": "assistant",
            "provider": "anthropic",
            "model": "claude-sonnet-4-6",
            "timestamp": 1765627201000i64,
            "content": [
                {
                    "type": "toolCall",
                    "id": "pi_edit_1",
                    "name": "edit",
                    "arguments": {
                        "path": "src/lib.rs",
                        "edits": [{ "oldText": "let x = 1;", "newText": "let x = 2;" }]
                    }
                },
                {
                    "type": "toolCall",
                    "id": "pi_cm_1",
                    "name": "codemode",
                    "arguments": { "code": "await tools.mcp__docs__search({ query: 'pi' });" }
                }
            ]
        }
    });
    fs::write(&live_file, format!("{header}\n{assistant}\n")).unwrap();

    // 2. Forked session file: copied ancestor before header.timestamp MUST be skipped,
    //    while genuine new call after header.timestamp MUST be captured!
    let fork_file = pi_sessions_dir.join("2026-12-13T12-05-00-000Z_pi-fork-2.jsonl");
    let fork_header = serde_json::json!({
        "type": "session",
        "version": 3,
        "id": "pi-fork-2",
        "timestamp": "2026-12-13T12:05:00.000Z",
        "cwd": canon_repo.display().to_string(),
        "parentSession": live_file.display().to_string()
    });
    let copied_ancestor = serde_json::json!({
        "type": "message",
        "id": "anc1",
        "timestamp": "2026-12-13T12:00:01.000Z",
        "message": {
            "role": "assistant",
            "timestamp": 1765627201000i64,
            "content": [{ "type": "toolCall", "id": "pi_anc_should_skip", "name": "bash", "arguments": { "command": "echo ancestor" } }]
        }
    });
    let fork_new = serde_json::json!({
        "type": "message",
        "id": "fn1",
        "timestamp": "2026-12-13T12:05:01.000Z",
        "message": {
            "role": "bashExecution",
            "command": "cargo check",
            "output": "Finished dev",
            "exitCode": 0,
            "cancelled": false,
            "truncated": false,
            "timestamp": 1765627501000i64
        }
    });
    fs::write(
        &fork_file,
        format!("{fork_header}\n{copied_ancestor}\n{fork_new}\n"),
    )
    .unwrap();

    // Spawn live `tt tail --source pi --json`
    let mut tail = Command::new(tt_bin())
        .args(["tail", "--source", "pi", "--json"])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .env("PI_CODING_AGENT_DIR", &pi_agent_dir)
        .env_remove("PI_CODING_AGENT_SESSION_DIR")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    std::thread::sleep(Duration::from_millis(550));

    // Now append terminal toolResult entries to the live session file while `tt` is running!
    {
        let mut f = fs::OpenOptions::new()
            .append(true)
            .open(&live_file)
            .unwrap();
        let edit_res = serde_json::json!({
            "type": "message",
            "id": "r_edit",
            "parentId": "a1",
            "timestamp": "2026-12-13T12:00:02.000Z",
            "message": {
                "role": "toolResult",
                "toolCallId": "pi_edit_1",
                "toolName": "edit",
                "content": [{ "type": "text", "text": "Successfully replaced 1 block(s) in src/lib.rs." }],
                "details": {
                    "patch": "--- src/lib.rs\n+++ src/lib.rs\n@@ -12,3 +12,3 @@\n fn main() {\n-let x = 1;\n+let x = 2;\n }\n",
                    "firstChangedLine": 13
                },
                "isError": false,
                "durationMs": 19,
                "timestamp": 1765627202000i64
            }
        });
        let cm_res = serde_json::json!({
            "type": "message",
            "id": "r_cm",
            "parentId": "r_edit",
            "timestamp": "2026-12-13T12:00:03.000Z",
            "message": {
                "role": "toolResult",
                "toolCallId": "pi_cm_1",
                "toolName": "codemode",
                "content": [{ "type": "text", "text": "Script completed\nWall time 0.3 seconds\nOutput:\nok" }],
                "details": { "calls": [{ "id": "pi_cm_1/1", "name": "mcp__docs__search", "status": "ok", "durationMs": 45 }] },
                "nestedCalls": {
                    "complete": true,
                    "calls": [{ "id": "pi_cm_1/1", "name": "mcp__docs__search", "status": "ok", "arguments": { "query": "pi" }, "durationMs": 45 }]
                },
                "isError": false,
                "durationMs": 300,
                "timestamp": 1765627203000i64
            }
        });
        writeln!(f, "{edit_res}").unwrap();
        writeln!(f, "{cm_res}").unwrap();
        f.flush().unwrap();
    }

    std::thread::sleep(Duration::from_millis(650));
    let _ = tail.kill();
    let tail_out = tail.wait_with_output().unwrap();
    let tail_stdout = String::from_utf8_lossy(&tail_out.stdout);
    // Live stream must show Running before Completed upsert for `pi_edit_1`!
    assert!(
        tail_stdout.contains("\"call_id\":\"pi_edit_1\""),
        "live tail must stream pi_edit_1: {tail_stdout}"
    );

    // Query project scoped to hyphenated repo!
    let q = Command::new(tt_bin())
        .args([
            "query",
            "--project",
            canon_repo.to_str().unwrap(),
            "--source",
            "pi",
            "--json",
        ])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .output()
        .unwrap();
    assert!(q.status.success());
    let qdoc: Value = serde_json::from_slice(&q.stdout).unwrap();
    let evs = qdoc["events"].as_array().unwrap();
    let call_ids: HashSet<&str> = evs.iter().filter_map(|e| e["call_id"].as_str()).collect();
    assert!(
        call_ids.contains("pi_edit_1"),
        "missing pi_edit_1: {call_ids:?}"
    );
    assert!(
        call_ids.contains("pi_cm_1"),
        "missing pi_cm_1: {call_ids:?}"
    );
    assert!(
        call_ids.contains("pi_cm_1/1"),
        "missing unpacked codemode nested call: {call_ids:?}"
    );
    assert!(
        call_ids.contains("pi-bash:fn1"),
        "missing bashExecution from fork: {call_ids:?}"
    );
    assert!(
        !call_ids.contains("pi_anc_should_skip"),
        "fork replay guard MUST skip copied ancestor entries: {call_ids:?}"
    );
    assert_eq!(
        evs.len(),
        4,
        "no duplicate rows after Running -> Completed upsert"
    );

    // Inspect `pi_edit_1`: upgraded to real native `details.patch` with exact durationMs!
    let insp = Command::new(tt_bin())
        .args(["inspect", "pi_edit_1", "--json"])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .output()
        .unwrap();
    assert!(insp.status.success());
    let detail: Value = serde_json::from_slice(&insp.stdout).unwrap();
    assert_eq!(detail["event"]["verdict"], "ok");
    assert_eq!(detail["event"]["duration_ms"], 19);
    assert_eq!(detail["input"]["kind"], "diff");
    assert!(
        detail["input"]["content"]
            .as_str()
            .unwrap()
            .contains("@@ -12,3 +12,3 @@")
    );

    // Inspect nested codemode child `pi_cm_1/1`: linked via parent_call_id!
    let insp_child = Command::new(tt_bin())
        .args(["inspect", "pi_cm_1/1", "--json"])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .output()
        .unwrap();
    assert!(insp_child.status.success());
    let child_detail: Value = serde_json::from_slice(&insp_child.stdout).unwrap();
    assert_eq!(child_detail["event"]["parent_call_id"], "pi_cm_1");
    assert_eq!(child_detail["event"]["metadata"]["nested"], true);
    assert_eq!(child_detail["event"]["metadata"]["mcp_server"], "docs");

    // 3. Native Phase 1 `tt mcp-wrap` + `tt doctor` + `tt uninstall` round-trip on Pi `mcp.json`!
    let pi_mcp_path = pi_agent_dir.join("mcp.json");
    fs::write(
        &pi_mcp_path,
        serde_json::json!({
            "autoEnableCodemode": false,
            "mcpServers": {
                "localfs": {
                    "command": "npx",
                    "args": ["-y", "@modelcontextprotocol/server-filesystem", "."],
                    "exposure": "direct",
                    "env": { "LOG_LEVEL": "info" }
                },
                "remote": {
                    "url": "https://example.com/mcp"
                }
            }
        })
        .to_string(),
    )
    .unwrap();

    // Wrapping stdio server succeeds & preserves Pi-specific fields.
    let wrap_ok = Command::new(tt_bin())
        .args([
            "mcp-wrap",
            "--config",
            pi_mcp_path.to_str().unwrap(),
            "--server",
            "localfs",
            "--binary",
            "/usr/local/bin/tt",
        ])
        .env("HOME", &home)
        .env("PI_CODING_AGENT_DIR", &pi_agent_dir)
        .output()
        .unwrap();
    assert!(
        wrap_ok.status.success(),
        "tt mcp-wrap must wrap Pi stdio MCP server: {}",
        String::from_utf8_lossy(&wrap_ok.stderr)
    );

    // Wrapping HTTP server cleanly fails without corrupting mcp.json.
    let wrap_http = Command::new(tt_bin())
        .args([
            "mcp-wrap",
            "--config",
            pi_mcp_path.to_str().unwrap(),
            "--server",
            "remote",
            "--binary",
            "/usr/local/bin/tt",
        ])
        .env("HOME", &home)
        .env("PI_CODING_AGENT_DIR", &pi_agent_dir)
        .output()
        .unwrap();
    assert!(!wrap_http.status.success());

    // `tt doctor --json` sees 1/2 wrapped on Pi!
    let doc_wrapped = Command::new(tt_bin())
        .args(["doctor", "--json"])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .env("PI_CODING_AGENT_DIR", &pi_agent_dir)
        .env_remove("PI_CODING_AGENT_SESSION_DIR")
        .output()
        .unwrap();
    assert!(doc_wrapped.status.success());
    let rep_w: Value = serde_json::from_slice(&doc_wrapped.stdout).unwrap();
    assert!(
        rep_w["mcp_configs_found"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["label"] == "Pi" && c["servers_total"] == 2 && c["servers_wrapped"] == 1),
        "tt doctor should report 1/2 wrapped for Pi mcp.json: {rep_w}"
    );

    // `tt uninstall` cleanly restores Pi `mcp.json` and preserves every Pi-specific field!
    let uninst = Command::new(tt_bin())
        .args(["uninstall"])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .env("PI_CODING_AGENT_DIR", &pi_agent_dir)
        .output()
        .unwrap();
    assert!(uninst.status.success());

    let restored: Value = serde_json::from_str(&fs::read_to_string(&pi_mcp_path).unwrap()).unwrap();
    assert_eq!(restored["autoEnableCodemode"], false);
    assert_eq!(restored["mcpServers"]["localfs"]["command"], "npx");
    assert_eq!(restored["mcpServers"]["localfs"]["exposure"], "direct");
    assert_eq!(
        restored["mcpServers"]["localfs"]["env"]["LOG_LEVEL"],
        "info"
    );
    assert_eq!(
        restored["mcpServers"]["remote"]["url"],
        "https://example.com/mcp"
    );
}

#[cfg(feature = "web")]
fn auth_watch_web(child: &mut std::process::Child) -> (String, String) {
    use std::{
        io::{BufRead, BufReader, Read},
        net::TcpStream,
    };

    let stdout = child.stdout.take().unwrap();
    let mut reader = BufReader::new(stdout);
    let mut first_line = String::new();
    reader.read_line(&mut first_line).unwrap();
    let url = first_line
        .trim()
        .strip_prefix("Tell-Tail Web UI: ")
        .unwrap_or_else(|| panic!("unexpected watch --web output: {first_line:?}"));
    let stripped = url.strip_prefix("http://").unwrap();
    let (host, rest) = stripped.split_once('/').unwrap();
    let auth_path = format!("/{rest}");

    let mut s1 = TcpStream::connect(host).unwrap();
    write!(
        s1,
        "GET {auth_path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut resp1 = String::new();
    s1.read_to_string(&mut resp1).unwrap();
    assert!(
        resp1.starts_with("HTTP/1.1 200"),
        "expected 200 from /auth, got: {resp1}"
    );
    let cookie_val = resp1
        .lines()
        .find(|l| l.to_ascii_lowercase().starts_with("set-cookie:"))
        .expect("missing set-cookie header")
        .split(':')
        .nth(1)
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .trim()
        .to_string();

    (host.to_string(), cookie_val)
}

#[cfg(feature = "web")]
fn fetch_watch_web_query(host: &str, cookie_val: &str) -> Value {
    use std::{io::Read, net::TcpStream};

    let mut s2 = TcpStream::connect(host).unwrap();
    write!(
        s2,
        "GET /api/query HTTP/1.1\r\nHost: {host}\r\nCookie: {cookie_val}\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut resp2 = String::new();
    s2.read_to_string(&mut resp2).unwrap();
    assert!(
        resp2.starts_with("HTTP/1.1 200"),
        "expected 200 from /api/query, got: {resp2}"
    );
    let body = resp2
        .split_once("\r\n\r\n")
        .map(|(_, b)| b)
        .expect("missing HTTP body");
    serde_json::from_str(body).unwrap()
}

#[cfg(feature = "web")]
#[test]
fn watch_from_home_skips_log_crawl_and_defaults_to_all_projects() {
    use std::fs;

    let tmp = tempfile::tempdir().unwrap();
    let fake_home = tmp.path().join("home");
    let repo = fake_home.join("code/alpha");
    let data = tmp.path().join("data");
    let sock = tmp.path().join("tt.sock");
    fs::create_dir_all(&repo).unwrap();
    fs::create_dir_all(repo.join(".git")).unwrap();

    // Place decoy logs in `$HOME`, Apple Music bundle, and OneDrive CloudStorage paths.
    fs::write(fake_home.join("loose.log"), "ERROR home_loose_log\n").unwrap();
    fs::create_dir_all(fake_home.join("Music/Music/Music Library.musiclibrary")).unwrap();
    fs::write(
        fake_home.join("Music/Music/Music Library.musiclibrary/media.log"),
        "ERROR apple_music_log\n",
    )
    .unwrap();
    fs::create_dir_all(fake_home.join("Library/CloudStorage/OneDrive-Personal")).unwrap();
    fs::write(
        fake_home.join("Library/CloudStorage/OneDrive-Personal/sync.log"),
        "ERROR onedrive_sync_log\n",
    )
    .unwrap();

    // Seed one real event scoped to `code/alpha` via `tt wrap`.
    let wrap_out = Command::new(tt_bin())
        .args(["wrap", "--", "/bin/sh", "-c", "echo alpha_project_marker"])
        .current_dir(&repo)
        .env("HOME", &fake_home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .output()
        .unwrap();
    assert!(wrap_out.status.success());

    // Launch `tt . --web --from-start --no-agents` directly from `$HOME`.
    let mut child = Command::new(tt_bin())
        .args([".", "--web", "--from-start", "--no-agents"])
        .current_dir(&fake_home)
        .env("HOME", &fake_home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    let (host, cookie) = auth_watch_web(&mut child);
    let doc = fetch_watch_web_query(&host, &cookie);
    let _ = child.kill();
    let _ = child.wait();

    let events = doc["events"].as_array().unwrap();
    let summaries: Vec<&str> = events
        .iter()
        .filter_map(|e| e["summary"].as_str())
        .collect();
    assert!(
        !events.iter().any(|e| e["event_kind"] == "log_record"),
        "running `tt .` from $HOME must NOT crawl or ingest any .log files: {summaries:?}"
    );
    assert!(
        events.iter().any(|e| {
            e["source_kind"] == "process"
                && e["summary"]
                    .as_str()
                    .is_some_and(|s| s.contains("alpha_project_marker"))
        }),
        "running `tt .` from $HOME must default to All Projects and show events from other repos: {doc}"
    );
}

#[cfg(feature = "web")]
#[test]
fn watch_short_all_flag_skips_cwd_log_crawl_and_honors_explicit_add() {
    use std::{fs, time::Duration};

    let tmp = tempfile::tempdir().unwrap();
    let fake_home = tmp.path().join("home");
    let repo_a = fake_home.join("code/repo-a");
    let repo_b = fake_home.join("code/repo-b");
    let data = tmp.path().join("data");
    let sock = tmp.path().join("tt.sock");
    fs::create_dir_all(repo_a.join(".git")).unwrap();
    fs::create_dir_all(repo_b.join(".git")).unwrap();

    // `app.log` sits in cwd (`repo-a`) and MUST NOT be auto-crawled in `-a` / `--all` mode,
    // while `explicit.log` passed via `--add` MUST still be watched.
    fs::write(repo_a.join("app.log"), "ERROR repo_a_auto_log\n").unwrap();
    let explicit_log = repo_a.join("explicit.log");
    fs::write(&explicit_log, "ERROR explicit_added_log\n").unwrap();

    // Seed an event in a different repo (`repo-b`) to confirm `-a` shows all projects.
    let wrap_out = Command::new(tt_bin())
        .args(["wrap", "--", "/bin/sh", "-c", "echo repo_b_marker"])
        .current_dir(&repo_b)
        .env("HOME", &fake_home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .output()
        .unwrap();
    assert!(wrap_out.status.success());

    // 1. `tt -a --add explicit.log --web --from-start --no-agents` from `repo-a`
    let mut child = Command::new(tt_bin())
        .args([
            "-a",
            "--add",
            explicit_log.to_str().unwrap(),
            "--web",
            "--from-start",
            "--no-agents",
        ])
        .current_dir(&repo_a)
        .env("HOME", &fake_home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    let (host, cookie) = auth_watch_web(&mut child);
    let mut doc = fetch_watch_web_query(&host, &cookie);
    for _ in 0..40 {
        if doc["events"].as_array().is_some_and(|evs| {
            evs.iter().any(|e| {
                e["summary"]
                    .as_str()
                    .is_some_and(|s| s.contains("explicit_added_log"))
            })
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
        doc = fetch_watch_web_query(&host, &cookie);
    }
    let _ = child.kill();
    let _ = child.wait();

    let events = doc["events"].as_array().unwrap();
    let summaries: Vec<&str> = events
        .iter()
        .filter_map(|e| e["summary"].as_str())
        .collect();
    assert!(
        summaries.iter().any(|s| s.contains("explicit_added_log")),
        "`tt -a --add <file>` must still ingest explicitly added log files: {summaries:?}"
    );
    assert!(
        !summaries.iter().any(|s| s.contains("repo_a_auto_log")),
        "`tt -a` must NOT auto-crawl cwd `.log` files: {summaries:?}"
    );
    assert!(
        events.iter().any(|e| {
            e["source_kind"] == "process"
                && e["summary"]
                    .as_str()
                    .is_some_and(|s| s.contains("repo_b_marker"))
        }),
        "`tt -a` must include events from other repos: {doc}"
    );

    // 2. `tt --all --web --from-start --no-agents` (visible alias) also skips cwd logs.
    let data2 = tmp.path().join("data2");
    let sock2 = tmp.path().join("tt2.sock");
    let mut child2 = Command::new(tt_bin())
        .args(["--all", "--web", "--from-start", "--no-agents"])
        .current_dir(&repo_a)
        .env("HOME", &fake_home)
        .env("TT_DATA_DIR", &data2)
        .env("TT_SOCKET", &sock2)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    let (host2, cookie2) = auth_watch_web(&mut child2);
    let doc2 = fetch_watch_web_query(&host2, &cookie2);
    let _ = child2.kill();
    let _ = child2.wait();

    let events2 = doc2["events"].as_array().unwrap();
    assert!(
        !events2.iter().any(|e| e["event_kind"] == "log_record"),
        "`tt --all` must NOT auto-crawl cwd `.log` files: {doc2}"
    );
}

#[cfg(feature = "web")]
#[test]
fn teardown_regressions_tcc_dirs_add_scoping_dir_reject_subcommand_hint_and_web_theme() {
    use std::{fs, io::Read, net::TcpStream, time::Duration};

    let tmp = tempfile::tempdir().unwrap();
    let fake_home = tmp.path().join("home");
    let docs_dir = fake_home.join("Documents");
    let onedrive_dir = fake_home.join("Library/CloudStorage/OneDrive-Personal");
    let repo_a = fake_home.join("code/repo-a");
    fs::create_dir_all(&docs_dir).unwrap();
    fs::create_dir_all(&onedrive_dir).unwrap();
    fs::create_dir_all(repo_a.join(".git")).unwrap();
    fs::write(docs_dir.join("notes.log"), "ERROR docs_tcc_canary\n").unwrap();
    fs::write(
        onedrive_dir.join("sync.log"),
        "ERROR onedrive_nested_canary\n",
    )
    .unwrap();

    // 1. Running `tt .` inside ~/Documents or ~/Library/CloudStorage/OneDrive-Personal skips log crawling.
    for (tag, dir) in [("docs", &docs_dir), ("onedrive", &onedrive_dir)] {
        let data = tmp.path().join(format!("data_{tag}"));
        let sock = tmp.path().join(format!("sock_{tag}.sock"));
        let mut child = Command::new(tt_bin())
            .args([".", "--web", "--from-start", "--no-agents"])
            .current_dir(dir)
            .env("HOME", &fake_home)
            .env("TT_DATA_DIR", &data)
            .env("TT_SOCKET", &sock)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let (host, cookie) = auth_watch_web(&mut child);
        let doc = fetch_watch_web_query(&host, &cookie);
        let _ = child.kill();
        let _ = child.wait();
        assert!(
            !doc["events"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["event_kind"] == "log_record"),
            "running `tt .` in {tag} must never crawl or ingest logs: {doc}"
        );
    }

    // 2. `tt -a --add /outside.log` from inside `repo-a` must NOT misattribute outside.log to repo-a!
    let outside_log = tmp.path().join("outside.log");
    fs::write(&outside_log, "ERROR outside_nginx_502\n").unwrap();
    let data_add = tmp.path().join("data_add");
    let sock_add = tmp.path().join("sock_add.sock");
    let mut child = Command::new(tt_bin())
        .args([
            "-a",
            "--add",
            outside_log.to_str().unwrap(),
            "--web",
            "--from-start",
            "--no-agents",
        ])
        .current_dir(&repo_a)
        .env("HOME", &fake_home)
        .env("TT_DATA_DIR", &data_add)
        .env("TT_SOCKET", &sock_add)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let (host, cookie) = auth_watch_web(&mut child);
    let mut doc = fetch_watch_web_query(&host, &cookie);
    for _ in 0..40 {
        if doc["events"].as_array().is_some_and(|evs| {
            evs.iter().any(|e| {
                e["summary"]
                    .as_str()
                    .is_some_and(|s| s.contains("outside_nginx_502"))
            })
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
        doc = fetch_watch_web_query(&host, &cookie);
    }
    let _ = child.kill();
    let _ = child.wait();
    assert!(
        doc["events"].as_array().unwrap().iter().any(|e| {
            e["summary"]
                .as_str()
                .is_some_and(|s| s.contains("outside_nginx_502"))
        }),
        "outside.log must appear in all-projects view: {doc}"
    );
    let scoped_q = Command::new(tt_bin())
        .args(["query", "--project", repo_a.to_str().unwrap(), "--json"])
        .env("HOME", &fake_home)
        .env("TT_DATA_DIR", &data_add)
        .env("TT_SOCKET", &sock_add)
        .output()
        .unwrap();
    assert!(scoped_q.status.success());
    let scoped_txt = String::from_utf8_lossy(&scoped_q.stdout);
    assert!(
        !scoped_txt.contains("outside_nginx_502"),
        "`tt -a --add <outside>` must not pollute repo-a project queries: {scoped_txt}"
    );

    // 3. `--add <directory>` must fail fast with a clear error instead of spawning a dead watcher.
    let bad_add = Command::new(tt_bin())
        .args(["-a", "--add", repo_a.to_str().unwrap(), "--web"])
        .current_dir(&repo_a)
        .env("HOME", &fake_home)
        .output()
        .unwrap();
    assert!(!bad_add.status.success());
    let bad_add_err = String::from_utf8_lossy(&bad_add.stderr);
    assert!(
        bad_add_err.contains("--add expects a file path, got directory"),
        "expected directory rejection for --add, got: {bad_add_err}"
    );

    // 4. `tt --theme light demo` must give an actionable subcommand ordering hint.
    let bad_order = Command::new(tt_bin())
        .args(["--theme", "light", "demo"])
        .current_dir(&repo_a)
        .env("HOME", &fake_home)
        .output()
        .unwrap();
    assert!(!bad_order.status.success());
    let bad_order_err = String::from_utf8_lossy(&bad_order.stderr);
    assert!(
        bad_order_err.contains("'demo' is a subcommand, not a watch target"),
        "expected subcommand ordering hint, got: {bad_order_err}"
    );

    // 5. `tt demo --theme light --web` exposes `"default_theme": "light"` via `/api/health`.
    let mut demo_web = Command::new(tt_bin())
        .args(["demo", "--theme", "light", "--web"])
        .env("HOME", &fake_home)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let stdout = demo_web.stdout.take().unwrap();
    let mut reader = std::io::BufReader::new(stdout);
    let mut first_line = String::new();
    std::io::BufRead::read_line(&mut reader, &mut first_line).unwrap();
    let url = first_line
        .trim()
        .strip_prefix("Tell-Tail Demo Web UI: ")
        .unwrap_or_else(|| panic!("unexpected demo --web output: {first_line:?}"));
    let (host_d, rest_d) = url
        .strip_prefix("http://")
        .unwrap()
        .split_once('/')
        .unwrap();
    let mut s1 = TcpStream::connect(host_d).unwrap();
    write!(
        s1,
        "GET /{rest_d} HTTP/1.1\r\nHost: {host_d}\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut r1 = String::new();
    s1.read_to_string(&mut r1).unwrap();
    let cookie_d = r1
        .lines()
        .find(|l| l.to_ascii_lowercase().starts_with("set-cookie:"))
        .unwrap()
        .split(':')
        .nth(1)
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .trim()
        .to_string();
    let mut s2 = TcpStream::connect(host_d).unwrap();
    write!(
        s2,
        "GET /api/health HTTP/1.1\r\nHost: {host_d}\r\nCookie: {cookie_d}\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut r2 = String::new();
    s2.read_to_string(&mut r2).unwrap();
    let _ = demo_web.kill();
    let _ = demo_web.wait();
    let health: Value = serde_json::from_str(r2.split_once("\r\n\r\n").unwrap().1).unwrap();
    assert_eq!(health["default_theme"], "light");

    // 6. Scoped `tt . --add /outside.log` MUST show the explicitly added file in scoped `/api/query`.
    let scoped_out_log = tmp.path().join("scoped_outside.log");
    fs::write(&scoped_out_log, "ERROR scoped_outside_visible_canary\n").unwrap();
    let data_so = tmp.path().join("data_scoped_out");
    let sock_so = tmp.path().join("sock_scoped_out.sock");
    let mut child_so = Command::new(tt_bin())
        .args([
            ".",
            "--no-logs",
            "--add",
            scoped_out_log.to_str().unwrap(),
            "--web",
            "--from-start",
            "--no-agents",
        ])
        .current_dir(&repo_a)
        .env("HOME", &fake_home)
        .env("TT_DATA_DIR", &data_so)
        .env("TT_SOCKET", &sock_so)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let (host_so, cookie_so) = auth_watch_web(&mut child_so);
    let mut doc_so = fetch_watch_web_query(&host_so, &cookie_so);
    for _ in 0..40 {
        if doc_so["events"].as_array().is_some_and(|evs| {
            evs.iter().any(|e| {
                e["summary"]
                    .as_str()
                    .is_some_and(|s| s.contains("scoped_outside_visible_canary"))
            })
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
        doc_so = fetch_watch_web_query(&host_so, &cookie_so);
    }
    let _ = child_so.kill();
    let _ = child_so.wait();
    assert!(
        doc_so["events"].as_array().unwrap().iter().any(|e| {
            e["summary"]
                .as_str()
                .is_some_and(|s| s.contains("scoped_outside_visible_canary"))
        }),
        "scoped `tt . --add /outside.log` must surface the added file in scoped view: {doc_so}"
    );

    // 7. Scoped `tt . --no-logs --add future.log` (bare relative filename created after startup)
    //    MUST surface in scoped `/api/query`.
    let data_fut = tmp.path().join("data_future");
    let sock_fut = tmp.path().join("sock_future.sock");
    let mut child_fut = Command::new(tt_bin())
        .args([
            ".",
            "--no-logs",
            "--add",
            "future_bare.log",
            "--web",
            "--from-start",
            "--no-agents",
        ])
        .current_dir(&repo_a)
        .env("HOME", &fake_home)
        .env("TT_DATA_DIR", &data_fut)
        .env("TT_SOCKET", &sock_fut)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let (host_fut, cookie_fut) = auth_watch_web(&mut child_fut);
    std::thread::sleep(Duration::from_millis(120));
    fs::write(
        repo_a.join("future_bare.log"),
        "ERROR bare_future_visible_canary\n",
    )
    .unwrap();
    let mut doc_fut = fetch_watch_web_query(&host_fut, &cookie_fut);
    for _ in 0..40 {
        if doc_fut["events"].as_array().is_some_and(|evs| {
            evs.iter().any(|e| {
                e["summary"]
                    .as_str()
                    .is_some_and(|s| s.contains("bare_future_visible_canary"))
            })
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
        doc_fut = fetch_watch_web_query(&host_fut, &cookie_fut);
    }
    let _ = child_fut.kill();
    let _ = child_fut.wait();
    assert!(
        doc_fut["events"].as_array().unwrap().iter().any(|e| {
            e["summary"]
                .as_str()
                .is_some_and(|s| s.contains("bare_future_visible_canary"))
        }),
        "scoped `tt . --no-logs --add future_bare.log` must surface once created: {doc_fut}"
    );
}

#[test]
fn agent_query_around_kind_self_noise_freshness_and_bounded_inspect_work_end_to_end() {
    use std::time::Duration;
    use tell_tail::{
        event::{BlobKind, EventKind, HostStatus, NewEvent, RawBlob, Severity, SourceKind, now_ms},
        scope::ProjectScope,
        store::Store,
    };

    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let repo = tmp.path().join("repo");
    let other_repo = tmp.path().join("other-repo");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(repo.join(".git")).unwrap();
    std::fs::create_dir_all(other_repo.join(".git")).unwrap();
    let canon_repo = repo.canonicalize().unwrap();
    let canon_other = other_repo.canonicalize().unwrap();
    let repo_pid = ProjectScope::from_cwd(&canon_repo).primary_id().unwrap();
    let other_pid = ProjectScope::from_cwd(&canon_other).primary_id().unwrap();

    let data = tmp.path().join("data");
    let sock = tmp.path().join("tt.sock");

    // 1. `--around` on a fresh machine fails cleanly with NotFound and creates 0 files.
    let fresh_around = Command::new(tt_bin())
        .args(["query", "--around", "1", "--json"])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .output()
        .unwrap();
    assert!(!fresh_around.status.success());
    assert!(!data.exists(), "--around on fresh dir must create 0 files");

    // 2. Seed realistic cross-layer events directly into SQLite WAL.
    let store = Store::open(data.join("events.sqlite3")).unwrap();
    let t0 = now_ms() - 60_000;

    let anchor = store
        .ingest(NewEvent {
            ts_ms: t0,
            project_id: Some(repo_pid.clone()),
            source_kind: SourceKind::Agent,
            source_name: "codex".into(),
            session_id: Some("sess_codex".into()),
            call_id: Some("call_anchor".into()),
            parent_call_id: None,
            event_kind: EventKind::ToolCall,
            tool_name: Some("exec_command".into()),
            host_status: Some(HostStatus::Completed),
            tool_error: Some(true),
            exit_code: Some(101),
            duration_ms: Some(900),
            severity: None,
            summary: "exec_command: cargo test checkout_timeout (exit 101)".into(),
            input: Some(RawBlob::new(
                BlobKind::Command,
                "cargo test checkout_timeout",
            )),
            output: Some(RawBlob::new(
                BlobKind::Output,
                "assertion failed: left 504 != right 200",
            )),
            metadata: None,
        })
        .unwrap();

    let big_stack = format!(
        "HEADER: POST /checkout 日本語 🚀\n{}FINAL_CAUSE: ECONNREFUSED 127.0.0.1:5432 at src/db.rs:88\n",
        "    at middleware::trace (src/http.rs:42)\n".repeat(300)
    );
    let api_err = store
        .ingest(NewEvent {
            ts_ms: t0 + 1_500,
            project_id: Some(repo_pid.clone()),
            source_kind: SourceKind::Log,
            source_name: "api.log".into(),
            session_id: None,
            call_id: None,
            parent_call_id: None,
            event_kind: EventKind::LogRecord,
            tool_name: None,
            host_status: None,
            tool_error: None,
            exit_code: None,
            duration_ms: None,
            severity: Some(Severity::Error),
            summary: "ERROR POST /checkout 504 ECONNREFUSED".into(),
            input: None,
            output: Some(RawBlob::new(BlobKind::Stacktrace, big_stack)),
            metadata: None,
        })
        .unwrap();

    let claude_ok = store
        .ingest(NewEvent {
            ts_ms: t0 + 2_000,
            project_id: Some(repo_pid.clone()),
            source_kind: SourceKind::Agent,
            source_name: "claude-code".into(),
            session_id: Some("sess_claude".into()),
            call_id: Some("call_claude_1".into()),
            parent_call_id: None,
            event_kind: EventKind::ToolCall,
            tool_name: Some("Bash".into()),
            host_status: Some(HostStatus::Completed),
            tool_error: Some(false),
            exit_code: Some(0),
            duration_ms: Some(40),
            severity: None,
            summary: "Bash: git status".into(),
            input: Some(RawBlob::new(BlobKind::Command, "git status")),
            output: Some(RawBlob::new(BlobKind::Output, "nothing to commit")),
            metadata: None,
        })
        .unwrap();

    // Global/Desktop unscoped MCP failure (`project_id = None`) within window!
    let mcp_err = store
        .ingest(NewEvent {
            ts_ms: t0 + 3_000,
            project_id: None,
            source_kind: SourceKind::Mcp,
            source_name: "github".into(),
            session_id: Some("mcp_gh_1".into()),
            call_id: Some("rpc:1".into()),
            parent_call_id: None,
            event_kind: EventKind::McpRpc,
            tool_name: Some("github.create_pr".into()),
            host_status: Some(HostStatus::Completed),
            tool_error: Some(true),
            exit_code: None,
            duration_ms: Some(220),
            severity: None,
            summary: "github.create_pr — 403 forbidden".into(),
            input: Some(RawBlob::new(
                BlobKind::Json,
                r#"{"repo":"zuchka/tell-tail"}"#,
            )),
            output: Some(RawBlob::new(BlobKind::Output, "403 missing scope")),
            metadata: None,
        })
        .unwrap();

    // Unrelated repo event within the same timestamp window (must stay isolated!)
    let other_ev = store
        .ingest(NewEvent {
            ts_ms: t0 + 4_000,
            project_id: Some(other_pid),
            source_kind: SourceKind::Log,
            source_name: "other.log".into(),
            session_id: None,
            call_id: None,
            parent_call_id: None,
            event_kind: EventKind::LogRecord,
            tool_name: None,
            host_status: None,
            tool_error: None,
            exit_code: None,
            duration_ms: None,
            severity: Some(Severity::Error),
            summary: "ERROR unrelated project failure".into(),
            input: None,
            output: None,
            metadata: None,
        })
        .unwrap();

    // Self-inspection `tt query` call echoing ECONNREFUSED in its stdout blob!
    let self_call = store
        .ingest(NewEvent {
            ts_ms: t0 + 5_000,
            project_id: Some(repo_pid.clone()),
            source_kind: SourceKind::Agent,
            source_name: "claude-code".into(),
            session_id: Some("sess_claude".into()),
            call_id: Some("call_self_1".into()),
            parent_call_id: None,
            event_kind: EventKind::ToolCall,
            tool_name: Some("Bash".into()),
            host_status: Some(HostStatus::Completed),
            tool_error: Some(false),
            exit_code: Some(0),
            duration_ms: Some(18),
            severity: None,
            summary: "Bash: tt query --text ECONNREFUSED --json".into(),
            input: Some(RawBlob::new(
                BlobKind::Command,
                "tt query --text ECONNREFUSED --json",
            )),
            output: Some(RawBlob::new(
                BlobKind::Output,
                r#"{"events":[{"summary":"ERROR POST /checkout 504 ECONNREFUSED"}]}"#,
            )),
            metadata: None,
        })
        .unwrap();

    // Out-of-window log event (+90s after anchor)
    let far_ev = store
        .ingest(NewEvent {
            ts_ms: t0 + 90_000,
            project_id: Some(repo_pid),
            source_kind: SourceKind::Log,
            source_name: "api.log".into(),
            session_id: None,
            call_id: None,
            parent_call_id: None,
            event_kind: EventKind::LogRecord,
            tool_name: None,
            host_status: None,
            tool_error: None,
            exit_code: None,
            duration_ms: None,
            severity: Some(Severity::Error),
            summary: "ERROR much later unrelated timeout".into(),
            input: None,
            output: None,
            metadata: None,
        })
        .unwrap();
    drop(store);

    // 3. `--around #<anchor> --window 15s --project <repo> --json`:
    //    connects anchor + api.log + claude + global MCP, excluding other_repo, far_ev, and self_call.
    let around_out = Command::new(tt_bin())
        .args([
            "query",
            "--project",
            canon_repo.to_str().unwrap(),
            "--around",
            &format!("#{}", anchor.seq),
            "--window",
            "15s",
            "--json",
        ])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .output()
        .unwrap();
    assert!(
        around_out.status.success(),
        "tt query --around failed: {}",
        String::from_utf8_lossy(&around_out.stderr)
    );
    let around_raw = String::from_utf8(around_out.stdout).unwrap();
    // Non-TTY `--json` is compact single-line JSON with null optionals omitted.
    assert_eq!(
        around_raw.lines().count(),
        1,
        "expected compact single-line JSON"
    );
    assert!(
        !around_raw.contains(":null"),
        "optional None fields must be omitted in JSON: {around_raw}"
    );
    let around_doc: Value = serde_json::from_str(&around_raw).unwrap();
    assert_eq!(around_doc["anchor_seq"], anchor.seq);
    assert_eq!(around_doc["store"]["db_exists"], true);
    assert_eq!(around_doc["store"]["daemon_running"], false);
    assert_eq!(around_doc["store"]["latest_seq"], far_ev.seq);
    assert!(around_doc["store"]["latest_received_ms"].is_i64());
    assert!(around_doc["store"]["latest_age_ms"].is_i64());

    let around_seqs: Vec<u64> = around_doc["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["seq"].as_u64().unwrap())
        .collect();
    assert_eq!(
        around_seqs,
        vec![mcp_err.seq, claude_ok.seq, api_err.seq, anchor.seq],
        "expected cross-layer window without other_repo, far_ev, or self_call"
    );
    assert!(!around_seqs.contains(&other_ev.seq));
    assert!(!around_seqs.contains(&far_ev.seq));
    assert!(!around_seqs.contains(&self_call.seq));

    // 4. `--kind log,mcp --failed --project <repo>` pulls external failures only (no agent echo!).
    let ext_out = Command::new(tt_bin())
        .args([
            "query",
            "--project",
            canon_repo.to_str().unwrap(),
            "--kind",
            "log,mcp",
            "--failed",
            "--json",
        ])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .output()
        .unwrap();
    assert!(ext_out.status.success());
    let ext_doc: Value = serde_json::from_slice(&ext_out.stdout).unwrap();
    let ext_seqs: Vec<u64> = ext_doc["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["seq"].as_u64().unwrap())
        .collect();
    assert_eq!(ext_seqs, vec![far_ev.seq, mcp_err.seq, api_err.seq]);

    // 5. `--exclude-source`, `--session`, and `--after-seq` filters
    let excl_out = Command::new(tt_bin())
        .args([
            "query",
            "--project",
            canon_repo.to_str().unwrap(),
            "--exclude-source",
            "codex,claude-code",
            "--json",
        ])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .output()
        .unwrap();
    assert!(excl_out.status.success());
    let excl_doc: Value = serde_json::from_slice(&excl_out.stdout).unwrap();
    assert!(
        excl_doc["events"]
            .as_array()
            .unwrap()
            .iter()
            .all(|e| !matches!(e["source_name"].as_str(), Some("codex" | "claude-code")))
    );

    let sess_out = Command::new(tt_bin())
        .args(["query", "--session", "sess_claude", "--json"])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .output()
        .unwrap();
    assert!(sess_out.status.success());
    let sess_doc: Value = serde_json::from_slice(&sess_out.stdout).unwrap();
    let sess_seqs: Vec<u64> = sess_doc["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["seq"].as_u64().unwrap())
        .collect();
    assert_eq!(sess_seqs, vec![claude_ok.seq]);

    let after_out = Command::new(tt_bin())
        .args(["query", "--after-seq", &self_call.seq.to_string(), "--json"])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .output()
        .unwrap();
    assert!(after_out.status.success());
    let after_doc: Value = serde_json::from_slice(&after_out.stdout).unwrap();
    let after_seqs: Vec<u64> = after_doc["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["seq"].as_u64().unwrap())
        .collect();
    assert_eq!(after_seqs, vec![far_ev.seq]);

    // 6. Recursive FTS5 self-noise suppression vs `--include-self`
    let fts_clean = Command::new(tt_bin())
        .args(["query", "--text", "ECONNREFUSED", "--json"])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .output()
        .unwrap();
    assert!(fts_clean.status.success());
    let fts_clean_doc: Value = serde_json::from_slice(&fts_clean.stdout).unwrap();
    let clean_seqs: Vec<u64> = fts_clean_doc["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["seq"].as_u64().unwrap())
        .collect();
    assert_eq!(clean_seqs, vec![api_err.seq]);

    let fts_all = Command::new(tt_bin())
        .args([
            "query",
            "--text",
            "ECONNREFUSED",
            "--include-self",
            "--json",
        ])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .output()
        .unwrap();
    assert!(fts_all.status.success());
    let fts_all_doc: Value = serde_json::from_slice(&fts_all.stdout).unwrap();
    let all_seqs: Vec<u64> = fts_all_doc["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["seq"].as_u64().unwrap())
        .collect();
    assert_eq!(all_seqs, vec![self_call.seq, api_err.seq]);

    // 7. Token-bounded `tt inspect --max-bytes` preserves head + tail + UTF-8 cleanly
    let insp_out = Command::new(tt_bin())
        .args([
            "inspect",
            &format!("#{}", api_err.seq),
            "--max-bytes",
            "512",
            "--json",
        ])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .output()
        .unwrap();
    assert!(insp_out.status.success());
    let insp_raw = String::from_utf8(insp_out.stdout).unwrap();
    assert_eq!(
        insp_raw.lines().count(),
        1,
        "expected compact single-line inspect JSON"
    );
    let insp_doc: Value = serde_json::from_str(&insp_raw).unwrap();
    assert_eq!(insp_doc["output"]["truncated"], true);
    assert!(insp_doc["output"]["bytes_original"].as_u64().unwrap() > 10_000);
    let sliced = insp_doc["output"]["content"].as_str().unwrap();
    assert!(
        sliced.len() <= 512,
        "sliced length {} exceeded 512",
        sliced.len()
    );
    assert!(sliced.starts_with("HEADER: POST /checkout 日本語 🚀"));
    assert!(sliced.contains("FINAL_CAUSE: ECONNREFUSED 127.0.0.1:5432 at src/db.rs:88"));

    let bad_cap = Command::new(tt_bin())
        .args(["inspect", &api_err.seq.to_string(), "--max-bytes", "0"])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .output()
        .unwrap();
    assert!(!bad_cap.status.success());

    let bad_kind = Command::new(tt_bin())
        .args(["query", "--kind", "bogus"])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .output()
        .unwrap();
    assert!(!bad_kind.status.success());

    // 8. Live UDS daemon reports `store.daemon_running == true`, then `false` once stopped!
    let mut daemon = Command::new(tt_bin())
        .args(["tail", "--json"])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut live_seen = false;
    for _ in 0..40 {
        if sock.exists() {
            let live_q = Command::new(tt_bin())
                .args(["query", "--limit", "1", "--json"])
                .env("HOME", &home)
                .env("TT_DATA_DIR", &data)
                .env("TT_SOCKET", &sock)
                .output()
                .unwrap();
            if live_q.status.success() {
                let live_doc: Value = serde_json::from_slice(&live_q.stdout).unwrap();
                if live_doc["store"]["daemon_running"] == true {
                    live_seen = true;
                    break;
                }
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = daemon.kill();
    let _ = daemon.wait();
    assert!(
        live_seen,
        "live tt daemon must report store.daemon_running == true"
    );

    // Once the daemon exits, `tt query --json` must report `daemon_running == false` even if a stale socket path remains.
    let after_stop = Command::new(tt_bin())
        .args(["query", "--limit", "1", "--json"])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .output()
        .unwrap();
    assert!(after_stop.status.success());
    let after_stop_doc: Value = serde_json::from_slice(&after_stop.stdout).unwrap();
    assert_eq!(after_stop_doc["store"]["daemon_running"], false);
}

#[test]
fn teardown_round2_regressions_around_burst_after_seq_project_validation_and_self_noise_e2e() {
    use tell_tail::{
        event::{BlobKind, EventKind, HostStatus, NewEvent, RawBlob, Severity, SourceKind, now_ms},
        scope::ProjectScope,
        store::Store,
    };

    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let repo = tmp.path().join("repo");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(repo.join(".git")).unwrap();
    let file_in_repo = repo.join("README.txt");
    std::fs::write(&file_in_repo, "hello").unwrap();
    let canon_repo = repo.canonicalize().unwrap();
    let repo_pid = ProjectScope::from_cwd(&canon_repo).primary_id().unwrap();

    let data = tmp.path().join("data");
    let sock = tmp.path().join("tt.sock");
    let store = Store::open(data.join("events.sqlite3")).unwrap();
    let t0 = now_ms() - 40_000;

    // 1. Pre-anchor patch + anchor failure + 35 post-anchor log burst lines (Probe 1)
    let patch_ev = store
        .ingest(NewEvent {
            ts_ms: t0 - 2_000,
            project_id: Some(repo_pid.clone()),
            source_kind: SourceKind::Agent,
            source_name: "codex".into(),
            session_id: Some("s_burst".into()),
            call_id: Some("c_patch".into()),
            parent_call_id: None,
            event_kind: EventKind::ToolCall,
            tool_name: Some("apply_patch".into()),
            host_status: Some(HostStatus::Completed),
            tool_error: Some(false),
            exit_code: Some(0),
            duration_ms: Some(15),
            severity: None,
            summary: "apply_patch: src/checkout.rs".into(),
            input: Some(RawBlob::new(BlobKind::Diff, "--- a/x\n+++ b/x\n-1\n+2")),
            output: None,
            metadata: None,
        })
        .unwrap();

    let anchor_ev = store
        .ingest(NewEvent {
            ts_ms: t0,
            project_id: Some(repo_pid.clone()),
            source_kind: SourceKind::Agent,
            source_name: "codex".into(),
            session_id: Some("s_burst".into()),
            call_id: Some("c_fail".into()),
            parent_call_id: None,
            event_kind: EventKind::ToolCall,
            tool_name: Some("exec_command".into()),
            host_status: Some(HostStatus::Completed),
            tool_error: Some(true),
            exit_code: Some(101),
            duration_ms: Some(300),
            severity: None,
            summary: "exec_command: cargo test (exit 101)".into(),
            input: Some(RawBlob::new(BlobKind::Command, "cargo test")),
            output: Some(RawBlob::new(BlobKind::Output, "FAILED")),
            metadata: None,
        })
        .unwrap();

    let mut burst_seqs = Vec::new();
    for i in 0..35 {
        let row = store
            .ingest(NewEvent {
                ts_ms: t0 + 300 + i * 100,
                project_id: Some(repo_pid.clone()),
                source_kind: SourceKind::Log,
                source_name: "api.log".into(),
                session_id: None,
                call_id: None,
                parent_call_id: None,
                event_kind: EventKind::LogRecord,
                tool_name: None,
                host_status: None,
                tool_error: None,
                exit_code: None,
                duration_ms: None,
                severity: Some(Severity::Info),
                summary: format!("INFO burst line {i}"),
                input: None,
                output: None,
                metadata: None,
            })
            .unwrap();
        burst_seqs.push(row.seq);
    }

    // 2. Repro B: Claude `Grep: tt query` (BlobKind::Json) MUST NOT be hidden!
    let grep_ev = store
        .ingest(NewEvent {
            ts_ms: t0 + 10_000,
            project_id: Some(repo_pid.clone()),
            source_kind: SourceKind::Agent,
            source_name: "claude-code".into(),
            session_id: Some("s_grep".into()),
            call_id: Some("c_grep".into()),
            parent_call_id: None,
            event_kind: EventKind::ToolCall,
            tool_name: Some("Grep".into()),
            host_status: Some(HostStatus::Completed),
            tool_error: Some(false),
            exit_code: None,
            duration_ms: Some(12),
            severity: None,
            summary: "Grep: tt query".into(),
            input: Some(RawBlob::new(BlobKind::Json, r#"{"pattern":"tt query"}"#)),
            output: Some(RawBlob::new(BlobKind::Output, "src/main.rs:42")),
            metadata: None,
        })
        .unwrap();

    // 3. Real canary error + Repro C (multiline Bash) + Repro E (Codex `bash -lc`) + Repro D (150 self-queries)
    let real_canary = store
        .ingest(NewEvent {
            ts_ms: t0 + 11_000,
            project_id: Some(repo_pid.clone()),
            source_kind: SourceKind::Log,
            source_name: "api.log".into(),
            session_id: None,
            call_id: None,
            parent_call_id: None,
            event_kind: EventKind::LogRecord,
            tool_name: None,
            host_status: None,
            tool_error: None,
            exit_code: None,
            duration_ms: None,
            severity: Some(Severity::Error),
            summary: "ERROR OTTERCANARY_999".into(),
            input: None,
            output: Some(RawBlob::new(
                BlobKind::Stacktrace,
                "OTTERCANARY_999 at db.rs:12",
            )),
            metadata: None,
        })
        .unwrap();

    for i in 0..150 {
        let (src, tool, cmd, sum) = match i % 3 {
            0 => (
                "claude-code",
                "Bash",
                "cd /tmp/repo\ntt query --text OTTERCANARY_999 --json",
                "Bash: cd /tmp/repo",
            ),
            1 => (
                "codex",
                "exec_command",
                "bash -lc tt query --text OTTERCANARY_999 --json",
                "exec_command: bash -lc tt query --text OTTERCANARY_999 --json",
            ),
            _ => (
                "claude-code",
                "Bash",
                "tt query --text OTTERCANARY_999 --json",
                "Bash: tt query --text OTTERCANARY_999 --json",
            ),
        };
        store
            .ingest(NewEvent {
                ts_ms: t0 + 12_000 + i,
                project_id: Some(repo_pid.clone()),
                source_kind: SourceKind::Agent,
                source_name: src.into(),
                session_id: Some("s_self".into()),
                call_id: Some(format!("c_self_{i}")),
                parent_call_id: None,
                event_kind: EventKind::ToolCall,
                tool_name: Some(tool.into()),
                host_status: Some(HostStatus::Completed),
                tool_error: Some(false),
                exit_code: Some(0),
                duration_ms: Some(10),
                severity: None,
                summary: sum.into(),
                input: Some(RawBlob::new(BlobKind::Command, cmd)),
                output: Some(RawBlob::new(
                    BlobKind::Output,
                    r#"{"events":[{"summary":"ERROR OTTERCANARY_999"}]}"#,
                )),
                metadata: None,
            })
            .unwrap();
    }
    drop(store);

    // Assert Probe 1: symmetric `--around` preserves anchor, pre-anchor patch, and immediate post-anchor lines!
    let around_out = Command::new(tt_bin())
        .args([
            "query",
            "--project",
            canon_repo.to_str().unwrap(),
            "--around",
            &anchor_ev.seq.to_string(),
            "--window",
            "15s",
            "--limit",
            "20",
            "--json",
        ])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .output()
        .unwrap();
    assert!(around_out.status.success());
    let around_doc: Value = serde_json::from_slice(&around_out.stdout).unwrap();
    let around_seqs: Vec<u64> = around_doc["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["seq"].as_u64().unwrap())
        .collect();
    assert_eq!(around_seqs.len(), 20);
    assert!(
        around_seqs.contains(&anchor_ev.seq),
        "anchor must survive burst"
    );
    assert!(
        around_seqs.contains(&patch_ev.seq),
        "pre-anchor patch must survive burst"
    );
    assert!(
        around_seqs.contains(&burst_seqs[0]),
        "immediate post-anchor log line must be included"
    );

    // Assert Repro A: `--after-seq` returns strictly ascending seqs (no skipped events!)
    let cursor_out = Command::new(tt_bin())
        .args([
            "query",
            "--after-seq",
            &anchor_ev.seq.to_string(),
            "--limit",
            "3",
            "--json",
        ])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .output()
        .unwrap();
    assert!(cursor_out.status.success());
    let cursor_doc: Value = serde_json::from_slice(&cursor_out.stdout).unwrap();
    let cursor_seqs: Vec<u64> = cursor_doc["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["seq"].as_u64().unwrap())
        .collect();
    assert_eq!(
        cursor_seqs,
        vec![burst_seqs[0], burst_seqs[1], burst_seqs[2]]
    );

    // Assert Repro B: `Grep: tt query` is visible by default!
    let grep_out = Command::new(tt_bin())
        .args(["query", "--session", "s_grep", "--json"])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .output()
        .unwrap();
    assert!(grep_out.status.success());
    let grep_doc: Value = serde_json::from_slice(&grep_out.stdout).unwrap();
    assert_eq!(grep_doc["count"], 1);
    assert_eq!(grep_doc["events"][0]["seq"], grep_ev.seq);

    // Assert Repros C, D, E: 150 multiline/Codex/standard self-queries + `--limit 1` finds ONLY real canary!
    let canary_out = Command::new(tt_bin())
        .args([
            "query",
            "--text",
            "OTTERCANARY_999",
            "--limit",
            "1",
            "--json",
        ])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .output()
        .unwrap();
    assert!(canary_out.status.success());
    let canary_doc: Value = serde_json::from_slice(&canary_out.stdout).unwrap();
    assert_eq!(canary_doc["count"], 1);
    assert_eq!(canary_doc["events"][0]["seq"], real_canary.seq);

    // Assert Probes 2 & B: nonexistent `--project` and regular-file `--project` fail loudly (never dump all repos!)
    let bad_dir = Command::new(tt_bin())
        .args([
            "query",
            "--project",
            tmp.path().join("does-not-exist").to_str().unwrap(),
            "--json",
        ])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .output()
        .unwrap();
    assert!(!bad_dir.status.success());

    let bad_file = Command::new(tt_bin())
        .args([
            "query",
            "--project",
            file_in_repo.to_str().unwrap(),
            "--json",
        ])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .output()
        .unwrap();
    assert!(!bad_file.status.success());

    // Assert Round-3 R1, R2, R3 + piped bash -lc & set -o pipefail end-to-end via `tt hook claude`
    let run_hook = |payload: Value| {
        let mut child = Command::new(tt_bin())
            .args(["hook", "claude"])
            .env("HOME", &home)
            .env("TT_DATA_DIR", &data)
            .env("TT_SOCKET", &sock)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        {
            use std::io::Write;
            let stdin = child.stdin.as_mut().unwrap();
            stdin.write_all(payload.to_string().as_bytes()).unwrap();
        }
        assert!(child.wait().unwrap().success());
    };

    // R1: Failed self-query MUST remain visible in `--failed`!
    run_hook(serde_json::json!({
        "hook_event_name": "PostToolUse",
        "session_id": "s_r3",
        "tool_name": "Bash",
        "tool_use_id": "tu_r1_fail",
        "cwd": canon_repo,
        "tool_input": {"command": "tt query --project ./nope --json"},
        "tool_response": {"stdout": "", "stderr": "tt: project path './nope' does not exist", "exitCode": 1}
    }));
    // R2: Side-effecting downstream pipe (`| xargs rm`) MUST remain visible!
    run_hook(serde_json::json!({
        "hook_event_name": "PostToolUse",
        "session_id": "s_r3",
        "tool_name": "Bash",
        "tool_use_id": "tu_r2_xargs",
        "cwd": canon_repo,
        "tool_input": {"command": "tt query --json | xargs rm"},
        "tool_response": {"stdout": "ok", "exitCode": 0}
    }));
    // R3: Output file redirect (`> /tmp/out.json`) MUST remain visible!
    run_hook(serde_json::json!({
        "hook_event_name": "PostToolUse",
        "session_id": "s_r3",
        "tool_name": "Bash",
        "tool_use_id": "tu_r3_redir",
        "cwd": canon_repo,
        "tool_input": {"command": "tt query --json > /tmp/out.json"},
        "tool_response": {"stdout": "", "exitCode": 0}
    }));
    // Read-only piped quoted `bash -lc` and `set -e -o pipefail` MUST be suppressed when OK!
    run_hook(serde_json::json!({
        "hook_event_name": "PostToolUse",
        "session_id": "s_r3",
        "tool_name": "Bash",
        "tool_use_id": "tu_r3_ok_pipe",
        "cwd": canon_repo,
        "tool_input": {"command": "bash -lc 'tt query --project . --json' | jq ."},
        "tool_response": {"stdout": "{}", "exitCode": 0}
    }));
    run_hook(serde_json::json!({
        "hook_event_name": "PostToolUse",
        "session_id": "s_r3",
        "tool_name": "Bash",
        "tool_use_id": "tu_r3_ok_seto",
        "cwd": canon_repo,
        "tool_input": {"command": "set -e -o pipefail\ntt query --failed --json 2>/dev/null"},
        "tool_response": {"stdout": "{}", "exitCode": 0}
    }));

    let r3_q = Command::new(tt_bin())
        .args(["query", "--session", "s_r3", "--json"])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .output()
        .unwrap();
    assert!(r3_q.status.success());
    let r3_doc: Value = serde_json::from_slice(&r3_q.stdout).unwrap();
    let r3_ids: std::collections::HashSet<&str> = r3_doc["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|e| e["call_id"].as_str())
        .collect();
    assert!(
        r3_ids.contains("tu_r1_fail"),
        "R1: failed self-query must stay visible: {r3_ids:?}"
    );
    assert!(
        r3_ids.contains("tu_r2_xargs"),
        "R2: pipe into xargs must stay visible: {r3_ids:?}"
    );
    assert!(
        r3_ids.contains("tu_r3_redir"),
        "R3: redirect to file must stay visible: {r3_ids:?}"
    );
    assert!(
        !r3_ids.contains("tu_r3_ok_pipe"),
        "piped quoted bash -lc | jq must be suppressed: {r3_ids:?}"
    );
    assert!(
        !r3_ids.contains("tu_r3_ok_seto"),
        "set -e -o pipefail + tt query must be suppressed: {r3_ids:?}"
    );

    let r1_failed = Command::new(tt_bin())
        .args(["query", "--session", "s_r3", "--failed", "--json"])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .output()
        .unwrap();
    assert!(r1_failed.status.success());
    let r1_doc: Value = serde_json::from_slice(&r1_failed.stdout).unwrap();
    assert_eq!(r1_doc["count"], 1);
    assert_eq!(r1_doc["events"][0]["call_id"], "tu_r1_fail");
}

#[cfg(unix)]
#[test]
fn e2e_mcp_proxy_sigterm_flushes_exit_event_and_leaves_no_ghost_running_row() {
    use std::io::{BufRead, BufReader, Write};
    use std::process::Stdio;

    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let data = tmp.path().join("data");
    let sock = data.join("run.sock");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&data).unwrap();

    // Fake stdio MCP server: answers `initialize`, then blocks sleeping until terminated.
    let mut child = Command::new(tt_bin())
        .args([
            "mcp-proxy",
            "--name",
            "sigterm-srv",
            "--",
            "/bin/sh",
            "-c",
            r#"read line; printf '{"jsonrpc":"2.0","id":1,"result":{"capabilities":{}}}\n'; exec sleep 30"#,
        ])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();

    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());

    writeln!(
        stdin,
        r#"{{"jsonrpc":"2.0","id":1,"method":"initialize","params":{{}}}}"#
    )
    .unwrap();
    stdin.flush().unwrap();

    let mut resp = String::new();
    stdout.read_line(&mut resp).unwrap();
    assert!(
        resp.contains(r#""id":1"#),
        "expected initialize reply, got: {resp}"
    );

    writeln!(
        stdin,
        r#"{{"jsonrpc":"2.0","method":"notifications/initialized"}}"#
    )
    .unwrap();
    stdin.flush().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(120));

    // Terminate proxy via SIGTERM just like desktop MCP hosts do on session shutdown.
    let pid = rustix::process::Pid::from_raw(child.id() as i32).unwrap();
    rustix::process::kill_process(pid, rustix::process::Signal::TERM).unwrap();
    let status = child.wait().unwrap();
    assert_eq!(status.code(), Some(143));

    let q = Command::new(tt_bin())
        .args(["query", "--source", "sigterm-srv", "--json"])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .output()
        .unwrap();
    assert!(q.status.success());
    let doc: Value = serde_json::from_slice(&q.stdout).unwrap();
    let events = doc["events"].as_array().unwrap();
    assert!(
        events.iter().all(|e| e["verdict"] != "running"),
        "SIGTERM must never leave a ghost running MCP lifecycle row: {events:#?}"
    );
    assert!(
        events.iter().any(|e| e["summary"]
            .as_str()
            .is_some_and(|s| s.contains("initialized (ready)"))),
        "expected initialized lifecycle event: {events:#?}"
    );
    assert!(
        events.iter().any(|e| {
            e["verdict"] == "cancelled"
                && e.get("exit_code").is_none()
                && e["summary"]
                    .as_str()
                    .is_some_and(|s| s.contains("stopped (signal exit 143)"))
        }),
        "expected cancelled SIGTERM exit lifecycle event without nonzero exit_code: {events:#?}"
    );

    // Normal desktop host SIGTERM teardown must NOT pollute `tt query --exit-nonzero`.
    let q_nz = Command::new(tt_bin())
        .args(["query", "--exit-nonzero", "--json"])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .output()
        .unwrap();
    assert!(q_nz.status.success());
    let nz_doc: Value = serde_json::from_slice(&q_nz.stdout).unwrap();
    assert_eq!(
        nz_doc["count"], 0,
        "clean SIGTERM MCP shutdown must not pollute --exit-nonzero: {nz_doc:#?}"
    );
}

#[cfg(unix)]
#[test]
fn e2e_note_link_subdir_create_with_260_memory_files_stays_under_nofile_256() {
    use std::process::Stdio;

    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let data = tmp.path().join("data");
    let sock = data.join("run.sock");
    let claude_projects = home.join(".claude/projects");
    let old_mem = claude_projects.join("-Users-demo-old/memory");
    std::fs::create_dir_all(&old_mem).unwrap();
    std::fs::create_dir_all(&data).unwrap();
    for i in 0..260 {
        std::fs::write(old_mem.join(format!("mem_{i:03}.md")), "note\n").unwrap();
    }

    // Run `tt tail` under stock macOS `ulimit -n 256`.
    let mut child = Command::new("/bin/sh")
        .args([
            "-c",
            &format!("ulimit -n 256; exec '{}' tail --json", tt_bin()),
        ])
        .env("HOME", &home)
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    // Wait for `run.sock` to come up (watchers active on `~/.claude/projects`).
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !sock.exists() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(sock.exists(), "tt tail daemon did not bind UDS socket");

    // Create a brand-new sibling Claude project directory (fires NOTE_LINK on `~/.claude/projects`)
    // and write a real session event inside it. If kqueue escalated recursively, the 260 `.md` files
    // would exhaust `ulimit -n 256` (`EMFILE`)!
    let new_proj = claude_projects.join("-Users-demo-new");
    std::fs::create_dir_all(&new_proj).unwrap();
    let sess_file = new_proj.join("sess-note-link.jsonl");
    let line = serde_json::json!({
        "type": "assistant",
        "sessionId": "sess-note-link",
        "cwd": tmp.path().display().to_string(),
        "timestamp": "2026-12-15T19:00:00Z",
        "message": {
            "role": "assistant",
            "content": [{
                "type": "tool_use",
                "id": "tu_note_link_1",
                "name": "Bash",
                "input": { "command": "echo survived_note_link_under_256" }
            }]
        }
    });
    std::fs::write(&sess_file, format!("{line}\n")).unwrap();

    // Poll `tt query` until the new session event is ingested cleanly under `ulimit -n 256`.
    let mut found = false;
    let poll_deadline = std::time::Instant::now() + std::time::Duration::from_secs(6);
    while std::time::Instant::now() < poll_deadline {
        let q = Command::new(tt_bin())
            .args(["query", "--source", "claude-code", "--json"])
            .env("HOME", &home)
            .env("TT_DATA_DIR", &data)
            .env("TT_SOCKET", &sock)
            .output()
            .unwrap();
        if q.status.success() {
            let doc: Value = serde_json::from_slice(&q.stdout).unwrap();
            if doc["events"]
                .as_array()
                .is_some_and(|arr| arr.iter().any(|e| e["call_id"] == "tu_note_link_1"))
            {
                found = true;
                break;
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }

    let pid = rustix::process::Pid::from_raw(child.id() as i32).unwrap();
    let _ = rustix::process::kill_process(pid, rustix::process::Signal::TERM);
    let _ = child.wait();
    assert!(
        found,
        "tt tail under ulimit -n 256 must ingest new Claude project after NOTE_LINK without EMFILE"
    );
}

#[cfg(unix)]
#[test]
fn e2e_fs_watch_survives_parent_dir_recreate_atomic_replace_and_rejects_fifo() {
    use std::io::{BufRead, BufReader};
    use std::process::Stdio;

    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");
    std::fs::create_dir_all(&data).unwrap();
    let sock = data.join("run.sock");

    // 1. FIFO input must fail fast instead of hanging in `FileFollower::init`.
    let fifo = tmp.path().join("pipe.log");
    let mkfifo_ok = Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .unwrap()
        .success();
    assert!(mkfifo_ok, "mkfifo failed");
    let fifo_out = Command::new(tt_bin())
        .args(["tail", fifo.to_str().unwrap(), "--json"])
        .env("HOME", tmp.path())
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .output()
        .unwrap();
    assert!(
        !fifo_out.status.success(),
        "tt tail <fifo> must exit nonzero"
    );
    let fifo_err = String::from_utf8_lossy(&fifo_out.stderr);
    assert!(
        fifo_err.contains("regular file"),
        "expected regular-file error for FIFO, got: {fifo_err}"
    );

    // 2. `tt tail <logs/app.log>` must survive parent directory rename + recreate (`mv logs logs.old; mkdir logs`).
    let logs = tmp.path().join("logs");
    std::fs::create_dir_all(&logs).unwrap();
    let app = logs.join("app.log");
    std::fs::write(&app, "INFO initial\n").unwrap();

    let mut tail_child = Command::new(tt_bin())
        .args(["tail", app.to_str().unwrap(), "--json"])
        .env("HOME", tmp.path())
        .env("TT_DATA_DIR", &data)
        .env("TT_SOCKET", &sock)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(250));

    std::fs::rename(&logs, tmp.path().join("logs.old")).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(80));
    std::fs::create_dir_all(&logs).unwrap();
    std::fs::write(&app, "ERROR survived_dir_swap\n").unwrap();

    let stdout = tail_child.stdout.take().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        while reader.read_line(&mut line).unwrap_or(0) > 0 {
            let _ = tx.send(line.clone());
            line.clear();
        }
    });

    let mut saw_after_swap = false;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while std::time::Instant::now() < deadline {
        if let Ok(line) = rx.recv_timeout(std::time::Duration::from_millis(200))
            && line.contains("survived_dir_swap")
        {
            saw_after_swap = true;
            break;
        }
    }
    assert!(
        saw_after_swap,
        "tt tail must re-attach and stream after parent directory rename + recreate"
    );

    // 3. Atomic rename replacement (`rename(tmp, app.log)`) followed by an append to the new
    //    inode must stream immediately on both macOS (`kqueue`) and Linux (`inotify`).
    let staged = logs.join("app.log.tmp");
    std::fs::write(&staged, "ERROR atomic_replace_canary\n").unwrap();
    std::fs::rename(&staged, &app).unwrap();
    let mut saw_atomic_replace = false;
    let deadline2 = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while std::time::Instant::now() < deadline2 {
        if let Ok(line) = rx.recv_timeout(std::time::Duration::from_millis(200))
            && line.contains("atomic_replace_canary")
        {
            saw_atomic_replace = true;
            break;
        }
    }
    let pid = rustix::process::Pid::from_raw(tail_child.id() as i32).unwrap();
    let _ = rustix::process::kill_process(pid, rustix::process::Signal::TERM);
    let _ = tail_child.wait();
    assert!(
        saw_atomic_replace,
        "tt tail must stream immediately after atomic rename replacement"
    );
}
