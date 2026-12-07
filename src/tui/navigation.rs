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
    pub help: bool,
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
        match code {
            KeyCode::Char('?') => self.help = !self.help,
            KeyCode::Esc => self.help = false,
            KeyCode::Char(' ') => {
                self.help = false;
                if self.frozen.take().is_none() {
                    self.frozen = Some(current);
                }
            }
            _ if self.help => (),
            KeyCode::Char('f') => {
                self.review.fatal_only = !self.review.fatal_only;
                self.review.follow();
            }
            KeyCode::Up
            | KeyCode::Down
            | KeyCode::PageUp
            | KeyCode::PageDown
            | KeyCode::Home
            | KeyCode::End => {
                // Preserve the legacy dashboard's freeze-on-scroll behavior.
                let displayed = if monitor::fits(area) {
                    self.frozen.as_ref().unwrap_or(&current)
                } else {
                    self.frozen.get_or_insert(current)
                };
                self.review.scroll(code, &displayed.snapshot);
            }
            _ => (),
        }
    }
}

impl Review {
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
            _ => self.offset,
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
}
