//! Salvaged Ding graphite/violet/coral/green palette with strict NO_COLOR support.

use crate::event::Verdict;
use ratatui::style::{Color, Modifier, Style};

pub const SUBTLE: Color = Color::Rgb(41, 49, 43);
pub const TEXT: Color = Color::Rgb(240, 241, 233);
pub const MUTED: Color = Color::Rgb(152, 164, 152);
pub const BORDER: Color = Color::Rgb(59, 71, 60);
pub const BRAND: Color = Color::Rgb(126, 231, 135);
pub const INFO: Color = Color::Rgb(194, 173, 223);
pub const WARNING: Color = Color::Rgb(235, 188, 116);
pub const INCIDENT: Color = Color::Rgb(240, 163, 152);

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

    pub fn brand(self) -> Style {
        if self.color {
            Style::default().fg(BRAND).add_modifier(Modifier::BOLD)
        } else {
            Style::default().add_modifier(Modifier::BOLD)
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

    pub fn diff_add(self) -> Style {
        if self.color {
            Style::default().fg(BRAND)
        } else {
            Style::default().add_modifier(Modifier::BOLD)
        }
    }

    pub fn diff_del(self) -> Style {
        if self.color {
            Style::default().fg(INCIDENT)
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
}
