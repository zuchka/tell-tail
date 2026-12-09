//! Zero-mutation passive Codex (CLI + Desktop) JSONL rollout watcher.
//!
//! Fixes every limitation in Tell-Tail v0.7:
//! - No UUIDv7 hardlock on session IDs.
//! - No 16 MiB tail cliff — reads incrementally from byte offsets.
//! - Supports BOTH Codex CLI and Codex Desktop rollouts.
//! - Extracts full shell commands, `apply_patch` unified diffs, MCP arguments,
//!   exact exit codes, durations, and failure outputs (all scrubbed downstream).
//! - Properly project-scoped via verified `session_meta.payload.cwd`.

use crate::{
    event::{
        BlobKind, EventKind, HostStatus, NewEvent, RawBlob, SourceKind, now_ms, sanitize_summary,
    },
    ingest::sessions::{SessionParser, matches_project, parse_rfc3339_ms},
    platform,
    scope::{ProjectId, ProjectScope},
};
use serde_json::Value;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

pub fn default_codex_sessions_dir() -> Option<PathBuf> {
    if let Some(home) = std::env::var_os("CODEX_HOME").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(home).join("sessions"));
    }
    platform::home_dir().ok().map(|h| h.join(".codex/sessions"))
}

#[derive(Default)]
struct FileState {
    session_id: Option<String>,
    originator: Option<String>,
    cwd: Option<String>,
    scope: ProjectScope,
    pending_calls: HashMap<String, PendingCall>,
}

struct PendingCall {
    tool_name: String,
    started_ms: i64,
    input: Option<RawBlob>,
    summary: String,
}

pub struct CodexParser {
    project_filter: Option<ProjectId>,
    files: HashMap<PathBuf, FileState>,
}

impl CodexParser {
    pub fn new(project_filter: Option<ProjectId>) -> Self {
        Self {
            project_filter,
            files: HashMap::new(),
        }
    }
}

impl SessionParser for CodexParser {
    fn is_session_file(&self, path: &Path) -> bool {
        path.extension().and_then(|e| e.to_str()) == Some("jsonl")
    }

    fn evict(&mut self, file: &Path) {
        self.files.remove(file);
    }

    fn prime_line(&mut self, file: &Path, line: &[u8]) {
        let Ok(doc) = serde_json::from_slice::<Value>(line) else {
            return;
        };
        let record_type = doc.get("type").and_then(Value::as_str).unwrap_or("");
        let payload = doc.get("payload").unwrap_or(&Value::Null);
        let state = self.files.entry(file.to_path_buf()).or_default();
        match record_type {
            "session_meta" => {
                if let Some(id) = payload.get("id").and_then(Value::as_str) {
                    state.session_id = Some(id.to_string());
                }
                if let Some(orig) = payload.get("originator").and_then(Value::as_str) {
                    state.originator = Some(orig.to_string());
                }
                if let Some(cwd) = payload.get("cwd").and_then(Value::as_str) {
                    state.cwd = Some(cwd.to_string());
                    state.scope = ProjectScope::from_cwd(Path::new(cwd));
                }
            }
            "turn_context" => {
                if let Some(cwd) = payload.get("cwd").and_then(Value::as_str) {
                    if state.cwd.as_deref() != Some(cwd) {
                        state.cwd = Some(cwd.to_string());
                        state.scope = ProjectScope::from_cwd(Path::new(cwd));
                    }
                }
            }
            _ => {}
        }
    }

    fn restore_meta(&mut self, file: &Path, session_id: Option<String>, cwd: Option<String>) {
        let state = self.files.entry(file.to_path_buf()).or_default();
        if let Some(id) = session_id {
            state.session_id = Some(id);
        }
        if let Some(c) = cwd {
            state.scope = ProjectScope::from_cwd(Path::new(&c));
            state.cwd = Some(c);
        }
    }

    fn current_meta(&self, file: &Path) -> (Option<String>, Option<String>) {
        self.files
            .get(file)
            .map(|s| (s.session_id.clone(), s.cwd.clone()))
            .unwrap_or((None, None))
    }

