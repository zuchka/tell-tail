use super::*;
use crate::monitor::fixture::four;
use ratatui::{Terminal, backend::TestBackend};

fn render(v: &mut Viewer, f: &Frame) -> Vec<String> {
    sized(v, f, 48, 14)
}

fn sized(v: &mut Viewer, f: &Frame, w: u16, h: u16) -> Vec<String> {
    let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
    t.draw(|frame| v.draw(frame, f)).unwrap();
    t.backend()
        .buffer()
        .content
        .chunks(usize::from(w))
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
    let rows = render(&mut v, &f);
    let reference: Vec<_> = include_str!("../../../../docs/DESIGN.md")
        .split("~~~text\n")
        .nth(2)
        .unwrap()
        .lines()
        .take(14)
        .collect();
    assert_eq!(rows, reference);
    v.key(KeyCode::Enter, &f);
    assert!(render(&mut v, &f).join("").contains("req-614"));
    v.key(KeyCode::Char(' '), &f);
    v.key(KeyCode::Down, &f);
    assert!(render(&mut v, &f)[12].contains("62 records"));
    v.key(KeyCode::Down, &f);
    assert!(render(&mut v, &f)[12].contains("Process exit 1"));
    v.key(KeyCode::End, &f);
    assert!(v.editing_allowed());
    assert!(render(&mut v, &f)[12].contains("Recovered after 18s"));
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
    assert!(render(&mut v, &f)[6].contains("renamed"));
    v.key(KeyCode::End, &f);
    assert!(render(&mut v, &f)[10].contains("5/5"));
    v.key(KeyCode::Enter, &f);
    v.key(KeyCode::Left, &f);
    f.rows.pop();
    v.sync(&f);
    let rows = render(&mut v, &f);
    assert!(rows[0].contains("Removed"));
    assert!(rows.join("\n").contains("Other run"));
    v.key(KeyCode::Esc, &f);
    assert!(render(&mut v, &f)[8].starts_with("› docs MCP"));
    v.key(KeyCode::Char(' '), &f);
    assert_eq!(v.index, 3);
    f.rows.truncate(2);
    v.sync(&f);
    assert!(render(&mut v, &f)[10].contains("2s per mark"));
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
            let rows = render(&mut Viewer::default(), &f);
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
    let lines = render(&mut v, &f);
    assert!(lines[1].contains("Following file"));
    assert!(lines[2].contains("182 records/s"));
    assert!(lines[5].contains("2s / mark"));
    assert!(lines[9].starts_with("› 10:42:42"));
    v.key(KeyCode::Down, &f);
    v.key(KeyCode::Enter, &f);
    assert!(render(&mut v, &f).join("").contains("req-608"));
    v.key(KeyCode::Esc, &f);
    f.rows[0].notes.remove(1);
    assert!(render(&mut v, &f)[10].starts_with("› 10:42:40"));
    v.key(KeyCode::Char(' '), &f);
    assert!(render(&mut v, &f)[8].contains("expired"));
    v.key(KeyCode::Home, &f);
    assert!(render(&mut v, &f)[9].starts_with("› 10:42:42"));
}

#[test]
fn a_temporary_peer_preserves_the_expanded_cursor_without_retargeting_list_inspect() {
    let mut f = four();
    let other = f.rows.split_off(1);
    let mut v = Viewer {
        read_only: true,
        ..Default::default()
    };
    render(&mut v, &f);
    v.key(KeyCode::Down, &f);
    assert!(render(&mut v, &f)[10].starts_with("› 10:42:40"));

    f.rows.extend(other);
    assert!(render(&mut v, &f)[2].starts_with("› api.log"));
    v.key(KeyCode::Enter, &f);
    assert!(render(&mut v, &f).join("").contains("req-614"));
    f.rows.truncate(1);
    v.key(KeyCode::Esc, &f);
    assert!(render(&mut v, &f)[2].starts_with("› api.log"));
    v.key(KeyCode::Char(' '), &f);
    assert!(sized(&mut v, &f, 80, 24)[18].starts_with("› 10:42:40"));

    // The next reader can issue the same numeric record IDs.
    f.rows.push(four().rows.remove(1));
    render(&mut v, &f);
    f.rows[0].revision = "restarted".into();
    f.rows.truncate(1);
    assert!(render(&mut v, &f)[8].contains("expired"));
    v.key(KeyCode::Enter, &f);
    assert!(v.pin.is_none());
    v.key(KeyCode::Home, &f);
    assert!(render(&mut v, &f)[9].starts_with("› 10:42:42"));
}

