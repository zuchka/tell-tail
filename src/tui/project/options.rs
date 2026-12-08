//! Machine preferences are staged separately from the project source list.
use super::{Line, Span, theme};
#[cfg(feature = "web")]
use crate::tool_trace::service::preferences::Capture;
use crate::{
    history::{self, diagnostics::Retention},
    tool_trace::agent::Agent,
};
use std::io;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Key {
    Monitor(Agent),
    Inspect(Agent),
    History,
}
use Agent::Codex;
use Key::*;

struct Choice {
    key: Key,
    current: Option<bool>,
    chosen: bool,
}
impl Choice {
    fn changed(&self) -> bool {
        self.current.is_some_and(|now| now != self.chosen)
    }
}

#[derive(Default)]
pub(super) struct Options {
    #[cfg(feature = "web")]
    capture: Option<Capture>,
    retention: Option<Retention>,
    choices: Vec<Choice>,
    legacy: bool,
}

impl Options {
    fn add(&mut self, key: Key, current: Option<bool>) {
        self.choices.push(Choice {
            key,
            current,
            chosen: current.unwrap_or_default(),
        });
    }

    pub(super) fn read() -> Self {
        let mut settings = Self::default();
        if !cfg!(all(feature = "web", target_os = "macos")) {
            return settings;
        }
        #[cfg(feature = "web")]
        {
            settings.capture = Capture::read().ok();
            settings.legacy = settings.capture.is_some_and(|c| c.needs_upgrade);
            settings.add(Monitor(Codex), settings.capture.map(|c| c.enabled));
            settings.add(Inspect(Codex), settings.capture.map(|c| c.inspect));
        }
        settings.retention = history::directory()
            .and_then(|dir| Retention::read(&dir))
            .ok();
        settings.add(History, settings.retention.map(|r| r.enabled));
        settings
    }
    #[cfg(feature = "web")]
    pub(super) fn focused_agent(&self, index: usize) -> Option<Agent> {
        match self.choices.get(index)?.key {
            Monitor(a) | Inspect(a) => Some(a),
            History => None,
        }
    }
    pub(super) fn len(&self) -> usize {
        self.choices.len()
    }
    fn on(&self, key: Key) -> bool {
        self.choices.iter().any(|c| c.key == key && c.chosen)
    }
    fn changed(&self, key: Key) -> bool {
        self.choices.iter().any(|c| c.key == key && c.changed())
    }
    pub(super) fn can_resume(&self) -> bool {
        self.tools() && !self.legacy
    }
    pub(super) fn tools(&self) -> bool {
        self.on(Monitor(Codex))
    }
    pub(super) fn toggle(&mut self, index: usize) -> io::Result<()> {
        let choice = &mut self.choices[index];
        if choice.current.is_none() {
            return Err(io::Error::other(match choice.key {
                History => "Can't read private history settings",
                _ => "Managed or edited setup · left unchanged",
            }));
        }
        choice.chosen = !choice.chosen;
        let dependency = match (choice.key, choice.chosen) {
            (Monitor(a), false) => Some((Inspect(a), false)),
            (Inspect(a), true) => Some((Monitor(a), true)),
            _ => None,
        };
        if let Some((key, value)) = dependency
            && let Some(c) = self.choices.iter_mut().find(|c| c.key == key)
        {
            c.chosen = value;
        }
        Ok(())
    }
    fn upgrade(&self, show_tools: bool) -> bool {
        self.legacy && self.tools() && show_tools
    }
    pub(super) fn pending(&self, show_tools: bool) -> bool {
        self.upgrade(show_tools) || self.choices.iter().any(Choice::changed)
    }
    fn label(&self, key: Key) -> String {
        match key {
            Monitor(Codex) => "Monitor tool calls and timing".into(),
            Inspect(Codex) => "Inspect commands and nested calls".into(),
            Monitor(a) => format!("{} · tool calls and timing", a.label()),
            Inspect(a) => format!("{} · inspect commands", a.label()),
            History => self.retention.map_or_else(
                || "Remember activity".into(),
                |r| {
                    format!(
                        "Remember activity for {} {}",
                        r.days,
                        if r.days == 1 { "day" } else { "days" }
                    )
                },
            ),
        }
    }

