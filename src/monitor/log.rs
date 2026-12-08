//! Interactive log measurements. The configured rolling window belongs to
//! metrics and alerts, whereas the strip always uses completed seconds.
use crate::stats::{Snapshot, State};

pub(crate) const MARKS: usize = 30;
const QUIET_SECONDS: f64 = 30.0;

#[derive(Clone, Copy, Default, Debug, serde::Serialize, serde::Deserialize)]
pub(crate) struct Mark {
    pub seconds: u8,
    pub records: u64,
    pub errors: u64,
}

impl Mark {
    pub fn rate(self) -> Option<f64> {
        (self.seconds != 0).then(|| self.records as f64 / f64::from(self.seconds))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Period {
    Older,
    Covered,
    Open,
}

pub(crate) struct LogView<'a> {
    pub snapshot: &'a Snapshot,
    pub strip: [Mark; MARKS],
    pub total: Mark,
    pub last_rate: Option<u64>,
}

impl<'a> LogView<'a> {
    pub fn new(snapshot: &'a Snapshot) -> Self {
        Self::aligned(snapshot, 0)
    }

    // Offset is the distance from this reader's last complete second to
    // the common right edge. Missing seconds are never filled with zeros.
    pub fn aligned(snapshot: &'a Snapshot, offset: i64) -> Self {
        let mut strip = [Mark::default(); MARKS];
        let mut total = Mark::default();
        // Work backwards so an odd startup second belongs to the oldest
        // partial pair. Unseen cells stay distinct from observed zeroes.
        for (i, (&records, severity)) in snapshot
            .history
            .iter()
            .rev()
            .zip(snapshot.severity_history.iter().rev())
            .take(MARKS * 2)
            .enumerate()
        {
            let position = i as i64 + offset;
            if !(0..60).contains(&position) {
                continue;
            }
            for bucket in [&mut strip[MARKS - 1 - position as usize / 2], &mut total] {
                bucket.seconds += 1;
                bucket.records = bucket.records.saturating_add(records);
                bucket.errors = bucket.errors.saturating_add(severity.error);
            }
        }
        Self {
            snapshot,
            strip,
            total,
            last_rate: usize::try_from(-offset)
                .ok()
                .and_then(|i| snapshot.history.iter().rev().nth(i).copied()),
        }
    }

    pub fn period(&self, elapsed: f64) -> Period {
        let end = self.snapshot.elapsed_seconds.floor();
        if elapsed >= end {
            Period::Open
        } else if elapsed < end - f64::from(self.total.seconds) {
            Period::Older
        } else {
            Period::Covered
        }
    }

    pub fn quiet(&self) -> bool {
        let s = self.snapshot;
        matches!(s.state, State::Reading | State::Following)
            && s.pending_bytes == 0
            && s.activity
                .last_record_age_seconds
                .is_some_and(|age| age >= QUIET_SECONDS)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::{cli::Args, engine::Engine};
    use clap::Parser;
    use std::time::Duration;

    // Same two-second averages as the one-file reference in docs/DESIGN.md.
    pub(crate) fn minute(window: u32) -> Snapshot {
        minute_with(window, |_| "ERROR GET /checkout HTTP 504".into())
    }

    pub(crate) fn minute_with(window: u32, error_line: impl Fn(usize) -> String) -> Snapshot {
        let mut engine = Engine::new(&Args::parse_from([
            "tell-tail",
            "api.log",
            "--output=tui",
            &format!("--window={window}"),
        ]));
        let rates = [
            138, 112, 108, 72, 95, 101, 139, 168, 124, 103, 81, 76, 102, 154, 112, 96, 56, 74, 109,
            158, 141, 96, 114, 95, 135, 162, 193, 157, 171, 178,
        ];
        for (i, rate) in rates.into_iter().enumerate() {
            for second in 0..2 {
                let t = 2 * i + second;
                let count = match t {
                    58 => 174,
                    59 => 182,
                    _ => rate,
                };
                let at = Duration::from_secs(t as u64);
                let error = matches!(t, 55 | 57 | 59);
                engine.feed(&b"INFO request\n".repeat(count - usize::from(error)), at);
                if error {
                    engine.feed(format!("{}\n", error_line(t)).as_bytes(), at);
                }
            }
        }
        let mut s = engine.snapshot(Duration::from_secs(60), State::Following, Some(0));
        s.observed_at_unix_seconds = 38_563.0; // 10:42:43 UTC
        s
    }

    #[test]
    fn completed_minute_is_independent_of_the_configured_window() {
        for window in [1, 60, 3600] {
            let s = minute(window);
            let v = LogView::new(&s);
            assert_eq!(v.last_rate, Some(182));
            assert_eq!((v.total.records, v.total.errors), (7240, 3));
            assert_eq!(format!("{:.1}", v.total.rate().unwrap()), "120.7");
            assert_eq!(v.strip[29].rate(), Some(178.0));
            assert!(v.strip[27..].iter().all(|m| m.errors == 1));
            assert_eq!(v.snapshot.activity.last_record_age_seconds, Some(1.0));
            let records: Vec<_> = s.recent_errors.iter().map(|e| e.record).collect();
            assert_eq!(records, [7240, 6884, 6542]);
            assert!(!v.quiet());
        }
    }

    #[test]
    fn partial_pairs_open_errors_and_expiry_use_elapsed_time() {
        let mut engine = Engine::new(&Args::parse_from(["tell-tail", "--output=tui"]));
        engine.feed(b"FATAL crash\nINFO ok\n", Duration::ZERO);
        let snapshot = |e: &mut Engine, t| e.snapshot(Duration::from_secs(t), State::Reading, None);
        let initial = snapshot(&mut engine, 0);
        let v = LogView::new(&initial);
        assert_eq!(v.last_rate, None);
        assert_eq!(v.total.rate(), None);
        assert_eq!(
            v.period(initial.recent_errors[0].elapsed_seconds),
            Period::Open
        );
        let odd = snapshot(&mut engine, 3);
        let v = LogView::new(&odd);
        assert_eq!(v.strip[27].rate(), None);
        assert_eq!(v.strip[28].rate(), Some(2.0));
        assert_eq!(v.strip[29].rate(), Some(0.0));
        assert_eq!(v.last_rate, Some(0));
        assert_eq!(v.total.errors, 1);
        assert_eq!(v.period(0.0), Period::Covered);
        let mut idle = snapshot(&mut engine, 61);
        let v = LogView::new(&idle);
        assert!(v.quiet());
        assert_eq!(v.total.errors, 0);
        assert_eq!(v.period(0.0), Period::Older);
        idle.pending_bytes = 1;
        assert!(!LogView::new(&idle).quiet());
        idle.pending_bytes = 0;
        idle.state = State::Waiting;
        assert!(!LogView::new(&idle).quiet());
    }
}
