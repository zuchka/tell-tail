//! Tell-Tail TUI palettes (Ding dark default, Alabaster light, classic dark presets,
//! ANSI 16-color fallback), strict `NO_COLOR` support, and safe OSC 11 + DA1 terminal
//! light/dark auto-detection.
//!
//! Semantic source categories (`SourceKind`):
//! - AI Agents (`codex`, `claude-code`, `cursor`, `antigravity`, `opencode`, `hermes`, `pi`):
//!   Bell Green (`#7EE787` / `#203324` dark; Emerald `#186A38` / `#DEF4E4` light)
//! - MCP Servers (`postgres`, `github`, `linear`, ...):
//!   Violet (`#C2ADDF` / `#332C40` dark; `#634496` / `#EFEAF8` light)
//! - Application Logs (`api.log`, `worker.log`, ...):
//!   Steel Blue (`#89C4E1` / `#1D2E38` dark; Cerulean `#166086` / `#DFF0F9` light)
//! - Wrapped Processes (`tt wrap`):
//!   Neutral Slate (`#F0F1E9` / `#29312B` dark; `#263029` / `#E4E7E0` light)
//! - Errors / Failures:
//!   Coral (`#F0A398` / `#3D2826` dark; Signal Red `#C72634` / `#FDECEE` light)
//! - Warnings / Frozen / `[REDACTED:*]`:
//!   Amber (`#EBBC74` / `#362D1E` dark; Ochre `#9A5B06` / `#FEF3D6` light)

use crate::event::{SourceKind, Verdict};
use ratatui::style::{Color, Modifier, Style};
use std::str::FromStr;

// Canonical Ding Dark constants (preserved unchanged for dark-mode immutability).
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

/// Per https://no-color.org/: `NO_COLOR` disables color only when present and non-empty.
pub fn no_color_enabled() -> bool {
    std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty())
}

/// User-facing theme selection (`--theme` / `TT_THEME`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, clap::ValueEnum)]
pub enum ThemeChoice {
    /// Auto-detect light vs. dark terminal background (OSC 11 + COLORFGBG), defaulting to dark.
    #[default]
    Auto,
    /// Ding graphite/ivory/Bell Green dark palette (default on dark terminals).
    Dark,
    /// Ding Alabaster/Warm Sage-Stone/Signal Red light palette.
    Light,
    /// Catppuccin Mocha dark truecolor palette (Mocha Base + Mauve accent).
    Catppuccin,
    /// Gruvbox Dark truecolor palette (warm espresso + Gruvbox Orange accent).
    Gruvbox,
    /// Tokyo Night dark truecolor palette (midnight indigo + Electric Blue accent).
    #[value(name = "tokyo-night")]
    TokyoNight,
    /// Standard 16-color terminal ANSI palette (follows any terminal theme).
    Ansi,
}

impl ThemeChoice {
    pub const VALID_NAMES: &'static str =
        "auto, dark, light, catppuccin, gruvbox, tokyo-night, ansi";

    /// Resolve CLI flag over `TT_THEME` env var, falling back to `Auto`.
    pub fn resolve_cli_and_env(cli: Option<Self>) -> Result<Self, String> {
        if let Some(choice) = cli {
            return Ok(choice);
        }
        Self::from_env_var("TT_THEME")
    }

    /// Initial theme hint passed to `--web` when the user explicitly selected light or dark.
    pub const fn web_default_theme(self) -> Option<&'static str> {
        match self {
            Self::Light => Some("light"),
            Self::Dark | Self::Catppuccin | Self::Gruvbox | Self::TokyoNight => Some("dark"),
            Self::Auto | Self::Ansi => None,
        }
    }

    pub fn from_env_var(var_name: &str) -> Result<Self, String> {
        let Ok(raw) = std::env::var(var_name) else {
            return Ok(Self::Auto);
        };
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Ok(Self::Auto);
        }
        trimmed.parse::<Self>().map_err(|_| {
            format!(
                "invalid {var_name}='{trimmed}' (expected one of: {})",
                Self::VALID_NAMES
            )
        })
    }
}

impl FromStr for ThemeChoice {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "auto" => Ok(Self::Auto),
            "dark" | "default" => Ok(Self::Dark),
            "light" => Ok(Self::Light),
            "catppuccin" | "catppuccin-mocha" => Ok(Self::Catppuccin),
            "gruvbox" | "gruvbox-dark" => Ok(Self::Gruvbox),
            "tokyo-night" | "tokyonight" => Ok(Self::TokyoNight),
            "ansi" | "terminal" => Ok(Self::Ansi),
            other => Err(format!(
                "unknown theme '{other}' (expected one of: {})",
                Self::VALID_NAMES
            )),
        }
    }
}

/// Concrete resolved TUI theme.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Theme {
    #[default]
    Dark,
    Light,
    Catppuccin,
    Gruvbox,
    TokyoNight,
    Ansi,
}