    fn parse_line(&mut self, file: &Path, line: &[u8]) -> Vec<NewEvent> {
        let Ok(doc) = serde_json::from_slice::<Value>(line) else {
            return Vec::new();
        };
        let ts_ms = doc
            .get("timestamp")
            .and_then(Value::as_str)
            .and_then(parse_rfc3339_ms)
            .unwrap_or_else(now_ms);
        let record_type = doc.get("type").and_then(Value::as_str).unwrap_or("");
        let payload = doc.get("payload").unwrap_or(&Value::Null);

        let state = self.files.entry(file.to_path_buf()).or_default();

        if record_type == "session_meta" {
            if let Some(id) = payload.get("id").and_then(Value::as_str) {
                state.session_id = Some(id.to_string());
            }
            if let Some(orig) = payload.get("originator").and_then(Value::as_str) {
                state.originator = Some(orig.to_string());
            }
            if let Some(cwd) = payload.get("cwd").and_then(Value::as_str) {
                state.cwd = Some(cwd.to_string());
                state.scope = ProjectScope::from_cwd(Path::new(cwd));
            }
            return Vec::new();
        }
        if record_type == "turn_context" {
            if let Some(cwd) = payload.get("cwd").and_then(Value::as_str) {
                if state.cwd.as_deref() != Some(cwd) {
                    state.cwd = Some(cwd.to_string());
                    state.scope = ProjectScope::from_cwd(Path::new(cwd));
                }
            }
            return Vec::new();
        }

        // Enforce project scope once `session_meta` has established cwd.
        // If `project_filter` is set and this rollout has no verified matching cwd, skip.
        if self.project_filter.is_some()
            && !matches_project(self.project_filter.as_ref(), &state.scope)
        {
            return Vec::new();
        }

        let project_id = state.scope.primary_id();
        let session_id = state
            .session_id
            .clone()
            .or_else(|| file.file_stem().map(|s| s.to_string_lossy().into_owned()));

        match record_type {
            "response_item" => handle_response_item(state, payload, ts_ms, project_id, session_id),
            "event_msg" => handle_event_msg(state, payload, ts_ms, project_id, session_id),
            _ => Vec::new(),
        }
    }
}

