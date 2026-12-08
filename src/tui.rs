mod attach;
pub use attach::attach;
mod monitor;
mod navigation;
mod session;
mod theme;

use crate::{
    output::percent, parse::Level, platform::StdoutWriter, runtime::Running, stats::Snapshot,
};
use crossterm::{
    cursor::{MoveTo, Show},
    execute,
    terminal::{self, Clear, ClearType, EnterAlternateScreen, LeaveAlternateScreen},
};
use navigation::{Navigation, Review};
use ratatui::{
    Frame, Terminal,
    backend::CrosstermBackend,
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Paragraph},
};
use std::{
    cell::RefCell,
    io::{self, IsTerminal, Write},
    rc::Rc,
    sync::{Arc, atomic::AtomicUsize},
};

pub fn available() -> bool {
    io::stdout().is_terminal()
        && std::env::var("TERM").is_ok_and(|term| term != "dumb")
        && std::fs::File::open("/dev/tty").is_ok()
}
struct SharedWriter(Rc<RefCell<StdoutWriter>>);
impl Write for SharedWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.borrow_mut().write(bytes)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.0.borrow_mut().flush()
    }
}
struct Restore {
    terminal: Option<Terminal<CrosstermBackend<SharedWriter>>>,
    writer: Rc<RefCell<StdoutWriter>>,
}
fn restore_screen() {
    let _ = terminal::disable_raw_mode();
    if let Ok(mut writer) = StdoutWriter::new(Arc::new(AtomicUsize::new(1))) {
        let _ = execute!(writer, LeaveAlternateScreen, Show);
    }
}
impl Drop for Restore {
    fn drop(&mut self) {
        // Stop an in-flight frame before sending cleanup through a fresh writer.
        self.writer.borrow_mut().discard();
        drop(self.terminal.take());
        restore_screen();
    }
}
fn open_terminal(writer: StdoutWriter) -> io::Result<Restore> {
    std::panic::set_hook(Box::new(|info| {
        let _ = terminal::disable_raw_mode();
        crate::writer::diagnostic(&format!("tell-tail: {info}\n"));
        // The guard restores the screen during unwinding, after stopping output.
    }));
    let writer = Rc::new(RefCell::new(writer));
    let terminal = Terminal::new(CrosstermBackend::new(SharedWriter(writer.clone())))?;
    let mut restore = Restore {
        terminal: Some(terminal),
        writer,
    };
    terminal::enable_raw_mode()?;
    let terminal = restore.terminal.as_mut().expect("active terminal");
    // Fullscreen output does not need a cursor-position query (which can wait
    // several seconds for a terminal response and bypass our output writer).
    execute!(
        terminal.backend_mut(),
        EnterAlternateScreen,
        Clear(ClearType::All),
        MoveTo(0, 0)
    )?;
    Ok(restore)
}

pub fn run(
    running: &mut Running,
    writer: StdoutWriter,
    stop: Arc<AtomicUsize>,
) -> io::Result<Snapshot> {
    use clap::Parser;
    run_files(
        running,
        writer,
        stop,
        &crate::cli::Args::parse_from(["tell-tail"]),
    )
}

pub fn run_files(
    running: &mut Running,
    writer: StdoutWriter,
    stop: Arc<AtomicUsize>,
    args: &crate::cli::Args,
) -> io::Result<Snapshot> {
    let mut session = session::Session::new(Some(args), &args.add_source)?;
    let mut restore = open_terminal(writer)?;
    let terminal = restore.terminal.as_mut().expect("active terminal");
    let reader = running.snapshot_reader();
    let mut nav = Navigation::default();
    loop {
        let current = reader.latest();
        nav.refresh(&current);
        let multi = session.primary(&current);
        let area = terminal
            .draw(|frame| {
                if let Some(live) = &multi {
                    session.draw(frame, live);
                } else {
                    draw_review(
                        frame,
                        nav.displayed(&current),
                        nav.frozen.is_some(),
                        nav.review.controls.help,
                        &nav.review,
                    );
                }
                session.overlay(frame);
            })?
            .area;
        if current.snapshot.state.is_final() {
            return Ok(current.snapshot);
        }
        if running.is_finished() {
            running.join()?;
            continue;
        }
        if let Some(code) = session.poll(&stop)? {
            let can_add = multi.is_some()
                || (monitor::fits(area) && nav.frozen.is_none() && !nav.review.controls.help);
            if !session.handle(code, multi.as_ref(), can_add) {
                nav.key(code, current, area);
            }
        }
    }
}

