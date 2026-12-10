//! Canonical event model — the single source of truth shared by storage,
//! ingestion, IPC, CLI, TUI, and the optional authenticated web UI.

use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};

pub const MAX_BLOB_BYTES: usize = 64 * 1024;
pub const MAX_SUMMARY_BYTES: usize = 512;

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceKind {
    Agent,
    Mcp,
    Log,
    Process,
}

impl SourceKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Agent => "agent",
            Self::Mcp => "mcp",
            Self::Log => "log",
            Self::Process => "process",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "agent" => Some(Self::Agent),
            "mcp" => Some(Self::Mcp),
            "log" => Some(Self::Log),
            "process" => Some(Self::Process),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventKind {
    ToolCall,
    McpRpc,
    McpLifecycle,
    LogRecord,
    ProcessOutput,
}

impl EventKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ToolCall => "tool_call",
            Self::McpRpc => "mcp_rpc",
            Self::McpLifecycle => "mcp_lifecycle",
            Self::LogRecord => "log_record",
            Self::ProcessOutput => "process_output",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "tool_call" => Some(Self::ToolCall),
            "mcp_rpc" => Some(Self::McpRpc),
            "mcp_lifecycle" => Some(Self::McpLifecycle),
            "log_record" => Some(Self::LogRecord),
            "process_output" => Some(Self::ProcessOutput),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HostStatus {
    Running,
    Completed,
    Failed,
    Denied,
    Cancelled,
    Timeout,
    Incomplete,
}

impl HostStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Denied => "denied",
            Self::Cancelled => "cancelled",
            Self::Timeout => "timeout",
            Self::Incomplete => "incomplete",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "running" => Some(Self::Running),
            "completed" => Some(Self::Completed),
            "failed" => Some(Self::Failed),
            "denied" => Some(Self::Denied),
            "cancelled" => Some(Self::Cancelled),
            "timeout" => Some(Self::Timeout),
            "incomplete" => Some(Self::Incomplete),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Trace,
    Debug,
    Info,
    Warn,
    Error,
    Fatal,
    Unknown,
}

impl Severity {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Trace => "trace",
            Self::Debug => "debug",
            Self::Info => "info",
            Self::Warn => "warn",
            Self::Error => "error",
            Self::Fatal => "fatal",
            Self::Unknown => "unknown",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "trace" => Some(Self::Trace),
            "debug" => Some(Self::Debug),
            "info" => Some(Self::Info),
            "warn" => Some(Self::Warn),
            "error" => Some(Self::Error),
            "fatal" => Some(Self::Fatal),
            "unknown" => Some(Self::Unknown),
            _ => None,
        }
    }

    pub fn is_failure(self) -> bool {
        matches!(self, Self::Error | Self::Fatal)
    }
}

/// Epistemic verdict computed from orthogonal host/tool/exit/severity signals.
/// Crucially: a completed host call with `exit_code == 1` or `tool_error == true`
/// always evaluates to `Verdict::Failed`, never false green.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Ok,
    Failed,
    Denied,
    Cancelled,
    Running,
    Warn,
    Unknown,
}

