//! Zero-mutation, FD-bounded passive Pi (`@earendil-works/pi-coding-agent` and
//! `@mariozechner/pi-coding-agent` / `badlogic/pi-mono`) tree-structured JSONL watcher.
//!
//! Specification: `docs/specs/pi.md` (instantiated from `docs/specs/AGENT_ADAPTER_SPEC.md`).
//!
//! Key guarantees:
//! - Discovers `~/.pi/agent/sessions/--<encoded-cwd>--/<timestamp>_<uuid>.jsonl` across
//!   macOS, Linux, and Windows (`PI_CODING_AGENT_DIR` / `PI_CODING_AGENT_SESSION_DIR` /
//!   `<agentDir>/settings.json` `"sessionDir"`), holding `0` FDs when Pi is absent.
//! - Zero-hook live `Running` -> terminal upserts: Pi persists `assistant` `toolCall`
//!   before executing tools and appends `toolResult` on completion with exact `durationMs`.
//! - Cross-file `/fork` & `--fork` replay guard: when `header.parentSession` is present,
//!   copied ancestor entries (`entry_ts < header_ts`) prime context only and never flood
//!   Tell-Tail with duplicate historical events.
//! - Native unified diff upgrade on `edit`: synthesizes a proposed unified `BlobKind::Diff`
//!   at `Running` (covering `edits[]`, JSON-string `edits`, and legacy `{oldText, newText}`),
//!   upgrades to Pi's real `details.patch` on completion, and preserves the proposed diff on error.
//! - Captures interactive `!` / `!!` user shell commands (`role == "bashExecution"`) and
//!   unpacks `codemode` `nestedCalls.calls[]` as `[nested]` child events linked via `parent_call_id`.
//! - Structural false-denial guard: `HostStatus::Denied` requires `isError == true` AND
//!   `durationMs` absent (proving `prepareToolCall` blocked before `execute()`) AND explicit
//!   block/denial text — immune to false positives on OS `EACCES` or `read`/`grep` outputs.

use crate::{
    event::{
        BlobKind, EventKind, HostStatus, NewEvent, RawBlob, SourceKind, now_ms, sanitize_summary,
    },
    ingest::sessions::{SessionParser, parse_rfc3339_ms},
    platform,
    scope::ProjectScope,
};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

const MAX_SETTINGS_JSON_BYTES: u64 = 256 * 1024;
const MAX_PENDING_CALLS_PER_FILE: usize = 512;
const MAX_NESTED_CALLS_PER_RESULT: usize = 256;

/// Expand a leading `~`, `~/...`, or (on Windows) `~\...` against the user's home directory.
pub(crate) fn expand_tilde_path(raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    if trimmed == "~"
        && let Ok(home) = platform::home_dir()
    {
        return home;
    }
    if let Some(rest) = trimmed.strip_prefix("~/")
        && let Ok(home) = platform::home_dir()
    {
        return home.join(rest);
    }
    #[cfg(windows)]
    if let Some(rest) = trimmed.strip_prefix("~\\")
        && let Ok(home) = platform::home_dir()
    {
        return home.join(rest);
    }
    PathBuf::from(trimmed)
}

/// Resolve Pi's base agent directory (`PI_CODING_AGENT_DIR` if set, else `~/.pi/agent`).
pub fn default_pi_agent_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("PI_CODING_AGENT_DIR").filter(|v| !v.is_empty()) {
        return Some(expand_tilde_path(&dir.to_string_lossy()));
    }
    platform::home_dir()
        .ok()
        .map(|h| h.join(".pi").join("agent"))
}

/// Global Pi MCP config path (`<agentDir>/mcp.json`, standard `{"mcpServers": {...}}` JSON).
pub fn default_pi_mcp_config_path() -> Option<PathBuf> {
    default_pi_agent_dir().map(|d| d.join("mcp.json"))
}

/// Read `<agentDir>/settings.json` strictly read-only (`O_NOFOLLOW` symlink-rejected,
/// capped at 256 KiB) to check for a custom `"sessionDir"` setting.
fn read_settings_session_dir(agent_dir: &Path) -> Option<PathBuf> {
    let settings_path = agent_dir.join("settings.json");
    let raw = platform::read_regular_under_root(
        agent_dir,
        &settings_path,
        MAX_SETTINGS_JSON_BYTES as usize,
    )
    .ok()?;
    let text = std::str::from_utf8(&raw).ok()?;
    let stripped = text.strip_prefix('\u{feff}').unwrap_or(text);
    let doc: Value = serde_json::from_str(stripped).ok()?;
    let dir = doc
        .get("sessionDir")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    let expanded = expand_tilde_path(dir);
    expanded.is_absolute().then_some(expanded)
}

/// Resolve Pi session root directories in documented precedence order:
/// 1. `PI_CODING_AGENT_SESSION_DIR` (isolated explicit session dir)
/// 2. `<agentDir>/sessions` (plus `<agentDir>/settings.json`'s `"sessionDir"` if distinct)
pub fn default_pi_session_roots() -> Vec<PathBuf> {
    if let Some(dir) = std::env::var_os("PI_CODING_AGENT_SESSION_DIR").filter(|v| !v.is_empty()) {
        return vec![expand_tilde_path(&dir.to_string_lossy())];
    }
    let Some(agent_dir) = default_pi_agent_dir() else {
        return Vec::new();
    };
    let mut roots = vec![agent_dir.join("sessions")];
    if let Some(custom) = read_settings_session_dir(&agent_dir)
        && !roots.iter().any(|r| r == &custom)
    {
        roots.push(custom);
    }
    roots
}

/// Strictly read-only count of Pi session `.jsonl` files across resolved roots for `tt doctor`.
pub fn count_pi_sessions(roots: &[PathBuf]) -> usize {
    let mut seen: HashSet<PathBuf> = HashSet::new();
    let mut total = 0usize;
    for root in roots {
        if !root.exists() {
            continue;
        }
        let mut stack = vec![(root.clone(), 0usize)];
        while let Some((dir, depth)) = stack.pop() {
            if depth > 2 || total >= 5000 {
                continue;
            }
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                if total >= 5000 {
                    break;
                }
                let Ok(ft) = entry.file_type() else {
                    continue;
                };
                if ft.is_symlink() {
                    continue;
                }
                let path = entry.path();
                if ft.is_dir() {
                    if path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.starts_with('.'))
                    {
                        continue;
                    }
                    stack.push((path, depth + 1));
                } else if ft.is_file() && path.extension().and_then(|e| e.to_str()) == Some("jsonl")
                {
                    let key = path.canonicalize().unwrap_or(path);
                    if seen.insert(key) {
                        total += 1;
                    }
                }
            }
        }
    }
    total
}

#[derive(Clone)]
struct PendingPiCall {
    tool_name: String,
    started_ms: i64,
    input: Option<RawBlob>,
    summary: String,
    mcp_server: Option<String>,
    mcp_tool: Option<String>,
    scope: ProjectScope,
    cwd: Option<String>,
}

#[derive(Default)]
struct PiFileState {
    valid_pi_session: bool,
    session_id: Option<String>,
    cwd: Option<String>,
    scope: ProjectScope,
    header_ts_ms: Option<i64>,
    parent_session: Option<String>,
    model: Option<String>,
    provider: Option<String>,
    thinking_level: Option<String>,
    session_name: Option<String>,
    pending_calls: HashMap<String, PendingPiCall>,
}

#[derive(Default)]
pub struct PiParser {
    files: HashMap<PathBuf, PiFileState>,
}

impl PiParser {
    pub fn new() -> Self {
        Self::default()
    }

    fn prime_header_line(&mut self, file: &Path, line: &[u8]) {
        let Ok(doc) = serde_json::from_slice::<Value>(line) else {
            return;
        };
        if matches!(
            doc.get("type").and_then(Value::as_str),
            Some("session" | "model_change" | "thinking_level_change" | "session_info")
        ) {
            let _ = self.process_line(file, line, false);
        }
    }

    fn process_line(&mut self, file: &Path, line: &[u8], emit: bool) -> Vec<NewEvent> {
        let Ok(doc) = serde_json::from_slice::<Value>(line) else {
            return Vec::new();
        };
        let Some(entry_type) = doc.get("type").and_then(Value::as_str) else {
            return Vec::new();
        };

        let state = self.files.entry(file.to_path_buf()).or_default();

        match entry_type {
            "session" => {
                if let Some(id) = doc
                    .get("id")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                {
                    state.valid_pi_session = true;
                    state.session_id = Some(id.to_string());
                }
                if let Some(ts) = doc
                    .get("timestamp")
                    .and_then(Value::as_str)
                    .and_then(parse_rfc3339_ms)
                {
                    state.header_ts_ms = Some(ts);
                }
                if let Some(parent) = doc
                    .get("parentSession")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                {
                    state.parent_session = Some(parent.to_string());
                }
                if let Some(cwd) = doc
                    .get("cwd")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                {
                    state.cwd = Some(cwd.to_string());
                    state.scope = resolve_header_scope(cwd);
                }
                Vec::new()
            }
            "model_change" => {
                if let Some(provider) = doc
                    .get("provider")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                {
                    state.provider = Some(provider.to_string());
                }
                if let Some(model) = doc
                    .get("modelId")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                {
                    state.model = Some(model.to_string());
                }
                Vec::new()
            }
            "thinking_level_change" => {
                if let Some(level) = doc
                    .get("thinkingLevel")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                {
                    state.thinking_level = Some(level.to_string());
                }
                Vec::new()
            }
            "session_info" => {
                state.session_name = doc
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                Vec::new()
            }
            "message" => {
                let Some(message) = doc.get("message") else {
                    return Vec::new();
                };
                let Some(role) = message.get("role").and_then(Value::as_str) else {
                    return Vec::new();
                };
                if matches!(
                    role,
                    "assistant" | "toolResult" | "bashExecution" | "user" | "system"
                ) {
                    state.valid_pi_session = true;
                }
                if !state.valid_pi_session {
                    return Vec::new();
                }

                let entry_id = doc.get("id").and_then(Value::as_str).unwrap_or("");
                let entry_ts_ms = doc
                    .get("timestamp")
                    .and_then(Value::as_str)
                    .and_then(parse_rfc3339_ms);
                let msg_ts_ms = extract_msg_timestamp_ms(message)
                    .or(entry_ts_ms)
                    .unwrap_or_else(now_ms);

                // Cross-file `/fork` & `--fork` replay guard:
                // Copied ancestor entries keep their original `entry.timestamp < header.timestamp`.
                // Prime state from them without emitting duplicate historical events!
                let is_fork_ancestor = state.parent_session.is_some()
                    && state
                        .header_ts_ms
                        .is_some_and(|cutoff| entry_ts_ms.unwrap_or(msg_ts_ms) < cutoff);
                let should_emit = emit && !is_fork_ancestor;

                let session_id = state
                    .session_id
                    .clone()
                    .or_else(|| file.file_stem().map(|s| s.to_string_lossy().into_owned()));

                match role {
                    "assistant" => handle_assistant_message(
                        state,
                        message,
                        entry_id,
                        msg_ts_ms,
                        session_id,
                        should_emit,
                    ),
                    "toolResult" => handle_tool_result_message(
                        state,
                        message,
                        entry_id,
                        msg_ts_ms,
                        session_id,
                        should_emit,
                    ),
                    "bashExecution" => {
                        if !should_emit {
                            return Vec::new();
                        }
                        handle_bash_execution_message(
                            state, message, entry_id, msg_ts_ms, session_id,
                        )
                    }
                    _ => Vec::new(),
                }
            }
            _ => Vec::new(),
        }
    }
}