impl Theme {
    pub const ALL: [Self; 6] = [
        Self::Dark,
        Self::Light,
        Self::Catppuccin,
        Self::Gruvbox,
        Self::TokyoNight,
        Self::Ansi,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::Light => "light",
            Self::Catppuccin => "catppuccin",
            Self::Gruvbox => "gruvbox",
            Self::TokyoNight => "tokyo-night",
            Self::Ansi => "ansi",
        }
    }

    pub const fn next(self) -> Self {
        match self {
            Self::Dark => Self::Light,
            Self::Light => Self::Catppuccin,
            Self::Catppuccin => Self::Gruvbox,
            Self::Gruvbox => Self::TokyoNight,
            Self::TokyoNight => Self::Ansi,
            Self::Ansi => Self::Dark,
        }
    }

    fn tokens(self) -> Option<&'static ThemeTokens> {
        match self {
            Self::Dark => Some(&DARK_TOKENS),
            Self::Light => Some(&LIGHT_TOKENS),
            Self::Catppuccin => Some(&CATPPUCCIN_TOKENS),
            Self::Gruvbox => Some(&GRUVBOX_TOKENS),
            Self::TokyoNight => Some(&TOKYO_NIGHT_TOKENS),
            Self::Ansi => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ThemeTokens {
    /// Explicit full-frame canvas fill (`None` for Ding Dark & ANSI so default dark terminals
    /// remain transparent; `Some` for Light and named truecolor presets so their base surfaces
    /// render authentically on any terminal).
    canvas: Option<Color>,
    rail_bg: Color,
    subtle_bg: Color,
    text: Color,
    muted: Color,
    axis_muted: Color,
    border: Color,
    quiet_border: Color,
    /// Primary UI chrome accent (`tt` badge, pane titles, commands, active pill).
    ui_brand: Color,
    brand_chip_bg: Color,
    brand_pill_bg: Color,
    brand_pill_fg: Color,
    frozen_pill_bg: Color,
    frozen_pill_fg: Color,
    /// Positive / Agent category / `Verdict::Ok` / diff `+` foreground.
    ok_fg: Color,
    ok_bg: Color,
    recovery: Color,
    info: Color,
    info_bg: Color,
    log_fg: Color,
    log_bg: Color,
    warning: Color,
    warn_bg: Color,
    incident: Color,
    err_bg: Color,
    proc_fg: Color,
    proc_bg: Color,
    strip_quiet: Color,
    strip_mid: Color,
    strip_high: Color,
}

const DARK_TOKENS: ThemeTokens = ThemeTokens {
    canvas: None,
    rail_bg: RAIL,
    subtle_bg: SUBTLE,
    text: TEXT,
    muted: MUTED,
    axis_muted: AXIS_MUTED,
    border: BORDER,
    quiet_border: QUIET_BORDER,
    ui_brand: BRAND,
    brand_chip_bg: OK_BG,
    brand_pill_bg: BRAND,
    brand_pill_fg: ON_BRAND,
    frozen_pill_bg: WARNING,
    frozen_pill_fg: ON_BRAND,
    ok_fg: BRAND,
    ok_bg: OK_BG,
    recovery: RECOVERY,
    info: INFO,
    info_bg: INFO_BG,
    log_fg: LOG_FG,
    log_bg: LOG_BG,
    warning: WARNING,
    warn_bg: WARN_BG,
    incident: INCIDENT,
    err_bg: ERR_BG,
    proc_fg: TEXT,
    proc_bg: SUBTLE,
    strip_quiet: STRIP_QUIET,
    strip_mid: STRIP_MID,
    strip_high: BRAND,
};

/// Ding Light Mode: Alabaster canvas (`#F7F6F2`), Warm Sage-Stone rail (`#ECEEE8`),
/// Bell Green (`#7EE787`) brand pill, Emerald/Violet/Cerulean/Ochre inks, Signal Red (`#C72634`).
const LIGHT_TOKENS: ThemeTokens = ThemeTokens {
    canvas: Some(Color::Rgb(247, 246, 242)),
    rail_bg: Color::Rgb(236, 238, 232),
    subtle_bg: Color::Rgb(232, 236, 228),
    text: Color::Rgb(28, 37, 31),
    muted: Color::Rgb(90, 102, 93),
    axis_muted: Color::Rgb(98, 110, 101),
    border: Color::Rgb(206, 213, 201),
    quiet_border: Color::Rgb(220, 225, 216),
    ui_brand: Color::Rgb(24, 106, 56),
    brand_chip_bg: Color::Rgb(222, 244, 228),
    brand_pill_bg: Color::Rgb(126, 231, 135),
    brand_pill_fg: Color::Rgb(19, 41, 25),
    frozen_pill_bg: Color::Rgb(243, 196, 93),
    frozen_pill_fg: Color::Rgb(42, 29, 5),
    ok_fg: Color::Rgb(24, 106, 56),
    ok_bg: Color::Rgb(222, 244, 228),
    recovery: Color::Rgb(24, 106, 56),
    info: Color::Rgb(99, 68, 150),
    info_bg: Color::Rgb(239, 234, 248),
    log_fg: Color::Rgb(22, 96, 134),
    log_bg: Color::Rgb(223, 240, 249),
    warning: Color::Rgb(154, 91, 6),
    warn_bg: Color::Rgb(254, 243, 214),
    incident: Color::Rgb(199, 38, 52),
    err_bg: Color::Rgb(253, 236, 238),
    proc_fg: Color::Rgb(38, 48, 41),
    proc_bg: Color::Rgb(228, 231, 224),
    strip_quiet: Color::Rgb(195, 203, 192),
    strip_mid: Color::Rgb(78, 173, 101),
    strip_high: Color::Rgb(24, 106, 56),
};

/// Catppuccin Mocha: authentic Mocha Base (`#1E1E2E`), Crust rail (`#11111B`),
/// signature Mauve (`#CBA6F7`) UI chrome & histogram, Peach warnings, Green/Lavender/Sapphire categories.
const CATPPUCCIN_TOKENS: ThemeTokens = ThemeTokens {
    canvas: Some(Color::Rgb(30, 30, 46)),
    rail_bg: Color::Rgb(17, 17, 27),
    subtle_bg: Color::Rgb(49, 50, 68),
    text: Color::Rgb(205, 214, 244),
    muted: Color::Rgb(166, 173, 200),
    axis_muted: Color::Rgb(127, 132, 156),
    border: Color::Rgb(88, 91, 112),
    quiet_border: Color::Rgb(69, 71, 90),
    ui_brand: Color::Rgb(203, 166, 247),
    brand_chip_bg: Color::Rgb(48, 38, 66),
    brand_pill_bg: Color::Rgb(203, 166, 247),
    brand_pill_fg: Color::Rgb(17, 17, 27),
    frozen_pill_bg: Color::Rgb(250, 179, 135),
    frozen_pill_fg: Color::Rgb(17, 17, 27),
    ok_fg: Color::Rgb(166, 227, 161),
    ok_bg: Color::Rgb(35, 54, 47),
    recovery: Color::Rgb(148, 226, 213),
    info: Color::Rgb(180, 190, 254),
    info_bg: Color::Rgb(46, 47, 74),
    log_fg: Color::Rgb(116, 199, 236),
    log_bg: Color::Rgb(29, 49, 64),
    warning: Color::Rgb(250, 179, 135),
    warn_bg: Color::Rgb(58, 43, 36),
    incident: Color::Rgb(243, 139, 168),
    err_bg: Color::Rgb(61, 34, 46),
    proc_fg: Color::Rgb(205, 214, 244),
    proc_bg: Color::Rgb(49, 50, 68),
    strip_quiet: Color::Rgb(69, 71, 90),
    strip_mid: Color::Rgb(150, 122, 198),
    strip_high: Color::Rgb(203, 166, 247),
};

/// Gruvbox Dark: warm espresso bg0 (`#282828`), bg0_h rail (`#1D2021`),
/// signature Gruvbox Orange (`#FE8019`) UI chrome & histogram, Olive-Lime Agents/Ok.
const GRUVBOX_TOKENS: ThemeTokens = ThemeTokens {
    canvas: Some(Color::Rgb(40, 40, 40)),
    rail_bg: Color::Rgb(29, 32, 33),
    subtle_bg: Color::Rgb(50, 46, 44),
    text: Color::Rgb(235, 219, 178),
    muted: Color::Rgb(168, 153, 132),
    axis_muted: Color::Rgb(152, 136, 120),
    border: Color::Rgb(102, 92, 84),
    quiet_border: Color::Rgb(80, 73, 69),
    ui_brand: Color::Rgb(254, 128, 25),
    brand_chip_bg: Color::Rgb(62, 39, 22),
    brand_pill_bg: Color::Rgb(254, 128, 25),
    brand_pill_fg: Color::Rgb(29, 32, 33),
    frozen_pill_bg: Color::Rgb(250, 189, 47),
    frozen_pill_fg: Color::Rgb(29, 32, 33),
    ok_fg: Color::Rgb(184, 187, 38),
    ok_bg: Color::Rgb(47, 51, 30),
    recovery: Color::Rgb(142, 192, 124),
    info: Color::Rgb(211, 134, 155),
    info_bg: Color::Rgb(59, 40, 49),
    log_fg: Color::Rgb(131, 165, 152),
    log_bg: Color::Rgb(35, 51, 50),
    warning: Color::Rgb(250, 189, 47),
    warn_bg: Color::Rgb(59, 47, 27),
    incident: Color::Rgb(253, 101, 80),
    err_bg: Color::Rgb(51, 25, 23),
    proc_fg: Color::Rgb(235, 219, 178),
    proc_bg: Color::Rgb(50, 46, 44),
    strip_quiet: Color::Rgb(80, 73, 69),
    strip_mid: Color::Rgb(214, 93, 14),
    strip_high: Color::Rgb(254, 128, 25),
};

/// Tokyo Night: deep midnight indigo (`#1A1B26`), dark rail (`#13141C`),
/// signature Electric Blue (`#7AA2F7`) UI chrome & histogram, Green/Purple/Cyan categories.
const TOKYO_NIGHT_TOKENS: ThemeTokens = ThemeTokens {
    canvas: Some(Color::Rgb(26, 27, 38)),
    rail_bg: Color::Rgb(19, 20, 28),
    subtle_bg: Color::Rgb(41, 46, 66),
    text: Color::Rgb(192, 202, 245),
    muted: Color::Rgb(154, 165, 206),
    axis_muted: Color::Rgb(120, 128, 168),
    border: Color::Rgb(65, 72, 104),
    quiet_border: Color::Rgb(41, 46, 66),
    ui_brand: Color::Rgb(122, 162, 247),
    brand_chip_bg: Color::Rgb(31, 42, 66),
    brand_pill_bg: Color::Rgb(122, 162, 247),
    brand_pill_fg: Color::Rgb(19, 20, 28),
    frozen_pill_bg: Color::Rgb(224, 175, 104),
    frozen_pill_fg: Color::Rgb(19, 20, 28),
    ok_fg: Color::Rgb(158, 206, 106),
    ok_bg: Color::Rgb(33, 48, 36),
    recovery: Color::Rgb(115, 218, 202),
    info: Color::Rgb(187, 154, 247),
    info_bg: Color::Rgb(46, 38, 66),
    log_fg: Color::Rgb(125, 207, 255),
    log_bg: Color::Rgb(27, 46, 61),
    warning: Color::Rgb(224, 175, 104),
    warn_bg: Color::Rgb(54, 45, 29),
    incident: Color::Rgb(247, 118, 142),
    err_bg: Color::Rgb(58, 32, 41),
    proc_fg: Color::Rgb(192, 202, 245),
    proc_bg: Color::Rgb(41, 46, 66),
    strip_quiet: Color::Rgb(65, 72, 104),
    strip_mid: Color::Rgb(86, 120, 198),
    strip_high: Color::Rgb(122, 162, 247),
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    pub color: bool,
    pub theme: Theme,
}

impl Palette {
    /// Detect `NO_COLOR` and resolve the requested theme (probing OSC 11 + `COLORFGBG`
    /// only when `choice == ThemeChoice::Auto` and color is enabled).
    /// Must be called after raw mode is active and before starting the TUI input thread.
    pub fn detect_for(choice: ThemeChoice) -> Self {
        let color = !no_color_enabled();
        if !color {
            return Self {
                color: false,
                theme: Theme::Dark,
            };
        }
        let detected_light = if matches!(choice, ThemeChoice::Auto) {
            detect_terminal_light_bg()
        } else {
            false
        };
        Self::resolve(color, choice, detected_light)
    }

    /// Pure deterministic resolution for testing and explicit overrides.
    pub const fn resolve(color: bool, choice: ThemeChoice, detected_light: bool) -> Self {
        let theme = match choice {
            ThemeChoice::Auto => {
                if detected_light {
                    Theme::Light
                } else {
                    Theme::Dark
                }
            }
            ThemeChoice::Dark => Theme::Dark,
            ThemeChoice::Light => Theme::Light,
            ThemeChoice::Catppuccin => Theme::Catppuccin,
            ThemeChoice::Gruvbox => Theme::Gruvbox,
            ThemeChoice::TokyoNight => Theme::TokyoNight,
            ThemeChoice::Ansi => Theme::Ansi,
        };
        Self { color, theme }
    }

    pub const fn for_theme(theme: Theme) -> Self {
        Self { color: true, theme }
    }

    #[cfg(test)]
    pub const fn plain() -> Self {
        Self {
            color: false,
            theme: Theme::Dark,
        }
    }

    pub const fn cycle_next(self) -> Self {
        Self {
            color: self.color,
            theme: self.theme.next(),
        }
    }

    /// Optional full-frame canvas fill style (`None` for `Theme::Dark`, `Theme::Ansi`, and
    /// `NO_COLOR` so default dark terminals remain transparent; `Some` for Light and named
    /// truecolor presets so their base surface renders authentically everywhere).
    pub fn canvas_style(self) -> Option<Style> {
        if !self.color {
            return None;
        }
        let t = self.theme.tokens()?;
        t.canvas.map(|bg| Style::default().bg(bg).fg(t.text))
    }

    pub fn text(self) -> Style {
        if !self.color {
            return Style::default();
        }
        match self.theme.tokens() {
            Some(t) => Style::default().fg(t.text),
            None => Style::default(),
        }
    }

    pub fn muted(self) -> Style {
        if !self.color {
            return Style::default().add_modifier(Modifier::DIM);
        }
        match self.theme.tokens() {
            Some(t) => Style::default().fg(t.muted),
            None => Style::default().add_modifier(Modifier::DIM),
        }
    }

    pub fn axis(self) -> Style {
        if !self.color {
            return Style::default().add_modifier(Modifier::DIM);
        }
        match self.theme.tokens() {
            Some(t) => Style::default().fg(t.axis_muted),
            None => Style::default().add_modifier(Modifier::DIM),
        }
    }

    pub fn rail(self) -> Style {
        if !self.color {
            return Style::default();
        }
        match self.theme.tokens() {
            Some(t) => Style::default().bg(t.rail_bg).fg(t.text),
            None => Style::default(),
        }
    }

    pub fn brand(self) -> Style {
        if !self.color {
            return Style::default().add_modifier(Modifier::BOLD);
        }
        match self.theme.tokens() {
            Some(t) => Style::default().fg(t.ui_brand).add_modifier(Modifier::BOLD),
            None => Style::default()
                .fg(Color::Green)
                .add_modifier(Modifier::BOLD),
        }
    }

    pub fn brand_chip(self) -> Style {
        if !self.color {
            return Style::default().add_modifier(Modifier::BOLD | Modifier::REVERSED);
        }
        match self.theme.tokens() {
            Some(t) => Style::default()
                .bg(t.brand_chip_bg)
                .fg(t.ui_brand)
                .add_modifier(Modifier::BOLD),
            None => Style::default()
                .fg(Color::Green)
                .add_modifier(Modifier::BOLD | Modifier::REVERSED),
        }
    }

    pub fn live_pill(self) -> Style {
        if !self.color {
            return Style::default().add_modifier(Modifier::BOLD | Modifier::REVERSED);
        }
        match self.theme.tokens() {
            Some(t) => Style::default()
                .bg(t.brand_pill_bg)
                .fg(t.brand_pill_fg)
                .add_modifier(Modifier::BOLD),
            None => Style::default()
                .fg(Color::Green)
                .add_modifier(Modifier::BOLD | Modifier::REVERSED),
        }
    }

    pub fn frozen_pill(self) -> Style {
        if !self.color {
            return Style::default().add_modifier(Modifier::BOLD | Modifier::REVERSED);
        }
        match self.theme.tokens() {
            Some(t) => Style::default()
                .bg(t.frozen_pill_bg)
                .fg(t.frozen_pill_fg)
                .add_modifier(Modifier::BOLD),
            None => Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD | Modifier::REVERSED),
        }
    }

    pub fn accent(self) -> Style {
        if !self.color {
            return Style::default();
        }
        match self.theme.tokens() {
            Some(t) => Style::default().fg(t.info),
            None => Style::default().fg(Color::Magenta),
        }
    }

    pub fn border(self) -> Style {
        if !self.color {
            return Style::default();
        }
        match self.theme.tokens() {
            Some(t) => Style::default().fg(t.quiet_border),
            None => Style::default().add_modifier(Modifier::DIM),
        }
    }

    pub fn border_active(self) -> Style {
        if !self.color {
            return Style::default();
        }
        match self.theme.tokens() {
            Some(t) => Style::default().fg(t.border),
            None => Style::default(),
        }
    }

    pub fn selected(self) -> Style {
        if !self.color {
            return Style::default().add_modifier(Modifier::REVERSED);
        }
        match self.theme.tokens() {
            Some(t) => Style::default()
                .bg(t.subtle_bg)
                .fg(t.text)
                .add_modifier(Modifier::BOLD),
            None => Style::default().add_modifier(Modifier::REVERSED | Modifier::BOLD),
        }
    }

    pub fn keycap(self) -> Style {
        if !self.color {
            return Style::default().add_modifier(Modifier::BOLD);
        }
        match self.theme.tokens() {
            Some(t) => Style::default()
                .bg(t.subtle_bg)
                .fg(t.text)
                .add_modifier(Modifier::BOLD),
            None => Style::default().add_modifier(Modifier::REVERSED | Modifier::BOLD),
        }
    }

    /// Semantic category header label style for the grouped Sources bar.
    pub fn category_label(self, kind: SourceKind) -> Style {
        if !self.color {
            return Style::default().add_modifier(Modifier::BOLD);
        }
        match self.theme.tokens() {
            Some(t) => match kind {
                SourceKind::Agent => Style::default().fg(t.ok_fg).add_modifier(Modifier::BOLD),
                SourceKind::Mcp => Style::default().fg(t.info).add_modifier(Modifier::BOLD),
                SourceKind::Log => Style::default().fg(t.log_fg).add_modifier(Modifier::BOLD),
                SourceKind::Process => Style::default().fg(t.muted).add_modifier(Modifier::BOLD),
            },
            None => match kind {
                SourceKind::Agent => Style::default()
                    .fg(Color::Green)
                    .add_modifier(Modifier::BOLD),
                SourceKind::Mcp => Style::default()
                    .fg(Color::Magenta)
                    .add_modifier(Modifier::BOLD),
                SourceKind::Log => Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::BOLD),
                SourceKind::Process => Style::default().add_modifier(Modifier::BOLD),
            },
        }
    }

    /// Semantic badge strictly categorized by `SourceKind`:
    /// all AI agents share the emerald/green category, MCP servers share violet/lavender,
    /// application logs share steel/cyan blue, and wrapped processes use neutral slate.
    pub fn source_chip(self, kind: SourceKind, active: bool) -> Style {
        if !self.color {
            return if active {
                Style::default().add_modifier(Modifier::BOLD | Modifier::REVERSED)
            } else {
                Style::default().add_modifier(Modifier::BOLD)
            };
        }
        match self.theme.tokens() {
            Some(t) => {
                if active {
                    return Style::default()
                        .bg(t.brand_pill_bg)
                        .fg(t.brand_pill_fg)
                        .add_modifier(Modifier::BOLD);
                }
                match kind {
                    SourceKind::Agent => Style::default()
                        .bg(t.ok_bg)
                        .fg(t.ok_fg)
                        .add_modifier(Modifier::BOLD),
                    SourceKind::Mcp => Style::default()
                        .bg(t.info_bg)
                        .fg(t.info)
                        .add_modifier(Modifier::BOLD),
                    SourceKind::Log => Style::default()
                        .bg(t.log_bg)
                        .fg(t.log_fg)
                        .add_modifier(Modifier::BOLD),
                    SourceKind::Process => Style::default().bg(t.proc_bg).fg(t.proc_fg),
                }
            }
            None => {
                if active {
                    return Style::default()
                        .fg(Color::Green)
                        .add_modifier(Modifier::BOLD | Modifier::REVERSED);
                }
                match kind {
                    SourceKind::Agent => Style::default()
                        .fg(Color::Green)
                        .add_modifier(Modifier::BOLD),
                    SourceKind::Mcp => Style::default()
                        .fg(Color::Magenta)
                        .add_modifier(Modifier::BOLD),
                    SourceKind::Log => Style::default()
                        .fg(Color::Cyan)
                        .add_modifier(Modifier::BOLD),
                    SourceKind::Process => Style::default().add_modifier(Modifier::BOLD),
                }
            }
        }
    }

    pub fn verdict(self, v: Verdict) -> Style {
        if !self.color {
            return match v {
                Verdict::Failed | Verdict::Denied => Style::default().add_modifier(Modifier::BOLD),
                _ => Style::default(),
            };
        }
        match self.theme.tokens() {
            Some(t) => match v {
                Verdict::Ok => Style::default().fg(t.ok_fg),
                Verdict::Failed | Verdict::Denied => {
                    Style::default().fg(t.incident).add_modifier(Modifier::BOLD)
                }
                Verdict::Warn | Verdict::Cancelled => Style::default().fg(t.warning),
                Verdict::Running => Style::default().fg(t.info).add_modifier(Modifier::BOLD),
                Verdict::Unknown => Style::default().fg(t.muted),
            },
            None => match v {
                Verdict::Ok => Style::default().fg(Color::Green),
                Verdict::Failed | Verdict::Denied => {
                    Style::default().fg(Color::Red).add_modifier(Modifier::BOLD)
                }
                Verdict::Warn | Verdict::Cancelled => Style::default().fg(Color::Yellow),
                Verdict::Running => Style::default()
                    .fg(Color::Magenta)
                    .add_modifier(Modifier::BOLD),
                Verdict::Unknown => Style::default().add_modifier(Modifier::DIM),
            },
        }
    }

    pub fn verdict_pill(self, v: Verdict) -> Style {
        if !self.color {
            return Style::default().add_modifier(Modifier::BOLD | Modifier::REVERSED);
        }
        match self.theme.tokens() {
            Some(t) => match v {
                Verdict::Ok => Style::default()
                    .bg(t.ok_bg)
                    .fg(t.ok_fg)
                    .add_modifier(Modifier::BOLD),
                Verdict::Failed | Verdict::Denied => Style::default()
                    .bg(t.err_bg)
                    .fg(t.incident)
                    .add_modifier(Modifier::BOLD),
                Verdict::Warn | Verdict::Cancelled => Style::default()
                    .bg(t.warn_bg)
                    .fg(t.warning)
                    .add_modifier(Modifier::BOLD),
                Verdict::Running => Style::default()
                    .bg(t.info_bg)
                    .fg(t.info)
                    .add_modifier(Modifier::BOLD),
                Verdict::Unknown => Style::default().bg(t.subtle_bg).fg(t.muted),
            },
            None => match v {
                Verdict::Ok => Style::default()
                    .fg(Color::Green)
                    .add_modifier(Modifier::BOLD | Modifier::REVERSED),
                Verdict::Failed | Verdict::Denied => Style::default()
                    .fg(Color::Red)
                    .add_modifier(Modifier::BOLD | Modifier::REVERSED),
                Verdict::Warn | Verdict::Cancelled => Style::default()
                    .fg(Color::Yellow)
                    .add_modifier(Modifier::BOLD | Modifier::REVERSED),
                Verdict::Running => Style::default()
                    .fg(Color::Magenta)
                    .add_modifier(Modifier::BOLD | Modifier::REVERSED),
                Verdict::Unknown => Style::default().add_modifier(Modifier::REVERSED),
            },
        }
    }

    pub fn redacted_chip(self) -> Style {
        if !self.color {
            return Style::default().add_modifier(Modifier::BOLD | Modifier::REVERSED);
        }
        match self.theme.tokens() {
            Some(t) => Style::default()
                .bg(t.warn_bg)
                .fg(t.warning)
                .add_modifier(Modifier::BOLD),
            None => Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD | Modifier::REVERSED),
        }
    }

    pub fn diff_add(self) -> Style {
        if !self.color {
            return Style::default().add_modifier(Modifier::BOLD);
        }
        match self.theme.tokens() {
            Some(t) => Style::default().bg(t.ok_bg).fg(t.ok_fg),
            None => Style::default().fg(Color::Green),
        }
    }

    pub fn diff_del(self) -> Style {
        if !self.color {
            return Style::default().add_modifier(Modifier::DIM);
        }
        match self.theme.tokens() {
            Some(t) => Style::default().bg(t.err_bg).fg(t.incident),
            None => Style::default().fg(Color::Red),
        }
    }

    pub fn diff_hunk(self) -> Style {
        if !self.color {
            return Style::default().add_modifier(Modifier::UNDERLINED);
        }
        match self.theme.tokens() {
            Some(t) => Style::default().fg(t.info).add_modifier(Modifier::BOLD),
            None => Style::default()
                .fg(Color::Magenta)
                .add_modifier(Modifier::BOLD),
        }
    }

    pub fn strip_quiet(self) -> Style {
        if !self.color {
            return Style::default().add_modifier(Modifier::DIM);
        }
        match self.theme.tokens() {
            Some(t) => Style::default().fg(t.strip_quiet),
            None => Style::default().add_modifier(Modifier::DIM),
        }
    }

    pub fn strip_mid(self) -> Style {
        if !self.color {
            return Style::default();
        }
        match self.theme.tokens() {
            Some(t) => Style::default().fg(t.strip_mid),
            None => Style::default().fg(Color::Green),
        }
    }

    pub fn strip_high(self) -> Style {
        if !self.color {
            return Style::default().add_modifier(Modifier::BOLD);
        }
        match self.theme.tokens() {
            Some(t) => Style::default().fg(t.strip_high),
            None => Style::default()
                .fg(Color::Green)
                .add_modifier(Modifier::BOLD),
        }
    }

    pub fn strip_error(self) -> Style {
        if !self.color {
            return Style::default().add_modifier(Modifier::BOLD);
        }
        match self.theme.tokens() {
            Some(t) => Style::default().fg(t.incident).add_modifier(Modifier::BOLD),
            None => Style::default().fg(Color::Red).add_modifier(Modifier::BOLD),
        }
    }

    pub fn strip_recovery(self) -> Style {
        if !self.color {
            return Style::default().add_modifier(Modifier::BOLD);
        }
        match self.theme.tokens() {
            Some(t) => Style::default().fg(t.recovery).add_modifier(Modifier::BOLD),
            None => Style::default()
                .fg(Color::Green)
                .add_modifier(Modifier::BOLD),
        }
    }
}

