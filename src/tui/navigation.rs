//! Navigation owns at most one frozen publication. Key events apply to the
//! frame that was just drawn, even if the reader published while polling.
use super::monitor;
use crate::{
    parse::Level,
    recent::RecentError,
    snapshots::PublishedSnapshot,
    stats::{Snapshot, State},
};
use crossterm::event::KeyCode;
use ratatui::layout::Rect;

#[derive(Default)]
pub(super) struct Navigation {
    pub frozen: Option<PublishedSnapshot>,
    pub review: Review,
    clock_origin: Option<f64>,
}

#[derive(Default)]
pub(super) struct Review {
    pub fatal_only: bool,
    pub offset: usize,
    // None follows the newest match. A chosen record may leave the ring.
    selected: Option<(String, u64)>,
    pub expired: bool,
    pub live_state: Option<State>,
    pub relative_time: bool,
    pub controls: Controls,
}

// The same transitions apply to a file publication and a collector frame.
// Each owner pins its own displayed data and interprets movement in Watch.
#[derive(Default)]
pub(super) struct Controls {
    pub help: bool,
    pub inspect: Option<Inspect>,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Action {
    Handled,
    Pin,
    Resume,
    Detail,
    Watch,
}

impl Controls {
    pub fn key(&mut self, code: KeyCode, frozen: bool, selected: Option<usize>) -> Action {
        match code {
            KeyCode::Char('?') => self.help = !self.help,
            KeyCode::Esc if self.help => self.help = false,
            KeyCode::Esc => self.inspect = None,
            KeyCode::Char(' ') => {
                self.help = false;
                self.inspect = None;
                return if frozen { Action::Resume } else { Action::Pin };
            }
            _ if self.help => (),
            _ if self.inspect.is_some() => return Action::Detail,
            KeyCode::Enter => {
                if let Some(index) = selected {
                    self.inspect = Some(Inspect::new(index));
                    if !frozen {
                        return Action::Pin;
                    }
                }
            }
            _ => return Action::Watch,
        }
        Action::Handled
    }
}

#[derive(Clone, Copy)]
pub(super) struct Inspect {
    // The cursor is positional only inside the immutable pinned publication.
    pub index: usize,
    pub scroll: usize,
}

impl Navigation {
    pub fn displayed<'a>(&'a self, current: &'a PublishedSnapshot) -> &'a Snapshot {
        &self.frozen.as_ref().unwrap_or(current).snapshot
    }

    pub fn refresh(&mut self, current: &PublishedSnapshot) {
        let s = &current.snapshot;
        self.review.live_state = self
            .frozen
            .as_ref()
            .filter(|pin| pin.snapshot.state != s.state)
            .map(|_| s.state);
        if self.frozen.is_none() {
            // The engine only records monotonic offsets. After a wall-clock
            // discontinuity, avoid assigning a new time to an old record.
            let origin = s.observed_at_unix_seconds - s.elapsed_seconds;
            let start = self.clock_origin.get_or_insert(origin);
            self.review.relative_time |= !origin.is_finite() || (origin - *start).abs() > 1.0;
            self.review.track(s);
        }
    }

    pub fn key(&mut self, code: KeyCode, current: PublishedSnapshot, area: Rect) {
        let selected = monitor::fits(area).then_some(self.review.offset);
        match self
            .review
            .controls
            .key(code, self.frozen.is_some(), selected)
        {
            Action::Handled => (),
            Action::Pin => self.frozen = Some(current),
            Action::Resume => self.frozen = None,
            Action::Detail => {
                if monitor::fits(area)
                    && let Some(pin) = &self.frozen
                {
                    self.review.detail_key(code, &pin.snapshot, area);
                }
            }
            Action::Watch if code == KeyCode::Char('f') => {
                self.review.fatal_only = !self.review.fatal_only;
                self.review.follow();
            }
            Action::Watch => {
                if monitor::fits(area) {
                    let displayed = self.frozen.as_ref().unwrap_or(&current);
                    self.review.scroll(code, &displayed.snapshot);
                }
            }
        }
    }
}

impl Inspect {
    pub fn new(index: usize) -> Self {
        Self { index, scroll: 0 }
    }

    pub fn navigate(&mut self, key: KeyCode, area: Rect, count: usize, lines: usize) {
        let page = usize::from(area.height.saturating_sub(5)).max(1);
        let max = lines.saturating_sub(page);
        let pos = self.scroll.min(max);
        self.scroll = match key {
            KeyCode::Left | KeyCode::Right if count > 0 => {
                self.index = if key == KeyCode::Left {
                    (self.index + 1).min(count - 1)
                } else {
                    self.index.saturating_sub(1)
                };
                0
            }
            KeyCode::Up => pos.saturating_sub(1),
            KeyCode::Down => pos + 1,
            KeyCode::PageUp => pos.saturating_sub(page),
            KeyCode::PageDown => pos + page,
            KeyCode::Home => 0,
            KeyCode::End => max,
            _ => pos,
        }
        .min(max);
    }
}

impl Review {
    fn detail_key(&mut self, key: KeyCode, s: &Snapshot, area: Rect) {
        let Some(mut detail) = self.controls.inspect else {
            return;
        };
        let count = if self.expired {
            0
        } else {
            self.entries(s).len()
        };
        let lines = monitor::detail_lines(s, self, detail.index, area).len();
        detail.navigate(key, area, count, lines);
        self.controls.inspect = Some(detail);
    }

