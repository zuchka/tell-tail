//! A first-run source picker. Once confirmed, Watch and Inspect own the terminal.
mod desktop;
use super::{
    monitor::{clip, no_color},
    open_terminal,
    session::Session,
    theme,
};
use crate::{
    file_policy::{MAX_PATH_BYTES, MAX_SOURCES},
    monitor::frame::Frame,
    platform::StdoutWriter,
    project::{
        discover, resolve,
        settings::{Settings, Source, files},
    },
    runtime::Signals,
};
use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use ratatui::{
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::Paragraph,
};
use std::{io, path::Path, sync::atomic::Ordering, time::Duration};

struct Picker {
    rows: Vec<Source>,
    selected: Vec<Source>,
    cursor: usize,
    partial: bool,
    prompt: Option<String>,
    message: String,
    configured: bool,
    confirming: bool,
}

impl Picker {
    fn new(root: &Path, saved: Option<Vec<Source>>) -> io::Result<Self> {
        let found = discover(root)?;
        let mut rows: Vec<_> = found.files.into_iter().map(Source::File).collect();
        let mut selected =
            saved.unwrap_or_else(|| rows.iter().take(MAX_SOURCES).cloned().collect());
        let (agents, configured) = desktop::candidates();
        // Keep desktop-wide options visible even in projects with many logs.
        rows.splice(0..0, agents);
        selected.retain(|s| match s {
            Source::File(p) => resolve(root, p).is_ok(),
            Source::Desktop(_) => true,
            Source::CodexTools => configured,
        });
        for source in &selected {
            if !rows.contains(source) {
                rows.push(source.clone());
            }
        }
        Ok(Self {
            rows,
            selected,
            cursor: 0,
            partial: found.partial,
            prompt: None,
            message: String::new(),
            configured,
            confirming: false,
        })
    }

    fn toggle(&mut self, root: &Path) -> io::Result<()> {
        let Some(s) = self.rows.get(self.cursor) else {
            return Ok(());
        };
        if *s == Source::CodexTools && !self.configured {
            self.confirming = true;
            return Ok(());
        }
        if let Some(i) = self.selected.iter().position(|v| v == s) {
            self.selected.remove(i);
        } else {
            let mut next = self.selected.clone();
            next.push(s.clone());
            files(root, &next)?;
            self.selected = next;
        }
        Ok(())
    }

    fn add(&mut self, root: &Path, value: &str) -> io::Result<()> {
        let path = Path::new(value)
            .strip_prefix(".")
            .unwrap_or(Path::new(value));
        resolve(root, path)?;
        let source = Source::File(path.to_owned());
        if !self.selected.contains(&source) {
            let mut next = self.selected.clone();
            next.push(source.clone());
            files(root, &next)?;
            self.selected = next;
        }
        self.cursor = self
            .rows
            .iter()
            .position(|v| *v == source)
            .unwrap_or_else(|| {
                self.rows.push(source);
                self.rows.len() - 1
            });
        Ok(())
    }