// =============================================================================
// Terminal Light/Dark Auto-Detection (OSC 11 + DA1 sentinel + COLORFGBG fallback)
// =============================================================================

/// Query sequence: OSC 11 background query (BEL-terminated for broad terminal support,
/// including macOS Terminal.app) immediately followed by DA1 (`\x1b[c`) as a universal
/// VT100 sentinel so non-OSC-11 terminals finish in ~1-3ms instead of stalling.
#[cfg(any(unix, test))]
const OSC11_AND_DA1_QUERY: &[u8] = b"\x1b]11;?\x07\x1b[c";

/// Detect whether the active terminal has a light background (`true`) or dark (`false`).
///
/// Strategy:
/// 1. On Unix, when stdin and stdout are real TTYs (already in raw mode), send OSC 11 + DA1
///    over `stdout` and `poll` `stdin`'s real PTY slave fd (`/dev/ttysNNN`, never `/dev/tty`,
///    which returns `POLLNVAL` under Darwin's `poll(2)`), with a hard 150 ms cap (local
///    terminals finish in ~1-3 ms on the DA1 sentinel).
/// 2. If OSC 11 yields no RGB (e.g. older `tmux` without passthrough), fall back to `COLORFGBG`.
/// 3. Otherwise default to `false` (dark).
pub fn detect_terminal_light_bg() -> bool {
    if let Some(is_light) = query_osc11_light_bg() {
        return is_light;
    }
    if let Ok(val) = std::env::var("COLORFGBG")
        && let Some(is_light) = parse_colorfgbg_is_light(&val)
    {
        return is_light;
    }
    false
}

