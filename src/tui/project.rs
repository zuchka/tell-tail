//! Choose on first run or reopen the picker from live project Watch.
mod desktop;
mod local;
mod options;
use super::{
    monitor::{clip, no_color},
    open_terminal,
    session::Session,
    theme,
};
use crate::{
    file_policy::MAX_PATH_BYTES,
    monitor::frame::Frame,
    platform::StdoutWriter,
    project::{
        discover, resolve,
        settings::{Settings, Source, files},
    },
    runtime::Signals,
};
use crate::{
    project::{agents, settings::Scope},
    tool_trace::agent::Agent,
};
use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use options::Options;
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
    review_top: usize,
}

impl Picker {
    fn new(root: &Path, saved: Option<Vec<Source>>) -> io::Result<Self> {
        let found = discover(root)?;
        let mut rows: Vec<_> = found.files.into_iter().map(Source::File).collect();
        let mut selected = saved.unwrap_or_default();
        let inventory = agents::discover(root);
        for candidate in &inventory.candidates {
            let agent = candidate.agent;
            if agent != Agent::Codex {
                let scope = selected
                    .iter()
                    .find_map(|s| match s {
                        Source::Agent {
                            agent: a, scope, ..
                        } if *a == agent => Some(*scope),
                        _ => None,
                    })
                    .unwrap_or(if agent == Agent::ClaudeCode {
                        Scope::All
                    } else {
                        Scope::Project
                    });
                let inspect = selected
                    .iter()
                    .any(|s| matches!(s,Source::Agent{agent:a,inspect:true,..} if *a==agent));
                rows.push(Source::Agent {
                    agent,
                    scope,
                    inspect,
                });
            }
        }
        let options = Options::for_project(root, &inventory);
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
        let cursor = if rows.is_empty() { 0 } else { options.len() };
        Ok(Self {
            rows,
            selected,
            cursor,
            partial: found.partial || inventory.partial,
            prompt: None,
            message: String::new(),
            options,
            confirming: false,
            review_top: 0,
        })
    }

    fn toggle(&mut self, root: &Path) -> io::Result<()> {
        if self.cursor < self.options.len() {
            let agent = self.options.focused_agent(self.cursor);
            let previous = agent.is_some_and(|a| self.options.enabled(a));
            let before = self.options.tools();
            self.options.toggle(self.cursor)?;
            if let Some(a) = agent
                && a != Agent::Codex
                && previous != self.options.enabled(a)
                && let Some(row) = self
                    .rows
                    .iter()
                    .find(|s| matches!(s,Source::Agent{agent,..} if *agent==a))
            {
                self.selected.retain(|s| s != row);
                if self.options.enabled(a) {
                    self.selected.push(row.clone())
                }
            }
            if before != self.options.tools() {
                self.sync_tools();
                if self.options.tools() {
                    self.selected.push(Source::CodexTools);
                }
            }
            return Ok(());
        }
        let Some(s) = self.rows.get(self.cursor - self.options.len()) else {
            return Ok(());
        };
        if let Some(i) = self.selected.iter().position(|v| v == s) {
            self.selected.remove(i);
        } else if let Source::Agent { agent, .. } = s {
            if !matches!(agent, Agent::Pi | Agent::OpenCode) {
                self.options.select(*agent)?;
            }
            self.selected.push(s.clone());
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
            .min((self.options.len() + self.rows.len()).saturating_sub(1));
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
        self.cursor = self.options.len()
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
        let capacity = self.capacity(height);
        let start = (self.cursor + 1).saturating_sub(capacity);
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
        if self.options.len() > 0 {
            lines.extend(self.options.rows(width, self.cursor));
        }
        let count = format!(
            "This project · {} selected · {} found{}",
            self.selected.len(),
            self.rows.len(),
            if self.partial { " · partial" } else { "" }
        );
        lines.push(Line::styled(count, theme::INFO));
        for (i, source) in self.rows.iter().enumerate() {
            let focus = self.cursor == self.options.len() + i;
            let checked = self.selected.contains(source);
            let label = match source {
                Source::File(p) => p.to_string_lossy().escape_debug().to_string(),
                Source::Desktop(host) => format!("{} MCP · all chats", host.label()),
                Source::CodexTools => "Show Codex tools here · all chats".into(),
                Source::Agent {
                    agent,
                    scope,
                    inspect,
                } => format!(
                    "{} · {}{}",
                    agent.label(),
                    scope.label(),
                    if *inspect { " · commands on" } else { "" }
                ),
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
        if !self.rows.iter().any(|s| matches!(s, Source::File(_))) {
            lines.push(Line::from("No logs found. Press a to enter a path."));
        }
        let focused = 1
            + usize::from(self.options.len() > 0)
            + self.cursor
            + usize::from(self.cursor >= self.options.len());
        let scroll = (focused + 5).saturating_sub(height).min(start + 1);
        if scroll > 0 {
            lines.drain(1..=scroll);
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
                    if let Some(Source::Agent { agent, .. }) =
                        self.rows.get(self.cursor.wrapping_sub(self.options.len()))
                    {
                        if self.options.pending(self.show_tools()) {
                            "Enter reviews changes · Now shows saved state"
                        } else if *agent == Agent::OpenCode {
                            "OpenCode v2 · i Inspect private commands"
                        } else if *agent == Agent::Pi {
                            "Read this project’s saved Pi sessions"
                        } else if self.options.available(*agent) {
                            "Space selects here · v checks local delivery"
                        } else {
                            "Managed or unsupported · left unchanged"
                        }
                    } else if self.cursor == self.options.len()
                        && self.rows.first() == Some(&Source::CodexTools)
                        && !self.options.pending(self.show_tools())
                    {
                        "Show or hide calls here. Capture stays on."
                    } else if self.options.len() > 0 {
                        self.options.hint(self.cursor, self.show_tools())
                    } else {
                        "Use Space to choose files for this project"
                    },
                    theme::MUTED,
                )
            });
            lines.push(Line::from(
                if cfg!(all(feature = "web", target_os = "macos")) {
                    "↑↓ Space  a Add file  c Clear  v Check  r Repair"
                } else {
                    "↑↓ Space Toggle  a Add file  c Clear"
                },
            ));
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
            if lines.len() > height {
                let offset = self.review_top.min(lines.len() - height + 1);
                let footer = lines.pop().unwrap();
                lines.drain(1..1 + offset);
                lines.truncate(height - 2);
                lines.push(Line::styled(
                    "↑↓ Review all changes · Home / End",
                    theme::MUTED,
                ));
                lines.push(footer);
            }
        }
        frame.render_widget(
            Paragraph::new(lines).style(Style::default().bg(theme::CANVAS).fg(theme::TEXT)),
            area,
        );
        no_color(frame);
    }

