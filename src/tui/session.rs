use super::{
    Navigation, draw_review,
    monitor::{self, multi::Viewer},
    theme,
};
use crate::{
    cli::Args,
    file_policy::MAX_PATH_BYTES,
    monitor::{
        files::{self, Files},
        frame::{Frame, Row},
    },
    snapshots::PublishedSnapshot,
};
use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use ratatui::{
    layout::Rect,
    style::Style,
    widgets::{Clear, Paragraph},
};
use std::{
    io,
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
    time::Duration,
};

// Bind the key to exactly the view that was drawn before polling. Only a
// session with peers needs a projected frame for a launch file or stdin.
pub(super) enum View<'a> {
    File(&'a mut Navigation, &'a PublishedSnapshot),
    Sources(Frame),
}

pub(super) struct Session {
    files: Files,
    viewer: Viewer,
    prompt: Option<(char, String)>,
    feedback: Option<String>,
}

impl Session {
    pub fn new(args: Option<&Args>, paths: &[PathBuf]) -> io::Result<Self> {
        let mut files = Files::new(args);
        for path in paths {
            files.add(path.clone())?;
        }
        Ok(Self {
            files,
            viewer: Viewer::default(),
            prompt: None,
            feedback: None,
        })
    }

    pub fn project(paths: &[PathBuf]) -> io::Result<Self> {
        let mut session = Self::new(None, &[])?;
        session.viewer.project = true;
        for path in paths {
            session.files.add_file(path.clone(), true)?;
        }
        Ok(session)
    }

    pub fn primary<'a>(&mut self, nav: &'a mut Navigation, p: &'a PublishedSnapshot) -> View<'a> {
        nav.refresh(p);
        if self.files.is_empty() {
            self.viewer.set_focus(None);
            return View::File(nav, p);
        }
        let mut frame = Frame::new(p.snapshot.session_id.clone(), crate::mcp::time::now_ms());
        frame.push(Row::log(
            "primary".into(),
            files::label(p.snapshot.source.as_ref()),
            p,
            frame.at_ms,
        ));
        self.files.rows(&mut frame);
        View::Sources(frame)
    }

    pub fn draw(&mut self, frame: &mut ratatui::Frame, view: &View<'_>) {
        match view {
            View::File(nav, current) => draw_review(
                frame,
                nav.displayed(current),
                nav.frozen.is_some(),
                nav.review.controls.help,
                &nav.review,
            ),
            View::Sources(live) => self.viewer.draw(frame, live),
        }
        self.overlay(frame);
    }

    fn overlay(&self, frame: &mut ratatui::Frame) {
        let area = frame.area();
        let text = if let Some((action, value)) = &self.prompt {
            let prefix = if *action == 'a' { "Add file" } else { "Rename" };
            let mut tail = value.as_str();
            while ratatui::text::Span::raw(tail).width()
                > usize::from(area.width).saturating_sub(prefix.len() + 3)
            {
                tail = &tail[tail.chars().next().unwrap().len_utf8()..];
            }
            format!("{prefix}  {tail}▏")
        } else if let Some(message) = &self.feedback {
            message.clone()
        } else {
            return;
        };
        let rect = Rect::new(area.x, area.bottom().saturating_sub(1), area.width, 1);
        frame.render_widget(Clear, rect);
        frame.render_widget(
            Paragraph::new(text).style(Style::default().fg(theme::BRAND).bg(theme::SURFACE)),
            rect,
        );
        super::monitor::no_color(frame);
    }

    pub fn poll(&self, stop: &AtomicUsize) -> io::Result<Option<KeyCode>> {
        if event::poll(Duration::from_millis(200))?
            && let Event::Key(key) = event::read()?
            && key.kind != KeyEventKind::Release
        {
            if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
                stop.store(signal_hook::consts::SIGINT as usize, Ordering::Relaxed);
            } else if self.prompt.is_none() && key.code == KeyCode::Char('q') {
                let _ = stop.compare_exchange(0, 1, Ordering::Relaxed, Ordering::Relaxed);
            } else {
                return Ok(Some(key.code));
            }
        }
        Ok(None)
    }

    pub fn handle(&mut self, key: KeyCode, view: View<'_>, area: Rect) {
        let can_edit = match &view {
            View::File(nav, _) => {
                monitor::fits(area) && nav.frozen.is_none() && !nav.review.controls.help
            }
            View::Sources(_) => self.viewer.editing_allowed(),
        };
        if self.edit(key, can_edit) {
            return;
        }
        match view {
            View::File(nav, current) => nav.key(key, current, area),
            View::Sources(live) => self.viewer.key(key, &live),
        }
    }

    fn edit(&mut self, key: KeyCode, can_edit: bool) -> bool {
        self.feedback = None;
        if let Some((action, mut value)) = self.prompt.take() {
            match key {
                KeyCode::Esc => return true,
                KeyCode::Enter => {
                    let result = if action == 'a' {
                        self.files
                            .add(value.into())
                            .map(|key| self.viewer.set_focus(Some(key)))
                    } else {
                        self.files
                            .edit(self.viewer.focused().unwrap_or_default(), action, &value)
                    };
                    self.feedback = result.err().map(|e| e.to_string());
                    return true;
                }
                KeyCode::Char(c)
                    if !c.is_control() && value.len() + c.len_utf8() <= MAX_PATH_BYTES =>
                {
                    value.push(c)
                }
                KeyCode::Backspace => {
                    value.pop();
                }
                _ => (),
            }
            self.prompt = Some((action, value));
            return true;
        }
        if can_edit && let KeyCode::Char(action @ ('a' | 'p' | 'd' | 'r')) = key {
            let id = self.viewer.focused().unwrap_or_default();
            if action != 'a' && !id.starts_with("local:") {
                self.feedback = Some("Select an added file first".into());
            } else if matches!(action, 'a' | 'r') {
                self.prompt = Some((action, String::new()));
            } else {
                self.feedback = self.files.edit(id, action, "").err().map(|e| e.to_string());
            }
            return true;
        }
        false
    }

    pub fn can_choose(&self) -> bool {
        self.prompt.is_none() && self.viewer.project && self.viewer.editing_allowed()
    }

    pub fn project_collector(&mut self, port: u16) {
        self.viewer.collector = Some(port);
    }

    pub fn read_only(&mut self, value: bool) {
        self.viewer.read_only = value;
    }

    pub fn sources(&self, mut live: Frame) -> View<'static> {
        if !self.files.is_empty() {
            let events = std::mem::take(&mut live.rows);
            self.files.rows(&mut live);
            for row in events {
                live.push(row);
            }
        }
        View::Sources(live)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::monitor::fixture;

    #[test]
    fn edits_only_open_in_owned_live_watch() {
        let mut session = Session::new(None, &[]).unwrap();
        let mut nav = Navigation::default();
        let current = PublishedSnapshot {
            generation: 7,
            snapshot: fixture::api(),
        };
        let area = Rect::new(0, 0, 48, 14);
        let add = KeyCode::Char('a');
        for key in [KeyCode::Enter, add, KeyCode::Esc, add, KeyCode::Char(' ')] {
            let view = session.primary(&mut nav, &current);
            assert!(matches!(view, View::File(..)));
            session.handle(key, view, area);
            assert!(session.prompt.is_none());
        }
        let view = session.primary(&mut nav, &current);
        session.handle(add, view, area);
        assert!(session.prompt.is_some());
        let view = session.primary(&mut nav, &current);
        session.handle(KeyCode::Esc, view, area);
        session.read_only(true);
        let view = session.sources(fixture::four());
        session.handle(add, view, area);
        assert!(session.prompt.is_none());
    }
}