#[cfg(unix)]
fn query_osc11_light_bg() -> Option<bool> {
    use std::io::{IsTerminal, stdin, stdout};
    use std::os::fd::AsFd;
    use std::time::Duration;

    let stdin = stdin();
    let mut stdout = stdout();
    if !stdin.is_terminal() || !stdout.is_terminal() {
        return None;
    }
    query_osc11_on_fd(stdin.as_fd(), &mut stdout, Duration::from_millis(150))
}

#[cfg(not(unix))]
fn query_osc11_light_bg() -> Option<bool> {
    None
}

#[cfg(unix)]
fn query_osc11_on_fd(
    read_fd: std::os::fd::BorrowedFd<'_>,
    writer: &mut dyn std::io::Write,
    timeout: std::time::Duration,
) -> Option<bool> {
    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    use std::time::Instant;

    writer.write_all(OSC11_AND_DA1_QUERY).ok()?;
    writer.flush().ok()?;

    let deadline = Instant::now() + timeout;
    let mut buf: Vec<u8> = Vec::with_capacity(128);
    let mut chunk = [0u8; 128];

    while buf.len() < 512 {
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            break;
        };
        if remaining.is_zero() {
            break;
        }
        let ts = Timespec {
            tv_sec: remaining.as_secs() as i64,
            tv_nsec: remaining.subsec_nanos() as i64,
        };
        let mut fds = [PollFd::new(&read_fd, PollFlags::IN)];
        match poll(&mut fds, Some(&ts)) {
            Ok(0) => break,
            Ok(_) => {
                let revents = fds[0].revents();
                if revents.contains(PollFlags::NVAL)
                    || revents.contains(PollFlags::ERR)
                    || !revents.contains(PollFlags::IN)
                {
                    break;
                }
                match rustix::io::read(read_fd, &mut chunk) {
                    Ok(0) => break,
                    Ok(n) => {
                        buf.extend_from_slice(&chunk[..n]);
                        if has_da1_response(&buf) {
                            break;
                        }
                    }
                    Err(e) if e == rustix::io::Errno::INTR => continue,
                    Err(_) => break,
                }
            }
            Err(e) if e == rustix::io::Errno::INTR => continue,
            Err(_) => break,
        }
    }

    let (r, g, b) = parse_osc11_rgb(&buf)?;
    Some(is_light_rgb(r, g, b))
}

