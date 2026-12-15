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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    pub source_kind: SourceKind,
    pub source_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub call_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_call_id: Option<String>,
    pub event_kind: EventKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_status: Option<HostStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_error: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub severity: Option<Severity>,
    pub verdict: Verdict,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_blob_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_blob_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<serde_json::Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EventDetail {
    pub event: Event,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<Blob>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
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

/// Truncate a blob in place to at most `max_bytes` UTF-8 bytes while preserving
/// both the head (~35%, command/header) and tail (~65%, stacktrace/exit reason).
pub fn truncate_blob_head_tail(blob: &mut Blob, max_bytes: usize) {
    if max_bytes == 0 || blob.content.len() <= max_bytes {
        return;
    }
    let s = blob.content.as_str();
    let total = s.len();
    let was_already_truncated = blob.truncated;
    blob.bytes_original = blob.bytes_original.max(total);
    blob.truncated = true;

    let hint = if was_already_truncated {
        "re-run without --max-bytes for full stored blob"
    } else {
        "re-run without --max-bytes for full blob"
    };
    let worst_marker = format!("\n... [truncated {total} bytes; {hint}] ...\n");
    if max_bytes < worst_marker.len() + 64 {
        let mut end = max_bytes.min(total);
        while end > 0 && !s.is_char_boundary(end) {
            end -= 1;
        }
        blob.content.truncate(end);
        return;
    }

    let budget = max_bytes - worst_marker.len();
    let head_budget = (budget * 35) / 100;
    let tail_budget = budget - head_budget;

    let mut head_end = head_budget.min(total);
    while head_end > 0 && !s.is_char_boundary(head_end) {
        head_end -= 1;
    }
    if let Some(nl) = s[..head_end].rfind('\n')
        && head_end - nl <= 128
        && nl > 0
    {
        head_end = nl;
    }

    let mut tail_start = total.saturating_sub(tail_budget).max(head_end);
    while tail_start < total && !s.is_char_boundary(tail_start) {
        tail_start += 1;
    }
    if let Some(rel_nl) = s[tail_start..].find('\n')
        && rel_nl <= 128
        && tail_start + rel_nl + 1 < total
    {
        tail_start += rel_nl + 1;
    }

    let omitted = tail_start.saturating_sub(head_end);
    let marker = format!("\n... [truncated {omitted} bytes; {hint}] ...\n");
    let mut out = String::with_capacity(head_end + marker.len() + (total - tail_start));
    out.push_str(&s[..head_end]);
    out.push_str(&marker);
    out.push_str(&s[tail_start..]);
    debug_assert!(out.len() <= max_bytes);
    blob.content = out;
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

    #[test]
    fn event_and_detail_json_omit_none_fields_and_round_trip() {
        let ev = Event {
            seq: 7,
            ts_ms: 1_700_000_000_000,
            received_ms: 1_700_000_000_123,
            project_id: None,
            source_kind: SourceKind::Log,
            source_name: "api.log".into(),
            session_id: None,
            call_id: None,
            parent_call_id: None,
            event_kind: EventKind::LogRecord,
            tool_name: None,
            host_status: None,
            tool_error: None,
            exit_code: None,
            duration_ms: None,
            severity: Some(Severity::Error),
            verdict: Verdict::Failed,
            summary: "ERROR timeout".into(),
            input_blob_id: None,
            output_blob_id: None,
            metadata: None,
        };
        let raw_json = serde_json::to_string(&ev).unwrap();
        assert!(!raw_json.contains("project_id"));
        assert!(!raw_json.contains("exit_code"));
        assert!(!raw_json.contains("null"));
        let decoded: Event = serde_json::from_str(&raw_json).unwrap();
        assert_eq!(decoded, ev);

        let detail = EventDetail {
            event: ev,
            input: None,
            output: None,
        };
        let detail_json = serde_json::to_string(&detail).unwrap();
        assert!(!detail_json.contains("\"input\""));
        assert!(!detail_json.contains("\"output\""));
        let decoded_detail: EventDetail = serde_json::from_str(&detail_json).unwrap();
        assert_eq!(decoded_detail, detail);
    }

    #[test]
    fn truncate_blob_head_tail_preserves_utf8_boundaries_head_and_tail() {
        let head = "HEADER: cargo test 日本語\n";
        let middle = "middle noise 🚀 café line\n".repeat(400);
        let tail = "PANIC: assertion failed at src/main.rs:99\n";
        let full = format!("{head}{middle}{tail}");
        let orig_len = full.len();

        let mut blob = Blob {
            id: "b1".into(),
            kind: BlobKind::Output,
            content: full.clone(),
            truncated: false,
            bytes_original: orig_len,
        };
        truncate_blob_head_tail(&mut blob, 512);
        assert!(blob.truncated);
        assert_eq!(blob.bytes_original, orig_len);
        assert!(blob.content.len() <= 512);
        assert!(blob.content.starts_with("HEADER: cargo test 日本語"));
        assert!(blob.content.contains("... [truncated "));
        assert!(blob.content.ends_with(tail));

        // Tiny budget never panics on multi-byte UTF-8 and honors byte cap strictly.
        let mut tiny = Blob {
            id: "b2".into(),
            kind: BlobKind::Output,
            content: "🚀日本語テスト".repeat(10),
            truncated: false,
            bytes_original: 190,
        };
        truncate_blob_head_tail(&mut tiny, 17);
        assert!(tiny.truncated);
        assert!(tiny.content.len() <= 17);

        // Already ingest-truncated blob uses honest "full stored blob" wording.
        let mut already = Blob {
            id: "b3".into(),
            kind: BlobKind::Output,
            content: "A".repeat(4096),
            truncated: true,
            bytes_original: 150_000,
        };
        truncate_blob_head_tail(&mut already, 512);
        assert!(already.truncated);
        assert_eq!(already.bytes_original, 150_000);
        assert!(already.content.len() <= 512);
        assert!(already.content.contains("for full stored blob"));
    }
}
