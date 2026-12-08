//! Capture provenance. The plugin namespace on a tool is independent of the
//! coding agent invoking it. Shared exporters do not prove a UI surface.
use serde::{Deserialize, Serialize};

#[derive(
    Clone, Copy, Debug, Default, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Agent {
    #[default]
    Codex,
    ClaudeCode,
    Pi,
    CursorEditor,
    CursorTerminal,
    OpenCode,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Method {
    #[default]
    Otlp,
    Session,
    Extension,
    Hook,
    Service,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Surface {
    Cli,
    Desktop,
    Editor,
    Terminal,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Origin {
    pub agent: Agent,
    pub surface: Option<Surface>,
    pub method: Method,
}

impl Agent {
    pub const ALL: [Self; 6] = [
        Self::Codex,
        Self::ClaudeCode,
        Self::Pi,
        Self::CursorEditor,
        Self::CursorTerminal,
        Self::OpenCode,
    ];

    pub fn client(self) -> &'static str {
        match self {
            Self::Codex => "codex_exporter",
            Self::ClaudeCode => "claude_code",
            Self::Pi => "pi",
            Self::CursorEditor => "cursor_editor",
            Self::CursorTerminal => "cursor_terminal",
            Self::OpenCode => "opencode",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Codex => "tools:codex",
            Self::ClaudeCode => "tools:claude_code",
            Self::Pi => "tools:pi",
            Self::CursorEditor => "tools:cursor_editor",
            Self::CursorTerminal => "tools:cursor_terminal",
            Self::OpenCode => "tools:opencode",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Codex => "Codex",
            Self::ClaudeCode => "Claude Code",
            Self::Pi => "Pi",
            Self::CursorEditor => "Cursor",
            Self::CursorTerminal => "Grok Build",
            Self::OpenCode => "OpenCode",
        }
    }
}

impl Origin {
    pub fn adapter(self) -> &'static str {
        match self.agent {
            Agent::Codex => "codex-otlp-tool-result-v1",
            Agent::ClaudeCode => "claude-code-otlp-v1",
            Agent::Pi if self.method == Method::Session => "pi-session-v1",
            Agent::Pi => "pi-extension-v1",
            Agent::CursorEditor => "cursor-editor-hook-v1",
            Agent::CursorTerminal => "cursor-terminal-hook-v1",
            Agent::OpenCode => "opencode-service-v1",
        }
    }
}
