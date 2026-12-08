use super::*;
use crate::{cli::Args, engine::Engine, monitor::log::tests::minute, tui::draw_review};
use clap::Parser;
use ratatui::{Terminal, backend::TestBackend};
use std::time::Duration;

fn rows(s: &Snapshot, width: u16, height: u16, review: &Review) -> Vec<String> {
    let mut t = Terminal::new(TestBackend::new(width, height)).unwrap();
    t.draw(|f| draw_review(f, s, false, false, review)).unwrap();
    t.backend()
        .buffer()
        .content
        .chunks(usize::from(width))
        .map(|row| {
            row.iter()
                .map(|c| c.symbol())
                .collect::<String>()
                .trim_end()
                .into()
        })
        .collect()
}

#[test]
fn exact_one_file_watch_uses_only_evidence_in_the_input() {
    let reference: Vec<_> = include_str!("../../../docs/DESIGN.md")
        .split_once("~~~text\n")
        .unwrap()
        .1
        .lines()
        .take(14)
        .collect();
    let structured = rows(&crate::monitor::fixture::api(), 48, 14, &Review::default());
    assert_eq!(structured, reference);
    let pane = rows(&minute(1), 48, 14, &Review::default());
    assert_eq!(pane[..8], reference[..8]);
    assert_eq!(
        pane[8..12],
        [
            "  3 errors in 60s",
            "› 10:42:42     ERROR GET /checkout HTTP 504",
            "  10:42:40     ERROR GET /checkout HTTP 504",
            "  10:42:38     ERROR GET /checkout HTTP 504",
        ]
    );
    assert_eq!(pane[12..], reference[12..]);
}

#[test]
fn selected_background_fills_the_entire_row() {
    let s = minute(60);
    let v = LogView::new(&s);
    let row = preview(&v, &s.recent_errors[0], 48, true, &Review::default());
    assert_eq!(row.width(), 48);
    assert_eq!(row.style.bg, Some(theme::SUBTLE));
    assert_eq!(records(1), "1 record");
}

#[test]
fn the_dock_stays_anchored_up_to_the_standard_breakpoint() {
    let s = minute(60);
    let pane = |w, h| rows(&s, w, h, &Review::default());
    assert_eq!(pane(1, 1), ["t"]);
    for (w, h) in [(47, 14), (48, 13)] {
        assert!(pane(w, h)[7].contains("Resize to 48"));
    }
    for (w, h) in [
        (48, 14),
        (49, 17),
        (48, 26),
        (80, 14),
        (59, 17),
        (60, 18),
        (79, 24),
        (80, 23),
    ] {
        let p = pane(w, h);
        assert_eq!(p[5].chars().nth(31), Some('!'));
        assert!(p[p.len() - 6].contains("3 errors"));
        assert!(p.last().unwrap().ends_with("Space Freeze"));
    }
}

#[test]
fn pending_unknown_and_fresh_are_distinct_from_completed_counts() {
    let mut engine = Engine::new(&Args::parse_from(["tell-tail", "--output=tui"]));
    let pane = |e: &mut Engine, t, state| {
        rows(
            &e.snapshot(Duration::from_secs(t), state, None),
            48,
            14,
            &Review::default(),
        )
    };
    let initial = pane(&mut engine, 0, State::Following);
    assert!(initial[2].contains("Warming up"));
    assert!(initial[8].contains("--from start"));
    assert!(pane(&mut engine, 0, State::Waiting)[8].contains("appear"));
    engine.feed(b"{bad", Duration::ZERO);
    assert!(pane(&mut engine, 0, State::Reading)[1].contains("Partial line"));
    engine.feed(b"\nplain\n", Duration::ZERO);
    let p = pane(&mut engine, 60, State::Reading);
    assert!(p[1].contains("Quiet"));
    assert!(p[3].contains("2 records in 60s"));
    assert!(p[11].contains("Unknown 2   Parse failures 1"), "{p:?}");
    engine.feed(b"ERROR first\tline\n", Duration::from_secs(60));
    let p = pane(&mut engine, 60, State::Reading);
    assert!(p[2].contains("0 errors"));
    assert!(p[9].contains("new ERROR first line"), "{p:?}");
    let p = pane(&mut engine, 121, State::Reading);
    assert!(p[8].contains("outside strip"));
    assert!(p[9].contains("old ERROR"));
}