#[test]
fn focus_spans_both_rows_and_the_evidence_dock_stays_anchored() {
    let f = four();
    let mut v = Viewer::default();
    v.sync(&f);
    let mut terminal = Terminal::new(TestBackend::new(48, 14)).unwrap();
    let plain = std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty());
    for y in [2, 4, 6, 8] {
        terminal.draw(|frame| v.draw(frame, &f)).unwrap();
        let buffer = terminal.backend().buffer();
        assert_eq!(buffer[(0, y)].symbol(), "›");
        if plain {
            assert!(
                buffer
                    .content
                    .iter()
                    .all(|c| c.fg == Color::Reset && c.bg == Color::Reset)
            );
        } else {
            for x in 0..48 {
                for line in 2..10 {
                    let bg = if line == y || line == y + 1 {
                        theme::SUBTLE
                    } else {
                        theme::CANVAS
                    };
                    assert_eq!(buffer[(x, line)].bg, bg);
                }
                assert_eq!(buffer[(x, 11)].bg, theme::SURFACE);
                assert_eq!(buffer[(x, 12)].bg, theme::SURFACE);
            }
            assert_eq!(buffer[(0, y)].fg, theme::BRAND);
            assert_eq!(buffer[(2, 3)].fg, theme::INFO);
            assert_eq!(buffer[(29, 3)].fg, theme::INCIDENT);
            assert_eq!(buffer[(26, 9)].fg, Color::Rgb(162, 228, 163));
            if y == 2 {
                assert_eq!(buffer[(12, 11)].fg, theme::TEXT);
                assert_eq!(buffer[(27, 11)].fg, theme::INCIDENT);
            }
        }
        v.key(KeyCode::Down, &f);
    }
}

#[test]
fn intermediate_panes_keep_the_controls_and_dock_at_the_bottom() {
    let f = four();
    let mut v = Viewer::default();
    for (w, h) in [(48, 14), (60, 18), (79, 23), (79, 24), (80, 23)] {
        let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
        t.draw(|frame| v.draw(frame, &f)).unwrap();
        let b = t.backend().buffer();
        assert_eq!(b[(0, h - 1)].symbol(), "↑");
        assert_eq!(b[(w - 1, h - 1)].symbol(), "e");
        assert_eq!(b[(2, h - 3)].symbol(), "1");
        assert_eq!(b[(14, h - 4)].symbol(), "─");
    }
}

fn checkout() -> Frame {
    let mut f = four();
    for row in &mut f.rows[..2] {
        row.context[0] = format!("checkout/{}", row.label);
    }
    f
}

#[test]
fn standard_list_matches_the_reference_without_guessing_a_chat_scope() {
    let mut f = checkout();
    let mut v = Viewer::default();
    let reference = include_str!("../../../../tests/fixtures/monitor/four-80x24.txt");
    let rows = sized(&mut v, &f, 80, 24);
    let want: Vec<_> = reference.lines().collect();
    assert_eq!(rows, want);
    f.rows[1].context[0] = "other/worker.log".into();
    assert!(!sized(&mut v, &f, 80, 24)[0].contains("checkout"));
}

#[test]
fn the_standard_viewport_scrolls_overflow_and_keeps_focus_through_resize() {
    let mut f = four();
    let mut v = Viewer::default();
    f.rows.push(Row::empty(
        "last".into(),
        "worker.log".into(),
        "Paused",
        f.at_ms,
    ));
    sized(&mut v, &f, 80, 24);
    v.key(KeyCode::End, &f);
    for (w, h, y) in [(80, 24, 9), (120, 40, 11), (48, 14, 8), (80, 24, 9)] {
        let rows = sized(&mut v, &f, w, h);
        assert!(
            rows[y].starts_with("› worker") && rows[y].contains(" #5"),
            "{}",
            rows[y]
        );
        if h == 24 {
            assert!(rows[11].ends_with("5/5"));
            assert!(!rows.join("").contains("api.log"));
        }
    }
    for len in [3, 2] {
        f.rows.truncate(len);
        let rows = sized(&mut v, &f, 80, 24);
        assert!(rows[11].contains("2s/mark"));
        assert_eq!(rows[12], "─".repeat(80));
        assert!(rows[23].ends_with("Space Freeze"));
    }
}

