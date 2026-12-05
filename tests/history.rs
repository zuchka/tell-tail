use serde_json::Value;
use std::{
    fs,
    path::Path,
    process::{Command, Output, Stdio},
    thread,
    time::{Duration, Instant},
};
fn command(dir: &Path, args: &[&str]) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_tell-tail"));
    c.env("TELL_TAIL_HISTORY_DIR", dir).args(args);
    c
}
fn run(dir: &Path, args: &[&str]) -> Output {
    let out = command(dir, args).output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    out
}
fn status(dir: &Path) -> Value {
    serde_json::from_slice(&run(dir, &["history", "status"]).stdout).unwrap()
}
const REPLAY: &str = "tests/fixtures/tool-trace/reliability.ndjson";
#[test]
fn opted_in_collector_commits_before_clean_exit_and_discloses_a_crash() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("history");
    run(
        &dir,
        &[
            "desktop",
            "--trace-replay",
            REPLAY,
            "--once",
            "--output",
            "json",
        ],
    );
    assert!(!dir.exists());
    run(&dir, &["history", "enable"]);
    run(
        &dir,
        &[
            "desktop",
            "--trace-replay",
            REPLAY,
            "--once",
            "--output",
            "json",
        ],
    );
    let a = status(&dir);
    assert_eq!(a["records"], 5);
    assert!(a["active_since_ms"].is_null());
    let mut live = command(
        &dir,
        &["desktop", "--trace-replay", REPLAY, "--output", "json"],
    )
    .stdout(Stdio::null())
    .stderr(Stdio::null())
    .spawn()
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(6);
    while status(&dir)["records"] != 6 {
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(25));
    }
    live.kill().unwrap();
    live.wait().unwrap();
    run(
        &dir,
        &[
            "desktop",
            "--trace-replay",
            REPLAY,
            "--once",
            "--output",
            "json",
        ],
    );
    let b = status(&dir);
    assert_eq!(b["records"], 7);
    assert_eq!(b["gaps"], 1);
    assert!(b["active_since_ms"].is_null());
    for f in fs::read_dir(&dir).unwrap().flatten() {
        let bytes = fs::read(f.path()).unwrap();
        assert!(!bytes.windows(7).any(|v| v == b"PRIVATE"));
    }
}
#[test]
fn preview_is_read_only_and_replay_import_reconciles_only_verified_calls() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("history");
    let preview = run(&dir, &["history", "import", "--dry-run", "--file", REPLAY]);
    let json: Value = serde_json::from_slice(&preview.stdout).unwrap();
    assert_eq!(json["sources"][0]["selected"], 6);
    assert_eq!(json["sources"][0]["undated"], 1);
    assert!(!dir.exists());
    run(&dir, &["history", "enable"]);
    run(
        &dir,
        &[
            "desktop",
            "--trace-replay",
            REPLAY,
            "--once",
            "--output",
            "json",
        ],
    );
    run(&dir, &["history", "import", "--apply", "--file", REPLAY]);
    let a = status(&dir);
    assert_eq!(a["records"], 6);
    run(&dir, &["history", "import", "--apply", "--file", REPLAY]);
    assert_eq!(a["watermark"], status(&dir)["watermark"]);
    let db = rusqlite::Connection::open(dir.join("history.sqlite3")).unwrap();
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM records WHERE lane='unmatched'",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        1
    );
}

#[test]
fn preview_and_import_errors_emit_only_safe_metadata() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("history");
    let file = tmp.path().join("PRIVATE_LOCATION.ndjson");
    fs::write(&file, b"PRIVATE_PAYLOAD\n").unwrap();
    let path = file.to_str().unwrap();
    let preview = run(&dir, &["history", "import", "--file", path, "--dry-run"]);
    let json: Value = serde_json::from_slice(&preview.stdout).unwrap();
    assert_eq!(json["sources"][0]["invalid"], 1);
    assert!(!dir.exists());
    run(&dir, &["history", "enable"]);
    let invalid = command(&dir, &["history", "import", "--file", path, "--apply"])
        .output()
        .unwrap();
    assert!(!invalid.status.success());
    assert_eq!(status(&dir)["records"], 0);
    let alias = tmp.path().join("PRIVATE_ALIAS");
    std::os::unix::fs::symlink(&dir, &alias).unwrap();
    let unsafe_dir = command(&alias, &["history", "status"]).output().unwrap();
    assert!(!unsafe_dir.status.success());
    for result in [preview, invalid, unsafe_dir] {
        for bytes in [result.stdout, result.stderr] {
            assert!(!String::from_utf8_lossy(&bytes).contains("PRIVATE_"));
        }
    }
}

