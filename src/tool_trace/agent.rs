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
