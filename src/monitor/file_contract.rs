//! Exercise shared file rules through both owners.
use super::files::Files;
use crate::{
    cli::Args,
    log_sources::{Config, Manager},
};
use clap::Parser;
use std::{
    fs,
    os::unix::fs::symlink,
    path::Path,
    time::{Duration, Instant},
};

fn config(path: &Path) -> Config {
    serde_json::from_value(serde_json::json!({"name":"worker","path":path})).unwrap()
}

#[test]
fn both_owners_reject_aliases_and_follow_a_missing_file_when_it_appears() {
    let dir = tempfile::tempdir().unwrap();
    let primary = dir.path().join("main.log");
    let peer = dir.path().join("worker.log");
    fs::write(&primary, "").unwrap();
    let args = Args::parse_from(["tell-tail", primary.to_str().unwrap()]);
    let mut terminal = Files::new(Some(&args));
    let mut browser = Manager::session(Some(primary.clone())).unwrap();
    terminal.add(peer.clone()).unwrap();
    let id = browser.add(config(&peer)).unwrap();
    // The log does not exist yet, but both paths already name the same slot.
    let link = dir.path().join("linked");
    symlink(dir.path(), &link).unwrap();
    let waiting = link.join("worker.log");
    assert!(terminal.add(waiting.clone()).is_err());
    assert!(browser.add(config(&waiting)).is_err());
    fs::write(&peer, "ERROR appeared\n").unwrap();
    let deadline = Instant::now() + Duration::from_secs(4);
    loop {
        let mut frame = super::frame::Frame::new("test".into(), crate::mcp::time::now_ms());
        terminal.rows(&mut frame);
        if frame.rows[0].notes.len() == 1
            && browser.publication(id).unwrap().snapshot.totals.records == 1
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "both followers should see the new file"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    for path in [&primary, &peer] {
        let hard = path.with_extension("hard");
        let soft = path.with_extension("soft");
        fs::hard_link(path, &hard).unwrap();
        symlink(path, &soft).unwrap();
        for alias in [path, &hard, &soft] {
            assert!(terminal.add(alias.clone()).is_err(), "{alias:?}");
            assert!(browser.add(config(alias)).is_err(), "{alias:?}");
        }
    }
    for invalid in [dir.path(), Path::new("/dev/null"), Path::new("/bad\npath")] {
        assert!(terminal.add(invalid.into()).is_err(), "{invalid:?}");
        assert!(browser.add(config(invalid)).is_err(), "{invalid:?}");
    }
    // Relative paths belong to the terminal's working directory.
    assert!(terminal.add("Cargo.toml".into()).is_ok());
    assert!(browser.add(config(Path::new("Cargo.toml"))).is_err());
}

#[test]
fn names_are_bounded_by_bytes_and_paused_files_count_towards_the_limit() {
    let dir = tempfile::tempdir().unwrap();
    let mut terminal = Files::new(None);
    let mut browser = Manager::session(None).unwrap();
    let first = dir.path().join("first");
    let key = terminal.add(first.clone()).unwrap();
    let id = browser.add(config(&first)).unwrap();
    terminal.edit(&key, 'p', "").unwrap();
    browser.action(id, "pause").unwrap();
    for (name, valid) in [
        ("a".into(), true),
        ("é".repeat(60), true),
        ("a".repeat(121), false),
        ("é".repeat(61), false),
        (" ".into(), false),
        ("bad\rname".into(), false),
    ] {
        let mut c = config(&first);
        c.name = name.clone();
        assert_eq!(terminal.edit(&key, 'r', &name).is_ok(), valid, "{name:?}");
        assert_eq!(browser.edit(id, c).is_ok(), valid, "{name:?}");
    }
    for index in 2..=17 {
        let path = dir.path().join(index.to_string());
        assert_eq!(terminal.add(path.clone()).is_ok(), index <= 16);
        assert_eq!(browser.add(config(&path)).is_ok(), index <= 16);
    }
    terminal.edit(&key, 'd', "").unwrap();
    browser.action(id, "remove").unwrap();
    let next = dir.path().join("next");
    assert_ne!(terminal.add(next.clone()).unwrap(), key);
    assert_ne!(browser.add(config(&next)).unwrap(), id);
}