    fn draw(&self, frame: &mut ratatui::Frame, root: &Path) {
        let area = frame.area();
        let width = usize::from(area.width);
        let height = usize::from(area.height);
        let capacity = height.saturating_sub(7);
        let start = (self.cursor + 1).saturating_sub(capacity);
        let title = root
            .file_name()
            .unwrap_or(root.as_os_str())
            .to_string_lossy()
            .escape_debug()
            .to_string();
        let mut lines = vec![
            Line::from(vec![
                Span::styled(
                    "tell-tail",
                    Style::default()
                        .fg(theme::BRAND)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled("  /  Project sources", theme::TEXT),
            ]),
            Line::styled(clip(&title, width, false), theme::MUTED),
            Line::styled(
                format!(
                    "{} selected · {} found{}",
                    self.selected.len(),
                    self.rows.len(),
                    if self.partial { " · partial scan" } else { "" }
                ),
                theme::INFO,
            ),
        ];
        for (i, source) in self.rows.iter().enumerate().skip(start).take(capacity) {
            let focus = self.cursor == i;
            let checked = self.selected.contains(source);
            let label = match source {
                Source::File(p) => p.to_string_lossy().escape_debug().to_string(),
                Source::Desktop(host) => format!("{} MCP · all chats", host.label()),
                Source::CodexTools if !self.configured => "Codex tools · all chats · set up".into(),
                Source::CodexTools => "Codex tools · all chats".into(),
            };
            let line = Line::from(vec![
                Span::styled(if focus { "› " } else { "  " }, theme::BRAND),
                Span::styled(
                    if checked { "[x] " } else { "[ ] " },
                    if checked { theme::BRAND } else { theme::MUTED },
                ),
                Span::raw(clip(&label, width.saturating_sub(6), false)),
            ]);
            lines.push(if focus {
                line.style(Style::default().bg(theme::SUBTLE))
            } else {
                line
            });
        }
        if self.rows.is_empty() {
            lines.push(Line::from("No logs found. Press a to enter a path."));
        }
        lines.resize(height.saturating_sub(4), Line::default());
        lines.push(Line::styled("─".repeat(width), theme::BORDER));
        if let Some(value) = &self.prompt {
            lines.push(Line::styled(
                "File path relative to this project",
                theme::INFO,
            ));
            let mut tail = value.as_str();
            while !tail.is_empty() && Span::raw(tail).width() + 3 > width {
                tail = &tail[tail.chars().next().unwrap().len_utf8()..];
            }
            lines.push(Line::from(format!("› {tail}▏")));
            lines.push(Line::styled("Enter Add   Esc Cancel", theme::BRAND));
        } else {
            lines.push(if !self.message.is_empty() {
                Line::styled(clip(&self.message, width, false), theme::WARNING)
            } else {
                Line::styled(
                    "Next time, use --choose to edit saved sources",
                    theme::MUTED,
                )
            });
            lines.push(Line::from("↑↓ Move   Space Toggle   a Add file   c Clear"));
            lines.push(Line::styled(
                "Enter Save & watch   w Watch once   q Quit",
                theme::BRAND,
            ));
        }
        if self.confirming {
            lines = vec![
                Line::styled("tell-tail  /  Enable Codex tool results?", theme::BRAND),
                Line::default(),
                Line::from("Send result metadata from all Codex chats"),
                Line::from("to Tell-Tail on this Mac. This changes your"),
                Line::from("Codex exporter and starts a login service."),
                Line::default(),
                Line::from("Capture stays on after you quit Watch."),
                Line::from("Restart Codex once after setup."),
                Line::default(),
                Line::styled("To stop, run tell-tail tracing disable", theme::MUTED),
                Line::styled("and restart Codex.", theme::MUTED),
                Line::default(),
                Line::styled("y Enable now   Esc Cancel", theme::BRAND),
            ];
        }
        if width < 48 || height < 14 {
            lines = vec![Line::from("Resize to 48 × 14 · q Quit")];
        }
        frame.render_widget(
            Paragraph::new(lines).style(Style::default().bg(theme::CANVAS).fg(theme::TEXT)),
            area,
        );
        no_color(frame);
    }

    fn choose(&mut self, root: &Path, signals: &Signals) -> io::Result<Option<bool>> {
        let mut guard = open_terminal(StdoutWriter::new(signals.requested.clone())?)?;
        let terminal = guard.terminal.as_mut().unwrap();
        while signals.requested.load(Ordering::Relaxed) == 0 {
            let size = terminal.draw(|f| self.draw(f, root))?.area;
            if !event::poll(Duration::from_millis(200))? {
                continue;
            }
            let Event::Key(key) = event::read()? else {
                continue;
            };
            if key.kind == KeyEventKind::Release {
                continue;
            }
            if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
                signals
                    .requested
                    .store(signal_hook::consts::SIGINT as usize, Ordering::Relaxed);
                return Ok(None);
            }
            if !super::monitor::fits(size) {
                if matches!(key.code, KeyCode::Esc | KeyCode::Char('q')) {
                    return Ok(None);
                }
                continue;
            }
            self.message.clear();
            if self.confirming {
                self.confirming = false;
                if key.code == KeyCode::Char('y') {
                    self.message = "Enabling local capture…".into();
                    terminal.draw(|f| self.draw(f, root))?;
                    match desktop::enable() {
                        Ok(()) => {
                            self.configured = true;
                            self.selected.push(Source::CodexTools);
                            self.message = "Enabled. Restart Codex once for results.".into();
                        }
                        Err(e) => self.message = e.to_string(),
                    }
                }
                continue;
            }
            if let Some(mut value) = self.prompt.take() {
                match key.code {
                    KeyCode::Esc => continue,
                    KeyCode::Enter => {
                        if let Err(e) = self.add(root, &value) {
                            self.message = e.to_string();
                        }
                        continue;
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
                self.prompt = Some(value);
                continue;
            }
            let last = self.rows.len().saturating_sub(1);
            match key.code {
                KeyCode::Up => self.cursor = self.cursor.saturating_sub(1),
                KeyCode::Down => self.cursor = (self.cursor + 1).min(last),
                KeyCode::Home => self.cursor = 0,
                KeyCode::End => self.cursor = last,
                KeyCode::PageDown => {
                    self.cursor = (self.cursor + usize::from(size.height - 7)).min(last)
                }
                KeyCode::PageUp => {
                    self.cursor = self.cursor.saturating_sub(usize::from(size.height - 7))
                }
                KeyCode::Char('a') => self.prompt = Some(String::new()),
                KeyCode::Char('c') => self.selected.clear(),
                KeyCode::Char(' ') => {
                    if let Err(e) = self.toggle(root) {
                        self.message = e.to_string();
                    }
                }
                KeyCode::Esc | KeyCode::Char('q') => return Ok(None),
                KeyCode::Enter | KeyCode::Char('w') => match files(root, &self.selected) {
                    Ok(_) => return Ok(Some(key.code == KeyCode::Enter)),
                    Err(e) => self.message = e.to_string(),
                },
                _ => (),
            }
        }
        Ok(None)
    }
}

pub fn project(root: &Path, choose: bool) -> io::Result<i32> {
    if !super::available() {
        return Err(io::Error::other(
            "Project selection needs an interactive terminal. Pass a file for redirected output.",
        ));
    }
    let root = root.canonicalize()?;
    let signals = Signals::install()?;
    let settings = Settings::for_root(&root)?;
    let saved = settings.load()?;
    let (sources, save) = if !choose
        && let Some(sources) = &saved
        && files(&root, sources).is_ok()
    {
        (sources.clone(), false)
    } else {
        let mut picker = Picker::new(&root, saved)?;
        let Some(save) = picker.choose(&root, &signals)? else {
            let sig = signals.requested.load(Ordering::Relaxed);
            return Ok(if sig == 0 { 0 } else { 128 + sig as i32 });
        };
        (picker.selected, save)
    };
    let paths = files(&root, &sources)?;
    let session = Session::project(&paths)?;
    let tools = sources.contains(&Source::CodexTools);
    if tools && let Some(receiver) = desktop::receiver() {
        return desktop::managed(receiver, &sources, &signals, |read| {
            if save {
                settings.save(&sources)?;
            }
            super::watch_sources(&signals, session, read)
        });
    }
    let mut desktop = desktop::Desktop::start(&sources, &signals)?;
    if save {
        settings.save(&sources)?;
    }
    super::watch_sources(&signals, session, || {
        let mut f = match &mut desktop {
            Some(desktop) => desktop.frame(crate::mcp::time::now_ms())?,
            None => Frame::new("project".into(), crate::mcp::time::now_ms()),
        };
        if tools {
            f.push(desktop::offline(f.at_ms));
        }
        Ok(f)
    })
}