impl SessionParser for PiParser {
    fn is_session_file(&self, path: &Path) -> bool {
        path.extension().and_then(|e| e.to_str()) == Some("jsonl")
    }

    fn should_descend(&self, dir: &Path, depth: usize) -> bool {
        if depth >= 2 {
            return false;
        }
        !dir.file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.starts_with('.'))
    }

    fn needs_head_prime_on_resume(&self) -> bool {
        true
    }

    fn needs_tail_prime(&self) -> bool {
        true
    }

    fn prime_line(&mut self, file: &Path, line: &[u8]) {
        self.prime_header_line(file, line);
    }

    fn prime_tail_line(&mut self, file: &Path, line: &[u8]) {
        let _ = self.process_line(file, line, false);
    }

    fn restore_meta(&mut self, file: &Path, session_id: Option<String>, cwd: Option<String>) {
        let state = self.files.entry(file.to_path_buf()).or_default();
        if let Some(id) = session_id {
            state.session_id = Some(id);
            state.valid_pi_session = true;
        }
        if let Some(c) = cwd {
            state.scope = resolve_header_scope(&c);
            state.cwd = Some(c);
        }
    }

    fn current_meta(&self, file: &Path) -> (Option<String>, Option<String>) {
        self.files
            .get(file)
            .map(|s| (s.session_id.clone(), s.cwd.clone()))
            .unwrap_or((None, None))
    }

    fn evict(&mut self, file: &Path) {
        self.files.remove(file);
    }

    fn parse_line(&mut self, file: &Path, line: &[u8]) -> Vec<NewEvent> {
        self.process_line(file, line, true)
    }
}

fn handle_assistant_message(
    state: &mut PiFileState,
    message: &Value,
    entry_id: &str,
    msg_ts_ms: i64,
    session_id: Option<String>,
    emit: bool,
) -> Vec<NewEvent> {
    if let Some(model) = message
        .get("model")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        state.model = Some(model.to_string());
    }
    if let Some(provider) = message
        .get("provider")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        state.provider = Some(provider.to_string());
    }
    if let Some(level) = message
        .get("thinkingLevel")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        state.thinking_level = Some(level.to_string());
    }

    let Some(content) = message.get("content").and_then(Value::as_array) else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for (idx, block) in content.iter().enumerate() {
        if block.get("type").and_then(Value::as_str) != Some("toolCall") {
            continue;
        }
        let tool_name = block
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("unknown_tool")
            .to_string();
        let call_id = block
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| {
                if entry_id.is_empty() {
                    format!("pi:{msg_ts_ms}:{idx}")
                } else {
                    format!("pi:{entry_id}:{idx}")
                }
            });
        let args = block.get("arguments").unwrap_or(&Value::Null);

        let (input_blob, hint) = format_pi_tool_input(&tool_name, args);
        let summary = if hint.is_empty() {
            tool_name.clone()
        } else {
            format!("{tool_name}: {hint}")
        };
        let (mcp_server, mcp_tool) = extract_mcp_identity(&tool_name, Some(args), None);
        let (call_scope, effective_cwd) = resolve_call_scope(state, Some(args));
        let project_id = call_scope.primary_id();

        if state.pending_calls.len() >= MAX_PENDING_CALLS_PER_FILE {
            // Evict the oldest pending entry to stay strictly bounded in RAM.
            if let Some(oldest_key) = state
                .pending_calls
                .iter()
                .min_by_key(|(_, v)| v.started_ms)
                .map(|(k, _)| k.clone())
            {
                state.pending_calls.remove(&oldest_key);
            }
        }
        state.pending_calls.insert(
            call_id.clone(),
            PendingPiCall {
                tool_name: tool_name.clone(),
                started_ms: msg_ts_ms,
                input: input_blob.clone(),
                summary: summary.clone(),
                mcp_server: mcp_server.clone(),
                mcp_tool: mcp_tool.clone(),
                scope: call_scope,
                cwd: effective_cwd.clone(),
            },
        );

        if emit {
            let meta = build_pi_metadata(
                state,
                effective_cwd.as_deref(),
                mcp_server.as_deref(),
                mcp_tool.as_deref(),
                None,
                None,
                false,
            );
            out.push(NewEvent {
                ts_ms: msg_ts_ms,
                project_id,
                source_kind: SourceKind::Agent,
                source_name: "pi".into(),
                session_id: session_id.clone(),
                call_id: Some(call_id),
                parent_call_id: None,
                event_kind: EventKind::ToolCall,
                tool_name: Some(tool_name),
                host_status: Some(HostStatus::Running),
                tool_error: None,
                exit_code: None,
                duration_ms: None,
                severity: None,
                summary: sanitize_summary(&summary),
                input: input_blob,
                output: None,
                metadata: Some(meta),
            });
        }
    }
    out
}

fn handle_tool_result_message(
    state: &mut PiFileState,
    message: &Value,
    entry_id: &str,
    msg_ts_ms: i64,
    session_id: Option<String>,
    emit: bool,
) -> Vec<NewEvent> {
    let call_id = message
        .get("toolCallId")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            if entry_id.is_empty() {
                format!("pi-res:{msg_ts_ms}")
            } else {
                format!("pi-res:{entry_id}")
            }
        });

    let pending = state.pending_calls.remove(&call_id);
    if !emit {
        return Vec::new();
    }

    let tool_name = message
        .get("toolName")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| pending.as_ref().map(|p| p.tool_name.clone()))
        .unwrap_or_else(|| "unknown_tool".to_string());

    let is_error = message
        .get("isError")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    // Preserve raw presence of `durationMs` BEFORE timestamp fallback!
    // `pi-agent-core` omits `durationMs` ONLY on immediate `prepareToolCall` exits
    // (including `beforeToolCall` `{ block: true }`), whereas every executed tool
    // (including OS `EACCES` errors) always sets `durationMs`.
    let raw_duration_ms = extract_duration_ms(message.get("durationMs"));
    let duration_ms = raw_duration_ms.or_else(|| {
        pending
            .as_ref()
            .map(|p| msg_ts_ms.saturating_sub(p.started_ms))
            .filter(|&d| (0..=3_600_000).contains(&d))
    });

    let details = message.get("details");
    let output_text = extract_pi_content_text(message.get("content"));

    let (host_status, tool_error, exit_code, status_tag) = classify_pi_tool_result(
        &tool_name,
        is_error,
        raw_duration_ms.is_none(),
        false,
        &output_text,
    );

    // Upgrade `edit` input blob from synthesized proposed diff to Pi's real file-numbered
    // unified patch (`details.patch`) on completion, while preserving proposed diff on error.
    let input_blob = if tool_name == "edit" && !is_error {
        extract_edit_result_diff(details).or_else(|| pending.as_ref().and_then(|p| p.input.clone()))
    } else {
        pending.as_ref().and_then(|p| p.input.clone())
    };

    let (parsed_mcp_server, parsed_mcp_tool) = extract_mcp_identity(&tool_name, None, details);
    let mcp_server =
        parsed_mcp_server.or_else(|| pending.as_ref().and_then(|p| p.mcp_server.clone()));
    let mcp_tool = parsed_mcp_tool.or_else(|| pending.as_ref().and_then(|p| p.mcp_tool.clone()));

    let full_output_path = details
        .and_then(|d| d.get("fullOutputPath"))
        .and_then(Value::as_str);
    let first_changed_line = details
        .and_then(|d| d.get("firstChangedLine"))
        .and_then(Value::as_i64);

    let output_blob = if !output_text.is_empty() {
        let is_mcp = mcp_server.is_some();
        let trimmed = output_text.trim_start();
        let kind = if is_mcp && (trimmed.starts_with('{') || trimmed.starts_with('[')) {
            BlobKind::Json
        } else {
            BlobKind::Output
        };
        Some(RawBlob::new(kind, output_text))
    } else {
        None
    };

    let base_summary = pending
        .as_ref()
        .map(|p| p.summary.clone())
        .unwrap_or_else(|| tool_name.clone());
    let summary = append_terminal_suffix(&base_summary, exit_code, status_tag);

    let effective_scope = pending
        .as_ref()
        .map(|p| p.scope.clone())
        .filter(|s| !s.ids.is_empty())
        .unwrap_or_else(|| state.scope.clone());
    let effective_cwd = pending.as_ref().and_then(|p| p.cwd.clone()).or_else(|| {
        if !state.scope.ids.is_empty() {
            state.cwd.clone()
        } else {
            None
        }
    });
    let project_id = effective_scope.primary_id();

    let ts_ms = pending.as_ref().map(|p| p.started_ms).unwrap_or(msg_ts_ms);
    let meta = build_pi_metadata(
        state,
        effective_cwd.as_deref(),
        mcp_server.as_deref(),
        mcp_tool.as_deref(),
        full_output_path,
        first_changed_line,
        false,
    );

    let mut out = vec![NewEvent {
        ts_ms,
        project_id: project_id.clone(),
        source_kind: SourceKind::Agent,
        source_name: "pi".into(),
        session_id: session_id.clone(),
        call_id: Some(call_id.clone()),
        parent_call_id: None,
        event_kind: EventKind::ToolCall,
        tool_name: Some(tool_name),
        host_status: Some(host_status),
        tool_error,
        exit_code,
        duration_ms,
        severity: None,
        summary: sanitize_summary(&summary),
        input: input_blob,
        output: output_blob,
        metadata: Some(meta),
    }];

    // Unpack `nestedCalls.calls[]` (e.g., `codemode` QuickJS nested tool calls).
    if let Some(nested_arr) = message
        .get("nestedCalls")
        .and_then(|nc| nc.get("calls"))
        .and_then(Value::as_array)
        && !nested_arr.is_empty()
    {
        let details_by_id = index_codemode_detail_calls(details);
        for (idx, nested) in nested_arr
            .iter()
            .take(MAX_NESTED_CALLS_PER_RESULT)
            .enumerate()
        {
            if let Some(child) = build_nested_call_event(
                state,
                nested,
                idx,
                &call_id,
                msg_ts_ms,
                &session_id,
                &effective_scope,
                effective_cwd.as_deref(),
                &details_by_id,
            ) {
                out.push(child);
            }
        }
    }

    out
}