#[test]
fn quiet_dock_uses_nonempty_measured_intervals_and_no_log_previews() {
    let mut f = checkout();
    let mut v = Viewer::default();
    v.sync(&f);
    v.key(KeyCode::Down, &f);
    let rows = sized(&mut v, &f, 80, 24);
    assert_eq!(rows[13], "  worker.log    No new lines for 47s");
    assert!(rows[14].contains("62 records in 60s"));
    assert!(rows[16].contains("End (UTC)"));
    assert!(rows[17].contains("10:41:57    Input received"));
    assert!(rows[18].contains("12 lines"));
    assert!(rows[19].ends_with("2s interval"));
    assert!(rows[21].contains("Receipt counts only"));
    assert!(f.rows[1].notes.is_empty());
    f.rows[1].status = "Stale".into();
    f.rows[1].partial = true;
    let rows = sized(&mut v, &f, 80, 24);
    assert!(!rows[13].contains("No new lines"));
    assert!(rows[21].contains("Partial coverage"));
    v.key(KeyCode::Char('f'), &f);
    assert!(
        !sized(&mut v, &f, 80, 24)
            .join("")
            .contains("Input received")
    );
}

#[test]
fn dock_separates_host_completion_from_exit_and_requires_a_matching_run() {
    let mut f = four();
    let mut v = Viewer::default();
    v.sync(&f);
    v.key(KeyCode::Down, &f);
    v.key(KeyCode::Down, &f);
    let rows = sized(&mut v, &f, 80, 24);
    assert_eq!(rows[13], "  Codex    Process exited with code 1");
    assert!(rows[17].contains("Exit 1") && rows[17].ends_with("Host completed"));
    assert!(!rows.join("").contains("secret command"));
    assert!(!rows.join("").contains("Exit 0"));
    v.key(KeyCode::End, &f);
    let rows = sized(&mut v, &f, 80, 24);
    assert_eq!(rows[13], "  docs MCP    Run A recovered after 18s");
    assert!(rows[14].ends_with("2 runs, 1 recovery in 60s"));
    assert!(rows[17].contains("Recovered") && rows[17].ends_with("Same execution"));
    assert!(rows[18].contains("Other run") && rows[18].ends_with("Different execution"));
    assert!(rows[19].contains("Failed"));
    let mut batch = crate::monitor::fixture::batch();
    batch.items.pop();
    f.rows[3] = batch.project(f.at_ms).rows.remove(1);
    let rows = sized(&mut v, &f, 80, 24);
    assert!(rows[13].contains("Unresolved"));
    assert!(rows[17].contains("Other run"));
    assert!(!rows.join("").contains("Recovered"));
}

