//! Machine preferences are staged separately from the project source list.
use super::{Line, Span, theme};
use crate::project::agents::Inventory;
#[cfg(feature = "web")]
use crate::tool_trace::service::preferences::Capture;
#[cfg(feature = "web")]
use crate::tool_trace::service::{self, clients::Client};
use crate::{
    history::{self, diagnostics::Retention},
    tool_trace::agent::Agent,
};
use std::{io, path::Path};
#[cfg(feature = "web")]
struct Adapter {
    client: Client,
    settings: fn(&Client, bool) -> io::Result<String>,
    restart: &'static str,
}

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
    repair: bool,
    code_tab: bool,
    #[cfg(feature = "web")]
    adapters: Vec<Adapter>,
}

impl Options {
    fn add(&mut self, key: Key, current: Option<bool>) {
        self.choices.push(Choice {
            key,
            current,
            chosen: current.unwrap_or_default(),
        });
    }

    pub(super) fn for_project(root: &Path, inventory: &Inventory) -> Self {
        let mut options = Self::read();
        #[cfg(feature = "web")]
        if cfg!(target_os = "macos")
            && let Some(home) = std::env::var_os("HOME").map(std::path::PathBuf::from)
        {
            for c in &inventory.candidates {
                if c.agent == Agent::CursorTerminal
                    && (!c.legacy_terminal || home.join(".grok/hooks/tell-tail.json").is_file())
                {
                    options.adapter(
                        c.agent,
                        service::hooks::terminal(root, &home),
                        service::hooks::terminal_settings,
                        true,
                        "Reload Grok Build · hooks unverified.",
                    );
                }
                if c.agent == Agent::CursorEditor {
                    options.adapter(
                        c.agent,
                        service::hooks::editor(root, &home),
                        service::hooks::settings,
                        true,
                        "Reload Cursor · hooks unverified.",
                    );
                }
                if c.agent == Agent::Pi
                    && (c.executable
                        || c.settings_present
                        || crate::project::agents::pi_home(&home)
                            .join("extensions/tell-tail.ts")
                            .is_file())
                {
                    options.adapter(
                        c.agent,
                        service::pi::read(root, &home),
                        service::pi::settings,
                        true,
                        "Reload Pi to update the live extension.",
                    );
                }
                if c.agent == Agent::ClaudeCode && (c.executable || c.desktop || c.settings_present)
                {
                    options.code_tab = c.desktop;
                    options.adapter(
                        c.agent,
                        service::claude::read(root, &home),
                        service::claude::settings,
                        true,
                        "Restart Claude Code to reload user settings.",
                    );
                }
            }
        }
        let _ = (&mut options, root, inventory);
        options
    }
    #[cfg(feature = "web")]
    fn adapter(
        &mut self,
        agent: Agent,
        client: io::Result<Client>,
        settings: fn(&Client, bool) -> io::Result<String>,
        inspection: bool,
        restart: &'static str,
    ) {
        let client = client
            .ok()
            .filter(|c| c.enabled || settings(c, false).is_ok());
        self.add(Monitor(agent), client.as_ref().map(|c| c.enabled));
        if inspection {
            self.add(Inspect(agent), client.as_ref().map(|c| c.grant.inspect));
        }
        if let Some(client) = client {
            self.adapters.push(Adapter {
                client,
                settings,
                restart,
            });
        }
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
        !self.legacy
    }
    pub(super) fn enabled(&self, agent: Agent) -> bool {
        self.on(Monitor(agent))
    }
    pub(super) fn available(&self, agent: Agent) -> bool {
        self.choices
            .iter()
            .any(|c| c.key == Monitor(agent) && c.current.is_some())
    }
    pub(super) fn select(&mut self, agent: Agent) -> io::Result<()> {
        if !self.available(agent) {
            return Err(io::Error::other("Managed or unsupported · left unchanged"));
        }
        if !self.enabled(agent) {
            let index = self
                .choices
                .iter()
                .position(|c| c.key == Monitor(agent))
                .unwrap();
            self.toggle(index)?;
        }
        Ok(())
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
    #[cfg(feature = "web")]
    pub fn repair(&mut self) -> &'static str {
        if self.capture.is_none()
            || !self
                .choices
                .iter()
                .any(|c| matches!(c.key, Monitor(_)) && c.current == Some(true))
        {
            return "No owned collector to repair";
        }
        self.repair = !self.repair;
        if self.repair {
            "Enter reviews collector repair · r Undo"
        } else {
            "Collector repair cancelled"
        }
    }
    fn upgrade(&self, show_tools: bool) -> bool {
        self.repair
            || (self.legacy
                && self.tools()
                && (show_tools || self.choices.iter().any(Choice::changed)))
    }
    pub(super) fn pending(&self, show_tools: bool) -> bool {
        self.upgrade(show_tools) || self.choices.iter().any(Choice::changed)
    }
    fn label(&self, key: Key) -> String {
        match key {
            Monitor(Codex) => "Monitor tool calls and timing".into(),
            Inspect(Codex) => "Inspect commands and nested calls".into(),
            Monitor(Agent::Pi) => "Pi · live extension and timing".into(),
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
            format!(
                "{:<n$}Now",
                "This Mac · Codex covers all chats",
                n = width - 3
            ),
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
            Some(Monitor(Agent::ClaudeCode)) if self.code_tab => {
                "Local Code tab unverified · no SSH or cloud"
            }
            Some(Monitor(_)) => "Send local results across projects · v Check",
            Some(Inspect(_)) => "Command inputs may include private text",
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
                let label = match c.key {
                    Monitor(Codex) => "Codex · tool calls and timing".into(),
                    Inspect(Codex) => "Codex · inspect commands and nested calls".into(),
                    _ => self.label(c.key),
                };
                lines.push(Line::from(format!("{action}  {label}")));
            }
        }
        if self.upgrade(show_tools) {
            lines.push(Line::from(if self.repair {
                "Repair and restart the local collector"
            } else {
                "Update the older background collector"
            }));
        }
        lines.push(Line::default());
        if self.changed(Monitor(Codex)) && self.tools() {
            lines.push(Line::from("Send Codex results to a local login service."));
            lines.push(Line::from("It keeps running when Watch is closed."));
        } else if self.changed(Monitor(Codex))
            || self.changed(Inspect(Codex))
            || self.upgrade(show_tools)
        {
            lines.push(Line::from(if self.tools() || self.repair {
                "Restart collector and clear live activity."
            } else if Agent::ALL
                .into_iter()
                .any(|a| a != Codex && self.enabled(a))
            {
                "Stop Codex capture. Keep other agents running."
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
        #[cfg(feature = "web")]
        for adapter in &self.adapters {
            let a = adapter.client.grant.agent;
            if self.changed(Monitor(a)) || self.changed(Inspect(a)) {
                lines.push(Line::from(if self.enabled(a) {
                    "Use the shared local login service."
                } else {
                    "Remove this observer and clear live data."
                }));
                if self.on(Inspect(a)) {
                    lines.push(Line::from("Command text may contain private data."));
                }
                lines.push(Line::styled(adapter.restart, theme::WARNING));
                if a == Agent::ClaudeCode && self.code_tab {
                    lines.push(Line::from("Code tab unverified. No SSH or cloud relay."));
                }
            }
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
        let retention = self.retention.filter(|_| self.changed(History));
        if let Some(expected) = retention
            && history::directory()
                .and_then(|dir| Retention::read(&dir))
                .ok()
                != Some(expected)
        {
            return Err(io::Error::other("History changed · reopen settings"));
        }
        let finish = || -> io::Result<()> {
            if let Some(r) = retention {
                history::directory()
                    .and_then(|dir| r.set_enabled(&dir, self.on(History)))
                    .map_err(|_| {
                        io::Error::other("History update failed · check saved settings")
                    })?;
            }
            Ok(())
        };
        #[cfg(feature = "web")]
        let mut changes = vec![];
        #[cfg(feature = "web")]
        for adapter in &self.adapters {
            let c = &adapter.client;
            let a = c.grant.agent;
            if self.changed(Monitor(a)) || self.changed(Inspect(a)) {
                let inspect = self.on(Inspect(a));
                let text = self
                    .enabled(a)
                    .then(|| (adapter.settings)(c, inspect))
                    .transpose()?;
                changes.extend(c.plan(text, inspect)?);
            }
        }
        #[cfg(feature = "web")]
        if let Some(capture) = self.capture {
            capture.apply(
                self.tools(),
                self.on(Inspect(Codex)),
                self.upgrade(show_tools),
            )?;
        }
        #[cfg(feature = "web")]
        if let Err(e) = service::shared::apply(&changes, finish) {
            if let Some(c) = self.capture
                && (self.changed(Monitor(Codex)) || self.changed(Inspect(Codex)))
                && Capture::read()?.apply(c.enabled, c.inspect, false).is_err()
            {
                return Err(io::Error::other("Partial recovery · check Codex settings"));
            }
            return Err(e);
        }
        // The existing writer checks for a newly enabled archive once per
        // second. Avoid dropping the first call made on entry to Watch.
        #[cfg(feature = "web")]
        if retention.is_some()
            && self.on(History)
            && service::project_port().is_some()
            && let Ok(dir) = history::directory()
        {
            use std::time::{Duration, Instant};
            let until = Instant::now() + Duration::from_secs(2);
            while !history::diagnostics::writer_active(&dir).unwrap_or(false) {
                if Instant::now() >= until {
                    return Err(io::Error::other(
                        "History on · writer unavailable · Enter to watch",
                    ));
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        #[cfg(not(feature = "web"))]
        {
            let _ = show_tools;
            finish()?;
        }
        Ok(())
    }
}
