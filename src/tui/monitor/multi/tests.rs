use super::*;
use crate::monitor::fixture::four;
use ratatui::{Terminal, backend::TestBackend};

fn render(v: &Viewer, f: &Frame) -> Vec<String> {
    let mut t = Terminal::new(TestBackend::new(48, 14)).unwrap();
    t.draw(|frame| v.draw(frame, f)).unwrap();
    t.backend()
        .buffer()
        .content
        .chunks(48)
        .map(|r| {
            r.iter()
                .map(|c| c.symbol())
                .collect::<String>()
                .trim_end()
                .to_owned()
        })
        .collect()
}

#[test]
fn four_source_reference_matches_the_approved_grid() {
    let f = four();
    let mut v = Viewer::default();
    v.sync(&f);
    let rows = render(&v, &f);
    let reference: Vec<_> = include_str!("../../../../docs/DESIGN.md")
        .split("~~~text\n")
        .nth(2)
        .unwrap()
        .lines()
        .take(14)
        .collect();
    assert_eq!(rows, reference);
    v.key(KeyCode::Enter, &f);
    assert!(render(&v, &f).join("").contains("req-614"));
    v.key(KeyCode::Char(' '), &f);
    v.key(KeyCode::Down, &f);
    assert!(render(&v, &f)[12].contains("62 records"));
    v.key(KeyCode::Down, &f);
    assert!(render(&v, &f)[12].contains("Process exit 1"));
    v.key(KeyCode::End, &f);
    assert!(v.editing_allowed());
    assert!(render(&v, &f)[12].contains("Recovered after 18s"));
}

#[test]
fn viewport_tracks_identity_and_inspection_keeps_a_removed_row() {
    let mut f = four();
    let mut v = Viewer::default();
    v.sync(&f);
    v.key(KeyCode::Down, &f);
    f.rows[1].label = "renamed".into();
    f.rows[1].status = "Paused".into();
    f.rows.insert(
        0,
        Row::empty("extra".into(), "api.log".into(), "Paused", f.at_ms),
    );
    v.sync(&f);
    assert_eq!(v.index, 2);
    assert!(render(&v, &f)[6].contains("renamed"));
    v.key(KeyCode::End, &f);
    assert!(render(&v, &f)[10].contains("5/5"));
    v.key(KeyCode::Enter, &f);
    v.key(KeyCode::Left, &f);
    f.rows.pop();
    v.sync(&f);
    let rows = render(&v, &f);
    assert!(rows[0].contains("Removed"));
    assert!(rows.join("\n").contains("Other run"));
    v.key(KeyCode::Esc, &f);
    assert!(render(&v, &f)[8].starts_with("› docs MCP"));
    v.key(KeyCode::Char(' '), &f);
    assert_eq!(v.index, 3);
    f.rows.truncate(2);
    v.sync(&f);
    assert!(render(&v, &f)[10].contains("2s per mark"));
    f.rows.truncate(1);
    v.sync(&f);
    assert_eq!(v.index, 0);
}

#[test]
fn timeout_grouping_needs_complete_consistent_evidence_for_every_error() {
    use crate::{monitor::log::tests::minute_with, snapshots::PublishedSnapshot};
    let timeout =
        r#"{"level":"error","method":"GET","path":"/cart","status":504,"error":"timeout"}"#;
    let mut f = four();
    for other in [
        "ERROR GET /cart HTTP 504",
        r#"{"level":"error","method":"GET","path":"/cart","status":504}"#,
        r#"{"level":"error","method":"GET","path":"/cart","status":504,"status":502,"error":"timeout"}"#,
        r#"{"level":"error","method":"GET","path":"/cart","status":504,"error":"unavailable"}"#,
    ] {
        let snapshot = minute_with(60, |t| if t == 57 { other } else { timeout }.into());
        let mut p = PublishedSnapshot {
            generation: 1,
            snapshot,
        };
        for missing in [false, true] {
            if missing {
                p.snapshot.recent_errors.clear();
            }
            f.rows[0] = Row::log("api".into(), "api.log".into(), &p, f.at_ms);
            let rows = render(&Viewer::default(), &f);
            assert_eq!(rows[12], "  3 errors  ·  7,240 records in 60s");
        }
    }
    assert!(Request::parse(timeout, true).is_none());
    assert!(Request::parse(&timeout.replace("/cart", r#"/\u001b[31m"#), false).is_none());
}

#[test]
fn last_collector_file_expands_and_older_selection_cannot_silently_change() {
    let mut f = four();
    let mut v = Viewer::default();
    v.sync(&f);
    f.rows.truncate(1);
    v.sync(&f);
    let lines = render(&v, &f);
    assert!(lines[1].contains("Following file"));
    assert!(lines[2].contains("182 records/s"));
    assert!(lines[5].contains("2s / mark"));
    assert!(lines[9].starts_with("› 10:42:42"));
    v.key(KeyCode::Down, &f);
    v.key(KeyCode::Enter, &f);
    assert!(render(&v, &f).join("").contains("req-608"));
    v.key(KeyCode::Esc, &f);
    f.rows[0].notes.remove(1);
    assert!(render(&v, &f)[10].starts_with("› 10:42:40"));
    v.key(KeyCode::Char(' '), &f);
    assert!(render(&v, &f)[8].contains("expired"));
    v.key(KeyCode::Home, &f);
    assert!(render(&v, &f)[9].starts_with("› 10:42:42"));
}