#[test]
fn pinned_inspection_follows_the_same_mark_and_observation_through_resize() {
    let mut f = checkout();
    let mut v = Viewer::default();
    for (i, mark, expected, older) in [
        (0, 29, "req-614", "req-608"),
        (
            1,
            6,
            "6 records in the 2s interval",
            "12 records in the 2s interval",
        ),
        (2, 28, "Host Completed", "run_tests"),
        (3, 24, "Recovered after 18s", "Other run"),
    ] {
        v.select(i, &f);
        v.key(KeyCode::Enter, &f);
        let rows = sized(&mut v, &f, 80, 24);
        assert_eq!(rows[5], format!("{}^", " ".repeat(4 + mark)));
        assert!(rows.join("").contains(expected), "{rows:?}");
        v.key(KeyCode::Left, &f);
        let older_rows = sized(&mut v, &f, 80, 24);
        assert!(older_rows.join("").contains(older));
        let small = sized(&mut v, &f, 48, 14);
        assert!(small[1].contains("2/"));
        assert_eq!(sized(&mut v, &f, 80, 24), older_rows);
        v.key(KeyCode::End, &f);
        assert!(sized(&mut v, &f, 80, 24).join("").contains("Publication"));
        v.key(KeyCode::Home, &f);
        v.key(KeyCode::Right, &f);
        assert_eq!(sized(&mut v, &f, 80, 24), rows);
        v.key(KeyCode::Esc, &f);
        assert!(sized(&mut v, &f, 80, 24)[3 + i * 2].starts_with("›"));
        v.key(KeyCode::Char(' '), &f);
    }
    v.key(KeyCode::Enter, &f);
    f.connection = Some("Disconnected");
    let rows = sized(&mut v, &f, 80, 24);
    assert!(rows[0].contains("Disconnected") && rows[0].contains("FROZEN"));
    assert!(rows[10].contains("Recovered after 18s"));
    f.connection = Some("Collector changed · reattach");
    let compact = render(&mut v, &f);
    assert!(compact[0].contains("Collector changed · reattach"));
    assert!(compact[0].ends_with("Ⅱ FROZEN"));
}

#[test]
fn a_lone_attached_file_matches_direct_watch_and_never_retargets_an_expired_pin() {
    let mut f = checkout();
    let mut v = Viewer {
        read_only: true,
        ..Default::default()
    };
    sized(&mut v, &f, 80, 24);
    f.rows.truncate(1);
    let rows = sized(&mut v, &f, 80, 24);
    let want = include_str!("../../../../tests/fixtures/monitor/one-80x24.txt");
    if !super::super::colors_disabled() {
        assert_eq!(rows, want.lines().collect::<Vec<_>>());
    }
    v.key(KeyCode::Down, &f);
    assert!(sized(&mut v, &f, 80, 24)[18].starts_with("› 10:42:40"));
    v.key(KeyCode::Enter, &f);
    f.rows[0].revision = "another reader".into();
    let frozen = sized(&mut v, &f, 80, 24);
    assert!(frozen[0].contains("Restarted") && frozen[10].contains("req-608"));
    v.key(KeyCode::Char(' '), &f);
    assert!(sized(&mut v, &f, 80, 24)[14].contains("expired"));
    v.key(KeyCode::Enter, &f);
    assert!(v.pin.is_none());
    v.key(KeyCode::Home, &f);
    assert!(sized(&mut v, &f, 80, 24)[17].starts_with("› 10:42:42"));
}

#[test]
fn long_execution_labels_leave_room_for_the_action_and_remain_available_in_inspect() {
    let mut f = four();
    f.rows[2].notes[0].title = "functions.exec_command".into();
    for (note, run) in
        f.rows[3]
            .notes
            .iter_mut()
            .zip(["mcp-abcd12345678", "mcp-ffffffff0000", "mcp-abcd12345678"])
    {
        note.details[2] = format!("Run {run}");
    }
    let mut v = Viewer::default();
    v.select(2, &f);
    assert!(sized(&mut v, &f, 80, 24)[17].contains("exec_command "));
    v.key(KeyCode::Enter, &f);
    v.key(KeyCode::End, &f);
    assert!(
        sized(&mut v, &f, 80, 24)
            .join("")
            .contains("functions.exec_command")
    );
    v.key(KeyCode::Char(' '), &f);
    v.key(KeyCode::Down, &f);
    let rows = sized(&mut v, &f, 80, 24);
    assert!(rows[17].contains("Run …345678 ready"));
    assert!(rows[19].contains("Run …345678 startup"));
    f.rows[3].notes[1].details[2] = "Run mcp-ffff12345678".into();
    assert!(!sized(&mut v, &f, 80, 24)[17].contains("…345678"));
}

#[test]
fn text_observation_spends_its_cells_on_the_message_and_keeps_the_original_in_inspect() {
    let mut f = four();
    f.rows[0].notes[0].title = "ERROR checkout timeout".into();
    let mut v = Viewer::default();
    let rows = sized(&mut v, &f, 80, 24);
    assert!(rows[17].contains("checkout timeout") && rows[17].matches("ERROR").count() == 1);
    v.key(KeyCode::Enter, &f);
    v.key(KeyCode::End, &f);
    assert!(
        sized(&mut v, &f, 80, 24)
            .join("")
            .contains("ERROR checkout timeout")
    );
}

