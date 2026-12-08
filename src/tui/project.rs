//! Choose on first run or reopen the picker from live project Watch.
mod desktop;
mod options;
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
use options::{Options, option_count};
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
    options: Options,
    confirming: bool,
}

impl Picker {
    fn new(root: &Path, saved: Option<Vec<Source>>) -> io::Result<Self> {
        let found = discover(root)?;
        let mut rows: Vec<_> = found.files.into_iter().map(Source::File).collect();
        let mut selected =
            saved.unwrap_or_else(|| rows.iter().take(MAX_SOURCES).cloned().collect());
        let options = Options::read();
        let mut agents = desktop::candidates();
        if options.tools() {
            agents.insert(0, Source::CodexTools);
        }
        // Keep desktop-wide options visible even in projects with many logs.
        rows.splice(0..0, agents);
        selected.retain(|s| match s {
            Source::File(p) => resolve(root, p).is_ok(),
            Source::Desktop(_) | Source::Agent { .. } | Source::CodexTools => true,
        });
        for source in &selected {
            if !rows.contains(source) {
                rows.push(source.clone());
            }
        }
        let cursor = if rows.is_empty() { 0 } else { option_count() };
        Ok(Self {
            rows,
            selected,
            cursor,
            partial: found.partial,
            prompt: None,
            message: String::new(),
            options,
            confirming: false,
        })
    }

    fn toggle(&mut self, root: &Path) -> io::Result<()> {
        if self.cursor < option_count() {
            let before = self.options.tools();
            self.options.toggle(self.cursor)?;
            if before != self.options.tools() {
                self.sync_tools();
                if self.options.tools() {
                    self.selected.push(Source::CodexTools);
                }
            }
            return Ok(());
        }
        let Some(s) = self.rows.get(self.cursor - option_count()) else {
            return Ok(());
        };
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

    fn sync_tools(&mut self) {
        self.rows.retain(|s| *s != Source::CodexTools);
        if self.options.tools() {
            self.rows.insert(0, Source::CodexTools);
        } else {
            self.selected.retain(|s| *s != Source::CodexTools);
        }
        self.cursor = self
            .cursor
            .min((option_count() + self.rows.len()).saturating_sub(1));
    }

    fn show_tools(&self) -> bool {
        self.selected.contains(&Source::CodexTools)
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
        self.cursor = option_count()
            + self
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
        if width < 48 || height < 14 {
            frame.render_widget(Paragraph::new("Resize to 48 × 14 · q Quit"), area);
            return;
        }
        let capacity = Self::capacity(height);
        let start = (self.cursor + 1).saturating_sub(option_count() + capacity);
        let title = root
            .file_name()
            .unwrap_or(root.as_os_str())
            .to_string_lossy()
            .escape_debug()
            .to_string();
        let mut lines = vec![Line::from(vec![
            Span::styled(
                "tell-tail",
                Style::default()
                    .fg(theme::BRAND)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled("  /  Project sources", theme::TEXT),
            Span::styled(
                format!("  {}", clip(&title, width.saturating_sub(31), false)),
                theme::MUTED,
            ),
        ])];
        if option_count() > 0 {
            lines.extend(self.options.rows(width, self.cursor));
        }
        let count = format!(
            "This project · {} selected · {} found{}",
            self.selected.len(),
            self.rows.len(),
            if self.partial { " · partial" } else { "" }
        );
        lines.push(Line::styled(count, theme::INFO));
        for (i, source) in self.rows.iter().enumerate().skip(start).take(capacity) {
            let focus = self.cursor == option_count() + i;
            let checked = self.selected.contains(source);
            let label = match source {
                Source::File(p) => p.to_string_lossy().escape_debug().to_string(),
                Source::Desktop(host) => format!("{} MCP · all chats", host.label()),
                Source::CodexTools => "Show Codex tools here · all chats".into(),
                Source::Agent { agent, scope } => format!("{} · {}", agent.label(), scope.label()),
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
                    if self.cursor == option_count()
                        && self.rows.first() == Some(&Source::CodexTools)
                        && !self.options.pending(self.show_tools())
                    {
                        "Show or hide calls here. Capture stays on."
                    } else if option_count() > 0 {
                        self.options.hint(self.cursor, self.show_tools())
                    } else {
                        "Use Space to choose files for this project"
                    },
                    theme::MUTED,
                )
            });
            lines.push(Line::from("↑↓ Move   Space Toggle   a Add file   c Clear"));
            lines.push(Line::styled(
                if self.options.pending(self.show_tools()) {
                    "Enter Review changes   Esc Cancel   q Quit"
                } else {
                    "Enter Save & watch   w Watch once   q Quit"
                },
                theme::BRAND,
            ));
        }
        if self.confirming {
            lines = self.options.review(self.show_tools());
        }
        frame.render_widget(
            Paragraph::new(lines).style(Style::default().bg(theme::CANVAS).fg(theme::TEXT)),
            area,
        );
        no_color(frame);
    }

    fn capacity(height: usize) -> usize {
        height.saturating_sub(6 + option_count() + usize::from(option_count() > 0))
    }