#[allow(clippy::too_many_arguments)]
fn build_nested_call_event(
    state: &PiFileState,
    nested: &Value,
    idx: usize,
    parent_call_id: &str,
    ts_ms: i64,
    session_id: &Option<String>,
    parent_scope: &ProjectScope,
    parent_cwd: Option<&str>,
    details_by_id: &HashMap<String, (&str, Option<i64>)>,
) -> Option<NewEvent> {
    let tool_name = nested
        .get("name")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())?
        .to_string();
    let nested_id = nested
        .get("id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("{parent_call_id}/{}", idx + 1));

    let args = nested.get("arguments");
    let (input_blob, hint) = if let Some(a) = args {
        format_pi_tool_input(&tool_name, a)
    } else if let Some(omitted) = nested.get("argumentsBytes").and_then(Value::as_u64) {
        (
            Some(RawBlob::new(
                BlobKind::Json,
                serde_json::json!({ "omitted_bytes": omitted }).to_string(),
            )),
            String::new(),
        )
    } else {
        (None, String::new())
    };

    let (mcp_server, mcp_tool) = extract_mcp_identity(&tool_name, args, None);
    let raw_status = nested.get("status").and_then(Value::as_str).unwrap_or("ok");
    let detail_override = details_by_id.get(&nested_id).copied();
    let effective_status = if detail_override.is_some_and(|(s, _)| s == "cancelled") {
        "cancelled"
    } else {
        raw_status
    };

    let duration_ms = extract_duration_ms(nested.get("durationMs"))
        .or_else(|| detail_override.and_then(|(_, d)| d));
    let err_text = nested.get("error").and_then(Value::as_str).unwrap_or("");
    let is_shell = matches!(tool_name.as_str(), "bash" | "powershell");

    let (host_status, tool_error, exit_code, status_tag) = match effective_status {
        "ok" => (
            HostStatus::Completed,
            Some(false),
            if is_shell { Some(0) } else { None },
            None,
        ),
        "cancelled" => (HostStatus::Cancelled, Some(true), None, Some("cancelled")),
        "unfinished" => (HostStatus::Incomplete, Some(true), None, Some("incomplete")),
        _ => classify_pi_tool_result(&tool_name, true, duration_ms.is_none(), true, err_text),
    };

    let output_blob = if !err_text.is_empty() {
        Some(RawBlob::new(BlobKind::Output, err_text.to_string()))
    } else {
        None
    };

    let base = if hint.is_empty() {
        format!("[nested] {tool_name}")
    } else {
        format!("[nested] {tool_name}: {hint}")
    };
    let summary = append_terminal_suffix(&base, exit_code, status_tag);

    let (call_scope, call_cwd) = if !parent_scope.ids.is_empty() {
        (parent_scope.clone(), parent_cwd.map(str::to_string))
    } else {
        resolve_call_scope(state, args)
    };

    let meta = build_pi_metadata(
        state,
        call_cwd.as_deref(),
        mcp_server.as_deref(),
        mcp_tool.as_deref(),
        None,
        None,
        true,
    );

    Some(NewEvent {
        ts_ms,
        project_id: call_scope.primary_id(),
        source_kind: SourceKind::Agent,
        source_name: "pi".into(),
        session_id: session_id.clone(),
        call_id: Some(nested_id),
        parent_call_id: Some(parent_call_id.to_string()),
        event_kind: EventKind::ToolCall,
        tool_name: Some(tool_name),
        host_status: Some(host_status),
        tool_error,
        exit_code,
        duration_ms,
        severity: None,
        summary: sanitize_summary(&summary),
        input: input_blob,
        output: output_blob,
        metadata: Some(meta),
    })
}

fn index_codemode_detail_calls(details: Option<&Value>) -> HashMap<String, (&str, Option<i64>)> {
    let mut map = HashMap::new();
    let Some(calls) = details
        .and_then(|d| d.get("calls"))
        .and_then(Value::as_array)
    else {
        return map;
    };
    for c in calls {
        if let Some(id) = c.get("id").and_then(Value::as_str)
            && let Some(status) = c.get("status").and_then(Value::as_str)
        {
            let dur = extract_duration_ms(c.get("durationMs"));
            map.insert(id.to_string(), (status, dur));
        }
    }
    map
}

fn handle_bash_execution_message(
    state: &PiFileState,
    message: &Value,
    entry_id: &str,
    msg_ts_ms: i64,
    session_id: Option<String>,
) -> Vec<NewEvent> {
    let command = message
        .get("command")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    if command.is_empty() {
        return Vec::new();
    }
    let output = message.get("output").and_then(Value::as_str).unwrap_or("");
    let exit_code = message
        .get("exitCode")
        .and_then(Value::as_i64)
        .map(|n| n as i32);
    let cancelled = message
        .get("cancelled")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let truncated = message
        .get("truncated")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let exclude_from_context = message
        .get("excludeFromContext")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let full_output_path = message.get("fullOutputPath").and_then(Value::as_str);

    let (host_status, tool_error, status_tag) = if cancelled {
        (HostStatus::Cancelled, Some(true), Some("cancelled"))
    } else if exit_code.is_some_and(|c| c != 0) {
        (HostStatus::Completed, Some(true), None)
    } else {
        (HostStatus::Completed, Some(false), None)
    };

    let prefix = if exclude_from_context {
        "bash (!!)"
    } else {
        "bash (!)"
    };
    let base = format!("{prefix}: {}", first_nonempty_line(command));
    let summary = append_terminal_suffix(&base, exit_code, status_tag);

    let call_id = if entry_id.is_empty() {
        format!("pi-bash:{msg_ts_ms}")
    } else {
        format!("pi-bash:{entry_id}")
    };

    let mut meta = build_pi_metadata(
        state,
        state.cwd.as_deref(),
        None,
        None,
        full_output_path,
        None,
        false,
    );
    if let Some(obj) = meta.as_object_mut() {
        obj.insert("user_bash".into(), Value::Bool(true));
        obj.insert(
            "exclude_from_context".into(),
            Value::Bool(exclude_from_context),
        );
        if truncated {
            obj.insert("truncated".into(), Value::Bool(true));
        }
    }

    vec![NewEvent {
        ts_ms: msg_ts_ms,
        project_id: state.scope.primary_id(),
        source_kind: SourceKind::Agent,
        source_name: "pi".into(),
        session_id,
        call_id: Some(call_id),
        parent_call_id: None,
        event_kind: EventKind::ToolCall,
        tool_name: Some("bash".into()),
        host_status: Some(host_status),
        tool_error,
        exit_code,
        duration_ms: None,
        severity: None,
        summary: sanitize_summary(&summary),
        input: Some(RawBlob::new(BlobKind::Command, command.to_string())),
        output: (!output.is_empty()).then(|| RawBlob::new(BlobKind::Output, output.to_string())),
        metadata: Some(meta),
    }]
}

fn build_pi_metadata(
    state: &PiFileState,
    cwd: Option<&str>,
    mcp_server: Option<&str>,
    mcp_tool: Option<&str>,
    full_output_path: Option<&str>,
    first_changed_line: Option<i64>,
    nested: bool,
) -> Value {
    let mut map = serde_json::Map::new();
    map.insert("transport".into(), Value::String("pi-jsonl".into()));
    map.insert("surface".into(), Value::String("pi".into()));
    if let Some(c) = cwd {
        map.insert("cwd".into(), Value::String(c.to_string()));
    }
    if let Some(m) = &state.model {
        map.insert("model".into(), Value::String(m.clone()));
    }
    if let Some(p) = &state.provider {
        map.insert("provider".into(), Value::String(p.clone()));
    }
    if let Some(t) = &state.thinking_level {
        map.insert("thinking_level".into(), Value::String(t.clone()));
    }
    if let Some(n) = &state.session_name {
        map.insert("session_name".into(), Value::String(n.clone()));
    }
    if let Some(ps) = &state.parent_session {
        map.insert("parent_session".into(), Value::String(ps.clone()));
    }
    if let Some(wt) = &state.scope.worktree_name {
        map.insert("worktree".into(), Value::String(wt.clone()));
    }
    if let Some(s) = mcp_server {
        map.insert("mcp_server".into(), Value::String(s.to_string()));
    }
    if let Some(t) = mcp_tool {
        map.insert("mcp_tool".into(), Value::String(t.to_string()));
    }
    if let Some(fop) = full_output_path {
        map.insert("full_output_path".into(), Value::String(fop.to_string()));
    }
    if let Some(line) = first_changed_line {
        map.insert("first_changed_line".into(), Value::Number(line.into()));
    }
    if nested {
        map.insert("nested".into(), Value::Bool(true));
    }
    Value::Object(map)
}