#[test]
fn standard_focus_fills_two_rows_and_only_the_dock_uses_surface() {
    let f = four();
    let mut v = Viewer::default();
    let mut t = Terminal::new(TestBackend::new(80, 24)).unwrap();
    for y in [3, 5, 7, 9] {
        t.draw(|frame| v.draw(frame, &f)).unwrap();
        let b = t.backend().buffer();
        assert_eq!(b[(0, y)].symbol(), "›");
        assert_eq!(b[(44, 3)].symbol(), "!");
        assert_eq!(b[(36, 9)].symbol(), "o");
        assert_eq!(b[(39, 9)].symbol(), "+");
        if super::super::colors_disabled() {
            assert!(
                b.content
                    .iter()
                    .all(|c| c.fg == Color::Reset && c.bg == Color::Reset)
            );
        } else {
            for x in 0..80 {
                for j in 3..11 {
                    let expected = if (y..=y + 1).contains(&j) {
                        theme::SUBTLE
                    } else {
                        theme::CANVAS
                    };
                    assert_eq!(b[(x, j)].bg, expected);
                }
                for j in 13..22 {
                    assert_eq!(b[(x, j)].bg, theme::SURFACE);
                }
            }
            assert_eq!(b[(15, 3)].fg, theme::INFO);
            assert_eq!(b[(44, 3)].fg, theme::INCIDENT);
            assert_eq!(b[(39, 9)].fg, theme::RECOVERY);
        }
        v.key(KeyCode::Down, &f);
    }
}

#[test]
fn wide_duplicate_labels_and_large_counts_leave_the_last_column_visible() {
    let mut f = four();
    for r in &mut f.rows[..2] {
        r.label = "代理服務資料庫名稱相同.log".into();
        r.partial = true;
        if let Measure::Log {
            ref mut rate,
            ref mut records,
            ..
        } = r.measure
        {
            *rate = Some(u64::MAX);
            *records = u64::MAX;
        }
    }
    let mut v = Viewer::default();
    let mut t = Terminal::new(TestBackend::new(80, 24)).unwrap();
    t.draw(|frame| v.draw(frame, &f)).unwrap();
    let b = t.backend().buffer();
    for (y, number) in [(3, "1"), (5, "2")] {
        let label = (2..15).map(|x| b[(x, y)].symbol()).collect::<String>();
        assert!(
            label.trim_end().ends_with(&format!(" #{number}")),
            "{label}"
        );
        assert_eq!(b[(79, y)].symbol(), "s");
        assert_eq!(b[(48, y + 1)].symbol(), "~");
    }
    assert_eq!(b[(15, 3)].symbol(), "▆");
}

#[test]
fn agent_decisions_remain_distinct_from_failed_execution() {
    use crate::tool_trace::{agent::Agent, model::Observation, store::Store};
    for (phase, label) in [("denied", "Denied"), ("cancelled", "Cancelled")] {
        let mut o = Observation::parse(
            serde_json::to_string(&serde_json::json!({
                "schema_version":1, "source":"test", "source_epoch":"e", "execution_id":"s",
                "call_id":"id", "tool":"Write", "phase":phase
            }))
            .unwrap()
            .as_bytes(),
        )
        .unwrap();
        o.origin.agent = Agent::ClaudeCode;
        let call = Store::default().accept(o, 1000, false).unwrap().unwrap();
        let frame = crate::monitor::activity::Batch {
            items: vec![crate::activity::project::call(&call, false)],
            epoch: "test".into(),
            sequence: 1,
            since_ms: 0,
            partial: false,
            demo: false,
        }
        .project(3000);
        let row = &frame.rows[0];
        assert_eq!(row.status, format!("1 {phase}"));
        assert!(!row.notes[0].failed);
        assert!(matches!(row.measure, Measure::Calls { failed: 0, .. }));
        assert_eq!(
            Viewer::default().evidence(row, frame.at_ms).items[0].result,
            label
        );
    }
}