    fn capacity(&self, height: usize) -> usize {
        height.saturating_sub(7)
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
                    KeyCode::Up => self.review_top = self.review_top.saturating_sub(1),
                    KeyCode::Home => self.review_top = 0,
                    KeyCode::End | KeyCode::Down => {
                        let max = self
                            .options
                            .review(self.show_tools())
                            .len()
                            .saturating_sub(usize::from(size.height))
                            .saturating_add(1);
                        self.review_top = if key.code == KeyCode::End {
                            max
                        } else {
                            (self.review_top + 1).min(max)
                        };
                    }
                    KeyCode::Char('y') => {
                        self.confirming = false;
                        self.message = "Applying settings…".into();
                        terminal.draw(|f| self.draw(f, root))?;
                        let result = self.options.apply(self.show_tools());
                        self.options = Options::for_project(root, &agents::discover(root));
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
            let last = (self.options.len() + self.rows.len()).saturating_sub(1);
            match key.code {
                KeyCode::Up => self.cursor = self.cursor.saturating_sub(1),
                KeyCode::Down => self.cursor = (self.cursor + 1).min(last),
                KeyCode::Home => self.cursor = 0,
                KeyCode::End => self.cursor = last,
                KeyCode::PageDown => {
                    self.cursor = (self.cursor + self.capacity(usize::from(size.height))).min(last)
                }
                KeyCode::PageUp => {
                    self.cursor = self
                        .cursor
                        .saturating_sub(self.capacity(usize::from(size.height)))
                }
                #[cfg(feature = "web")]
                KeyCode::Char('r') => self.message = self.options.repair().into(),
                #[cfg(feature = "web")]
                KeyCode::Char('v') => {
                    let agent = self.options.focused_agent(self.cursor).or_else(|| {
                        match self.rows.get(self.cursor.wrapping_sub(self.options.len())) {
                            Some(Source::Agent { agent, .. }) => Some(*agent),
                            Some(Source::CodexTools) => Some(Agent::Codex),
                            _ => None,
                        }
                    });
                    self.message = agent.map_or_else(
                        || "Focus an agent to verify delivery".into(),
                        crate::tool_trace::service::shared::check,
                    );
                }
                KeyCode::Char('i') => {
                    if let Some(
                        row @ Source::Agent {
                            agent: Agent::OpenCode,
                            ..
                        },
                    ) = self
                        .rows
                        .get_mut(self.cursor.wrapping_sub(self.options.len()))
                    {
                        self.selected.retain(|s| s != row);
                        if let Source::Agent { inspect, .. } = row {
                            *inspect = !*inspect;
                            self.message = if *inspect {
                                "Private commands in local Inspect · i Off"
                            } else {
                                "Command inspection off"
                            }
                            .into();
                        }
                        self.selected.push(row.clone());
                    }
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
                        self.review_top = 0;
                        self.confirming = true;
                    } else if let Err(e) = files(root, &self.selected) {
                        self.message = e.to_string();
                    } else if pending {
                        self.review_top = 0;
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
    let mut session = Session::project(&paths)?;
    let root = crate::project::scope::Project::at(editor.root)
        .ok_or_else(|| io::Error::other("Project moved"))?;
    let scope = crate::monitor::scope::AgentScope::selected(sources, root);
    let mut local = vec![];
    if scope.includes(Agent::Pi) {
        local.push(local::Local::pi(root)?)
    }
    if scope.includes(Agent::OpenCode) {
        let inspect = sources.iter().any(|s| {
            matches!(
                s,
                Source::Agent {
                    agent: Agent::OpenCode,
                    inspect: true,
                    ..
                }
            )
        });
        local.push(local::Local::opencode(editor.root, root, inspect)?)
    }
    let tools = Agent::ALL.into_iter().any(|a| scope.includes(a));
    if tools
        && let Some(receiver) = desktop::receiver()
        && (receiver.2 || scope.includes(Agent::Codex))
    {
        if receiver.2 {
            session.project_collector(receiver.0);
        }
        return desktop::managed(receiver, root, sources, &signals, |read| {
            if let Some(settings) = save {
                settings.save(sources)?;
            }
            super::watch_sources(
                &signals,
                session,
                || {
                    let mut f = read()?;
                    for reader in &mut local {
                        reader.merge(&mut f)
                    }
                    Ok(f)
                },
                Some(editor),
            )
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
                desktop::fill(&mut f, scope, false, false);
                for reader in &mut local {
                    reader.merge(&mut f)
                }
            }
            Ok(f)
        },
        Some(editor),
    )
}