fn classify_pi_tool_result(
    tool_name: &str,
    is_error: bool,
    duration_absent: bool,
    is_nested: bool,
    output_text: &str,
) -> (HostStatus, Option<bool>, Option<i32>, Option<&'static str>) {
    let is_shell = matches!(tool_name, "bash" | "powershell");
    let is_codemode = tool_name == "codemode";

    if !is_error {
        let exit_code = if is_shell { Some(0) } else { None };
        return (HostStatus::Completed, Some(false), exit_code, None);
    }

    let trimmed = output_text.trim();
    let last_line = trailing_nonempty_line(trimmed);
    // Only inspect the final `Script error:\n` block emitted by `codemode/execute.js:557`
    // so earlier script stdout (`console.log(...)`) cannot spoof Timeout or Cancelled.
    let codemode_err_tail = is_codemode
        .then(|| {
            output_text
                .rsplit_once("Script error:\n")
                .map(|(_, tail)| tail.trim_start())
        })
        .flatten();

    // 1. Aborted / Cancelled
    if trimmed == "Operation aborted"
        || (is_shell && last_line == "Command aborted")
        || codemode_err_tail.is_some_and(|t| t.starts_with("Script aborted:"))
    {
        return (HostStatus::Cancelled, Some(true), None, Some("cancelled"));
    }

    // 2. Timeout (including bash background-process shell exit code reporting)
    if is_shell && last_line.starts_with("Command timed out after ") {
        let exit_code = parse_timeout_shell_exit_code(last_line);
        return (HostStatus::Timeout, Some(true), exit_code, Some("timeout"));
    }
    if codemode_err_tail.is_some_and(|t| t.starts_with("Script timed out:")) {
        return (HostStatus::Timeout, Some(true), None, Some("timeout"));
    }

    // 3. Shell nonzero exit code MUST run before `Denied`: a `"Command exited with code N"`
    // footer proves a real shell process executed and exited (never blocked in `beforeToolCall`),
    // even if the command's own stdout started with `"Blocked..."` or `"Denied..."`.
    if is_shell
        && let Some(code) = parse_trailing_exit_code(last_line)
        && code != 0
    {
        return (HostStatus::Completed, Some(true), Some(code), None);
    }

    // 4. Pre-execution block / denial (`beforeToolCall` `{ block: true }`).
    // - Top-level calls omit `durationMs` in `prepareToolCall` (structural proof), while exact
    //   Pi framework sentinels (`"Tool execution was blocked"`, `"Extension failed, blocking execution:..."`)
    //   are always unambiguous.
    // - Nested calls (`NestedCallRecorder`) ALWAYS stamp `durationMs` (including 3s+ interactive
    //   user prompts), so use a strict semantic matcher (`is_nested_pi_blocked_text`) with no
    //   fragile timing cliff, keeping OS `EACCES` and HTTP/MCP `"Not allowed"` strictly `Failed`.
    let is_denied = if is_nested {
        is_nested_pi_blocked_text(trimmed)
    } else {
        let lower = trimmed.to_ascii_lowercase();
        let is_framework_block = lower == "tool execution was blocked"
            || lower.starts_with("extension failed, blocking execution:");
        (is_framework_block || duration_absent) && is_pi_blocked_text(trimmed)
    };
    if is_denied {
        return (HostStatus::Denied, Some(true), None, Some("denied"));
    }

    // 5. General failure
    (HostStatus::Failed, Some(true), None, None)
}

fn trailing_nonempty_line(s: &str) -> &str {
    s.lines()
        .rev()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("")
}

fn parse_trailing_exit_code(last_line: &str) -> Option<i32> {
    let rest = last_line.strip_prefix("Command exited with code ")?;
    rest.trim().parse::<i32>().ok()
}

fn parse_timeout_shell_exit_code(last_line: &str) -> Option<i32> {
    let idx = last_line.find("The shell exited with code ")?;
    let rest = &last_line[idx + "The shell exited with code ".len()..];
    let token = rest.split_whitespace().next()?;
    token.parse::<i32>().ok()
}

/// Strict semantic matcher for nested `codemode` `beforeToolCall` blocks, where
/// `NestedCallRecorder` always stamps `durationMs` (from 0ms policy hooks to 3s+
/// interactive user prompts). Matches only unambiguous Pi framework/policy/user
/// denial phrases — never bare `"Not allowed"`, `"Blocked"`, or OS `EACCES`.
fn is_nested_pi_blocked_text(text: &str) -> bool {
    if text.is_empty()
        || (text.starts_with("Tool ") && text.ends_with(" not found"))
        || text.starts_with("Validation failed for tool ")
        || text.starts_with("Invalid arguments")
    {
        return false;
    }
    let lower = text.to_ascii_lowercase();
    lower == "tool execution was blocked"
        || lower.starts_with("extension failed, blocking execution:")
        || lower.starts_with("user denied")
        || lower.starts_with("user rejected")
        || lower.starts_with("user declined")
        || lower.starts_with("permission denied by user")
        || lower.starts_with("policy denied")
        || lower.starts_with("policy blocked")
        || lower.contains("denied by user")
        || lower.contains("rejected by user")
        || lower.contains("permission denied by user")
        || lower.contains("blocked by policy")
        || lower.contains("blocked by hook")
        || lower.contains("blocked by safety")
        || lower.contains("blocked by permission")
        || lower.contains("blocked by guard")
        || lower.contains("doesn't want to proceed")
}

/// Match explicit Pi `beforeToolCall` block/denial messages.
/// Only invoked for top-level calls when `isError == true` AND `durationMs` is absent
/// (or exact Pi framework sentinel text matched).
fn is_pi_blocked_text(text: &str) -> bool {
    if text.is_empty() {
        return false;
    }
    // Reject known non-denial `prepareToolCall` immediate errors first.
    if (text.starts_with("Tool ") && text.ends_with(" not found"))
        || text.starts_with("Validation failed for tool ")
        || text.starts_with("Invalid arguments")
    {
        return false;
    }
    let lower = text.to_ascii_lowercase();
    lower == "tool execution was blocked"
        || lower.starts_with("extension failed, blocking execution:")
        || lower.starts_with("blocked")
        || lower.starts_with("denied")
        || lower.starts_with("permission denied by")
        || lower.starts_with("user denied")
        || lower.starts_with("user rejected")
        || lower.starts_with("rejected by")
        || lower.starts_with("disallowed")
        || lower.starts_with("not allowed")
        || lower.starts_with("policy denied")
        || lower.starts_with("policy blocked")
        || lower.contains("blocked by")
        || lower.contains("denied by user")
        || lower.contains("rejected by user")
        || lower.contains("permission denied by user")
        || lower.contains("user declined")
        || lower.contains("doesn't want to proceed")
}

fn format_pi_tool_input(tool_name: &str, args: &Value) -> (Option<RawBlob>, String) {
    match tool_name {
        "bash" | "powershell" => {
            if let Some(cmd) = args.get("command").and_then(Value::as_str) {
                let hint = first_nonempty_line(cmd).to_string();
                return (Some(RawBlob::new(BlobKind::Command, cmd.to_string())), hint);
            }
        }
        "edit" => {
            let path = args.get("path").and_then(Value::as_str).unwrap_or("");
            let pairs = extract_pi_edit_pairs(args);
            if !pairs.is_empty() {
                let diff = synthesize_multi_edit_diff(path, &pairs);
                return (Some(RawBlob::new(BlobKind::Diff, diff)), short_path(path));
            }
            if !path.is_empty() {
                return (pretty_json_blob(args), short_path(path));
            }
        }
        "write" => {
            let path = args.get("path").and_then(Value::as_str).unwrap_or("");
            if let Some(content) = args.get("content").and_then(Value::as_str) {
                let diff = synthesize_write_diff(path, content);
                return (Some(RawBlob::new(BlobKind::Diff, diff)), short_path(path));
            }
            if !path.is_empty() {
                return (pretty_json_blob(args), short_path(path));
            }
        }
        "read" => {
            let path = args.get("path").and_then(Value::as_str).unwrap_or("");
            let mut hint = short_path(path);
            if let Some(offset) = args.get("offset").and_then(Value::as_i64) {
                if let Some(limit) = args.get("limit").and_then(Value::as_i64) {
                    hint.push_str(&format!(" ({offset}..{})", offset + limit));
                } else {
                    hint.push_str(&format!(" (+{offset})"));
                }
            }
            return (pretty_json_blob(args), hint);
        }
        "grep" | "find" => {
            let pattern = args.get("pattern").and_then(Value::as_str).unwrap_or("");
            let path = args
                .get("path")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty() && *s != ".");
            let hint = match (pattern.is_empty(), path) {
                (false, Some(p)) => format!("{pattern} in {}", short_path(p)),
                (false, None) => pattern.to_string(),
                (true, Some(p)) => short_path(p),
                (true, None) => String::new(),
            };
            return (pretty_json_blob(args), hint);
        }
        "ls" => {
            let path = args.get("path").and_then(Value::as_str).unwrap_or(".");
            return (pretty_json_blob(args), short_path(path));
        }
        "codemode" => {
            if let Some(code) = args.get("code").and_then(Value::as_str) {
                let hint = first_code_line(code).to_string();
                return (
                    Some(RawBlob::new(BlobKind::Command, code.to_string())),
                    hint,
                );
            }
        }
        "tool_search" => {
            let query = args.get("query").and_then(Value::as_str).unwrap_or("");
            return (pretty_json_blob(args), query.to_string());
        }
        "list_mcp_resources" | "list_mcp_resource_templates" | "read_mcp_resource" => {
            let server = args.get("server").and_then(Value::as_str).unwrap_or("");
            let uri = args.get("uri").and_then(Value::as_str).unwrap_or("");
            let hint = match (server.is_empty(), uri.is_empty()) {
                (false, false) => format!("{server} {uri}"),
                (false, true) => server.to_string(),
                (true, false) => uri.to_string(),
                (true, true) => String::new(),
            };
            return (pretty_json_blob(args), hint);
        }
        _ => {}
    }

    let hint = extract_generic_hint(args);
    (pretty_json_blob(args), hint)
}

