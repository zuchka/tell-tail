use serde_json::Value;
use std::{
    path::Path,
    process::{Command, Output},
};

fn command(home: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_tell-tail"))
        .env("HOME", home)
        .env("CODEX_HOME", home.join("PRIVATE_CODEX"))
        .env("TELL_TAIL_HISTORY_DIR", home.join("PRIVATE_HISTORY"))
        .args(args)
        .output()
        .unwrap()
}
fn report(out: &Output) -> Value {
    assert!(!String::from_utf8_lossy(&out.stdout).contains("PRIVATE_"));
    assert!(!String::from_utf8_lossy(&out.stderr).contains("PRIVATE_"));
    serde_json::from_slice(&out.stdout).unwrap()
}
fn check<'a>(r: &'a Value, code: &str) -> &'a Value {
    let rows: Vec<_> = r["checks"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["code"] == code)
        .collect();
    assert_eq!(rows.len(), 1, "{code}");
    rows[0]
}
#[test]
fn missing_install_is_inspectable_without_creating_any_files() {
    let tmp = tempfile::tempdir().unwrap();
    let out = command(tmp.path(), &["doctor", "--json"]);
    assert!(out.status.success());
    let r = report(&out);
    assert_eq!(r["schema_version"], 1);
    assert_eq!(check(&r, "history.commit")["status"], "disabled");
    let needed = command(tmp.path(), &["doctor", "--require", "history"]);
    assert_eq!(needed.status.code(), Some(1));
    assert!(
        String::from_utf8(needed.stdout)
            .unwrap()
            .contains("never observed")
    );
    assert_eq!(std::fs::read_dir(tmp.path()).unwrap().count(), 0);
}