    pub(super) fn rows(&self, width: usize, cursor: usize) -> Vec<Line<'static>> {
        let mut lines = vec![Line::styled(
            format!("{:<n$}Now", "Codex · all chats on this Mac", n = width - 3),
            theme::INFO,
        )];
        for (i, c) in self.choices.iter().enumerate() {
            let focus = i == cursor;
            let marker = if c.current.is_none() {
                "[-]"
            } else if c.chosen {
                "[x]"
            } else {
                "[ ]"
            };
            let now = match c.current {
                Some(true) => " On",
                Some(false) => "Off",
                None => "  ?",
            };
            let line = Line::from(vec![
                Span::styled(if focus { "› " } else { "  " }, theme::BRAND),
                Span::styled(
                    format!("{marker} "),
                    if c.chosen { theme::BRAND } else { theme::MUTED },
                ),
                Span::raw(format!("{:<n$}", self.label(c.key), n = width - 9)),
                Span::styled(
                    now,
                    if c.changed() {
                        theme::WARNING
                    } else {
                        theme::MUTED
                    },
                ),
            ]);
            lines.push(if focus {
                line.style(ratatui::style::Style::default().bg(theme::SUBTLE))
            } else {
                line
            });
        }
        lines
    }

    pub(super) fn hint(&self, cursor: usize, show_tools: bool) -> &'static str {
        if self.pending(show_tools) {
            return "Enter reviews changes · Now shows saved state";
        }
        match self.choices.get(cursor).map(|c| c.key) {
            Some(Monitor(Codex)) => "Codex outcomes and durations across all chats",
            Some(Inspect(Codex)) => "Adds command inputs, linked calls and chats",
            Some(History) if !self.tools() => "History needs a running collector for new data",
            Some(History) => "Local tool and MCP history · no command text",
            _ => "↑ to change settings · c clears sources only",
        }
    }

    pub(super) fn review(&self, show_tools: bool) -> Vec<Line<'static>> {
        let mut lines = vec![
            Line::styled("tell-tail  /  Review changes", theme::BRAND),
            Line::styled("All chats and projects on this Mac", theme::INFO),
        ];
        for c in &self.choices {
            if c.changed() {
                let action = if c.chosen { "On " } else { "Off" };
                lines.push(Line::from(format!("{action}  {}", self.label(c.key))));
            }
        }
        if self.upgrade(show_tools) {
            lines.push(Line::from("Update the older background collector"));
        }
        lines.push(Line::default());
        if self.changed(Monitor(Codex)) && self.tools() {
            lines.push(Line::from("Send Codex results to a local login service."));
            lines.push(Line::from("It keeps running when Watch is closed."));
        } else if self.changed(Monitor(Codex))
            || self.changed(Inspect(Codex))
            || self.upgrade(show_tools)
        {
            lines.push(Line::from(if self.tools() {
                "Restart collector and clear live activity."
            } else {
                "Stop the service and clear live activity."
            }));
        }
        if self.changed(Inspect(Codex)) && self.on(Inspect(Codex)) {
            lines.push(Line::from("Command inputs and chat names may be private."));
        }
        if self.changed(Monitor(Codex)) || self.changed(Inspect(Codex)) {
            lines.push(Line::styled(
                "Restart Codex once for changes to take effect.",
                theme::WARNING,
            ));
        }
        if self.changed(History)
            && let Some(r) = self.retention
        {
            if self.on(History) {
                lines.push(Line::from(format!(
                    "Save tool and MCP summaries up to {} MiB.",
                    r.mib
                )));
                lines.push(Line::from("Excludes prompts, commands and outputs."));
                if !self.tools() {
                    lines.push(Line::from("Turn on tool monitoring to save Codex calls."));
                }
            } else {
                lines.push(Line::from("Stop saving. Existing records stay on disk."));
            }
        }
        lines.push(Line::default());
        lines.push(Line::styled(
            "y Apply changes   Esc Back   q Quit",
            theme::BRAND,
        ));
        lines
    }

    pub(super) fn apply(&self, show_tools: bool) -> io::Result<()> {
        #[cfg(feature = "web")]
        if let Some(capture) = self.capture {
            capture.apply(
                self.tools(),
                self.on(Inspect(Codex)),
                self.upgrade(show_tools),
            )?;
        }
        #[cfg(not(feature = "web"))]
        let _ = show_tools;
        if self.changed(History)
            && let Some(retention) = self.retention
        {
            history::directory()
                .and_then(|dir| retention.set_enabled(&dir, self.on(History)))
                .map_err(|_| io::Error::other("History update failed · check saved settings"))?;
        }
        Ok(())
    }
}