    fn choose(
        &mut self,
        root: &Path,
        signals: &Signals,
        terminal: &mut super::Screen,
    ) -> io::Result<Option<bool>> {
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
            if key.code == KeyCode::Char('q') && self.prompt.is_none() {
                let _ =
                    signals
                        .requested
                        .compare_exchange(0, 1, Ordering::Relaxed, Ordering::Relaxed);
                return Ok(None);
            }
            if !super::monitor::fits(size) {
                if key.code == KeyCode::Esc {
                    return Ok(None);
                }
                continue;
            }
            self.message.clear();
            if self.confirming {
                match key.code {
                    KeyCode::Esc | KeyCode::Char('n') => self.confirming = false,
                    KeyCode::Char('y') => {
                        self.confirming = false;
                        self.message = "Applying settings…".into();
                        terminal.draw(|f| self.draw(f, root))?;
                        let result = self.options.apply(self.show_tools());
                        self.options = Options::read();
                        self.sync_tools();
                        match result {
                            Ok(()) if !self.selected.is_empty() => return Ok(Some(true)),
                            Ok(()) => {
                                self.message = "Settings saved. Choose a source to watch.".into()
                            }
                            Err(e) => self.message = e.to_string(),
                        }
                    }
                    _ => (),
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
            let last = (option_count() + self.rows.len()).saturating_sub(1);
            match key.code {
                KeyCode::Up => self.cursor = self.cursor.saturating_sub(1),
                KeyCode::Down => self.cursor = (self.cursor + 1).min(last),
                KeyCode::Home => self.cursor = 0,
                KeyCode::End => self.cursor = last,
                KeyCode::PageDown => {
                    self.cursor = (self.cursor + Self::capacity(usize::from(size.height))).min(last)
                }
                KeyCode::PageUp => {
                    self.cursor = self
                        .cursor
                        .saturating_sub(Self::capacity(usize::from(size.height)))
                }
                KeyCode::Char('a') => self.prompt = Some(String::new()),
                KeyCode::Char('c') => self.selected.clear(),
                KeyCode::Char(' ') => {
                    if let Err(e) = self.toggle(root) {
                        self.message = e.to_string();
                    }
                }
                KeyCode::Esc => return Ok(None),
                KeyCode::Enter | KeyCode::Char('w') => {
                    let save = key.code == KeyCode::Enter;
                    let pending = self.options.pending(self.show_tools());
                    if pending && !save {
                        self.message = "Review changes with Enter or undo with Space".into();
                    } else if pending && self.selected.is_empty() {
                        self.confirming = true;
                    } else if let Err(e) = files(root, &self.selected) {
                        self.message = e.to_string();
                    } else if pending {
                        self.confirming = true;
                    } else {
                        return Ok(Some(save));
                    }
                }
                _ => (),
            }
        }
        Ok(None)
    }
}

/// Keep the current readers alive while editing, including on cancellation.
/// Only a confirmed selection hands off to a new set of readers.
pub(super) struct Editor<'a> {
    root: &'a Path,
    sources: &'a [Source],
    next: Option<(Vec<Source>, bool)>,
}

impl Editor<'_> {
    pub(super) fn open(
        &mut self,
        signals: &Signals,
        terminal: &mut super::Screen,
    ) -> io::Result<bool> {
        let mut picker = Picker::new(self.root, Some(self.sources.to_vec()))?;
        if let Some(save) = picker.choose(self.root, signals, terminal)? {
            self.next = Some((picker.selected, save));
        }
        Ok(self.next.is_some())
    }
}

pub fn project(root: &Path, choose: bool) -> io::Result<i32> {
    if !super::available() {
        return Err(io::Error::other(
            "Project selection needs an interactive terminal. Pass a file for redirected output.",
        ));
    }
    let root = root.canonicalize()?;
    let settings = Settings::for_root(&root)?;
    let saved = settings.load()?;
    let (mut sources, mut save) = if !choose
        && let Some(sources) = &saved
        && files(&root, sources).is_ok()
        && (!sources.contains(&Source::CodexTools) || Options::read().can_resume())
    {
        (sources.clone(), false)
    } else {
        let signals = Signals::install()?;
        let mut picker = Picker::new(&root, saved)?;
        let mut guard = open_terminal(StdoutWriter::new(signals.requested.clone())?)?;
        let Some(save) = picker.choose(&root, &signals, guard.terminal.as_mut().unwrap())? else {
            let sig = signals.requested.load(Ordering::Relaxed);
            return Ok(if sig <= 1 { 0 } else { 128 + sig as i32 });
        };
        (picker.selected, save)
    };
    loop {
        let mut editor = Editor {
            root: &root,
            sources: &sources,
            next: None,
        };
        let code = watch(&mut editor, save.then_some(&settings))?;
        let Some(next) = editor.next else {
            return Ok(code);
        };
        (sources, save) = next;
    }
}

fn watch(editor: &mut Editor<'_>, save: Option<&Settings>) -> io::Result<i32> {
    let signals = Signals::install()?;
    let sources = editor.sources;
    let paths = files(editor.root, sources)?;
    let session = Session::project(&paths)?;
    let tools = sources.contains(&Source::CodexTools);
    if tools && let Some(receiver) = desktop::receiver() {
        return desktop::managed(receiver, sources, &signals, |read| {
            if let Some(settings) = save {
                settings.save(sources)?;
            }
            super::watch_sources(&signals, session, read, Some(editor))
        });
    }
    let mut desktop = desktop::Desktop::start(sources, &signals)?;
    if let Some(settings) = save {
        settings.save(sources)?;
    }
    super::watch_sources(
        &signals,
        session,
        || {
            let mut f = match &mut desktop {
                Some(desktop) => desktop.frame(crate::mcp::time::now_ms())?,
                None => Frame::new("project".into(), crate::mcp::time::now_ms()),
            };
            if tools {
                f.push(desktop::offline(f.at_ms));
            }
            Ok(f)
        },
        Some(editor),
    )
}