impl Verdict {
    pub fn is_failure(self) -> bool {
        matches!(self, Self::Failed | Self::Denied)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Failed => "failed",
            Self::Denied => "denied",
            Self::Cancelled => "cancelled",
            Self::Running => "running",
            Self::Warn => "warn",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlobKind {
    Command,
    Diff,
    Json,
    Output,
    Stacktrace,
}

impl BlobKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Command => "command",
            Self::Diff => "diff",
            Self::Json => "json",
            Self::Output => "output",
            Self::Stacktrace => "stacktrace",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "command" => Some(Self::Command),
            "diff" => Some(Self::Diff),
            "json" => Some(Self::Json),
            "output" => Some(Self::Output),
            "stacktrace" => Some(Self::Stacktrace),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Blob {
    pub id: String,
    pub kind: BlobKind,
    pub content: String,
    pub truncated: bool,
    pub bytes_original: usize,
}

/// Unstored payload attached to an incoming `NewEvent`. Scrubbed and
/// content-addressed before touching SQLite or the broadcast hub.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RawBlob {
    pub kind: BlobKind,
    pub content: String,
}

impl RawBlob {
    pub fn new(kind: BlobKind, content: impl Into<String>) -> Self {
        Self {
            kind,
            content: content.into(),
        }
    }
}

/// Producer-supplied event prior to scrubbing and sequence assignment.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct NewEvent {
    pub ts_ms: i64,
    pub project_id: Option<String>,
    pub source_kind: SourceKind,
    pub source_name: String,
    pub session_id: Option<String>,
    pub call_id: Option<String>,
    pub parent_call_id: Option<String>,
    pub event_kind: EventKind,
    pub tool_name: Option<String>,
    pub host_status: Option<HostStatus>,
    pub tool_error: Option<bool>,
    pub exit_code: Option<i32>,
    pub duration_ms: Option<i64>,
    pub severity: Option<Severity>,
    pub summary: String,
    pub input: Option<RawBlob>,
    pub output: Option<RawBlob>,
    pub metadata: Option<serde_json::Value>,
}

/// Persisted, scrubbed, sequenced event — identical across SQLite, ring buffer,
/// IPC, CLI `--json`, TUI, and Web API.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub seq: u64,
    pub ts_ms: i64,
    pub received_ms: i64,
    pub project_id: Option<String>,
    pub source_kind: SourceKind,
    pub source_name: String,
    pub session_id: Option<String>,
    pub call_id: Option<String>,
    pub parent_call_id: Option<String>,
    pub event_kind: EventKind,
    pub tool_name: Option<String>,
    pub host_status: Option<HostStatus>,
    pub tool_error: Option<bool>,
    pub exit_code: Option<i32>,
    pub duration_ms: Option<i64>,
    pub severity: Option<Severity>,
    pub verdict: Verdict,
    pub summary: String,
    pub input_blob_id: Option<String>,
    pub output_blob_id: Option<String>,
    pub metadata: Option<serde_json::Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EventDetail {
    pub event: Event,
    pub input: Option<Blob>,
    pub output: Option<Blob>,
}

pub fn compute_verdict(
    host_status: Option<HostStatus>,
    tool_error: Option<bool>,
    exit_code: Option<i32>,
    severity: Option<Severity>,
) -> Verdict {
    if matches!(
        host_status,
        Some(HostStatus::Failed | HostStatus::Timeout | HostStatus::Incomplete)
    ) {
        return Verdict::Failed;
    }
    if host_status == Some(HostStatus::Denied) {
        return Verdict::Denied;
    }
    if host_status == Some(HostStatus::Cancelled) {
        return Verdict::Cancelled;
    }
    if tool_error == Some(true) {
        return Verdict::Failed;
    }
    if exit_code.is_some_and(|code| code != 0) {
        return Verdict::Failed;
    }
    if host_status == Some(HostStatus::Running) {
        return Verdict::Running;
    }
    if let Some(sev) = severity {
        return match sev {
            Severity::Error | Severity::Fatal => Verdict::Failed,
            Severity::Warn => Verdict::Warn,
            Severity::Trace | Severity::Debug | Severity::Info => Verdict::Ok,
            Severity::Unknown => Verdict::Unknown,
        };
    }
    if host_status == Some(HostStatus::Completed) {
        return Verdict::Ok;
    }
    Verdict::Unknown
}

