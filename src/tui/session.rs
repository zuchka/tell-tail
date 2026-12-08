use super::{monitor::multi::Viewer, theme};
use crate::{
    cli::Args,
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

    pub fn primary(&self, p: &PublishedSnapshot) -> Option<Frame> {
        if self.files.is_empty() {
            return None;
        }
        let mut frame = Frame::new(p.snapshot.session_id.clone(), crate::mcp::time::now_ms());
        frame.push(Row::log(
            "primary".into(),
            files::label(p.snapshot.source.as_ref()),
            p,
            frame.at_ms,
        ));
        self.files.rows(&mut frame);
        Some(frame)
    }

    pub fn draw(&mut self, frame: &mut ratatui::Frame, live: &Frame) {
        self.viewer.sync(live);
        self.viewer.draw(frame, live);
    }

    pub fn overlay(&self, frame: &mut ratatui::Frame, multi: bool) {
        let mut area = frame.area();
        if multi {
            area.width = area.width.min(48);
            area.height = area.height.min(14);
        }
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

    pub fn handle(&mut self, key: KeyCode, live: Option<&Frame>, can_add: bool) -> bool {
        self.feedback = None;
        if let Some((action, mut value)) = self.prompt.take() {
            match key {
                KeyCode::Esc => return true,
                KeyCode::Enter => {
                    let result = if action == 'a' {
                        self.files
                            .add(value.into())
                            .map(|key| self.viewer.focus = Some(key))
                    } else {
                        self.files.edit(
                            self.viewer.focus.as_deref().unwrap_or_default(),
                            action,
                            &value,
                        )
                    };
                    self.feedback = result.err().map(|e| e.to_string());
                    return true;
                }
                KeyCode::Char(c) if !c.is_control() && value.len() + c.len_utf8() <= 4096 => {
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
        if can_add
            && self.viewer.editing_allowed()
            && let KeyCode::Char(action @ ('a' | 'p' | 'd' | 'r')) = key
        {
            let id = self.viewer.focus.as_deref().unwrap_or_default();
            if action != 'a' && !id.starts_with("local:") {
                self.feedback = Some("Select an added file first".into());
            } else if matches!(action, 'a' | 'r') {
                self.prompt = Some((action, String::new()));
            } else {
                self.feedback = self.files.edit(id, action, "").err().map(|e| e.to_string());
            }
            return true;
        }
        if let Some(live) = live {
            self.viewer.key(key, live);
            true
        } else {
            false
        }
    }
}

impl Session {
    pub fn read_only(&mut self, value: bool) {
        self.viewer.read_only = value;
    }
    pub fn prepend_files(&self, live: &mut Frame) {
        if !self.files.is_empty() {
            let events = std::mem::take(&mut live.rows);
            self.files.rows(live);
            for row in events {
                live.push(row);
            }
        }
    }
}