/// Detect whether `buf` contains a completed VT100 Primary Device Attributes (DA1) reply
/// of the form `\x1b[?<params>c` or `\x1b[<params>c`.
pub fn has_da1_response(buf: &[u8]) -> bool {
    let mut i = 0;
    while i + 2 < buf.len() {
        if buf[i] == 0x1b && buf[i + 1] == b'[' {
            let mut j = i + 2;
            if j < buf.len() && (buf[j] == b'?' || buf[j] == b'>') {
                j += 1;
            }
            while j < buf.len() && (buf[j].is_ascii_digit() || buf[j] == b';') {
                j += 1;
            }
            if j < buf.len() && buf[j] == b'c' {
                return true;
            }
        }
        i += 1;
    }
    false
}

/// Parse an OSC 11 RGB reply (`\x1b]11;rgb:RRRR/GGGG/BBBB` terminated by BEL `\x07` or ST `\x1b\\`),
/// supporting 1..=4 hex digits per channel (`XParseColor` spec), returning normalized `[0.0, 1.0]` RGB.
pub fn parse_osc11_rgb(buf: &[u8]) -> Option<(f64, f64, f64)> {
    const PREFIX: &[u8] = b"\x1b]11;";
    let start = buf.windows(PREFIX.len()).position(|w| w == PREFIX)?;
    let rest = &buf[start + PREFIX.len()..];

    // Find terminator: BEL (0x07) or ST (ESC \)
    let mut end = None;
    let mut i = 0;
    while i < rest.len() {
        if rest[i] == 0x07 {
            end = Some(i);
            break;
        }
        if rest[i] == 0x1b && i + 1 < rest.len() && rest[i + 1] == b'\\' {
            end = Some(i);
            break;
        }
        i += 1;
    }
    let payload = std::str::from_utf8(&rest[..end?]).ok()?;
    let rgb_str = payload
        .strip_prefix("rgb:")
        .or_else(|| payload.strip_prefix("RGB:"))?;

    let mut parts = rgb_str.split('/');
    let r = parse_x_hex_channel(parts.next()?)?;
    let g = parse_x_hex_channel(parts.next()?)?;
    let b = parse_x_hex_channel(parts.next()?)?;
    if parts.next().is_some() {
        return None;
    }
    Some((r, g, b))
}