/// Skip an ANSI CSI (`ESC [ ... final`) or OSC (`ESC ] ... BEL|ST`) escape sequence
/// starting at `bytes[i] == 0x1b`, returning the index immediately after the sequence.
fn skip_ansi_escape(bytes: &[u8], i: usize) -> Option<usize> {
    if bytes.get(i) != Some(&0x1b) {
        return None;
    }
    match bytes.get(i + 1) {
        Some(&b'[') => {
            let mut j = i + 2;
            while j < bytes.len() && !(0x40..=0x7e).contains(&bytes[j]) {
                j += 1;
            }
            if j < bytes.len() {
                j += 1;
            }
            Some(j)
        }
        Some(&b']') => {
            let mut j = i + 2;
            while j < bytes.len() && bytes[j] != 0x07 {
                if bytes[j] == 0x1b && bytes.get(j + 1) == Some(&b'\\') {
                    return Some(j + 2);
                }
                j += 1;
            }
            if j < bytes.len() && bytes[j] == 0x07 {
                j += 1;
            }
            Some(j)
        }
        _ => None,
    }
}

/// Sanitize a single-line summary for safe display in terminals (strips ANSI
/// escape sequences, control characters, and Unicode BiDi spoofing overrides).
pub fn sanitize_summary(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len().min(MAX_SUMMARY_BYTES));
    let mut prev_space = false;
    let bytes = raw.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if let Some(next_i) = skip_ansi_escape(bytes, i) {
            i = next_i;
            continue;
        }
        let ch = raw[i..].chars().next().unwrap();
        i += ch.len_utf8();
        let ch =
            if ch.is_control() || matches!(ch, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}') {
                ' '
            } else {
                ch
            };
        if ch == ' ' {
            if prev_space || out.is_empty() {
                continue;
            }
            prev_space = true;
        } else {
            prev_space = false;
        }
        if out.len() + ch.len_utf8() > MAX_SUMMARY_BYTES {
            break;
        }
        out.push(ch);
    }
    while out.ends_with(' ') {
        out.pop();
    }
    out
}

/// Sanitize multiline content while preserving real newlines and tabs (never
/// `escape_debug()`), stripping dangerous terminal escape sequences and BiDi.
pub fn sanitize_multiline(raw: &str, max_bytes: usize) -> (String, bool) {
    let mut out = String::with_capacity(raw.len().min(max_bytes));
    let mut truncated = false;
    let bytes = raw.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if let Some(next_i) = skip_ansi_escape(bytes, i) {
            i = next_i;
            continue;
        }
        let ch = raw[i..].chars().next().unwrap();
        i += ch.len_utf8();
        if ch == '\r' {
            continue;
        }
        if matches!(ch, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}') {
            continue;
        }
        if ch.is_control() && !matches!(ch, '\n' | '\t') {
            continue;
        }
        if out.len() + ch.len_utf8() > max_bytes {
            truncated = true;
            break;
        }
        out.push(ch);
    }
    (out, truncated)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn completed_host_with_nonzero_exit_or_tool_error_is_failed() {
        assert_eq!(
            compute_verdict(Some(HostStatus::Completed), None, Some(1), None),
            Verdict::Failed
        );
        assert_eq!(
            compute_verdict(Some(HostStatus::Completed), Some(true), Some(0), None),
            Verdict::Failed
        );
        assert_eq!(
            compute_verdict(Some(HostStatus::Completed), Some(false), Some(0), None),
            Verdict::Ok
        );
        assert_eq!(
            compute_verdict(Some(HostStatus::Denied), None, None, None),
            Verdict::Denied
        );
    }

    #[test]
    fn multiline_preserves_newlines_and_strips_ansi_and_bidi() {
        let raw = "\x1b[31merror:\x1b[0m failed\n\tat \u{202e}main.rs:42\r\n\tdetail";
        let (clean, trunc) = sanitize_multiline(raw, 1024);
        assert!(!trunc);
        assert_eq!(clean, "error: failed\n\tat main.rs:42\n\tdetail");
    }

    #[test]
    fn summary_strips_ansi_csi_osc_and_bidi_cleanly() {
        let raw = "\x1b[31mERROR\x1b[0m \x1b]0;evil title\x07connection \u{202e}reset\nnext";
        assert_eq!(sanitize_summary(raw), "ERROR connection reset next");
    }
}