#[test]
fn reimport_after_offline_expiry_rebuilds_the_selection() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("history");
    run(&dir, &["history", "enable", "--days", "1"]);
    let apply = ["history", "import", "--file", REPLAY, "--apply"];
    run(&dir, &apply);
    let original = status(&dir);
    let db = rusqlite::Connection::open(dir.join("history.sqlite3")).unwrap();
    db.execute_batch("BEGIN; UPDATE versions SET saved=1; UPDATE imports SET saved=1; COMMIT;")
        .unwrap();
    drop(db);
    // Import is the first operation after the simulated period offline.
    run(&dir, &apply);
    let after = status(&dir);
    assert_eq!(original["records"], after["records"]);
    assert!(after["floor"].as_i64().unwrap() > original["watermark"].as_i64().unwrap());
}

#[test]
fn rollout_preview_counts_page_to_exact_offsets_and_reject_changed_bytes() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("history");
    let file = tmp.path().join("PRIVATE_rollout.jsonl");
    let path = file.to_str().unwrap();
    let fixture = include_str!("fixtures/codex-rollout/exec-0.171.jsonl");
    let mut bytes = String::new();
    for line in fixture.lines().take(4) {
        bytes.push_str(line);
        bytes.push('\n');
    }
    let first_bad = bytes.len();
    bytes.push_str(&"{PRIVATE_BAD\n".repeat(101));
    fs::write(&file, &bytes).unwrap();
    let args = [
        "history",
        "import",
        "--format",
        "codex-rollout",
        "--file",
        path,
    ];
    let preview = |metric: &str, cursor: Option<&str>| {
        let mut a = args.to_vec();
        a.extend(["--evidence", metric]);
        if let Some(c) = cursor {
            a.extend(["--cursor", c]);
        }
        command(&dir, &a).output().unwrap()
    };
    let source = |out: Output| {
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let v: Value = serde_json::from_slice(&out.stdout).unwrap();
        v["sources"][0].clone()
    };
    let a = source(preview("invalid", None));
    let cursor = a["evidence"]["next_cursor"].as_str().unwrap();
    let b = source(preview("malformed", Some(cursor)));
    assert_eq!(a["rollout"]["malformed"], 101);
    assert_eq!(a["invalid"], a["evidence"]["total"]);
    assert!(b["evidence"]["next_cursor"].is_null());
    let actual: Vec<_> = [&a, &b]
        .into_iter()
        .flat_map(|p| p["evidence"]["byte_offsets"].as_array().unwrap())
        .map(|n| n.as_u64().unwrap() as usize)
        .collect();
    assert_eq!(
        actual,
        (0..101)
            .map(|i| first_bad + i * "{PRIVATE_BAD\n".len())
            .collect::<Vec<_>>()
    );
    for (metric, kind) in [
        ("selected", "response_item"),
        ("unfinished-calls", "response_item"),
        ("interrupted-turns", "event_msg"),
    ] {
        let s = source(preview(metric, None));
        assert_eq!(s["evidence"]["total"], 1);
        let byte = s["evidence"]["byte_offsets"][0].as_u64().unwrap() as usize;
        let line: Value = serde_json::from_str(bytes[byte..].lines().next().unwrap()).unwrap();
        assert_eq!(line["type"], kind);
    }
    assert!(!preview("selected", Some(cursor)).status.success());
    assert!(!dir.exists());
    run(&dir, &["history", "enable"]);
    let apply = [args.as_slice(), &["--apply"]].concat();
    assert!(!command(&dir, &apply).output().unwrap().status.success());
    assert_eq!(status(&dir)["records"], 0);
    fs::write(&file, format!("{bytes}\n")).unwrap();
    assert!(!preview("invalid", Some(cursor)).status.success());
}