/// Extract `(oldText, newText)` replacement pairs matching all 4 forms accepted by
/// Pi's `edit.js` (`prepareEditArguments`):
/// 1. `edits: [{ oldText, newText }, ...]`
/// 2. `edits: "[{\"oldText\":...,\"newText\":...}]"` (JSON string quirk)
/// 3. `edits: { oldText, newText }` (single object quirk)
/// 4. Legacy top-level `{ oldText, newText }`
fn extract_pi_edit_pairs(args: &Value) -> Vec<(String, String)> {
    let mut pairs = Vec::new();
    let mut push_one = |val: &Value| {
        if let Some(old_t) = val.get("oldText").and_then(Value::as_str)
            && let Some(new_t) = val.get("newText").and_then(Value::as_str)
        {
            pairs.push((old_t.to_string(), new_t.to_string()));
        }
    };

    if let Some(edits) = args.get("edits") {
        match edits {
            Value::Array(arr) => {
                for item in arr {
                    push_one(item);
                }
            }
            Value::Object(_) => push_one(edits),
            Value::String(s) => {
                if let Ok(parsed) = serde_json::from_str::<Value>(s) {
                    match &parsed {
                        Value::Array(arr) => {
                            for item in arr {
                                push_one(item);
                            }
                        }
                        Value::Object(_) => push_one(&parsed),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    push_one(args);
    pairs
}

fn extract_edit_result_diff(details: Option<&Value>) -> Option<RawBlob> {
    let d = details?;
    if let Some(patch) = d
        .get("patch")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
    {
        return Some(RawBlob::new(BlobKind::Diff, patch.to_string()));
    }
    if let Some(diff) = d
        .get("diff")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
    {
        return Some(RawBlob::new(BlobKind::Diff, diff.to_string()));
    }
    None
}

fn synthesize_multi_edit_diff(path: &str, pairs: &[(String, String)]) -> String {
    let target = if path.is_empty() { "file" } else { path };
    let mut out = format!("--- a/{target}\n+++ b/{target}\n");
    for (old_s, new_s) in pairs {
        let old_lines: Vec<&str> = old_s.lines().collect();
        let new_lines: Vec<&str> = new_s.lines().collect();
        out.push_str(&format!(
            "@@ -1,{} +1,{} @@\n",
            old_lines.len().max(1),
            new_lines.len().max(1)
        ));
        for line in old_lines {
            out.push('-');
            out.push_str(line);
            out.push('\n');
        }
        for line in new_lines {
            out.push('+');
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

fn synthesize_write_diff(path: &str, content: &str) -> String {
    let target = if path.is_empty() { "file" } else { path };
    let lines: Vec<&str> = content.lines().collect();
    let mut out = format!(
        "--- /dev/null\n+++ b/{target}\n@@ -0,0 +1,{} @@\n",
        lines.len()
    );
    for line in lines {
        out.push('+');
        out.push_str(line);
        out.push('\n');
    }
    out
}

fn extract_pi_content_text(content: Option<&Value>) -> String {
    match content {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(items)) => {
            let mut parts = Vec::new();
            for item in items {
                match item.get("type").and_then(Value::as_str) {
                    Some("text") => {
                        if let Some(t) = item.get("text").and_then(Value::as_str)
                            && !t.is_empty()
                        {
                            parts.push(t.to_string());
                        }
                    }
                    Some("image") => {
                        let mime = item
                            .get("mimeType")
                            .and_then(Value::as_str)
                            .unwrap_or("image");
                        parts.push(format!("[image: {mime}]"));
                    }
                    _ => {}
                }
            }
            parts.join("\n")
        }
        _ => String::new(),
    }
}

fn extract_mcp_identity(
    tool_name: &str,
    args: Option<&Value>,
    details: Option<&Value>,
) -> (Option<String>, Option<String>) {
    // Prefer exact unmangled server/tool names from Pi's MCP `toolResult.details`.
    if let Some(d) = details
        && let Some(srv) = d
            .get("server")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
    {
        let tool = d
            .get("tool")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        return (Some(srv.to_string()), tool);
    }

    if let Some(rest) = tool_name.strip_prefix("mcp__")
        && let Some((ns, tool)) = rest.split_once("__")
        && !ns.is_empty()
        && !tool.is_empty()
    {
        return (Some(ns.to_string()), Some(tool.to_string()));
    }

    if matches!(
        tool_name,
        "list_mcp_resources" | "list_mcp_resource_templates" | "read_mcp_resource"
    ) {
        let srv = args
            .and_then(|a| a.get("server"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        return (srv, Some(tool_name.to_string()));
    }

    (None, None)
}

fn resolve_header_scope(cwd: &str) -> ProjectScope {
    let trimmed = cwd.trim();
    if trimmed.is_empty() {
        return ProjectScope::default();
    }
    let p = Path::new(trimmed);
    if is_generic_header_dir(p) {
        return ProjectScope::default();
    }
    ProjectScope::from_cwd(p)
}

fn is_generic_header_dir(p: &Path) -> bool {
    if p.parent().is_none() {
        return true;
    }
    if let Ok(home) = platform::home_dir() {
        if p == home && !home.join(".git").exists() {
            return true;
        }
        if p.starts_with(home.join(".pi")) {
            return true;
        }
    }
    false
}

fn is_useful_fallback_dir(p: &Path) -> bool {
    if !p.is_absolute() || p.parent().is_none() {
        return false;
    }
    if is_generic_header_dir(p) {
        return false;
    }
    let s = p.to_string_lossy();
    !matches!(
        s.as_ref(),
        "/tmp" | "/private/tmp" | "/var" | "/etc" | "/usr" | "/bin" | "/System"
    )
}

fn resolve_call_scope(state: &PiFileState, args: Option<&Value>) -> (ProjectScope, Option<String>) {
    if !state.scope.ids.is_empty() {
        return (state.scope.clone(), state.cwd.clone());
    }
    // Fallback: infer project scope from an absolute `path` argument on file tools.
    if let Some(raw_path) = args
        .and_then(|a| a.get("path"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        let p = Path::new(raw_path);
        if p.is_absolute() {
            let dir = if p.is_dir() { Some(p) } else { p.parent() };
            if let Some(d) = dir
                && is_useful_fallback_dir(d)
            {
                return (ProjectScope::from_cwd(d), Some(d.display().to_string()));
            }
        }
    }
    (ProjectScope::default(), state.cwd.clone())
}

fn extract_msg_timestamp_ms(message: &Value) -> Option<i64> {
    let v = message.get("timestamp")?;
    if let Some(n) = v.as_i64() {
        return Some(n);
    }
    if let Some(f) = v.as_f64() {
        return Some(f.round() as i64);
    }
    v.as_str().and_then(parse_rfc3339_ms)
}

fn extract_duration_ms(v: Option<&Value>) -> Option<i64> {
    let v = v?;
    if let Some(n) = v.as_i64() {
        return Some(n.max(0));
    }
    v.as_f64().map(|f| (f.round() as i64).max(0))
}

fn pretty_json_blob(v: &Value) -> Option<RawBlob> {
    if v.is_null() {
        return None;
    }
    if let Some(obj) = v.as_object()
        && obj.is_empty()
    {
        return None;
    }
    serde_json::to_string_pretty(v)
        .ok()
        .map(|s| RawBlob::new(BlobKind::Json, s))
}

fn extract_generic_hint(args: &Value) -> String {
    let Some(obj) = args.as_object() else {
        return String::new();
    };
    for key in [
        "path", "command", "query", "pattern", "url", "name", "action", "uri",
    ] {
        if let Some(val) = obj.get(key).and_then(Value::as_str) {
            let line = first_nonempty_line(val);
            if !line.is_empty() {
                return if key == "path" {
                    short_path(line)
                } else {
                    line.to_string()
                };
            }
        }
    }
    String::new()
}

fn append_terminal_suffix(base: &str, exit_code: Option<i32>, status_tag: Option<&str>) -> String {
    let mut summary = base.to_string();
    if let Some(code) = exit_code.filter(|&c| c != 0) {
        let tag = format!("(exit {code})");
        if !summary.contains(&tag) {
            summary.push(' ');
            summary.push_str(&tag);
        }
    } else if let Some(tag) = status_tag {
        let paren = format!("({tag})");
        if !summary.contains(&paren) {
            summary.push(' ');
            summary.push_str(&paren);
        }
    }
    summary
}

fn first_nonempty_line(s: &str) -> &str {
    s.lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("")
}

fn first_code_line(s: &str) -> &str {
    s.lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.starts_with("// @options:"))
        .or_else(|| first_nonempty_line(s).into())
        .unwrap_or("")
}

fn short_path(path: &str) -> String {
    let trimmed = path.trim();
    if trimmed.is_empty() || trimmed == "." {
        return trimmed.to_string();
    }
    let parts: Vec<&str> = trimmed
        .split(['/', '\\'])
        .filter(|p| !p.is_empty())
        .collect();
    match parts.len() {
        0 => trimmed.to_string(),
        1 => parts[0].to_string(),
        n => format!("{}/{}", parts[n - 2], parts[n - 1]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::Verdict;
    use crate::store::{QueryFilter, Store};

    fn header_line(id: &str, ts: &str, cwd: &str, parent_session: Option<&str>) -> String {
        let mut obj = serde_json::json!({
            "type": "session",
            "version": 3,
            "id": id,
            "timestamp": ts,
            "cwd": cwd,
        });
        if let Some(ps) = parent_session {
            obj["parentSession"] = Value::String(ps.to_string());
        }
        obj.to_string()
    }

    #[test]
    fn parses_all_builtin_tools_and_upgrades_edit_to_native_patch() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("tell-tail");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        let file = tmp.path().join("2026-12-13T10-00-00-000Z_s1.jsonl");

        let mut parser = PiParser::new();
        let store = Store::ephemeral().unwrap();

        let lines = vec![
            header_line("s1", "2026-12-13T10:00:00.000Z", &repo.display().to_string(), None),
            serde_json::json!({
                "type": "model_change",
                "id": "m1",
                "parentId": null,
                "timestamp": "2026-12-13T10:00:00.010Z",
                "provider": "anthropic",
                "modelId": "claude-sonnet-4-6"
            })
            .to_string(),
            serde_json::json!({
                "type": "session_info",
                "id": "si1",
                "parentId": "m1",
                "timestamp": "2026-12-13T10:00:00.020Z",
                "name": "Fix parser bug"
            })
            .to_string(),
            // Assistant issues read, grep, find, ls, write, edit (multi-edit), bash, powershell
            serde_json::json!({
                "type": "message",
                "id": "a1",
                "parentId": "si1",
                "timestamp": "2026-12-13T10:00:01.000Z",
                "message": {
                    "role": "assistant",
                    "provider": "anthropic",
                    "model": "claude-sonnet-4-6",
                    "timestamp": 1765620001000i64,
                    "content": [
                        { "type": "toolCall", "id": "tc_read", "name": "read", "arguments": { "path": "src/main.rs", "offset": 10, "limit": 20 } },
                        { "type": "toolCall", "id": "tc_grep", "name": "grep", "arguments": { "pattern": "PiParser", "path": "src" } },
                        { "type": "toolCall", "id": "tc_find", "name": "find", "arguments": { "pattern": "*.rs" } },
                        { "type": "toolCall", "id": "tc_ls", "name": "ls", "arguments": { "path": "src/ingest" } },
                        { "type": "toolCall", "id": "tc_write", "name": "write", "arguments": { "path": "src/new.rs", "content": "pub fn hi() {}\n" } },
                        { "type": "toolCall", "id": "tc_edit", "name": "edit", "arguments": {
                            "path": "src/lib.rs",
                            "edits": [
                                { "oldText": "old_a", "newText": "new_a" },
                                { "oldText": "old_b", "newText": "new_b" }
                            ]
                        }},
                        { "type": "toolCall", "id": "tc_bash", "name": "bash", "arguments": { "command": "cargo test --lib\necho done" } },
                        { "type": "toolCall", "id": "tc_ps", "name": "powershell", "arguments": { "command": "Get-ChildItem" } }
                    ]
                }
            })
            .to_string(),
        ];

        for l in &lines {
            let evs = parser.parse_line(&file, l.as_bytes());
            if !evs.is_empty() {
                store.ingest_batch(evs).unwrap();
            }
        }

        // All 8 tool calls start as Running with hyphenated repo project_id resolved from header.cwd!
        let running = store.query(&QueryFilter::default()).unwrap();
        assert_eq!(running.len(), 8);
        let expected_pid = ProjectScope::from_cwd(&repo).primary_id();
        assert!(expected_pid.is_some());
        assert!(running.iter().all(|e| e.verdict == Verdict::Running));
        assert!(running.iter().all(|e| e.project_id == expected_pid));

        // Proposed edit diff exists while Running.
        let edit_running = store.find_by_call_id("tc_edit").unwrap().unwrap();
        assert_eq!(edit_running.input.as_ref().unwrap().kind, BlobKind::Diff);
        assert!(
            edit_running
                .input
                .as_ref()
                .unwrap()
                .content
                .contains("-old_a")
        );
        assert!(
            edit_running
                .input
                .as_ref()
                .unwrap()
                .content
                .contains("+new_b")
        );

        // Now deliver terminal results: edit upgrades to native `details.patch`, read has image block,
        // bash succeeds with exit 0, powershell fails with exit 1.
        let native_patch =
            "--- src/lib.rs\n+++ src/lib.rs\n@@ -42,3 +42,3 @@\n ctx\n-old_a\n+new_a\n";
        let results = vec![
            serde_json::json!({
                "type": "message",
                "id": "r_edit",
                "parentId": "a1",
                "timestamp": "2026-12-13T10:00:01.050Z",
                "message": {
                    "role": "toolResult",
                    "toolCallId": "tc_edit",
                    "toolName": "edit",
                    "content": [{ "type": "text", "text": "Successfully replaced 2 block(s) in src/lib.rs." }],
                    "details": { "patch": native_patch, "diff": "+43 new_a", "firstChangedLine": 43 },
                    "isError": false,
                    "durationMs": 14,
                    "timestamp": 1765620001050i64
                }
            })
            .to_string(),
            serde_json::json!({
                "type": "message",
                "id": "r_read",
                "parentId": "r_edit",
                "timestamp": "2026-12-13T10:00:01.060Z",
                "message": {
                    "role": "toolResult",
                    "toolCallId": "tc_read",
                    "toolName": "read",
                    "content": [
                        { "type": "text", "text": "Read image file [image/png]" },
                        { "type": "image", "data": "iVBORw0KGgoAAAANSUhEUgAAAAE=", "mimeType": "image/png" }
                    ],
                    "isError": false,
                    "durationMs": 5,
                    "timestamp": 1765620001060i64
                }
            })
            .to_string(),
            serde_json::json!({
                "type": "message",
                "id": "r_bash",
                "parentId": "r_read",
                "timestamp": "2026-12-13T10:00:02.000Z",
                "message": {
                    "role": "toolResult",
                    "toolCallId": "tc_bash",
                    "toolName": "bash",
                    "content": [{ "type": "text", "text": "test result: ok.\ndone" }],
                    "isError": false,
                    "durationMs": 980,
                    "timestamp": 1765620002000i64
                }
            })
            .to_string(),
            serde_json::json!({
                "type": "message",
                "id": "r_ps",
                "parentId": "r_bash",
                "timestamp": "2026-12-13T10:00:02.100Z",
                "message": {
                    "role": "toolResult",
                    "toolCallId": "tc_ps",
                    "toolName": "powershell",
                    "content": [{ "type": "text", "text": "Access denied\n\nCommand exited with code 1" }],
                    "isError": true,
                    "durationMs": 120,
                    "timestamp": 1765620002100i64
                }
            })
            .to_string(),
        ];

        for l in &results {
            let evs = parser.parse_line(&file, l.as_bytes());
            store.ingest_batch(evs).unwrap();
        }

        // Still 8 total rows (zero duplicates!).
        assert_eq!(store.query(&QueryFilter::default()).unwrap().len(), 8);

        // `edit` upgraded to real native `details.patch`!
        let edit_done = store.find_by_call_id("tc_edit").unwrap().unwrap();
        assert_eq!(edit_done.event.verdict, Verdict::Ok);
        assert_eq!(edit_done.event.duration_ms, Some(14));
        assert_eq!(edit_done.input.as_ref().unwrap().kind, BlobKind::Diff);
        assert!(
            edit_done
                .input
                .as_ref()
                .unwrap()
                .content
                .contains("@@ -42,3 +42,3 @@")
        );

        // `read` summarized image block without dumping base64.
        let read_done = store.find_by_call_id("tc_read").unwrap().unwrap();
        let read_out = &read_done.output.as_ref().unwrap().content;
        assert!(read_out.contains("[image: image/png]"));
        assert!(!read_out.contains("iVBORw0KGgo"));

        // `bash` succeeded with exit_code 0 & exact duration.
        let bash_done = store.find_by_call_id("tc_bash").unwrap().unwrap();
        assert_eq!(bash_done.event.verdict, Verdict::Ok);
        assert_eq!(bash_done.event.exit_code, Some(0));
        assert_eq!(bash_done.event.duration_ms, Some(980));
        assert_eq!(bash_done.input.as_ref().unwrap().kind, BlobKind::Command);

        // `powershell` failed with exit_code 1 (not false green, not false Denied!).
        let ps_done = store.find_by_call_id("tc_ps").unwrap().unwrap();
        assert_eq!(ps_done.event.verdict, Verdict::Failed);
        assert_eq!(ps_done.event.host_status, Some(HostStatus::Completed));
        assert_eq!(ps_done.event.exit_code, Some(1));
        assert!(ps_done.event.summary.contains("(exit 1)"));
    }

    #[test]
    fn edit_accepts_json_string_and_legacy_args_and_preserves_diff_on_failure() {
        let mut parser = PiParser::new();
        let store = Store::ephemeral().unwrap();
        let file = Path::new("/tmp/pi-edit-quirks.jsonl");

        let h = header_line("s_ed", "2026-12-13T10:00:00Z", "/tmp/proj", None);
        let a = serde_json::json!({
            "type": "message",
            "id": "a1",
            "timestamp": "2026-12-13T10:00:01Z",
            "message": {
                "role": "assistant",
                "timestamp": 1765620001000i64,
                "content": [
                    { "type": "toolCall", "id": "e_str", "name": "edit", "arguments": { "path": "a.rs", "edits": "[{\"oldText\":\"x\",\"newText\":\"y\"}]" } },
                    { "type": "toolCall", "id": "e_leg", "name": "edit", "arguments": { "path": "b.rs", "oldText": "foo", "newText": "bar" } }
                ]
            }
        })
        .to_string();
        let r_fail = serde_json::json!({
            "type": "message",
            "id": "r1",
            "timestamp": "2026-12-13T10:00:02Z",
            "message": {
                "role": "toolResult",
                "toolCallId": "e_leg",
                "toolName": "edit",
                "content": [{ "type": "text", "text": "Could not find the exact text in b.rs." }],
                "isError": true,
                "durationMs": 3,
                "timestamp": 1765620002000i64
            }
        })
        .to_string();

        for l in [&h, &a, &r_fail] {
            let evs = parser.parse_line(file, l.as_bytes());
            if !evs.is_empty() {
                store.ingest_batch(evs).unwrap();
            }
        }

        let d1 = store.find_by_call_id("e_str").unwrap().unwrap();
        assert_eq!(d1.input.as_ref().unwrap().kind, BlobKind::Diff);
        assert!(d1.input.as_ref().unwrap().content.contains("+y"));

        let d2 = store.find_by_call_id("e_leg").unwrap().unwrap();
        assert_eq!(d2.event.verdict, Verdict::Failed);
        assert_eq!(d2.input.as_ref().unwrap().kind, BlobKind::Diff);
        assert!(d2.input.as_ref().unwrap().content.contains("-foo"));
    }

    #[test]
    fn epistemic_verdict_matrix_and_structural_false_denial_guard() {
        let mut parser = PiParser::new();
        let file = Path::new("/tmp/pi-verdicts.jsonl");
        let _ = parser.parse_line(
            file,
            header_line("sv", "2026-12-13T10:00:00Z", "/tmp/proj", None).as_bytes(),
        );

        let make_res = |id: &str, tool: &str, text: &str, dur: Option<i64>| {
            let mut msg = serde_json::json!({
                "role": "toolResult",
                "toolCallId": id,
                "toolName": tool,
                "content": [{ "type": "text", "text": text }],
                "isError": true,
                "timestamp": 1765620005000i64
            });
            if let Some(d) = dur {
                msg["durationMs"] = Value::Number(d.into());
            }
            serde_json::json!({
                "type": "message",
                "id": format!("e_{id}"),
                "timestamp": "2026-12-13T10:00:05Z",
                "message": msg
            })
            .to_string()
        };

        // 1. `beforeToolCall` `{ block: true }` -> durationMs absent -> Denied
        let blocked = parser.parse_line(
            file,
            make_res("c_blk", "bash", "Tool execution was blocked", None).as_bytes(),
        );
        assert_eq!(blocked[0].host_status, Some(HostStatus::Denied));

        // 2. Custom extension policy block -> durationMs absent -> Denied
        let custom_blk = parser.parse_line(
            file,
            make_res("c_pol", "bash", "Blocked by safety hook: rm -rf", None).as_bytes(),
        );
        assert_eq!(custom_blk[0].host_status, Some(HostStatus::Denied));

        // 3. OS EACCES inside `execute()` -> durationMs PRESENT -> Failed (NEVER false Denied!)
        let eacces = parser.parse_line(
            file,
            make_res(
                "c_eacces",
                "read",
                "EACCES: permission denied, open '/etc/shadow'",
                Some(2),
            )
            .as_bytes(),
        );
        assert_eq!(eacces[0].host_status, Some(HostStatus::Failed));

        // 4. Unknown tool -> durationMs absent -> Failed (NOT Denied!)
        let unknown = parser.parse_line(
            file,
            make_res("c_unk", "nope", "Tool nope not found", None).as_bytes(),
        );
        assert_eq!(unknown[0].host_status, Some(HostStatus::Failed));

        // 5. Validation error -> durationMs absent -> Failed (NOT Denied!)
        let val_err = parser.parse_line(
            file,
            make_res(
                "c_val",
                "bash",
                "Validation failed for tool \"bash\": command must be string",
                None,
            )
            .as_bytes(),
        );
        assert_eq!(val_err[0].host_status, Some(HostStatus::Failed));

        // 6. Bash timeout with background-process shell exit code -> Timeout + exit_code
        let timeout = parser.parse_line(
            file,
            make_res(
                "c_to",
                "bash",
                "partial out\n\nCommand timed out after 10 seconds. The shell exited with code 2 after 1.2 seconds, but background processes it started kept writing output until the timeout.",
                Some(10_000),
            )
            .as_bytes(),
        );
        assert_eq!(timeout[0].host_status, Some(HostStatus::Timeout));
        assert_eq!(timeout[0].exit_code, Some(2));

        // 7. Aborted bash & generic tool -> Cancelled
        let aborted = parser.parse_line(
            file,
            make_res("c_ab", "bash", "partial\n\nCommand aborted", Some(500)).as_bytes(),
        );
        assert_eq!(aborted[0].host_status, Some(HostStatus::Cancelled));

        let op_aborted = parser.parse_line(
            file,
            make_res("c_opab", "read", "Operation aborted", None).as_bytes(),
        );
        assert_eq!(op_aborted[0].host_status, Some(HostStatus::Cancelled));

        // 8. `read` file containing "Command exited with code 99" must NOT steal an exit_code!
        let read_text = parser.parse_line(
            file,
            make_res("c_rtxt", "read", "Command exited with code 99", Some(1)).as_bytes(),
        );
        assert_eq!(read_text[0].exit_code, None);
        assert_eq!(read_text[0].host_status, Some(HostStatus::Failed));
    }

    #[test]
    fn unpacks_codemode_nested_calls_and_mcp_details_and_bash_execution() {
        let mut parser = PiParser::new();
        let store = Store::ephemeral().unwrap();
        let file = Path::new("/tmp/pi-codemode.jsonl");

        let lines = vec![
            header_line("s_cm", "2026-12-13T10:00:00Z", "/tmp/proj", None),
            // User interactive `!` and `!!` bash commands
            serde_json::json!({
                "type": "message",
                "id": "b1",
                "timestamp": "2026-12-13T10:00:01Z",
                "message": {
                    "role": "bashExecution",
                    "command": "git status -sb",
                    "output": "## main",
                    "exitCode": 0,
                    "cancelled": false,
                    "truncated": false,
                    "timestamp": 1765620001000i64
                }
            })
            .to_string(),
            serde_json::json!({
                "type": "message",
                "id": "b2",
                "timestamp": "2026-12-13T10:00:02Z",
                "message": {
                    "role": "bashExecution",
                    "command": "sleep 99",
                    "output": "",
                    "exitCode": null,
                    "cancelled": true,
                    "truncated": false,
                    "excludeFromContext": true,
                    "timestamp": 1765620002000i64
                }
            })
            .to_string(),
            // Assistant issues codemode + direct MCP call
            serde_json::json!({
                "type": "message",
                "id": "a1",
                "timestamp": "2026-12-13T10:00:03Z",
                "message": {
                    "role": "assistant",
                    "timestamp": 1765620003000i64,
                    "content": [
                        { "type": "toolCall", "id": "cm_1", "name": "codemode", "arguments": { "code": "// @options: {\"timeout_ms\": 5000}\nawait tools.mcp__my_docs__search({ query: 'wal' });" } },
                        { "type": "toolCall", "id": "mcp_1", "name": "mcp__my_docs__search", "arguments": { "query": "kqueue" } }
                    ]
                }
            })
            .to_string(),
            // Codemode toolResult with `nestedCalls` + `details.calls` (marking 2nd call cancelled)
            serde_json::json!({
                "type": "message",
                "id": "r_cm",
                "timestamp": "2026-12-13T10:00:04Z",
                "message": {
                    "role": "toolResult",
                    "toolCallId": "cm_1",
                    "toolName": "codemode",
                    "content": [{ "type": "text", "text": "Script completed\nWall time 1.0 seconds\nOutput:\nok" }],
                    "details": {
                        "calls": [
                            { "id": "cm_1/1", "name": "mcp__my_docs__search", "status": "ok", "durationMs": 40 },
                            { "id": "cm_1/2", "name": "bash", "status": "cancelled", "durationMs": 80 }
                        ]
                    },
                    "nestedCalls": {
                        "complete": true,
                        "calls": [
                            { "id": "cm_1/1", "name": "mcp__my_docs__search", "status": "ok", "arguments": { "query": "wal" }, "durationMs": 40 },
                            { "id": "cm_1/2", "name": "bash", "status": "error", "arguments": { "command": "cargo check" }, "durationMs": 80, "error": "Command aborted" }
                        ]
                    },
                    "isError": false,
                    "durationMs": 1000,
                    "timestamp": 1765620004000i64
                }
            })
            .to_string(),
            // Direct MCP toolResult carrying exact unmangled `details.server = "my-docs"`
            serde_json::json!({
                "type": "message",
                "id": "r_mcp",
                "timestamp": "2026-12-13T10:00:04.200Z",
                "message": {
                    "role": "toolResult",
                    "toolCallId": "mcp_1",
                    "toolName": "mcp__my_docs__search",
                    "content": [{ "type": "text", "text": "{\"hits\": 3}" }],
                    "details": { "server": "my-docs", "tool": "search" },
                    "isError": false,
                    "durationMs": 200,
                    "timestamp": 1765620004200i64
                }
            })
            .to_string(),
        ];

        for l in &lines {
            let evs = parser.parse_line(file, l.as_bytes());
            if !evs.is_empty() {
                store.ingest_batch(evs).unwrap();
            }
        }

        // `!` user bash
        let b1 = store.find_by_call_id("pi-bash:b1").unwrap().unwrap();
        assert_eq!(b1.event.verdict, Verdict::Ok);
        assert_eq!(b1.event.exit_code, Some(0));
        assert!(b1.event.summary.starts_with("bash (!): git status -sb"));
        assert_eq!(b1.event.metadata.as_ref().unwrap()["user_bash"], true);

        // `!!` cancelled user bash
        let b2 = store.find_by_call_id("pi-bash:b2").unwrap().unwrap();
        assert_eq!(b2.event.verdict, Verdict::Cancelled);
        assert!(b2.event.summary.starts_with("bash (!!): sleep 99"));
        assert_eq!(
            b2.event.metadata.as_ref().unwrap()["exclude_from_context"],
            true
        );

        // Codemode parent + 2 nested children linked via parent_call_id
        let cm = store.find_by_call_id("cm_1").unwrap().unwrap();
        assert_eq!(cm.event.verdict, Verdict::Ok);
        assert_eq!(cm.input.as_ref().unwrap().kind, BlobKind::Command);

        let child1 = store.find_by_call_id("cm_1/1").unwrap().unwrap();
        assert_eq!(child1.event.parent_call_id.as_deref(), Some("cm_1"));
        assert_eq!(child1.event.verdict, Verdict::Ok);
        assert_eq!(child1.event.metadata.as_ref().unwrap()["nested"], true);
        assert_eq!(
            child1.event.metadata.as_ref().unwrap()["mcp_server"],
            "my_docs"
        );
        assert!(
            child1
                .event
                .summary
                .starts_with("[nested] mcp__my_docs__search")
        );

        let child2 = store.find_by_call_id("cm_1/2").unwrap().unwrap();
        assert_eq!(child2.event.parent_call_id.as_deref(), Some("cm_1"));
        assert_eq!(child2.event.verdict, Verdict::Cancelled);
        assert_eq!(child2.input.as_ref().unwrap().kind, BlobKind::Command);

        // Direct MCP prefers unmangled `details.server = "my-docs"` and Json output blob!
        let mcp = store.find_by_call_id("mcp_1").unwrap().unwrap();
        assert_eq!(
            mcp.event.metadata.as_ref().unwrap()["mcp_server"],
            "my-docs"
        );
        assert_eq!(mcp.event.metadata.as_ref().unwrap()["mcp_tool"], "search");
        assert_eq!(mcp.output.as_ref().unwrap().kind, BlobKind::Json);
    }

    #[test]
    fn fork_replay_guard_skips_copied_ancestors_and_emits_new_fork_calls() {
        let mut parser = PiParser::new();
        let file = Path::new("/tmp/pi-fork.jsonl");

        // Header timestamp = 10:05:00Z with parentSession set.
        let h = header_line(
            "fork-2",
            "2026-12-13T10:05:00.000Z",
            "/tmp/proj",
            Some("/Users/me/.pi/agent/sessions/--tmp-proj--/old.jsonl"),
        );
        // Copied ancestor entry at 10:01:00Z (< 10:05:00Z) -> must NOT emit!
        let old_call = serde_json::json!({
            "type": "message",
            "id": "old_a",
            "timestamp": "2026-12-13T10:01:00.000Z",
            "message": {
                "role": "assistant",
                "model": "claude-opus-4-6",
                "provider": "anthropic",
                "timestamp": 1765620060000i64,
                "content": [{ "type": "toolCall", "id": "old_tc", "name": "bash", "arguments": { "command": "echo old" } }]
            }
        })
        .to_string();
        let old_res = serde_json::json!({
            "type": "message",
            "id": "old_r",
            "timestamp": "2026-12-13T10:01:01.000Z",
            "message": {
                "role": "toolResult",
                "toolCallId": "old_tc",
                "toolName": "bash",
                "content": [{ "type": "text", "text": "old" }],
                "isError": false,
                "durationMs": 5,
                "timestamp": 1765620061000i64
            }
        })
        .to_string();
        // Genuine new call in the fork at 10:05:01Z (>= 10:05:00Z) -> MUST emit!
        let new_call = serde_json::json!({
            "type": "message",
            "id": "new_a",
            "timestamp": "2026-12-13T10:05:01.000Z",
            "message": {
                "role": "assistant",
                "timestamp": 1765620301000i64,
                "content": [{ "type": "toolCall", "id": "new_tc", "name": "bash", "arguments": { "command": "echo forked" } }]
            }
        })
        .to_string();

        assert!(parser.parse_line(file, h.as_bytes()).is_empty());
        assert!(parser.parse_line(file, old_call.as_bytes()).is_empty());
        assert!(parser.parse_line(file, old_res.as_bytes()).is_empty());

        let emitted = parser.parse_line(file, new_call.as_bytes());
        assert_eq!(emitted.len(), 1);
        assert_eq!(emitted[0].call_id.as_deref(), Some("new_tc"));
        assert_eq!(emitted[0].session_id.as_deref(), Some("fork-2"));
        // Even model context primed from the skipped ancestor is preserved!
        assert_eq!(
            emitted[0].metadata.as_ref().unwrap()["model"],
            "claude-opus-4-6"
        );
        assert!(
            emitted[0].metadata.as_ref().unwrap()["parent_session"]
                .as_str()
                .unwrap()
                .ends_with("old.jsonl")
        );
    }

    #[test]
    fn reads_custom_session_dir_from_settings_json_and_rejects_symlinks() {
        let tmp = tempfile::tempdir().unwrap();
        let custom = tmp.path().join("custom-sessions");
        std::fs::write(
            tmp.path().join("settings.json"),
            format!("\u{feff}{{\"sessionDir\": \"{}\"}}", custom.display()),
        )
        .unwrap();
        assert_eq!(read_settings_session_dir(tmp.path()), Some(custom));

        // Corrupt JSON degrades silently.
        let tmp2 = tempfile::tempdir().unwrap();
        std::fs::write(tmp2.path().join("settings.json"), "{bad json").unwrap();
        assert_eq!(read_settings_session_dir(tmp2.path()), None);

        // Relative sessionDir (e.g. "./sessions" or ".") MUST be rejected!
        let tmp3 = tempfile::tempdir().unwrap();
        std::fs::write(
            tmp3.path().join("settings.json"),
            r#"{"sessionDir": "./relative-sessions"}"#,
        )
        .unwrap();
        assert_eq!(read_settings_session_dir(tmp3.path()), None);

        std::fs::write(tmp3.path().join("settings.json"), r#"{"sessionDir": "."}"#).unwrap();
        assert_eq!(read_settings_session_dir(tmp3.path()), None);

        // Symlinked settings.json MUST be rejected via O_NOFOLLOW!
        #[cfg(unix)]
        {
            let tmp4 = tempfile::tempdir().unwrap();
            let real = tmp.path().join("settings.json");
            std::os::unix::fs::symlink(&real, tmp4.path().join("settings.json")).unwrap();
            assert_eq!(
                read_settings_session_dir(tmp4.path()),
                None,
                "symlinked settings.json must be rejected"
            );
        }
    }

    #[test]
    fn teardown_regressions_nested_denial_codemode_spoof_and_header_only_prime() {
        let mut parser = PiParser::new();
        let store = Store::ephemeral().unwrap();
        let file = Path::new("/tmp/pi-teardown-reg.jsonl");

        // 1. Header-only prime_line MUST NOT populate pending_calls from head assistant messages!
        let h = header_line("s_reg", "2026-12-13T10:00:00Z", "/tmp/proj", None);
        let head_assistant = serde_json::json!({
            "type": "message",
            "id": "ha1",
            "timestamp": "2026-12-13T10:00:01Z",
            "message": {
                "role": "assistant",
                "timestamp": 1765620001000i64,
                "content": [{ "type": "toolCall", "id": "stale_head_tc", "name": "bash", "arguments": { "command": "echo stale" } }]
            }
        })
        .to_string();
        parser.prime_line(file, h.as_bytes());
        parser.prime_line(file, head_assistant.as_bytes());
        assert!(
            parser.files[file].pending_calls.is_empty(),
            "prime_line must only load header/session metadata, never populate stale pending_calls"
        );

        // 2. Codemode nested `beforeToolCall` blocked calls (with `durationMs: 0`) -> Denied,
        //    while nested OS `EACCES` (with `durationMs: 1`) -> Failed (never false Denied!).
        let nested_res = serde_json::json!({
            "type": "message",
            "id": "r_nb",
            "timestamp": "2026-12-13T10:00:02Z",
            "message": {
                "role": "toolResult",
                "toolCallId": "cm_nb",
                "toolName": "codemode",
                "content": [{ "type": "text", "text": "Script failed\nWall time 0.1 seconds\nOutput:\nScript error:\nError: blocked" }],
                "nestedCalls": {
                    "complete": true,
                    "calls": [
                        { "id": "cm_nb/1", "name": "bash", "status": "error", "arguments": { "command": "rm -rf /" }, "durationMs": 0, "error": "Tool execution was blocked" },
                        { "id": "cm_nb/2", "name": "bash", "status": "error", "arguments": { "command": "sudo x" }, "durationMs": 1, "error": "Blocked by policy: no sudo" },
                        { "id": "cm_nb/3", "name": "read", "status": "error", "arguments": { "path": "/etc/shadow" }, "durationMs": 1, "error": "EACCES: permission denied, open '/etc/shadow'" },
                        { "id": "cm_nb/4", "name": "bash", "status": "error", "arguments": { "command": "echo 'Blocked by firewall' && exit 1" }, "durationMs": 4, "error": "Blocked by firewall\n\nCommand exited with code 1" },
                        { "id": "cm_nb/5", "name": "bash", "status": "error", "arguments": { "command": "rm -rf /tmp/x" }, "durationMs": 3200, "error": "User denied destructive command" },
                        { "id": "cm_nb/6", "name": "mcp__api__delete", "status": "error", "arguments": { "id": 1 }, "durationMs": 2, "error": "Not allowed: method DELETE disabled" }
                    ]
                },
                "isError": true,
                "durationMs": 50,
                "timestamp": 1765620002000i64
            }
        })
        .to_string();
        let evs = parser.parse_line(file, nested_res.as_bytes());
        store.ingest_batch(evs).unwrap();

        assert_eq!(
            store
                .find_by_call_id("cm_nb/1")
                .unwrap()
                .unwrap()
                .event
                .verdict,
            Verdict::Denied
        );
        assert_eq!(
            store
                .find_by_call_id("cm_nb/2")
                .unwrap()
                .unwrap()
                .event
                .verdict,
            Verdict::Denied
        );
        assert_eq!(
            store
                .find_by_call_id("cm_nb/3")
                .unwrap()
                .unwrap()
                .event
                .verdict,
            Verdict::Failed
        );
        // Fast bash printing "Blocked by firewall" + exit 1 -> Failed with exit_code=1 (NEVER Denied!)
        let nb4 = store.find_by_call_id("cm_nb/4").unwrap().unwrap();
        assert_eq!(nb4.event.verdict, Verdict::Failed);
        assert_eq!(nb4.event.exit_code, Some(1));
        // Interactive 3.2s user denial inside codemode -> Denied (no 5ms timing cliff!)
        assert_eq!(
            store
                .find_by_call_id("cm_nb/5")
                .unwrap()
                .unwrap()
                .event
                .verdict,
            Verdict::Denied
        );
        // Fast 2ms MCP HTTP 405 "Not allowed" -> Failed (NEVER false Denied!)
        assert_eq!(
            store
                .find_by_call_id("cm_nb/6")
                .unwrap()
                .unwrap()
                .event
                .verdict,
            Verdict::Failed
        );

        // 3. Codemode stdout spoofing "Script error:\nScript timed out:" before a normal JS error
        //    MUST resolve to HostStatus::Failed (NOT Timeout!), while genuine timeout/abort work.
        let make_cm_err = |id: &str, text: &str| {
            serde_json::json!({
                "type": "message",
                "id": id,
                "timestamp": "2026-12-13T10:00:03Z",
                "message": {
                    "role": "toolResult",
                    "toolCallId": id,
                    "toolName": "codemode",
                    "content": [{ "type": "text", "text": text }],
                    "isError": true,
                    "durationMs": 100,
                    "timestamp": 1765620003000i64
                }
            })
            .to_string()
        };
        let spoof = parser.parse_line(
            file,
            make_cm_err(
                "cm_spoof",
                "Script failed\nWall time 0.1 seconds\nOutput:\nScript error:\nScript timed out: fake log\nScript error:\nReferenceError: foo is not defined",
            )
            .as_bytes(),
        );
        assert_eq!(spoof[0].host_status, Some(HostStatus::Failed));

        let real_to = parser.parse_line(
            file,
            make_cm_err(
                "cm_to",
                "Script failed\nWall time 5.0 seconds\nOutput:\nScript error:\nScript timed out: Execution timed out after 5000 ms",
            )
            .as_bytes(),
        );
        assert_eq!(real_to[0].host_status, Some(HostStatus::Timeout));

        let real_ab = parser.parse_line(
            file,
            make_cm_err(
                "cm_ab",
                "Script failed\nWall time 0.4 seconds\nOutput:\nScript error:\nScript aborted: Execution aborted",
            )
            .as_bytes(),
        );
        assert_eq!(real_ab[0].host_status, Some(HostStatus::Cancelled));
    }
}
