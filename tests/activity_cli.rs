use std::{fs, process::Command};
fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_tell-tail"))
}
#[test]
fn ai_once_unifies_observations_without_private_values() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("desktop.log"),
        concat!(
            include_str!("fixtures/desktop-activity.log"),
            "2026-11-19T12:01:00Z info [AppServerConnection] future_event\n"
        ),
    )
    .unwrap();
    let result = bin()
        .args(["ai", "--source", "codex-desktop", "--log-dir"])
        .arg(dir.path())
        .args(["--once", "--output", "json"])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let text = String::from_utf8(result.stdout).unwrap();
    assert!(!text.contains("PRIVATE"));
    let values: Vec<serde_json::Value> = text
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let items: Vec<_> = values
        .iter()
        .filter(|v| v["kind"] == "activity_item")
        .collect();
    let signals = &values.last().unwrap()["snapshot"]["sources"]["signals"];
    assert!(signals["desktop"]["last_accepted_ms"].is_i64());
    assert!(signals["desktop"]["last_unsupported_ms"].is_i64());
    assert!(signals["desktop"]["last_live_ms"].is_null());
    assert!(signals["codex_mcp"]["last_accepted_ms"].is_i64());
    assert!(signals["claude_mcp"]["last_accepted_ms"].is_null());
    assert_eq!(items.len(), 14);
    assert!(items.iter().any(|v| v["item"]["category"] == "mcp"));
    assert!(items.iter().any(|v| v["item"]["category"] == "connections"));
    assert_eq!(
        values.last().unwrap()["snapshot"]["sources"]["running"],
        false
    );
}
#[test]
fn ai_help_names_the_command() {
    let help = bin().arg("--help").output().unwrap();
    let help = String::from_utf8_lossy(&help.stdout);
    assert!(help.contains("tell-tail ai --open"));
    let output = bin().args(["ai", "--help"]).output().unwrap();
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("Usage: tell-tail ai [OPTIONS]"));
}

#[test]
fn command_names_can_be_escaped_to_monitor_files() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["ai", "desktop"] {
        fs::write(dir.path().join(name), "INFO example\n").unwrap();
    }
    for args in [
        vec!["./desktop", "--once", "--output", "json"],
        vec!["./ai", "--once", "--output", "json"],
        vec!["--once", "--output", "json", "--", "ai"],
    ] {
        let output = bin().current_dir(dir.path()).args(args).output().unwrap();
        assert!(output.status.success());
        let row: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(row["totals"]["records"], 1);
    }
}

#[test]
fn ai_demo_is_isolated_and_includes_every_category() {
    let dir = tempfile::tempdir().unwrap();
    let output = bin()
        .env("HOME", dir.path())
        .env_remove("CODEX_HOME")
        .args(["ai", "--demo", "--once", "--output", "json"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = String::from_utf8(output.stdout).unwrap();
    let rows: Vec<serde_json::Value> = text
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    for category in ["tools", "mcp", "connections", "desktop"] {
        assert!(
            rows.iter().any(|v| v["item"]["category"] == category),
            "{category}"
        );
    }
    assert_eq!(rows.last().unwrap()["snapshot"]["sources"]["demo"], true);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}
