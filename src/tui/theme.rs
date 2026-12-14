//! Ding graphite/ivory/violet/steel/amber/coral/green palette with strict NO_COLOR support.
//!
//! Semantic source categories (`SourceKind`):
//! - AI Agents (`codex`, `claude-code`, `cursor`, `antigravity`, `opencode`, `hermes`, `pi`): Bell Green (`#7EE787` / `#203324`)
//! - MCP Servers (`postgres`, `github`, `linear`, ...): Violet (`#C2ADDF` / `#332C40`)
//! - Application Logs (`api.log`, `worker.log`, ...): Steel Blue (`#89C4E1` / `#1D2E38`)
//! - Wrapped Processes (`tt wrap`): Neutral Slate (`#F0F1E9` / `#29312B`)
//! - Errors / Failures: Coral (`#F0A398` / `#3D2826`)
//! - Warnings / Frozen / `[REDACTED:*]`: Amber (`#EBBC74` / `#362D1E`)

use crate::event::{SourceKind, Verdict};
use ratatui::style::{Color, Modifier, Style};

pub const RAIL: Color = Color::Rgb(18, 23, 19);
pub const SUBTLE: Color = Color::Rgb(41, 49, 43);
pub const TEXT: Color = Color::Rgb(240, 241, 233);
pub const MUTED: Color = Color::Rgb(152, 164, 152);
pub const AXIS_MUTED: Color = Color::Rgb(92, 108, 95);
pub const BORDER: Color = Color::Rgb(59, 71, 60);
pub const QUIET_BORDER: Color = Color::Rgb(46, 58, 48);
pub const BRAND: Color = Color::Rgb(126, 231, 135);
pub const ON_BRAND: Color = Color::Rgb(23, 37, 28);
pub const RECOVERY: Color = Color::Rgb(162, 228, 163);
pub const INFO: Color = Color::Rgb(194, 173, 223);
pub const LOG_FG: Color = Color::Rgb(137, 196, 225);
pub const WARNING: Color = Color::Rgb(235, 188, 116);
pub const INCIDENT: Color = Color::Rgb(240, 163, 152);

pub const OK_BG: Color = Color::Rgb(32, 51, 36);
pub const INFO_BG: Color = Color::Rgb(51, 44, 64);
pub const LOG_BG: Color = Color::Rgb(29, 46, 56);
pub const WARN_BG: Color = Color::Rgb(54, 45, 30);
pub const ERR_BG: Color = Color::Rgb(61, 40, 38);
pub const STRIP_QUIET: Color = Color::Rgb(56, 70, 58);
pub const STRIP_MID: Color = Color::Rgb(90, 168, 101);

#[derive(Clone, Copy)]
pub struct Palette {
    pub color: bool,
}

impl Palette {
    pub fn detect() -> Self {
        Self {
            color: std::env::var_os("NO_COLOR").is_none(),
        }
    }

    #[cfg(test)]
    pub fn plain() -> Self {
        Self { color: false }
    }

    pub fn text(self) -> Style {
        if self.color {
            Style::default().fg(TEXT)
        } else {
            Style::default()
        }
    }

    pub fn muted(self) -> Style {
        if self.color {
            Style::default().fg(MUTED)
        } else {
            Style::default().add_modifier(Modifier::DIM)
        }
    }

    pub fn axis(self) -> Style {
        if self.color {
            Style::default().fg(AXIS_MUTED)
        } else {
            Style::default().add_modifier(Modifier::DIM)
        }
    }

    pub fn rail(self) -> Style {
        if self.color {
            Style::default().bg(RAIL).fg(TEXT)
        } else {
            Style::default()
        }
    }

    pub fn brand(self) -> Style {
        if self.color {
            Style::default().fg(BRAND).add_modifier(Modifier::BOLD)
        } else {
            Style::default().add_modifier(Modifier::BOLD)
        }
    }

    pub fn brand_chip(self) -> Style {
        if self.color {
            Style::default()
                .bg(OK_BG)
                .fg(BRAND)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().add_modifier(Modifier::BOLD | Modifier::REVERSED)
        }
    }

    pub fn live_pill(self) -> Style {
        if self.color {
            Style::default()
                .bg(BRAND)
                .fg(ON_BRAND)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().add_modifier(Modifier::BOLD | Modifier::REVERSED)
        }
    }

    pub fn frozen_pill(self) -> Style {
        if self.color {
            Style::default()
                .bg(WARNING)
                .fg(ON_BRAND)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().add_modifier(Modifier::BOLD | Modifier::REVERSED)
        }
    }

    pub fn accent(self) -> Style {
        if self.color {
            Style::default().fg(INFO)
        } else {
            Style::default()
        }
    }

    pub fn border(self) -> Style {
        if self.color {
            Style::default().fg(QUIET_BORDER)
        } else {
            Style::default()
        }
    }

    pub fn border_active(self) -> Style {
        if self.color {
            Style::default().fg(BORDER)
        } else {
            Style::default()
        }
    }

    pub fn selected(self) -> Style {
        if self.color {
            Style::default()
                .bg(SUBTLE)
                .fg(TEXT)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().add_modifier(Modifier::REVERSED)
        }
    }

    pub fn keycap(self) -> Style {
        if self.color {
            Style::default()
                .bg(SUBTLE)
                .fg(TEXT)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().add_modifier(Modifier::BOLD)
        }
    }