fn handle_response_item(
    state: &mut FileState,
    payload: &Value,
    ts_ms: i64,
    project_id: Option<String>,
    session_id: Option<String>,
) -> Vec<NewEvent> {
    let item_type = payload.get("type").and_then(Value::as_str).unwrap_or("");
    match item_type {
        "function_call" | "custom_tool_call" => {
            let name = payload
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("unknown_tool")
                .to_string();
            let call_id = payload
                .get("call_id")
                .or_else(|| payload.get("id"))
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| format!("codex-{ts_ms}"));
            let raw_args = payload
                .get("arguments")
                .or_else(|| payload.get("input"))
                .map(|v| match v {
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                })
                .unwrap_or_default();

            let (input_blob, headline_hint) = format_codex_input(&name, &raw_args);
            let summary = if headline_hint.is_empty() {
                name.clone()
            } else {
                format!("{name}: {headline_hint}")
            };

            state.pending_calls.insert(
                call_id.clone(),
                PendingCall {
                    tool_name: name.clone(),
                    started_ms: ts_ms,
                    input: input_blob.clone(),
                    summary: summary.clone(),
                },
            );

            vec![NewEvent {
                ts_ms,
                project_id,
                source_kind: SourceKind::Agent,
                source_name: "codex".into(),
                session_id,
                call_id: Some(call_id),
                parent_call_id: None,
                event_kind: EventKind::ToolCall,
                tool_name: Some(name),
                host_status: Some(HostStatus::Running),
                tool_error: None,
                exit_code: None,
                duration_ms: None,
                severity: None,
                summary: sanitize_summary(&summary),
                input: input_blob,
                output: None,
                metadata: Some(serde_json::json!({
                    "transport": "session-rollout",
                    "originator": state.originator,
                    "cwd": state.cwd,
                })),
            }]
        }
        "function_call_output" | "custom_tool_call_output" => {
            let call_id = payload
                .get("call_id")
                .and_then(Value::as_str)
                .map(str::to_string);
            let output_raw = match payload.get("output") {
                Some(Value::String(s)) => s.clone(),
                Some(Value::Array(arr)) => arr
                    .iter()
                    .filter_map(|i| i.get("text").and_then(Value::as_str))
                    .collect::<Vec<_>>()
                    .join("\n"),
                Some(other) if !other.is_null() => other.to_string(),
                _ => String::new(),
            };

            let (output_text, structured_exit, structured_dur_ms) =
                unpack_codex_output(&output_raw);
            let exit_code = structured_exit.or_else(|| parse_codex_exit_code(&output_text));

            let pending = call_id
                .as_deref()
                .and_then(|id| state.pending_calls.remove(id));
            let duration_ms = structured_dur_ms.or_else(|| {
                pending
                    .as_ref()
                    .map(|p| ts_ms.saturating_sub(p.started_ms))
                    .filter(|&d| (0..=3_600_000).contains(&d))
            });

            let tool_name = pending.as_ref().map(|p| p.tool_name.clone());
            let mut summary = pending
                .as_ref()
                .map(|p| p.summary.clone())
                .unwrap_or_default();

            let explicit_error = output_text.starts_with("Error:")
                || output_text.starts_with("Command failed")
                || output_text.contains("apply_patch verification failed")
                || exit_code.is_some_and(|c| c != 0);

            if !summary.is_empty() {
                if let Some(code) = exit_code.filter(|&c| c != 0) {
                    summary.push_str(&format!(" (exit {code})"));
                }
            }

            vec![NewEvent {
                ts_ms,
                project_id,
                source_kind: SourceKind::Agent,
                source_name: "codex".into(),
                session_id,
                call_id,
                parent_call_id: None,
                event_kind: EventKind::ToolCall,
                tool_name,
                host_status: Some(HostStatus::Completed),
                tool_error: Some(explicit_error),
                exit_code,
                duration_ms,
                severity: None,
                summary: sanitize_summary(&summary),
                input: pending.and_then(|p| p.input),
                output: (!output_text.is_empty())
                    .then(|| RawBlob::new(BlobKind::Output, output_text)),
                metadata: Some(serde_json::json!({
                    "transport": "session-rollout",
                    "originator": state.originator,
                    "cwd": state.cwd,
                })),
            }]
        }
        "web_search_call" => {
            let call_id = payload
                .get("call_id")
                .or_else(|| payload.get("id"))
                .and_then(Value::as_str)
                .map(str::to_string);
            let query = payload
                .pointer("/action/query")
                .or_else(|| payload.get("query"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let status_s = payload
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("completed");
            let host_status = match status_s {
                "in_progress" | "searching" => HostStatus::Running,
                "failed" => HostStatus::Failed,
                _ => HostStatus::Completed,
            };
            let summary = if query.is_empty() {
                "web_search".to_string()
            } else {
                format!("web_search: {query}")
            };
            vec![NewEvent {
                ts_ms,
                project_id,
                source_kind: SourceKind::Agent,
                source_name: "codex".into(),
                session_id,
                call_id,
                parent_call_id: None,
                event_kind: EventKind::ToolCall,
                tool_name: Some("web_search".into()),
                host_status: Some(host_status),
                tool_error: Some(host_status == HostStatus::Failed),
                exit_code: None,
                duration_ms: None,
                severity: None,
                summary: sanitize_summary(&summary),
                input: (!query.is_empty()).then(|| RawBlob::new(BlobKind::Command, query)),
                output: None,
                metadata: Some(serde_json::json!({
                    "transport": "session-rollout",
                    "originator": state.originator,
                    "cwd": state.cwd,
                })),
            }]
        }
        _ => Vec::new(),
    }
}

fn handle_event_msg(
    state: &mut FileState,
    payload: &Value,
    ts_ms: i64,
    project_id: Option<String>,
    session_id: Option<String>,
) -> Vec<NewEvent> {
    let ev_type = payload.get("type").and_then(Value::as_str).unwrap_or("");
    match ev_type {
        "exec_command_end" => {
            return handle_exec_command_end(state, payload, ts_ms, project_id, session_id);
        }
        "patch_apply_end" => {
            return handle_patch_apply_end(state, payload, ts_ms, project_id, session_id);
        }
        "mcp_tool_call_end" => {
            return handle_mcp_tool_call_end(state, payload, ts_ms, project_id, session_id);
        }
        "item_completed" => {}
        _ => return Vec::new(),
    }
    let item = payload.get("item").unwrap_or(&Value::Null);
    let item_type = item.get("type").and_then(Value::as_str).unwrap_or("");
    match item_type {
        "CommandExecution" | "command_execution" => {
            if item.get("source").and_then(Value::as_str) == Some("user_shell") {
                return Vec::new();
            }
            let call_id = item
                .get("call_id")
                .or_else(|| item.get("id"))
                .and_then(Value::as_str)
                .map(str::to_string);
            let cmd = match item.get("command") {
                Some(Value::String(s)) => s.clone(),
                Some(Value::Array(arr)) => arr
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(" "),
                _ => String::new(),
            };
            let exit_code = item
                .get("exit_code")
                .and_then(Value::as_i64)
                .map(|n| n as i32);
            let duration_ms = item.get("duration_ms").and_then(Value::as_i64);
            let output = item
                .get("aggregated_output")
                .or_else(|| item.get("output"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let status_s = item
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("completed");
            let host_status = match status_s {
                "failed" => HostStatus::Failed,
                "declined" | "denied" => HostStatus::Denied,
                "cancelled" | "aborted" => HostStatus::Cancelled,
                _ => HostStatus::Completed,
            };
            let first = cmd.lines().next().unwrap_or("command");
            let summary = match exit_code {
                Some(code) if code != 0 => format!("exec_command: {first} (exit {code})"),
                _ => format!("exec_command: {first}"),
            };
            if let Some(id) = &call_id {
                state.pending_calls.remove(id);
            }
            vec![NewEvent {
                ts_ms,
                project_id,
                source_kind: SourceKind::Agent,
                source_name: "codex".into(),
                session_id,
                call_id,
                parent_call_id: None,
                event_kind: EventKind::ToolCall,
                tool_name: Some("exec_command".into()),
                host_status: Some(host_status),
                tool_error: Some(
                    exit_code.is_some_and(|c| c != 0) || host_status == HostStatus::Failed,
                ),
                exit_code,
                duration_ms,
                severity: None,
                summary: sanitize_summary(&summary),
                input: (!cmd.is_empty()).then(|| RawBlob::new(BlobKind::Command, cmd)),
                output: (!output.is_empty()).then(|| RawBlob::new(BlobKind::Output, output)),
                metadata: Some(serde_json::json!({
                    "transport": "session-rollout",
                    "originator": state.originator,
                    "cwd": state.cwd,
                })),
            }]
        }
        "McpToolCall" | "MCPToolCall" | "mcp_tool_call" => {
            let call_id = item
                .get("call_id")
                .or_else(|| item.get("id"))
                .and_then(Value::as_str)
                .map(str::to_string);
            let server = item.get("server").and_then(Value::as_str).unwrap_or("mcp");
            let tool = item.get("tool").and_then(Value::as_str).unwrap_or("call");
            let duration_ms = item.get("duration_ms").and_then(Value::as_i64);
            let err = item.get("error").filter(|v| !v.is_null());
            let result_is_err = item.pointer("/result/isError") == Some(&Value::Bool(true));
            let failed = err.is_some() || result_is_err;
            let args_blob = item
                .get("arguments")
                .and_then(|v| serde_json::to_string_pretty(v).ok())
                .map(|s| RawBlob::new(BlobKind::Json, s));
            let out_blob = err
                .or_else(|| item.get("result"))
                .and_then(|v| serde_json::to_string_pretty(v).ok())
                .map(|s| RawBlob::new(BlobKind::Json, s));
            if let Some(id) = &call_id {
                state.pending_calls.remove(id);
            }
            vec![NewEvent {
                ts_ms,
                project_id,
                source_kind: SourceKind::Agent,
                source_name: "codex".into(),
                session_id,
                call_id,
                parent_call_id: None,
                event_kind: EventKind::ToolCall,
                tool_name: Some(format!("mcp.{server}.{tool}")),
                host_status: Some(if err.is_some() {
                    HostStatus::Failed
                } else {
                    HostStatus::Completed
                }),
                tool_error: Some(failed),
                exit_code: None,
                duration_ms,
                severity: None,
                summary: sanitize_summary(&format!(
                    "mcp.{server}.{tool}{}",
                    if failed { " (failed)" } else { "" }
                )),
                input: args_blob,
                output: out_blob,
                metadata: Some(serde_json::json!({
                    "transport": "session-rollout",
                    "server": server,
                    "cwd": state.cwd,
                })),
            }]
        }
        "FileChange" | "PatchApply" | "WebSearch" | "DynamicToolCall" | "CollabAgentToolCall" => {
            let call_id = item
                .get("call_id")
                .or_else(|| item.get("id"))
                .and_then(Value::as_str)
                .map(str::to_string);
            let tool_name = match item_type {
                "FileChange" | "PatchApply" => "apply_patch".to_string(),
                "WebSearch" => "web_search".to_string(),
                _ => item
                    .get("tool")
                    .and_then(Value::as_str)
                    .unwrap_or(item_type)
                    .to_string(),
            };
            let status_s = item
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("completed");
            let host_status = match status_s {
                "failed" | "Failed" => HostStatus::Failed,
                "declined" | "denied" => HostStatus::Denied,
                "cancelled" | "interrupted" => HostStatus::Cancelled,
                _ => HostStatus::Completed,
            };
            let failed = host_status == HostStatus::Failed
                || item.get("success") == Some(&Value::Bool(false))
                || item.get("error").is_some_and(|v| !v.is_null());
            let detail = serde_json::to_string_pretty(item).ok();
            vec![NewEvent {
                ts_ms,
                project_id,
                source_kind: SourceKind::Agent,
                source_name: "codex".into(),
                session_id,
                call_id,
                parent_call_id: None,
                event_kind: EventKind::ToolCall,
                tool_name: Some(tool_name.clone()),
                host_status: Some(host_status),
                tool_error: Some(failed),
                exit_code: None,
                duration_ms: item.get("duration_ms").and_then(Value::as_i64),
                severity: None,
                summary: sanitize_summary(&format!(
                    "{tool_name}{}",
                    if failed { " (failed)" } else { "" }
                )),
                input: None,
                output: detail.map(|s| RawBlob::new(BlobKind::Json, s)),
                metadata: Some(serde_json::json!({
                    "transport": "session-rollout",
                    "item_type": item_type,
                    "cwd": state.cwd,
                })),
            }]
        }
        _ => Vec::new(),
    }
}

fn format_codex_input(tool_name: &str, raw: &str) -> (Option<RawBlob>, String) {
    if raw.is_empty() {
        return (None, String::new());
    }
    if tool_name == "apply_patch" || raw.contains("*** Begin Patch") {
        let file_hint = raw
            .lines()
            .find_map(|l| {
                l.strip_prefix("*** Update File: ")
                    .or_else(|| l.strip_prefix("*** Add File: "))
                    .or_else(|| l.strip_prefix("*** Delete File: "))
            })
            .unwrap_or("patch")
            .to_string();
        return (Some(RawBlob::new(BlobKind::Diff, raw)), file_hint);
    }
    if let Ok(val) = serde_json::from_str::<Value>(raw) {
        if let Some(cmd) = val
            .get("cmd")
            .or_else(|| val.get("command"))
            .or_else(|| val.get("code"))
            .and_then(Value::as_str)
        {
            let first = cmd.lines().next().unwrap_or("").to_string();
            return (Some(RawBlob::new(BlobKind::Command, cmd)), first);
        }
        if let Some(arr) = val.get("command").and_then(Value::as_array) {
            let joined = arr
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(" ");
            if !joined.is_empty() {
                let first = joined.lines().next().unwrap_or("").to_string();
                return (Some(RawBlob::new(BlobKind::Command, joined)), first);
            }
        }
        if let Some(patch) = val.get("patch").and_then(Value::as_str) {
            return (Some(RawBlob::new(BlobKind::Diff, patch)), "patch".into());
        }
        let pretty = serde_json::to_string_pretty(&val).unwrap_or_else(|_| raw.to_string());
        let hint = val
            .get("path")
            .or_else(|| val.get("file_path"))
            .or_else(|| val.get("query"))
            .or_else(|| val.get("url"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        return (Some(RawBlob::new(BlobKind::Json, pretty)), hint);
    }
    let first = raw.lines().next().unwrap_or("").to_string();
    (Some(RawBlob::new(BlobKind::Command, raw)), first)
}

/// Codex `function_call_output.output` is often a JSON string `{"output":"...","metadata":{"exit_code":1,"duration_seconds":0.42}}`.
fn unpack_codex_output(raw: &str) -> (String, Option<i32>, Option<i64>) {
    if let Ok(val) = serde_json::from_str::<Value>(raw) {
        if let Some(obj) = val.as_object() {
            let exit = obj
                .get("metadata")
                .and_then(|m| m.get("exit_code"))
                .and_then(Value::as_i64)
                .map(|n| n as i32);
            let dur = obj
                .get("metadata")
                .and_then(|m| m.get("duration_seconds"))
                .and_then(Value::as_f64)
                .map(|s| (s * 1000.0).round() as i64);
            if let Some(out) = obj.get("output").and_then(Value::as_str) {
                return (out.to_string(), exit, dur);
            }
        }
    }
    (raw.to_string(), None, None)
}

fn parse_codex_duration_ms(val: Option<&Value>) -> Option<i64> {
    let v = val?;
    if let Some(ms) = v.as_i64() {
        return Some(ms);
    }
    if let Some(obj) = v.as_object() {
        let secs = obj.get("secs").and_then(Value::as_i64).unwrap_or(0);
        let nanos = obj.get("nanos").and_then(Value::as_i64).unwrap_or(0);
        return Some(secs.saturating_mul(1000).saturating_add(nanos / 1_000_000));
    }
    None
}

fn handle_exec_command_end(
    state: &mut FileState,
    payload: &Value,
    ts_ms: i64,
    project_id: Option<String>,
    session_id: Option<String>,
) -> Vec<NewEvent> {
    let call_id = payload
        .get("call_id")
        .and_then(Value::as_str)
        .map(str::to_string);
    let cmd = match payload.get("command") {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(arr)) => arr
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(" "),
        _ => String::new(),
    };
    let exit_code = payload
        .get("exit_code")
        .and_then(Value::as_i64)
        .map(|n| n as i32);
    let duration_ms = payload
        .get("duration_ms")
        .and_then(Value::as_i64)
        .or_else(|| parse_codex_duration_ms(payload.get("duration")));
    let output = payload
        .get("formatted_output")
        .or_else(|| payload.get("aggregated_output"))
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| {
            let out = payload.get("stdout").and_then(Value::as_str).unwrap_or("");
            let err = payload.get("stderr").and_then(Value::as_str).unwrap_or("");
            match (out.is_empty(), err.is_empty()) {
                (false, false) => format!("{out}\n--- stderr ---\n{err}"),
                (false, true) => out.to_string(),
                (true, false) => err.to_string(),
                (true, true) => String::new(),
            }
        });
    if let Some(id) = &call_id {
        state.pending_calls.remove(id);
    }
    let first = cmd.lines().next().unwrap_or("command");
    let summary = match exit_code {
        Some(code) if code != 0 => format!("exec_command: {first} (exit {code})"),
        _ => format!("exec_command: {first}"),
    };
    vec![NewEvent {
        ts_ms,
        project_id,
        source_kind: SourceKind::Agent,
        source_name: "codex".into(),
        session_id,
        call_id,
        parent_call_id: None,
        event_kind: EventKind::ToolCall,
        tool_name: Some("exec_command".into()),
        host_status: Some(HostStatus::Completed),
        tool_error: Some(exit_code.is_some_and(|c| c != 0)),
        exit_code,
        duration_ms,
        severity: None,
        summary: sanitize_summary(&summary),
        input: (!cmd.is_empty()).then(|| RawBlob::new(BlobKind::Command, cmd)),
        output: (!output.is_empty()).then(|| RawBlob::new(BlobKind::Output, output)),
        metadata: Some(serde_json::json!({
            "transport": "session-rollout",
            "event": "exec_command_end",
            "cwd": state.cwd,
        })),
    }]
}

fn handle_patch_apply_end(
    state: &mut FileState,
    payload: &Value,
    ts_ms: i64,
    project_id: Option<String>,
    session_id: Option<String>,
) -> Vec<NewEvent> {
    let call_id = payload
        .get("call_id")
        .and_then(Value::as_str)
        .map(str::to_string);
    let success = payload
        .get("success")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let pending = call_id
        .as_deref()
        .and_then(|id| state.pending_calls.remove(id));
    let out = payload
        .get("stderr")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| payload.get("stdout").and_then(Value::as_str))
        .unwrap_or("")
        .to_string();
    let files_hint = payload
        .get("changes")
        .and_then(Value::as_object)
        .and_then(|m| m.keys().next())
        .cloned()
        .unwrap_or_else(|| "patch".into());
    let summary = if success {
        format!("apply_patch: {files_hint}")
    } else {
        format!("apply_patch: {files_hint} (failed)")
    };
    vec![NewEvent {
        ts_ms,
        project_id,
        source_kind: SourceKind::Agent,
        source_name: "codex".into(),
        session_id,
        call_id,
        parent_call_id: None,
        event_kind: EventKind::ToolCall,
        tool_name: Some("apply_patch".into()),
        host_status: Some(if success {
            HostStatus::Completed
        } else {
            HostStatus::Failed
        }),
        tool_error: Some(!success),
        exit_code: None,
        duration_ms: None,
        severity: None,
        summary: sanitize_summary(&summary),
        input: pending.and_then(|p| p.input),
        output: (!out.is_empty()).then(|| RawBlob::new(BlobKind::Output, out)),
        metadata: Some(serde_json::json!({
            "transport": "session-rollout",
            "event": "patch_apply_end",
            "cwd": state.cwd,
        })),
    }]
}

fn handle_mcp_tool_call_end(
    state: &mut FileState,
    payload: &Value,
    ts_ms: i64,
    project_id: Option<String>,
    session_id: Option<String>,
) -> Vec<NewEvent> {
    let call_id = payload
        .get("call_id")
        .and_then(Value::as_str)
        .map(str::to_string);
    let inv = payload.get("invocation").unwrap_or(&Value::Null);
    let server = inv.get("server").and_then(Value::as_str).unwrap_or("mcp");
    let tool = inv.get("tool").and_then(Value::as_str).unwrap_or("call");
    let duration_ms = parse_codex_duration_ms(payload.get("duration"));
    let res = payload.get("result");
    let err_val = res.and_then(|r| r.get("Err"));
    let ok_val = res.and_then(|r| r.get("Ok"));
    let is_err = err_val.is_some()
        || ok_val
            .and_then(|o| o.get("is_error").or_else(|| o.get("isError")))
            .and_then(Value::as_bool)
            .unwrap_or(false);
    if let Some(id) = &call_id {
        state.pending_calls.remove(id);
    }
    let args_blob = inv
        .get("arguments")
        .and_then(|v| serde_json::to_string_pretty(v).ok())
        .map(|s| RawBlob::new(BlobKind::Json, s));
    let out_blob = err_val
        .or(ok_val)
        .or(res)
        .and_then(|v| serde_json::to_string_pretty(v).ok())
        .map(|s| RawBlob::new(BlobKind::Json, s));
    vec![NewEvent {
        ts_ms,
        project_id,
        source_kind: SourceKind::Agent,
        source_name: "codex".into(),
        session_id,
        call_id,
        parent_call_id: None,
        event_kind: EventKind::ToolCall,
        tool_name: Some(format!("mcp.{server}.{tool}")),
        host_status: Some(if err_val.is_some() {
            HostStatus::Failed
        } else {
            HostStatus::Completed
        }),
        tool_error: Some(is_err),
        exit_code: None,
        duration_ms,
        severity: None,
        summary: sanitize_summary(&format!(
            "mcp.{server}.{tool}{}",
            if is_err { " (failed)" } else { "" }
        )),
        input: args_blob,
        output: out_blob,
        metadata: Some(serde_json::json!({
            "transport": "session-rollout",
            "event": "mcp_tool_call_end",
            "server": server,
            "cwd": state.cwd,
        })),
    }]
}

/// Extract exit code from Codex shell tool output (`Process exited with code N`).
pub fn parse_codex_exit_code(output: &str) -> Option<i32> {
    for line in output.lines().take(12) {
        if let Some(rest) = line.trim().strip_prefix("Process exited with code ") {
            if let Ok(code) = rest.trim().parse::<i32>() {
                return Some(code);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::Verdict;
    use crate::store::{QueryFilter, Store};

    #[test]
    fn parses_codex_desktop_and_cli_rollout_with_command_diff_exit_and_project_scope() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("my-app");
        let other = tmp.path().join("other-app");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::create_dir_all(other.join(".git")).unwrap();

        let repo_id = ProjectId::at(&repo).unwrap();
        let store = Store::ephemeral().unwrap();
        let mut parser = CodexParser::new(Some(repo_id));

        let rollout = tmp.path().join("rollout-custom-id-not-uuidv7.jsonl");
        let lines = [
            serde_json::json!({
                "timestamp": "2026-12-08T10:00:00.000Z",
                "type": "session_meta",
                "payload": {
                    "id": "desktop-non-uuidv7-session",
                    "originator": "codex_desktop",
                    "cwd": repo.display().to_string()
                }
            }),
            serde_json::json!({
                "timestamp": "2026-12-08T10:00:01.000Z",
                "type": "response_item",
                "payload": {
                    "type": "function_call",
                    "name": "exec_command",
                    "call_id": "call_test_1",
                    "arguments": "{\"cmd\":\"cargo test --lib\"}"
                }
            }),
            serde_json::json!({
                "timestamp": "2026-12-08T10:00:01.550Z",
                "type": "response_item",
                "payload": {
                    "type": "function_call_output",
                    "call_id": "call_test_1",
                    "output": "{\"output\":\"FAILED auth_test\\nassertion left == right\",\"metadata\":{\"exit_code\":101,\"duration_seconds\":0.55}}"
                }
            }),
            serde_json::json!({
                "timestamp": "2026-12-08T10:00:02.000Z",
                "type": "response_item",
                "payload": {
                    "type": "custom_tool_call",
                    "name": "apply_patch",
                    "call_id": "call_patch_2",
                    "input": "*** Begin Patch\n*** Update File: src/auth.rs\n@@\n-let ok = false;\n+let ok = true;\n*** End Patch"
                }
            }),
        ];

        for line in &lines {
            let raw = line.to_string();
            for ev in parser.parse_line(&rollout, raw.as_bytes()) {
                store.ingest(ev).unwrap();
            }
        }

        // Also feed an unrelated project's session — must be filtered out!
        let other_rollout = tmp.path().join("other.jsonl");
        for line in [
            serde_json::json!({
                "timestamp": "2026-12-08T10:00:03.000Z",
                "type": "session_meta",
                "payload": { "id": "other-sess", "cwd": other.display().to_string() }
            }),
            serde_json::json!({
                "timestamp": "2026-12-08T10:00:04.000Z",
                "type": "response_item",
                "payload": { "type": "function_call", "name": "exec_command", "call_id": "c_other", "arguments": "{\"cmd\":\"ls\"}" }
            }),
        ] {
            for ev in parser.parse_line(&other_rollout, line.to_string().as_bytes()) {
                store.ingest(ev).unwrap();
            }
        }

        let events = store.query(&QueryFilter::default()).unwrap();
        assert_eq!(
            events.len(),
            2,
            "must include 2 repo calls and exclude other-app"
        );

        let patch_ev = &events[0];
        assert_eq!(patch_ev.tool_name.as_deref(), Some("apply_patch"));
        let patch_detail = store.detail(patch_ev.seq).unwrap().unwrap();
        assert_eq!(patch_detail.input.as_ref().unwrap().kind, BlobKind::Diff);
        assert!(
            patch_detail
                .input
                .as_ref()
                .unwrap()
                .content
                .contains("+let ok = true;")
        );

        let test_ev = &events[1];
        assert_eq!(test_ev.verdict, Verdict::Failed);
        assert_eq!(test_ev.exit_code, Some(101));
        assert_eq!(test_ev.duration_ms, Some(550));
        let test_detail = store.detail(test_ev.seq).unwrap().unwrap();
        assert_eq!(test_detail.input.unwrap().content, "cargo test --lib");
        assert!(
            test_detail
                .output
                .unwrap()
                .content
                .contains("FAILED auth_test")
        );
    }

    #[test]
    fn handles_turn_context_cwd_and_real_cli_event_msg_end_variants() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("cli-app");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        let repo_id = ProjectId::at(&repo).unwrap();

        let store = Store::ephemeral().unwrap();
        let mut parser = CodexParser::new(Some(repo_id));
        let rollout = tmp.path().join("rollout-cli.jsonl");

        let lines = [
            // No session_meta cwd — established via turn_context!
            serde_json::json!({
                "timestamp": "2026-12-08T12:00:00Z",
                "type": "turn_context",
                "payload": { "cwd": repo.display().to_string() }
            }),
            serde_json::json!({
                "timestamp": "2026-12-08T12:00:01Z",
                "type": "event_msg",
                "payload": {
                    "type": "exec_command_end",
                    "call_id": "cmd_1",
                    "command": ["bash", "-lc", "cargo check"],
                    "exit_code": 101,
                    "stderr": "error[E0425]: cannot find value",
                    "duration": { "secs": 1, "nanos": 250_000_000 }
                }
            }),
            serde_json::json!({
                "timestamp": "2026-12-08T12:00:02Z",
                "type": "event_msg",
                "payload": {
                    "type": "mcp_tool_call_end",
                    "call_id": "mcp_1",
                    "invocation": { "server": "github", "tool": "get_issue", "arguments": { "id": 7 } },
                    "result": { "Err": "404 Not Found" },
                    "duration": { "secs": 0, "nanos": 310_000_000 }
                }
            }),
            serde_json::json!({
                "timestamp": "2026-12-08T12:00:03Z",
                "type": "response_item",
                "payload": {
                    "type": "web_search_call",
                    "id": "ws_1",
                    "status": "completed",
                    "action": { "query": "rust fts5 delete" }
                }
            }),
        ];

        for line in &lines {
            for ev in parser.parse_line(&rollout, line.to_string().as_bytes()) {
                store.ingest(ev).unwrap();
            }
        }

        let events = store.query(&QueryFilter::default()).unwrap();
        assert_eq!(events.len(), 3);
        let cmd = events
            .iter()
            .find(|e| e.call_id.as_deref() == Some("cmd_1"))
            .unwrap();
        assert_eq!(cmd.verdict, Verdict::Failed);
        assert_eq!(cmd.exit_code, Some(101));
        assert_eq!(cmd.duration_ms, Some(1250));
        let mcp = events
            .iter()
            .find(|e| e.call_id.as_deref() == Some("mcp_1"))
            .unwrap();
        assert_eq!(mcp.verdict, Verdict::Failed);
        assert_eq!(mcp.tool_name.as_deref(), Some("mcp.github.get_issue"));
        assert_eq!(mcp.duration_ms, Some(310));
        let ws = events
            .iter()
            .find(|e| e.call_id.as_deref() == Some("ws_1"))
            .unwrap();
        assert_eq!(ws.tool_name.as_deref(), Some("web_search"));
        assert!(ws.summary.contains("rust fts5 delete"));
    }
}