#[test]
fn fit_paths_graphemes_and_large_values_without_wrapping() {
    assert_eq!(clip("e\u{301}東東", 4, false), "e\u{301}東…");
    let mut s = minute(60);
    s.source = "/one/with-a-very-long-directory/東京/api.log".into();
    let p = rows(&s, 48, 14, &Review::default());
    assert!(p[1].contains("…/api.log"));
    s.source = s.source.replace("one", "two");
    s.history[59] = u64::MAX;
    s.severity_history[59].error = u64::MAX;
    let other = rows(&s, 48, 14, &Review::default());
    assert_ne!(p[1], other[1]);
    assert!(other[2].ends_with("Last 1s ago"));
    assert!(other[3].ends_with("/s"));
    assert!(other[5].contains("!!!"));
    let details = detail_lines(&s, &Review::default(), 0, Rect::new(0, 0, 48, 14));
    assert!(
        details
            .iter()
            .any(|l| l.to_string().contains("18,446,744,073,709,551,615"))
    );
    s.history[59] = 9_000_000;
    s.severity_history[59].error = 8_000_000;
    s.activity.last_record_age_seconds = Some(0.1);
    let busy = rows(&s, 48, 14, &Review::default());
    assert!(
        busy[2].contains(" errors Last <1s ago") || busy[2].contains(" errors  Last <1s ago"),
        "{busy:?}"
    );
}

#[test]
fn inspect_shows_safe_scrollable_context_even_without_errors() {
    let mut engine = Engine::new(&Args::parse_from([
        "tell-tail",
        "--output=tui",
        "--window=7",
    ]));
    engine.feed(b"INFO active\nunfinished", Duration::ZERO);
    let mut s = engine.snapshot(Duration::from_secs(1), State::Following, Some(23));
    s.source = "/one/very/long/path/with/control/\x1b[31m-red/東京/api.log".into();
    let review = Review::default();
    let body = |s: &Snapshot| {
        detail_lines(s, &review, 0, Rect::new(0, 0, 48, 14))
            .into_iter()
            .map(|l| {
                assert!(l.width() <= 46);
                l.to_string().trim_start().to_owned()
            })
            .collect::<String>()
    };
    let text = body(&s);
    for expected in [
        "Window 7s",
        "Window · 100.00% recognized",
        "100.00% recognized",
        "Pending 10 B",
        "Backlog 23 B",
        "東京/api.log",
    ] {
        assert!(text.contains(expected), "{text}");
    }
    assert!(!text.contains('\x1b'));
    engine.discard_partial();
    engine.feed(
        format!("FATAL {}\n", "界".repeat(200)).as_bytes(),
        Duration::from_secs(2),
    );
    let s = engine.snapshot(Duration::from_secs(3), State::Reading, None);
    let text = body(&s);
    assert!(text.contains("FATAL #2"));
    assert!(text.contains("Preview truncated"));
    assert!(text.contains(&"界".repeat(150)));
    assert!(text.contains("skipped 10 B"));
    assert!(text.contains("discarded partials 1"));
}

#[test]
fn retain_only_twenty_examples_without_hiding_the_true_count() {
    let mut engine = Engine::new(&Args::parse_from(["tell-tail", "--output=tui"]));
    engine.feed(&b"ERROR failed\n".repeat(25), Duration::ZERO);
    let s = engine.snapshot(Duration::from_secs(2), State::Reading, None);
    let mut review = Review::default();
    let p = rows(&s, 48, 14, &review);
    assert!(p[8].contains("25 errors in 2s · 20 retained"));
    assert!(p[8].ends_with("1/20"));
    review.fatal_only = true;
    let p = rows(&s, 48, 14, &review);
    assert!(p[2].contains("25 errors"));
    assert!(p[8].contains("No retained fatals"));
}

#[test]
fn inspection_preserves_the_large_dashboard_diagnostics() {
    let mut engine = Engine::new(&Args::parse_from(["tell-tail", "--output=tui"]));
    engine.feed(
        b"ERROR failed\nINFO ready\nplain\n{\"level\":50}\n",
        Duration::ZERO,
    );
    let s = engine.snapshot(Duration::from_secs(2), State::Reading, Some(42));
    for width in [48, 80] {
        let text = detail_lines(&s, &Review::default(), 0, Rect::new(0, 0, width, 24))
            .iter()
            .map(|line| {
                assert!(line.width() <= usize::from(width));
                line.to_string().trim_start().to_owned()
            })
            .collect::<String>();
        for expected in [
            "1 session · 1 window · 25.00%",
            "MiB/s",
            "session 2.0s",
            "Last error 2.0s ago",
            "Backlog 42 B",
            "text 2 · JSON 0",
            "syslog 0",
            "--profile",
        ] {
            assert!(text.contains(expected), "{expected}: {text}");
        }
    }
}