    /// Semantic category header label style for the grouped Sources bar.
    pub fn category_label(self, kind: SourceKind) -> Style {
        if !self.color {
            return Style::default().add_modifier(Modifier::BOLD);
        }
        match kind {
            SourceKind::Agent => Style::default().fg(BRAND).add_modifier(Modifier::BOLD),
            SourceKind::Mcp => Style::default().fg(INFO).add_modifier(Modifier::BOLD),
            SourceKind::Log => Style::default().fg(LOG_FG).add_modifier(Modifier::BOLD),
            SourceKind::Process => Style::default().fg(MUTED).add_modifier(Modifier::BOLD),
        }
    }

    /// Semantic 24-bit RGB badge strictly categorized by `SourceKind`:
    /// all AI agents share Bell Green, all MCP servers share Violet,
    /// all application logs share Steel Blue, and wrapped processes use Neutral Slate.
    pub fn source_chip(self, kind: SourceKind, active: bool) -> Style {
        if !self.color {
            return if active {
                Style::default().add_modifier(Modifier::BOLD | Modifier::REVERSED)
            } else {
                Style::default().add_modifier(Modifier::BOLD)
            };
        }
        if active {
            return Style::default()
                .bg(BRAND)
                .fg(ON_BRAND)
                .add_modifier(Modifier::BOLD);
        }
        match kind {
            SourceKind::Agent => Style::default()
                .bg(OK_BG)
                .fg(BRAND)
                .add_modifier(Modifier::BOLD),
            SourceKind::Mcp => Style::default()
                .bg(INFO_BG)
                .fg(INFO)
                .add_modifier(Modifier::BOLD),
            SourceKind::Log => Style::default()
                .bg(LOG_BG)
                .fg(LOG_FG)
                .add_modifier(Modifier::BOLD),
            SourceKind::Process => Style::default().bg(SUBTLE).fg(TEXT),
        }
    }

    pub fn verdict(self, v: Verdict) -> Style {
        if !self.color {
            return match v {
                Verdict::Failed | Verdict::Denied => Style::default().add_modifier(Modifier::BOLD),
                _ => Style::default(),
            };
        }
        match v {
            Verdict::Ok => Style::default().fg(BRAND),
            Verdict::Failed | Verdict::Denied => {
                Style::default().fg(INCIDENT).add_modifier(Modifier::BOLD)
            }
            Verdict::Warn | Verdict::Cancelled => Style::default().fg(WARNING),
            Verdict::Running => Style::default().fg(INFO).add_modifier(Modifier::BOLD),
            Verdict::Unknown => Style::default().fg(MUTED),
        }
    }

    pub fn verdict_pill(self, v: Verdict) -> Style {
        if !self.color {
            return Style::default().add_modifier(Modifier::BOLD | Modifier::REVERSED);
        }
        match v {
            Verdict::Ok => Style::default()
                .bg(OK_BG)
                .fg(BRAND)
                .add_modifier(Modifier::BOLD),
            Verdict::Failed | Verdict::Denied => Style::default()
                .bg(ERR_BG)
                .fg(INCIDENT)
                .add_modifier(Modifier::BOLD),
            Verdict::Warn | Verdict::Cancelled => Style::default()
                .bg(WARN_BG)
                .fg(WARNING)
                .add_modifier(Modifier::BOLD),
            Verdict::Running => Style::default()
                .bg(INFO_BG)
                .fg(INFO)
                .add_modifier(Modifier::BOLD),
            Verdict::Unknown => Style::default().bg(SUBTLE).fg(MUTED),
        }
    }

    pub fn redacted_chip(self) -> Style {
        if self.color {
            Style::default()
                .bg(WARN_BG)
                .fg(WARNING)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().add_modifier(Modifier::BOLD | Modifier::REVERSED)
        }
    }

    pub fn diff_add(self) -> Style {
        if self.color {
            Style::default().bg(OK_BG).fg(BRAND)
        } else {
            Style::default().add_modifier(Modifier::BOLD)
        }
    }

    pub fn diff_del(self) -> Style {
        if self.color {
            Style::default().bg(ERR_BG).fg(INCIDENT)
        } else {
            Style::default().add_modifier(Modifier::DIM)
        }
    }

    pub fn diff_hunk(self) -> Style {
        if self.color {
            Style::default().fg(INFO).add_modifier(Modifier::BOLD)
        } else {
            Style::default().add_modifier(Modifier::UNDERLINED)
        }
    }

    pub fn strip_quiet(self) -> Style {
        if self.color {
            Style::default().fg(STRIP_QUIET)
        } else {
            Style::default().add_modifier(Modifier::DIM)
        }
    }

    pub fn strip_mid(self) -> Style {
        if self.color {
            Style::default().fg(STRIP_MID)
        } else {
            Style::default()
        }
    }

    pub fn strip_high(self) -> Style {
        if self.color {
            Style::default().fg(BRAND)
        } else {
            Style::default().add_modifier(Modifier::BOLD)
        }
    }

    pub fn strip_error(self) -> Style {
        if self.color {
            Style::default().fg(INCIDENT).add_modifier(Modifier::BOLD)
        } else {
            Style::default().add_modifier(Modifier::BOLD)
        }
    }

    pub fn strip_recovery(self) -> Style {
        if self.color {
            Style::default().fg(RECOVERY).add_modifier(Modifier::BOLD)
        } else {
            Style::default().add_modifier(Modifier::BOLD)
        }
    }
}