pub(crate) fn run_sources(
    signals: &crate::runtime::Signals,
    paths: &[std::path::PathBuf],
    read_only: bool,
    mut source: impl FnMut() -> io::Result<crate::monitor::frame::Frame>,
) -> io::Result<i32> {
    let mut session = session::Session::new(None, paths)?;
    session.read_only(read_only);
    let mut restore = open_terminal(StdoutWriter::new(signals.requested.clone())?)?;
    let terminal = restore.terminal.as_mut().expect("active terminal");
    while signals.requested.load(std::sync::atomic::Ordering::Relaxed) == 0 {
        let mut live = source()?;
        session.prepend_files(&mut live);
        terminal.draw(|frame| {
            session.draw(frame, &live);
            session.overlay(frame);
        })?;
        if let Some(key) = session.poll(&signals.requested)? {
            session.handle(key, Some(&live), !read_only);
        }
    }
    let sig = signals.requested.load(std::sync::atomic::Ordering::Relaxed);
    Ok(if sig > 1 { 128 + sig as i32 } else { 0 })
}

pub fn draw(frame: &mut Frame, s: &Snapshot, frozen: bool, help: bool) {
    draw_review(frame, s, frozen, help, &Review::default());
}

fn activity_summary(s: &Snapshot) -> String {
    let age = |value: Option<f64>| {
        value.map_or_else(|| "none observed".into(), |v| format!("{v:.1}s ago"))
    };
    format!(
        "Last record: {} · last error: {}",
        age(s.activity.last_record_age_seconds),
        age(s.activity.last_error_age_seconds)
    )
}

fn waiting_hint(s: &Snapshot) -> &'static str {
    if s.state.is_final() {
        "No complete records observed in this session."
    } else if s.state == crate::stats::State::Waiting {
        "Waiting for the input file to appear."
    } else if s.pending_bytes > 0 {
        "Partial record buffered; waiting for a newline."
    } else if s.state == crate::stats::State::Following {
        "Following new records; --from start includes existing lines."
    } else {
        "Waiting for complete records from the input."
    }
}