fn parse_x_hex_channel(hex: &str) -> Option<f64> {
    let max = match hex.len() {
        1 => 15.0,
        2 => 255.0,
        3 => 4095.0,
        4 => 65535.0,
        _ => return None,
    };
    let val = u16::from_str_radix(hex, 16).ok()?;
    Some(val as f64 / max)
}

/// Perceptual Rec. 709 luma check on gamma-encoded sRGB `[0.0, 1.0]` channels.
pub fn is_light_rgb(r: f64, g: f64, b: f64) -> bool {
    (0.2126 * r + 0.7152 * g + 0.0722 * b) > 0.5
}

/// Parse `COLORFGBG` (e.g. `0;15` or `0;default;15` → light; `15;0` → dark).
pub fn parse_colorfgbg_is_light(val: &str) -> Option<bool> {
    let bg_str = val.rsplit(';').next()?.trim();
    let bg: u8 = bg_str.parse().ok()?;
    match bg {
        7 | 15 => Some(true),
        0..=6 | 8..=14 => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn srgb_to_lin(c: u8) -> f64 {
        let f = c as f64 / 255.0;
        if f <= 0.04045 {
            f / 12.92
        } else {
            ((f + 0.055) / 1.055).powf(2.4)
        }
    }

    fn wcag_contrast(a: Color, b: Color) -> f64 {
        let (Color::Rgb(r1, g1, b1), Color::Rgb(r2, g2, b2)) = (a, b) else {
            panic!("expected RGB colors, got {a:?} / {b:?}");
        };
        let l1 = 0.2126 * srgb_to_lin(r1) + 0.7152 * srgb_to_lin(g1) + 0.0722 * srgb_to_lin(b1);
        let l2 = 0.2126 * srgb_to_lin(r2) + 0.7152 * srgb_to_lin(g2) + 0.0722 * srgb_to_lin(b2);
        let (hi, lo) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
        (hi + 0.05) / (lo + 0.05)
    }

    #[test]
    fn dark_theme_matches_original_rgb_constants_byte_for_byte() {
        let p = Palette::for_theme(Theme::Dark);
        assert_eq!(p.canvas_style(), None);
        assert_eq!(p.text(), Style::default().fg(TEXT));
        assert_eq!(p.muted(), Style::default().fg(MUTED));
        assert_eq!(p.axis(), Style::default().fg(AXIS_MUTED));
        assert_eq!(p.rail(), Style::default().bg(RAIL).fg(TEXT));
        assert_eq!(
            p.brand(),
            Style::default().fg(BRAND).add_modifier(Modifier::BOLD)
        );
        assert_eq!(
            p.brand_chip(),
            Style::default()
                .bg(OK_BG)
                .fg(BRAND)
                .add_modifier(Modifier::BOLD)
        );
        assert_eq!(
            p.live_pill(),
            Style::default()
                .bg(BRAND)
                .fg(ON_BRAND)
                .add_modifier(Modifier::BOLD)
        );
        assert_eq!(
            p.frozen_pill(),
            Style::default()
                .bg(WARNING)
                .fg(ON_BRAND)
                .add_modifier(Modifier::BOLD)
        );
        assert_eq!(p.accent(), Style::default().fg(INFO));
        assert_eq!(p.border(), Style::default().fg(QUIET_BORDER));
        assert_eq!(p.border_active(), Style::default().fg(BORDER));
        assert_eq!(
            p.selected(),
            Style::default()
                .bg(SUBTLE)
                .fg(TEXT)
                .add_modifier(Modifier::BOLD)
        );
        assert_eq!(
            p.keycap(),
            Style::default()
                .bg(SUBTLE)
                .fg(TEXT)
                .add_modifier(Modifier::BOLD)
        );
        assert_eq!(
            p.source_chip(SourceKind::Agent, true),
            Style::default()
                .bg(BRAND)
                .fg(ON_BRAND)
                .add_modifier(Modifier::BOLD)
        );
        assert_eq!(
            p.source_chip(SourceKind::Agent, false),
            Style::default()
                .bg(OK_BG)
                .fg(BRAND)
                .add_modifier(Modifier::BOLD)
        );
        assert_eq!(
            p.source_chip(SourceKind::Mcp, false),
            Style::default()
                .bg(INFO_BG)
                .fg(INFO)
                .add_modifier(Modifier::BOLD)
        );
        assert_eq!(
            p.source_chip(SourceKind::Log, false),
            Style::default()
                .bg(LOG_BG)
                .fg(LOG_FG)
                .add_modifier(Modifier::BOLD)
        );
        assert_eq!(
            p.source_chip(SourceKind::Process, false),
            Style::default().bg(SUBTLE).fg(TEXT)
        );
        assert_eq!(
            p.verdict_pill(Verdict::Failed),
            Style::default()
                .bg(ERR_BG)
                .fg(INCIDENT)
                .add_modifier(Modifier::BOLD)
        );
        assert_eq!(p.diff_add(), Style::default().bg(OK_BG).fg(BRAND));
        assert_eq!(p.diff_del(), Style::default().bg(ERR_BG).fg(INCIDENT));
        assert_eq!(
            p.diff_hunk(),
            Style::default().fg(INFO).add_modifier(Modifier::BOLD)
        );
        assert_eq!(p.strip_quiet(), Style::default().fg(STRIP_QUIET));
        assert_eq!(p.strip_mid(), Style::default().fg(STRIP_MID));
        assert_eq!(p.strip_high(), Style::default().fg(BRAND));
        assert_eq!(
            p.strip_error(),
            Style::default().fg(INCIDENT).add_modifier(Modifier::BOLD)
        );
        assert_eq!(
            p.strip_recovery(),
            Style::default().fg(RECOVERY).add_modifier(Modifier::BOLD)
        );
    }

    #[test]
    fn light_theme_uses_alabaster_canvas_sage_rail_bell_green_pill_and_signal_red() {
        let p = Palette::for_theme(Theme::Light);
        assert_eq!(
            p.canvas_style(),
            Some(
                Style::default()
                    .bg(Color::Rgb(247, 246, 242))
                    .fg(Color::Rgb(28, 37, 31))
            )
        );
        assert_eq!(
            p.rail(),
            Style::default()
                .bg(Color::Rgb(236, 238, 232))
                .fg(Color::Rgb(28, 37, 31))
        );
        assert_eq!(
            p.live_pill(),
            Style::default()
                .bg(Color::Rgb(126, 231, 135))
                .fg(Color::Rgb(19, 41, 25))
                .add_modifier(Modifier::BOLD)
        );
        assert_eq!(
            p.verdict_pill(Verdict::Failed),
            Style::default()
                .bg(Color::Rgb(253, 236, 238))
                .fg(Color::Rgb(199, 38, 52))
                .add_modifier(Modifier::BOLD)
        );
    }

    #[test]
    fn all_new_themes_meet_wcag_aa_contrast_and_are_visually_distinct_from_dark() {
        let dark = &DARK_TOKENS;
        for (name, t) in [
            ("light", &LIGHT_TOKENS),
            ("catppuccin", &CATPPUCCIN_TOKENS),
            ("gruvbox", &GRUVBOX_TOKENS),
            ("tokyo-night", &TOKYO_NIGHT_TOKENS),
        ] {
            let canvas = t.canvas.expect("named preset must set explicit canvas");
            assert_ne!(
                t.ui_brand, dark.ui_brand,
                "{name} must have a visually distinct primary UI accent from Ding Dark"
            );
            let pairs = [
                ("text/canvas", t.text, canvas),
                ("text/rail", t.text, t.rail_bg),
                ("text/subtle", t.text, t.subtle_bg),
                ("muted/subtle", t.muted, t.subtle_bg),
                ("ok/subtle", t.ok_fg, t.subtle_bg),
                ("info/subtle", t.info, t.subtle_bg),
                ("log/subtle", t.log_fg, t.subtle_bg),
                ("warn/subtle", t.warning, t.subtle_bg),
                ("err/subtle", t.incident, t.subtle_bg),
                ("muted/canvas", t.muted, canvas),
                ("muted/rail", t.muted, t.rail_bg),
                ("axis/rail", t.axis_muted, t.rail_bg),
                ("ui_brand/canvas", t.ui_brand, canvas),
                ("ui_brand/rail", t.ui_brand, t.rail_bg),
                ("ui_brand/chip_bg", t.ui_brand, t.brand_chip_bg),
                ("ok/canvas", t.ok_fg, canvas),
                ("ok/ok_bg", t.ok_fg, t.ok_bg),
                ("live_pill", t.brand_pill_fg, t.brand_pill_bg),
                ("frozen_pill", t.frozen_pill_fg, t.frozen_pill_bg),
                ("info/canvas", t.info, canvas),
                ("info/info_bg", t.info, t.info_bg),
                ("log/canvas", t.log_fg, canvas),
                ("log/log_bg", t.log_fg, t.log_bg),
                ("warn/canvas", t.warning, canvas),
                ("warn/warn_bg", t.warning, t.warn_bg),
                ("err/canvas", t.incident, canvas),
                ("err/err_bg", t.incident, t.err_bg),
                ("err/rail", t.incident, t.rail_bg),
                ("proc", t.proc_fg, t.proc_bg),
            ];
            for (label, fg, bg) in pairs {
                let ratio = wcag_contrast(fg, bg);
                assert!(
                    ratio >= 4.5,
                    "{name} {label} contrast {ratio:.2}:1 fell below WCAG AA 4.5:1 ({fg:?} on {bg:?})"
                );
            }
        }
    }

    #[test]
    fn every_theme_distinguishes_all_four_source_categories() {
        for theme in Theme::ALL {
            let p = Palette::for_theme(theme);
            let a = p.source_chip(SourceKind::Agent, false);
            let m = p.source_chip(SourceKind::Mcp, false);
            let l = p.source_chip(SourceKind::Log, false);
            let pr = p.source_chip(SourceKind::Process, false);
            assert_ne!(a, m, "Agent vs MCP in {theme:?}");
            assert_ne!(a, l, "Agent vs Log in {theme:?}");
            assert_ne!(m, l, "MCP vs Log in {theme:?}");
            assert_ne!(a, pr, "Agent vs Process in {theme:?}");
            assert_ne!(m, pr, "MCP vs Process in {theme:?}");
            assert_ne!(l, pr, "Log vs Process in {theme:?}");
        }
    }

    #[test]
    fn resolve_precedence_and_theme_choice_parsing() {
        assert_eq!(
            Palette::resolve(false, ThemeChoice::Light, true),
            Palette {
                color: false,
                theme: Theme::Light
            }
        );
        // Plain mode strips all color regardless of resolved theme
        let no_color = Palette::resolve(false, ThemeChoice::Light, true);
        assert_eq!(no_color.canvas_style(), None);
        assert_eq!(no_color.text(), Style::default());

        assert_eq!(
            Palette::resolve(true, ThemeChoice::Auto, true).theme,
            Theme::Light
        );
        assert_eq!(
            Palette::resolve(true, ThemeChoice::Auto, false).theme,
            Theme::Dark
        );
        assert_eq!(
            Palette::resolve(true, ThemeChoice::Dark, true).theme,
            Theme::Dark
        );
        assert_eq!(
            Palette::resolve(true, ThemeChoice::Catppuccin, true).theme,
            Theme::Catppuccin
        );
        assert_eq!(
            "tokyo-night".parse::<ThemeChoice>(),
            Ok(ThemeChoice::TokyoNight)
        );
        assert_eq!("GRUVBOX".parse::<ThemeChoice>(), Ok(ThemeChoice::Gruvbox));
        assert_eq!("ansi".parse::<ThemeChoice>(), Ok(ThemeChoice::Ansi));
        assert!("neon-unicorn".parse::<ThemeChoice>().is_err());

        // Cycling through all themes visits every variant and wraps back to Dark
        let mut p = Palette::for_theme(Theme::Dark);
        let mut visited = vec![p.theme];
        for _ in 0..Theme::ALL.len() {
            p = p.cycle_next();
            visited.push(p.theme);
        }
        assert_eq!(visited.first(), visited.last());
        assert_eq!(&visited[..Theme::ALL.len()], &Theme::ALL);
    }

    #[test]
    fn osc11_parser_handles_hex_widths_terminators_and_noise() {
        // 4-digit hex ST-terminated white (macOS Terminal.app / Ghostty light)
        let (r, g, b) = parse_osc11_rgb(b"\x1b]11;rgb:ffff/ffff/ffff\x1b\\\x1b[?62;22c").unwrap();
        assert!(is_light_rgb(r, g, b));

        // 4-digit hex BEL-terminated Alabaster / Solarized Light
        let (r, g, b) = parse_osc11_rgb(b"noise\x1b]11;rgb:fdfd/f6f6/e3e3\x07").unwrap();
        assert!(is_light_rgb(r, g, b));

        // 4-digit hex Tell-Tail dark graphite
        let (r, g, b) = parse_osc11_rgb(b"\x1b]11;rgb:1717/1c1c/1919\x1b\\").unwrap();
        assert!(!is_light_rgb(r, g, b));

        // 2-digit hex Catppuccin Mocha
        let (r, g, b) = parse_osc11_rgb(b"\x1b]11;rgb:1e/1e/2e\x07").unwrap();
        assert!(!is_light_rgb(r, g, b));

        // 1-digit hex white
        let (r, g, b) = parse_osc11_rgb(b"\x1b]11;rgb:f/f/f\x07").unwrap();
        assert!(is_light_rgb(r, g, b));

        // Malformed / truncated / missing terminator -> None
        assert!(parse_osc11_rgb(b"\x1b]11;rgb:ffff/ffff/ffff").is_none());
        assert!(parse_osc11_rgb(b"\x1b]11;rgb:ffff/ffff\x07").is_none());
        assert!(parse_osc11_rgb(b"\x1b[?62;c").is_none());
        assert!(has_da1_response(
            b"\x1b]11;rgb:ffff/ffff/ffff\x07\x1b[?62;22c"
        ));
        assert!(has_da1_response(b"\x1b[1;2c"));
        assert!(!has_da1_response(b"\x1b]11;rgb:ffff/ffff/ffff\x07"));
    }

    #[test]
    fn colorfgbg_parser_classifies_light_and_dark() {
        assert_eq!(parse_colorfgbg_is_light("0;15"), Some(true));
        assert_eq!(parse_colorfgbg_is_light("0;default;7"), Some(true));
        assert_eq!(parse_colorfgbg_is_light("15;0"), Some(false));
        assert_eq!(parse_colorfgbg_is_light("7;0"), Some(false));
        assert_eq!(parse_colorfgbg_is_light("garbage"), None);
        assert_eq!(parse_colorfgbg_is_light("0;255"), None);
    }

    #[cfg(unix)]
    #[test]
    fn osc11_probe_over_real_unix_fds_handles_light_dark_and_da1_short_circuit() {
        use std::io::{Read, Write};
        use std::os::fd::AsFd;
        use std::os::unix::net::UnixStream;
        use std::time::{Duration, Instant};

        // 1. Simulated light terminal responding with OSC 11 + DA1
        let (client, mut server) = UnixStream::pair().unwrap();
        let mut client_write = client.try_clone().unwrap();
        let responder = std::thread::spawn(move || {
            let mut req = [0u8; 64];
            let n = server.read(&mut req).unwrap();
            assert_eq!(&req[..n], OSC11_AND_DA1_QUERY);
            server
                .write_all(b"\x1b]11;rgb:ffff/ffff/ffff\x1b\\\x1b[?62;22c")
                .unwrap();
        });
        let t0 = Instant::now();
        let res = query_osc11_on_fd(
            client.as_fd(),
            &mut client_write,
            Duration::from_millis(200),
        );
        responder.join().unwrap();
        assert_eq!(res, Some(true));
        assert!(t0.elapsed() < Duration::from_millis(100));

        // 2. Simulated dark terminal
        let (client, mut server) = UnixStream::pair().unwrap();
        let mut client_write = client.try_clone().unwrap();
        let responder = std::thread::spawn(move || {
            let mut req = [0u8; 64];
            let _ = server.read(&mut req).unwrap();
            server
                .write_all(b"\x1b]11;rgb:1717/1c1c/1919\x07\x1b[?1;2c")
                .unwrap();
        });
        let res = query_osc11_on_fd(
            client.as_fd(),
            &mut client_write,
            Duration::from_millis(200),
        );
        responder.join().unwrap();
        assert_eq!(res, Some(false));

        // 3. Simulated old tmux (drops OSC 11, immediately answers DA1 -> short-circuits fast!)
        let (client, mut server) = UnixStream::pair().unwrap();
        let mut client_write = client.try_clone().unwrap();
        let responder = std::thread::spawn(move || {
            let mut req = [0u8; 64];
            let _ = server.read(&mut req).unwrap();
            server.write_all(b"\x1b[?62;c").unwrap();
        });
        let t0 = Instant::now();
        let res = query_osc11_on_fd(
            client.as_fd(),
            &mut client_write,
            Duration::from_millis(500),
        );
        responder.join().unwrap();
        assert_eq!(res, None);
        assert!(
            t0.elapsed() < Duration::from_millis(150),
            "DA1 sentinel should short-circuit without waiting for the 500ms timeout"
        );
    }
}