#[test]
fn standard_dock_uses_full_evidence_and_never_infers_timeout_from_status() {
    let mut s = crate::monitor::fixture::api();
    let render = |s: &Snapshot| {
        evidence::lines(&LogView::new(s), &Review::default(), 80, 3)
            .into_iter()
            .map(|l| {
                assert!(l.width() <= 80);
                l.to_string().trim_end().to_owned()
            })
            .collect::<Vec<_>>()
    };
    let rows = render(&s);
    assert_eq!(rows.len(), 8);
    assert!(rows[0].contains("Three upstream timeouts"));
    assert_eq!(
        rows[3],
        "› 10:42:42      GET /checkout         HTTP 504       3.00s        req-614"
    );
    assert!(rows[4].ends_with("3.02s        req-608"));
    assert!(rows[5].ends_with("3.01s        req-601"));
    let original = s.recent_errors[1].preview.clone();
    s.recent_errors[1].preview = r#"{"method":"GET","path":"/cart","status":504}"#.into();
    let rows = render(&s);
    assert_eq!(rows[0], "  3 errors in 60s");
    assert!(rows[4].ends_with("—            —"));
    for invalid in [
        r#""duration_ms":1,"duration_ms":2"#,
        r#""request_id":"\u001b[2J""#,
        r#""duration_ms":-1"#,
    ] {
        s.recent_errors[1].preview =
            format!(r#"{{"method":"GET","path":"/checkout","status":504,{invalid}}}"#).into();
        assert!(render(&s)[2].contains("Severity and preview"));
    }
    s.recent_errors[1].preview = original;
    s.recent_errors[1].truncated = true;
    assert!(render(&s)[2].contains("Severity and preview"));
    s.recent_errors.pop();
    assert!(render(&s)[0].contains("2 retained"));
}

#[test]
fn standard_watch_matches_all_24_rows_of_the_approved_one_file_reference() {
    let mut s = crate::monitor::fixture::api();
    s.source = "checkout/api.log".into();
    let mut t = Terminal::new(TestBackend::new(80, 24)).unwrap();
    t.draw(|f| draw_review(f, &s, false, false, &Review::default()))
        .unwrap();
    let buffer = t.backend().buffer();
    let reference = include_str!("../../../tests/fixtures/monitor/one-80x24.txt");
    assert_eq!(reference.lines().count(), 24);
    for (y, (row, want)) in buffer.content.chunks(80).zip(reference.lines()).enumerate() {
        let text = row.iter().map(|c| c.symbol()).collect::<String>();
        if colors_disabled() && y == 11 {
            assert!(text.trim_end().ends_with("█!█!█!"));
        } else if colors_disabled() && y == 5 {
            assert_eq!(text.trim_end(), want.replace('■', "!"));
        } else {
            assert_eq!(text.trim_end(), want, "row {}", y + 1);
        }
    }
    if !colors_disabled() {
        for x in 0..80 {
            assert_eq!(buffer[(x, 17)].bg, theme::SUBTLE);
            assert_eq!(buffer[(x, 21)].bg, theme::SURFACE);
        }
        assert_eq!(buffer[(60, 11)].fg, theme::INFO);
        assert_eq!(buffer[(62, 11)].fg, theme::INCIDENT);
    }
}

#[test]
fn standard_inspect_marks_only_the_selected_completed_pair() {
    let mut s = crate::monitor::fixture::api();
    let area = Rect::new(0, 0, 80, 24);
    let review = Review::default();
    for (index, id) in ["req-614", "req-608", "req-601"].iter().enumerate() {
        let body = detail_lines(&s, &review, index, area);
        assert_eq!(body[2].to_string(), format!("{}^", " ".repeat(33 - index)));
        assert!(body[7].to_string().contains(id));
        assert!(body[14 - index].to_string().contains('›'));
        assert!(body[18].to_string().contains("Collection continues"));
        assert!(body[19].to_string().contains("ERROR #"));
    }
    for (elapsed, tag) in [(60., "current second"), (125., "outside strip")] {
        s.elapsed_seconds = elapsed;
        s.recent_errors[0].elapsed_seconds = 60.;
        let body = detail_lines(&s, &review, 0, area);
        assert!(body[2].to_string().contains(tag));
    }
}