fn draw_review(frame: &mut Frame, s: &Snapshot, frozen: bool, help: bool, review: &Review) {
    let area = frame.area();
    frame.render_widget(
        Block::default().style(Style::default().fg(theme::TEXT).bg(theme::CANVAS)),
        area,
    );
    if monitor::fits(area) {
        monitor::draw(frame, s, frozen, help, review);
        return;
    }
    frame.render_widget(
        Paragraph::new(vec![
            Line::from(vec![
                Span::styled(
                    "tell-tail",
                    Style::default()
                        .fg(theme::BRAND)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!(" · {:?}", s.state),
                    Style::default().fg(theme::state(s.state)),
                ),
            ]),
            Line::raw(format!(
                "{} records · {} bytes",
                s.totals.records, s.bytes_read
            )),
            Line::from(vec![
                Span::styled(
                    format!("warn {}", percent(s.window.warning_ratio)),
                    Style::default().fg(theme::WARNING),
                ),
                Span::raw(" · "),
                Span::styled(
                    format!("error {}", percent(s.window.error_ratio)),
                    Style::default().fg(theme::INCIDENT),
                ),
            ]),
            Line::styled(
                format!("Unknown: {}", s.totals.levels.get(Level::Unknown)),
                Style::default().fg(theme::INFO),
            ),
            Line::raw(format!("Parse failures: {}", s.totals.parse_failures)),
            Line::raw(format!(
                "Severity recognized: {} (window)",
                percent(s.window.counts.recognized_ratio())
            )),
            Line::raw(activity_summary(s)),
            Line::styled(
                "Resize to 48 × 14 for monitor",
                Style::default().fg(theme::MUTED),
            ),
            Line::styled("q quit · space freeze", Style::default().fg(theme::MUTED)),
        ]),
        area,
    );
    monitor::no_color(frame);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        parse::Classification,
        stats::{State, Stats},
    };
    use crossterm::event::KeyCode;
    use ratatui::backend::TestBackend;
    use std::time::Duration;

    #[test]
    fn activity_ages_and_file_waiting_guidance_are_visible() {
        let mut stats = Stats::new(1, "app.log".into());
        let waiting = stats.snapshot(Duration::from_secs(2), State::Following, 0, Some(0));
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        terminal.draw(|f| draw(f, &waiting, false, false)).unwrap();
        let text = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|c| c.symbol())
            .collect::<String>();
        assert!(text.contains("--from start"));
        assert!(text.contains("Last input —"));
        stats.record(
            Classification {
                level: Level::Fatal,
                parse_failure: false,
            },
            false,
            Duration::from_secs(3),
        );
        let idle = stats.snapshot(Duration::from_secs(5), State::Following, 0, Some(0));
        terminal.draw(|f| draw(f, &idle, true, false)).unwrap();
        let text = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|c| c.symbol())
            .collect::<String>();
        assert!(text.contains("Last input 2s ago"));
        assert!(
            monitor::detail_lines(
                &idle,
                &Review::default(),
                0,
                ratatui::layout::Rect::new(0, 0, 80, 24)
            )
            .iter()
            .any(|l| l.to_string().contains("Last error 2.0s ago"))
        );
        assert!(text.contains("Ⅱ FROZEN"));
    }

    #[test]
    fn narrow_chart_keeps_the_newest_completed_second() {
        let mut snapshot = Stats::new(60, "stdin".into()).snapshot(
            Duration::from_secs(60),
            State::Following,
            0,
            None,
        );
        snapshot.history = vec![0; 60];
        snapshot.history[59] = 100;
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        terminal.draw(|f| draw(f, &snapshot, false, false)).unwrap();
        let buffer = terminal.backend().buffer();
        assert_eq!(buffer[(66, 6)].symbol(), "█");
        assert_eq!(buffer[(1, 6)].symbol(), " ");
    }

    #[test]
    fn recent_errors_can_be_filtered_and_scrolled_without_losing_metrics() {
        use clap::Parser;
        let mut engine = crate::engine::Engine::new(&crate::cli::Args::parse_from([
            "tell-tail",
            "--output",
            "tui",
        ]));
        engine.feed(
            b"ERROR first\nFATAL second\nERROR third\n",
            Duration::from_secs(1),
        );
        let snapshot = engine.snapshot(Duration::from_secs(2), State::Following, None);
        let mut review = Review::default();
        for (width, height) in [(60, 20), (80, 24), (120, 40)] {
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            terminal
                .draw(|f| draw_review(f, &snapshot, true, false, &review))
                .unwrap();
            let text = terminal
                .backend()
                .buffer()
                .content
                .iter()
                .map(|c| c.symbol())
                .collect::<String>();
            assert!(text.contains("ERROR third"), "{width}x{height}: {text}");
            assert!(text.contains("3 records in 2s"));
            assert!(text.contains("3 errors"));
            assert!(text.contains("Ⅱ FROZEN"));
        }
        review.scroll(KeyCode::End, &snapshot);
        assert_eq!(
            review.entries(&snapshot)[review.offset].preview.as_ref(),
            "ERROR first"
        );
        review.scroll(KeyCode::Home, &snapshot);
        review.fatal_only = true;
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        terminal
            .draw(|f| draw_review(f, &snapshot, false, false, &review))
            .unwrap();
        let text = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|c| c.symbol())
            .collect::<String>();
        assert!(text.contains("FATAL second"));
        assert!(!text.contains("ERROR third"));
        assert!(!text.contains("ERROR first"));
    }
    #[test]
    fn unknown_and_parse_failures_remain_visible_in_compact_view() {
        let mut stats = Stats::new(60, "stdin".into());
        stats.record(
            Classification {
                level: Level::Unknown,
                parse_failure: true,
            },
            false,
            Duration::ZERO,
        );
        let snapshot = stats.snapshot(Duration::from_secs(1), State::Following, 0, None);
        for (width, height) in [(20, 8), (40, 10), (60, 22), (100, 26)] {
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            terminal
                .draw(|frame| draw(frame, &snapshot, false, false))
                .unwrap();
            let text = terminal
                .backend()
                .buffer()
                .content
                .iter()
                .map(|cell| cell.symbol())
                .collect::<String>();
            let sep = if width < 48 { ": " } else { " " };
            assert!(
                text.contains(&format!("Parse failures{sep}1")),
                "{width}x{height}: {text}"
            );
            assert!(text.contains(&format!("Unknown{sep}1")));
        }
    }

    #[test]
    fn dashboard_contains_counts_and_handles_small_terminals() {
        let mut stats = Stats::new(60, "app.log".into());
        stats.record(
            Classification {
                level: Level::Error,
                parse_failure: false,
            },
            false,
            Duration::ZERO,
        );
        let s = stats.snapshot(Duration::from_secs(1), State::Following, 4, Some(5));
        for (width, height) in [(120, 40), (100, 26), (80, 24), (60, 18), (20, 5), (1, 1)] {
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            terminal.draw(|f| draw(f, &s, true, false)).unwrap();
            let text = terminal
                .backend()
                .buffer()
                .content
                .iter()
                .map(|c| c.symbol())
                .collect::<String>();
            if width >= 48 {
                assert!(text.contains("1 error"));
                assert!(text.contains("100.00%"));
                assert!(text.contains("Error previews unavailable"));
                assert!(text.contains("Space Live"));
            }
        }
    }
}
