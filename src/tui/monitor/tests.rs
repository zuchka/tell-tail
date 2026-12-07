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
fn only_the_new_size_range_gets_the_dock() {
    let s = minute(60);
    let pane = |w, h| rows(&s, w, h, &Review::default());
    assert_eq!(pane(1, 1), ["t"]);
    for (w, h) in [(47, 14), (48, 13)] {
        assert!(pane(w, h)[7].contains("Resize to 48"));
    }
    assert!(pane(60, 18).join("\n").contains("UNKNOWN"));
    for (w, h) in [(48, 14), (49, 17), (48, 26), (80, 14)] {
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
}
