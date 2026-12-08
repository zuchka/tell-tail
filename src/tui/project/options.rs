//! Machine preferences are staged separately from the project source list.
//! Remember them in the exporter and archive themselves, never in a project.
use super::{Line, Span, theme};
use crate::history::{self, diagnostics::Retention};
#[cfg(feature = "web")]
use crate::tool_trace::service::preferences::Capture;
use std::io;

pub(super) fn option_count() -> usize {
    if cfg!(all(feature = "web", target_os = "macos")) {
        3
    } else {
        0
    }
}

#[derive(Default)]
pub(super) struct Options {
    #[cfg(feature = "web")]
    capture: Option<Capture>,
    retention: Option<Retention>,
    current: [Option<bool>; 3],
    chosen: [bool; 3],
    legacy: bool,
}

impl Options {
    pub(super) fn read() -> Self {
        let mut settings = Self::default();
        if option_count() == 0 {
            return settings;
        }
        #[cfg(feature = "web")]
        if let Ok(capture) = Capture::read() {
            settings.capture = Some(capture);
            settings.current[0] = Some(capture.enabled);
            settings.current[1] = Some(capture.inspect);
            settings.legacy = capture.needs_upgrade;
        }
        if let Ok(retention) = history::directory().and_then(|dir| Retention::read(&dir)) {
            settings.retention = Some(retention);
            settings.current[2] = Some(retention.enabled);
        }
        settings.chosen = settings.current.map(Option::unwrap_or_default);
        settings
    }

    pub(super) fn can_resume(&self) -> bool {
        self.tools() && !self.legacy
    }

    pub(super) fn tools(&self) -> bool {
        self.chosen[0]
    }

    pub(super) fn toggle(&mut self, index: usize) -> io::Result<()> {
        if self.current[index].is_none() {
            return Err(io::Error::other(if index == 2 {
                "Can't read private history settings"
            } else {
                "Can't edit this Codex setup · left unchanged"
            }));
        }
        self.chosen[index] = !self.chosen[index];
        if index == 0 && !self.tools() {
            self.chosen[1] = false;
        } else if index == 1 && self.chosen[1] {
            self.chosen[0] = true;
        }
        Ok(())
    }

    fn changed(&self, i: usize) -> bool {
        self.current[i].is_some_and(|now| now != self.chosen[i])
    }

    fn upgrade(&self, show_tools: bool) -> bool {
        self.legacy && self.tools() && show_tools
    }

    pub(super) fn pending(&self, show_tools: bool) -> bool {
        self.upgrade(show_tools) || (0..option_count()).any(|i| self.changed(i))
    }

    fn label(&self, i: usize) -> String {
        match i {
            0 => "Monitor tool calls and timing".into(),
            1 => "Inspect commands and nested calls".into(),
            _ => self.retention.map_or_else(
                || "Remember activity".into(),
                |r| {
                    let unit = if r.days == 1 { "day" } else { "days" };
                    format!("Remember activity for {} {unit}", r.days)
                },
            ),
        }
    }

    pub(super) fn rows(&self, width: usize, cursor: usize) -> Vec<Line<'static>> {
        let mut lines = vec![Line::styled(
            format!("{:<n$}Now", "Codex · all chats on this Mac", n = width - 3),
            theme::INFO,
        )];
        for i in 0..option_count() {
            let focus = i == cursor;
            let marker = if self.current[i].is_none() {
                "[-]"
            } else if self.chosen[i] {
                "[x]"
            } else {
                "[ ]"
            };
            let now = match self.current[i] {
                Some(true) => " On",
                Some(false) => "Off",
                None => "  ?",
            };
            let line = Line::from(vec![
                Span::styled(if focus { "› " } else { "  " }, theme::BRAND),
                Span::styled(
                    format!("{marker} "),
                    if self.chosen[i] {
                        theme::BRAND
                    } else {
                        theme::MUTED
                    },
                ),
                Span::raw(format!("{:<n$}", self.label(i), n = width - 9)),
                Span::styled(
                    now,
                    if self.changed(i) {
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
        match cursor {
            0 => "Codex outcomes and durations across all chats",
            1 => "Adds command inputs, linked calls and chats",
            2 if !self.tools() => "History needs a running collector for new data",
            2 => "Local tool and MCP history · no command text",
            _ => "↑ to change settings · c clears sources only",
        }
    }

    pub(super) fn review(&self, show_tools: bool) -> Vec<Line<'static>> {
        let mut lines = vec![
            Line::styled("tell-tail  /  Review changes", theme::BRAND),
            Line::styled("All chats and projects on this Mac", theme::INFO),
        ];
        for i in 0..option_count() {
            if self.changed(i) {
                let action = if self.chosen[i] { "On " } else { "Off" };
                lines.push(Line::from(format!("{action}  {}", self.label(i))));
            }
        }
        if self.upgrade(show_tools) {
            lines.push(Line::from("Update the older background collector"));
        }
        lines.push(Line::default());
        if self.changed(0) && self.tools() {
            lines.push(Line::from("Send Codex results to a local login service."));
            lines.push(Line::from("It keeps running when Watch is closed."));
        } else if self.changed(0) || self.changed(1) || self.upgrade(show_tools) {
            lines.push(Line::from(if self.tools() {
                "Restart collector and clear live activity."
            } else {
                "Stop the service and clear live activity."
            }));
        }
        if self.changed(1) && self.chosen[1] {
            lines.push(Line::from("Command inputs and chat names may be private."));
        }
        if self.changed(0) || self.changed(1) {
            lines.push(Line::styled(
                "Restart Codex once for changes to take effect.",
                theme::WARNING,
            ));
        }
        if self.changed(2)
            && let Some(r) = self.retention
        {
            if self.chosen[2] {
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
            capture.apply(self.tools(), self.chosen[1], self.upgrade(show_tools))?;
        }
        #[cfg(not(feature = "web"))]
        let _ = show_tools;
        if self.changed(2)
            && let Some(retention) = self.retention
        {
            history::directory()
                .and_then(|dir| retention.set_enabled(&dir, self.chosen[2]))
                .map_err(|_| io::Error::other("History update failed · check saved settings"))?;
        }
        Ok(())
    }
}