    pub fn entries<'a>(&self, s: &'a Snapshot) -> Vec<&'a RecentError> {
        s.recent_errors
            .iter()
            .filter(|e| !self.fatal_only || e.level == Level::Fatal)
            .collect()
    }

    fn track(&mut self, s: &Snapshot) {
        if let Some((session, id)) = &self.selected {
            let found = self
                .entries(s)
                .iter()
                .position(|e| e.record == *id && session == &s.session_id);
            self.expired = found.is_none();
            if let Some(index) = found {
                self.offset = index;
            }
        }
    }

    fn follow(&mut self) {
        self.selected = None;
        self.expired = false;
        self.offset = 0;
    }

    pub fn scroll(&mut self, key: KeyCode, s: &Snapshot) {
        let entries = self.entries(s);
        let index = match key {
            KeyCode::Down => self.offset.saturating_add(1),
            KeyCode::PageDown => self.offset.saturating_add(5),
            KeyCode::Up => self.offset.saturating_sub(1),
            KeyCode::PageUp => self.offset.saturating_sub(5),
            KeyCode::End => usize::MAX,
            KeyCode::Home => 0,
            _ => return,
        }
        .min(entries.len().saturating_sub(1));
        if index == 0 {
            self.follow();
        } else {
            self.offset = index;
            self.selected = Some((s.session_id.clone(), entries[index].record));
            self.expired = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{cli::Args, engine::Engine};
    use clap::Parser;
    use std::time::Duration;

    const SMALL: Rect = Rect::new(0, 0, 48, 14);

    fn publish(engine: &mut Engine, generation: u64, lines: &[u8]) -> PublishedSnapshot {
        let t = Duration::from_secs(generation);
        engine.feed(lines, t);
        PublishedSnapshot {
            generation,
            snapshot: engine.snapshot(t, State::Reading, None),
        }
    }

    #[test]
    fn only_live_inspection_requests_a_new_pin_and_help_intercepts_movement() {
        let mut controls = Controls::default();
        let space = KeyCode::Char(' ');
        assert_eq!(controls.key(KeyCode::Enter, false, None), Action::Handled);
        assert!(controls.inspect.is_none());
        assert_eq!(controls.key(KeyCode::Enter, false, Some(2)), Action::Pin);
        assert_eq!(controls.inspect.unwrap().index, 2);
        controls.key(KeyCode::Char('?'), true, None);
        assert_eq!(controls.key(KeyCode::Down, true, None), Action::Handled);
        controls.key(KeyCode::Esc, true, None);
        assert_eq!(controls.key(KeyCode::Down, true, None), Action::Detail);
        controls.key(KeyCode::Esc, true, None);
        assert_eq!(controls.key(KeyCode::Down, true, None), Action::Watch);
        assert_eq!(controls.key(KeyCode::Enter, true, Some(1)), Action::Handled);
        assert_eq!(controls.inspect.unwrap().index, 1);
        controls.key(KeyCode::Char('?'), true, None);
        assert_eq!(controls.key(space, true, None), Action::Resume);
        assert!(!controls.help && controls.inspect.is_none());
        assert_eq!(controls.key(space, false, None), Action::Pin);
    }

    #[test]
    fn detail_scroll_clamps_after_resize_and_resets_only_when_stepping_through_evidence() {
        let mut detail = Inspect::new(0);
        detail.navigate(KeyCode::PageDown, SMALL, 2, 30);
        assert_eq!(detail.scroll, 9);
        detail.navigate(KeyCode::End, SMALL, 2, 30);
        assert_eq!(detail.scroll, 21);
        detail.navigate(KeyCode::Up, Rect::new(0, 0, 80, 24), 2, 30);
        assert_eq!(detail.scroll, 10);
        detail.navigate(KeyCode::Left, SMALL, 0, 30);
        assert_eq!((detail.index, detail.scroll), (0, 10));
        detail.navigate(KeyCode::Left, SMALL, 2, 30);
        assert_eq!((detail.index, detail.scroll), (1, 0));
        detail.navigate(KeyCode::Right, SMALL, 2, 30);
        assert_eq!(detail.index, 0);
    }

    #[test]
    fn live_selection_survives_insertions_but_never_aliases_an_evicted_record() {
        let mut nav = Navigation::default();
        let mut engine = Engine::new(&Args::parse_from(["tell-tail", "--output=tui"]));
        let first = publish(&mut engine, 1, b"ERROR first\nERROR second\n");
        nav.key(KeyCode::Down, first, SMALL);
        let next = publish(&mut engine, 2, b"ERROR third\n");
        nav.refresh(&next);
        assert!(nav.frozen.is_none());
        assert_eq!(nav.review.offset, 2);
        let mut other = next.clone();
        other.snapshot.session_id.push('x');
        nav.refresh(&other);
        assert!(nav.review.expired);
        nav.refresh(&next);
        assert!(!nav.review.expired);
        nav.key(KeyCode::Char(' '), next, SMALL);
        let mut later = publish(&mut engine, 3, &b"ERROR later\n".repeat(21));
        later.snapshot.state = State::Waiting;
        nav.refresh(&later);
        assert_eq!(nav.review.live_state, Some(State::Waiting));
        assert_eq!(nav.displayed(&later).totals.records, 3);
        nav.key(KeyCode::Char(' '), later.clone(), SMALL);
        nav.refresh(&later);
        assert!(nav.review.expired);
        nav.key(KeyCode::Home, later.clone(), SMALL);
        assert!(!nav.review.expired);
        assert_eq!(nav.review.offset, 0);
        nav.key(KeyCode::PageDown, later.clone(), SMALL);
        assert_eq!(nav.review.offset, 5);
        nav.key(KeyCode::Char('f'), later.clone(), SMALL);
        assert!(nav.review.entries(&later.snapshot).is_empty());
        assert!(nav.frozen.is_none());
    }

    #[test]
    fn resizing_keeps_live_selection_and_the_frozen_record_across_layouts() {
        let mut engine = Engine::new(&Args::parse_from(["tell-tail", "--output=tui"]));
        let current = publish(&mut engine, 1, b"ERROR one\nERROR two\n");
        let later = publish(&mut engine, 2, b"ERROR three\n");
        for (w, h) in [
            (48, 14),
            (59, 17),
            (60, 18),
            (79, 23),
            (79, 24),
            (80, 23),
            (80, 24),
            (120, 40),
        ] {
            let area = Rect::new(0, 0, w, h);
            let mut nav = Navigation::default();
            nav.key(KeyCode::Down, current.clone(), area);
            assert!(nav.frozen.is_none());
            assert_eq!(nav.review.offset, 1);
            nav.key(KeyCode::Enter, current.clone(), area);
            nav.refresh(&later);
            assert_eq!(nav.review.controls.inspect.unwrap().index, 1);
            nav.key(KeyCode::Esc, later.clone(), SMALL);
            assert_eq!(
                nav.displayed(&later).recent_errors[nav.review.offset].record,
                1
            );
            nav.key(KeyCode::Char(' '), later.clone(), area);
            nav.refresh(&later);
            assert!(nav.frozen.is_none());
            assert_eq!(nav.review.offset, 2);
        }
    }

    #[test]
    fn inspect_pins_the_displayed_generation_and_back_restores_watch() {
        let mut engine = Engine::new(&Args::parse_from(["tell-tail", "--output=tui"]));
        let first = publish(&mut engine, 1, b"ERROR first\nFATAL second\nERROR third\n");
        let later = publish(&mut engine, 2, b"ERROR fourth\n");
        for manual_freeze in [false, true] {
            let mut nav = Navigation::default();
            nav.key(KeyCode::Down, first.clone(), SMALL);
            if manual_freeze {
                nav.key(KeyCode::Char(' '), first.clone(), SMALL);
            }
            let at_enter = if manual_freeze { &later } else { &first };
            nav.key(KeyCode::Enter, at_enter.clone(), SMALL);
            nav.refresh(&later);
            assert_eq!(nav.frozen.as_ref().unwrap().generation, 1);
            assert_eq!(nav.review.controls.inspect.unwrap().index, 1);
            nav.key(KeyCode::Left, later.clone(), SMALL);
            assert_eq!(nav.review.controls.inspect.unwrap().index, 2);
            nav.key(KeyCode::End, later.clone(), SMALL);
            assert!(nav.review.controls.inspect.unwrap().scroll > 0);
            nav.key(KeyCode::Char('?'), later.clone(), SMALL);
            nav.key(KeyCode::Esc, later.clone(), SMALL);
            assert!(!nav.review.controls.help);
            assert!(nav.review.controls.inspect.is_some());
            nav.key(KeyCode::Esc, later.clone(), SMALL);
            assert!(nav.review.controls.inspect.is_none());
            assert_eq!(nav.review.offset, 1);
            assert_eq!(nav.displayed(&later).totals.records, 3);
            nav.key(KeyCode::Char(' '), later.clone(), SMALL);
            nav.refresh(&later);
            assert_eq!(nav.review.offset, 2);
            assert_eq!(nav.displayed(&later).totals.records, 4);
        }
    }

    #[test]
    fn clock_jump_falls_back_to_elapsed_time_without_reassigning_events() {
        let mut engine = Engine::new(&Args::parse_from(["tell-tail", "--output=tui"]));
        let mut nav = Navigation::default();
        let first = publish(&mut engine, 1, b"ERROR first\n");
        nav.refresh(&first);
        let mut later = publish(&mut engine, 3, b"");
        later.snapshot.observed_at_unix_seconds += 3600.0;
        nav.refresh(&later);
        let lines = monitor::detail_lines(&later.snapshot, &nav.review, 0, SMALL);
        assert!(lines[0].to_string().contains("Received 2.0s ago"));
    }
}
