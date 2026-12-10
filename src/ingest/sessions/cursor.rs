//! Zero-mutation passive Cursor IDE JSONL transcript watcher (Layer 1) and
//! lossless workspace slug resolver.
//!
//! Watches `~/.cursor/projects/<encoded-path>/agent-transcripts/**/*.jsonl`
//! (including nested `<session-id>/subagents/<subagent-id>.jsonl`), prunes
//! non-transcript directories (`mcps/`, `terminals/`, `agent-tools/`), and pairs
//! with Layer 2 read-only `O(log N)` `state.vscdb` enrichment (`cursor_vscdb.rs`)
//! via `Store` monotone terminal enrichment.
//!
//! Note: Cursor CLI (`~/.cursor/chats/*/*/store.db`, Layer 3) is intentionally
//! deferred for a future pass.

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
    collections::HashMap,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

pub fn default_cursor_projects_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("CURSOR_PROJECTS_DIR").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(dir));
    }
    platform::home_dir()
        .ok()
        .map(|h| h.join(".cursor/projects"))
}

fn default_cursor_user_dir() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        platform::home_dir()
            .ok()
            .map(|h| h.join("Library/Application Support/Cursor/User"))
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
            return Some(PathBuf::from(xdg).join("Cursor/User"));
        }
        platform::home_dir()
            .ok()
            .map(|h| h.join(".config/Cursor/User"))
    }
    #[cfg(windows)]
    {
        std::env::var_os("APPDATA")
            .filter(|v| !v.is_empty())
            .map(|d| PathBuf::from(d).join("Cursor\\User"))
    }
}

pub fn default_cursor_global_vscdb_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("CURSOR_STATE_DB").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(path));
    }
    default_cursor_user_dir().map(|u| u.join("globalStorage/state.vscdb"))
}

fn default_cursor_workspace_storage_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("CURSOR_WORKSPACE_STORAGE_DIR").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(dir));
    }
    default_cursor_user_dir().map(|u| u.join("workspaceStorage"))
}

pub fn default_cursor_mcp_config_path() -> Option<PathBuf> {
    platform::home_dir()
        .ok()
        .map(|h| h.join(".cursor/mcp.json"))
}

/// Read-only count of Cursor `agent-transcripts/**/*.jsonl` files for `tt doctor`.
pub fn count_cursor_transcripts(projects_root: &Path) -> usize {
    if !projects_root.exists() {
        return 0;
    }
    let mut total = 0usize;
    let mut stack = vec![(projects_root.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        if depth > 4 || total >= 5000 {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() {
                continue;
            }
            let path = entry.path();
            if ft.is_dir() {
                if cursor_should_descend(&path, depth) {
                    stack.push((path, depth + 1));
                }
            } else if ft.is_file() && is_cursor_transcript_file(&path) {
                total += 1;
            }
        }
    }
    total
}

fn cursor_should_descend(dir: &Path, depth: usize) -> bool {
    let Some(name) = dir.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    match depth {
        // `<projects>/<encoded-slug>`
        0 => !name.starts_with('.'),
        // `<projects>/<encoded-slug>/agent-transcripts` (skip mcps/, terminals/, agent-tools/)
        1 => name == "agent-transcripts",
        // `<projects>/<encoded-slug>/agent-transcripts/<session-uuid>`
        2 => !name.starts_with('.'),
        // `<projects>/<encoded-slug>/agent-transcripts/<session-uuid>/subagents`
        3 => name == "subagents",
        _ => false,
    }
}

fn is_cursor_transcript_file(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()) == Some("jsonl")
        && path
            .components()
            .any(|c| c.as_os_str() == "agent-transcripts")
}

const WORKSPACE_CACHE_TTL: Duration = Duration::from_secs(10);
const MAX_WORKSPACE_STORAGE_DIRS: usize = 512;

/// Lossless resolver mapping Cursor `<encoded-path>` slugs back to real workspace
/// directories using:
/// 1) `Cursor/User/workspaceStorage/*/workspace.json` reverse lookup
/// 2) Filesystem-guided greedy un-mangling fallback for hyphenated repo names.
struct CursorWorkspaceResolver {
    workspace_storage_dir: Option<PathBuf>,
    last_refresh: Option<Instant>,
    slug_to_path: HashMap<String, PathBuf>,
}

impl CursorWorkspaceResolver {
    fn new(workspace_storage_dir: Option<PathBuf>) -> Self {
        Self {
            workspace_storage_dir,
            last_refresh: None,
            slug_to_path: HashMap::new(),
        }
    }

    fn resolve_slug(&mut self, slug: &str) -> Option<PathBuf> {
        self.refresh_workspace_storage_if_stale();
        let norm = slug.trim_start_matches('-');
        if let Some(p) = self
            .slug_to_path
            .get(slug)
            .or_else(|| self.slug_to_path.get(norm))
            && p.is_dir()
        {
            return Some(p.clone());
        }
        let resolved = greedy_unmangle_slug(norm)?;
        self.slug_to_path.insert(norm.to_string(), resolved.clone());
        Some(resolved)
    }

    fn refresh_workspace_storage_if_stale(&mut self) {
        if self
            .last_refresh
            .is_some_and(|t| t.elapsed() < WORKSPACE_CACHE_TTL)
        {
            return;
        }
        self.last_refresh = Some(Instant::now());
        self.slug_to_path.clear();

        let Some(root) = self.workspace_storage_dir.as_deref() else {
            return;
        };
        let Ok(entries) = std::fs::read_dir(root) else {
            return;
        };
        for entry in entries.flatten().take(MAX_WORKSPACE_STORAGE_DIRS) {
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() || !ft.is_dir() {
                continue;
            }
            let ws_json = entry.path().join("workspace.json");
            let Ok(raw) = platform::read_regular_under_root(root, &ws_json, 64 * 1024) else {
                continue;
            };
            let Ok(doc) = serde_json::from_slice::<Value>(&raw) else {
                continue;
            };
            let Some(uri) = doc
                .get("folder")
                .or_else(|| doc.get("workspace"))
                .and_then(Value::as_str)
            else {
                continue;
            };
            let Some(path) = file_uri_to_path(uri) else {
                continue;
            };
            let canonical = path.canonicalize().unwrap_or(path);
            for key in encode_cursor_slug_variants(&canonical) {
                self.slug_to_path.insert(key, canonical.clone());
            }
        }
    }
}

pub(crate) fn file_uri_to_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    // Strip optional `localhost` authority.
    let raw_path = rest.strip_prefix("localhost").unwrap_or(rest);
    let decoded = percent_decode(raw_path);
    if decoded.is_empty() {
        return None;
    }
    #[cfg(windows)]
    let decoded = decoded
        .strip_prefix('/')
        .filter(|s| s.as_bytes().get(1) == Some(&b':'))
        .unwrap_or(&decoded)
        .to_string();
    Some(PathBuf::from(decoded))
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn encode_cursor_slug_variants(path: &Path) -> Vec<String> {
    let s = path.to_string_lossy();
    let trimmed = s.trim_start_matches(['/', '\\']);
    let slash_to_dash: String = trimmed
        .chars()
        .map(|c| {
            if matches!(c, '/' | '\\' | ':') {
                '-'
            } else {
                c
            }
        })
        .collect();
    let non_alnum_to_dash: String = trimmed
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let mut out = vec![slash_to_dash.clone(), format!("-{slash_to_dash}")];
    if non_alnum_to_dash != slash_to_dash {
        out.push(non_alnum_to_dash.clone());
        out.push(format!("-{non_alnum_to_dash}"));
    }
    out
}

/// Filesystem-guided greedy un-mangling of a hyphen-encoded absolute Unix path
/// (e.g. `Users-zuchka-code-tell-tail-teardown` -> `/Users/zuchka/code/tell-tail-teardown`).
///
/// Works even when ancestor directories (such as `/home` or sandboxed temp parents)
/// are execute-only (`0711`/`0111`, no `read_dir` permission): tries `$HOME` prefix
/// first and falls back to `stat()`-based hyphen-segment probing whenever `read_dir`
/// fails or finds no match.
fn greedy_unmangle_slug(slug: &str) -> Option<PathBuf> {
    #[cfg(unix)]
    {
        let mut remaining = slug.trim_start_matches('-');
        if remaining.is_empty() {
            return None;
        }
        let mut current = PathBuf::from("/");

        // Fast-path: match canonical `$HOME` prefix first so execute-only `/home`
        // (0711) is bypassed directly without needing `read_dir("/home")`.
        if let Ok(home) = platform::home_dir().and_then(|h| h.canonicalize()) {
            let mut variants: Vec<String> = encode_cursor_slug_variants(&home)
                .into_iter()
                .map(|v| v.trim_start_matches('-').to_string())
                .filter(|v| !v.is_empty())
                .collect();
            variants.sort_by_key(|v| std::cmp::Reverse(v.len()));
            variants.dedup();
            for prefix in variants {
                if let Some(after) = remaining.strip_prefix(prefix.as_str())
                    && (after.is_empty() || after.starts_with('-'))
                {
                    current = home;
                    remaining = after.strip_prefix('-').unwrap_or(after);
                    break;
                }
            }
        }

        for _ in 0..32 {
            if remaining.is_empty() {
                return current.is_dir().then_some(current);
            }
            let mut best: Option<(usize, PathBuf)> = None;
            if let Ok(entries) = std::fs::read_dir(&current) {
                for entry in entries.flatten() {
                    let Ok(ft) = entry.file_type() else {
                        continue;
                    };
                    if !ft.is_dir() && !ft.is_symlink() {
                        continue;
                    }
                    let name = entry.file_name();
                    let name_s = name.to_string_lossy();
                    let normalized: String = name_s
                        .chars()
                        .map(|c| {
                            if c.is_ascii_alphanumeric() || c == '-' {
                                c
                            } else {
                                '-'
                            }
                        })
                        .collect();
                    for cand in [name_s.as_ref(), normalized.as_str()] {
                        if let Some(after) = remaining.strip_prefix(cand)
                            && (after.is_empty() || after.starts_with('-'))
                        {
                            let matched_len = cand.len();
                            if best.as_ref().is_none_or(|(b, _)| matched_len > *b) {
                                best = Some((matched_len, entry.path()));
                            }
                        }
                    }
                }
            }
            if best.is_none() {
                best = probe_dir_by_stat(&current, remaining);
            }
            let (len, next_dir) = best?;
            current = next_dir;
            let rest = &remaining[len..];
            remaining = rest.strip_prefix('-').unwrap_or(rest);
        }
        remaining
            .is_empty()
            .then_some(current)
            .filter(|p| p.is_dir())
    }
    #[cfg(not(unix))]
    {
        let _ = slug;
        None
    }
}

#[cfg(unix)]
fn probe_dir_by_stat(current: &Path, remaining: &str) -> Option<(usize, PathBuf)> {
    let mut ends: Vec<usize> = Vec::with_capacity(8);
    for (idx, b) in remaining.bytes().enumerate() {
        if b == b'-' && idx > 0 {
            ends.push(idx);
            if ends.len() >= 8 {
                break;
            }
        }
    }
    if ends.len() < 8 && !remaining.is_empty() {
        ends.push(remaining.len());
    }
    for end in ends.into_iter().rev() {
        let cand = &remaining[..end];
        if cand.is_empty() || cand == "." || cand == ".." {
            continue;
        }
        let path = current.join(cand);
        if path.is_dir() {
            return Some((end, path));
        }
        if let Some(dot_rest) = cand.strip_prefix('-')
            && !dot_rest.is_empty()
        {
            let hidden = current.join(format!(".{dot_rest}"));
            if hidden.is_dir() {
                return Some((end, hidden));
            }
        }
    }
    None
}

#[derive(Default)]
struct CursorFileState {
    session_id: Option<String>,
    cwd: Option<String>,
    scope: ProjectScope,
    line_seq: u64,
    pending: HashMap<String, PendingCursorCall>,
}

struct PendingCursorCall {
    tool_name: String,
    started_ms: i64,
    input: Option<RawBlob>,
    summary: String,
}

pub struct CursorTranscriptParser {
    resolver: CursorWorkspaceResolver,
    files: HashMap<PathBuf, CursorFileState>,
}

impl Default for CursorTranscriptParser {
    fn default() -> Self {
        Self::new()
    }
}

impl CursorTranscriptParser {
    pub fn new() -> Self {
        Self::with_workspace_storage(default_cursor_workspace_storage_dir())
    }

    pub(crate) fn with_workspace_storage(workspace_storage_dir: Option<PathBuf>) -> Self {
        Self {
            resolver: CursorWorkspaceResolver::new(workspace_storage_dir),
            files: HashMap::new(),
        }
    }

    fn ensure_file_meta(&mut self, file: &Path, state: &mut CursorFileState) {
        if state.session_id.is_none() {
            state.session_id = cursor_session_id_from_path(file);
        }
        if state.scope.primary_id().is_none()
            && let Some(slug) = cursor_slug_from_path(file)
            && let Some(resolved) = self.resolver.resolve_slug(&slug)
        {
            let scope = ProjectScope::from_cwd(&resolved);
            if scope.primary_id().is_some() {
                state.cwd = Some(resolved.to_string_lossy().into_owned());
                state.scope = scope;
            }
        }
    }
}

impl SessionParser for CursorTranscriptParser {
    fn is_session_file(&self, path: &Path) -> bool {
        is_cursor_transcript_file(path)
    }

    fn should_descend(&self, dir: &Path, depth: usize) -> bool {
        cursor_should_descend(dir, depth)
    }

    fn evict(&mut self, file: &Path) {
        self.files.remove(file);
    }

    fn prime_line(&mut self, file: &Path, line: &[u8]) {
        let mut state = self.files.remove(file).unwrap_or_default();
        self.ensure_file_meta(file, &mut state);
        if let Ok(doc) = serde_json::from_slice::<Value>(line) {
            infer_cursor_scope_from_doc(&mut state, &doc);
        }
        self.files.insert(file.to_path_buf(), state);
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
            .unwrap_or_else(|| (cursor_session_id_from_path(file), None))
    }

    fn parse_line(&mut self, file: &Path, line: &[u8]) -> Vec<NewEvent> {
        let Ok(doc) = serde_json::from_slice::<Value>(line) else {
            return Vec::new();
        };
        let ts_ms = parse_cursor_ts_ms(&doc).unwrap_or_else(now_ms);

        let mut state = self.files.remove(file).unwrap_or_default();
        state.line_seq += 1;
        self.ensure_file_meta(file, &mut state);
        infer_cursor_scope_from_doc(&mut state, &doc);

        let project_id = state.scope.primary_id();
        let session_id = state.session_id.clone();
        let is_subagent = file.components().any(|c| c.as_os_str() == "subagents");
        let subagent_id = is_subagent
            .then(|| file.file_stem().map(|s| s.to_string_lossy().into_owned()))
            .flatten();

        let mut events = Vec::new();

        // Shape A: Anthropic-style `message.content[]` or top-level `content[]` array blocks.
        if let Some(blocks) = doc
            .pointer("/message/content")
            .or_else(|| doc.get("content"))
            .and_then(Value::as_array)
        {
            for (idx, block) in blocks.iter().enumerate() {
                let btype = block.get("type").and_then(Value::as_str).unwrap_or("");
                if btype == "tool_use" {
                    emit_cursor_tool_use(
                        &mut state,
                        block,
                        idx,
                        ts_ms,
                        project_id.clone(),
                        session_id.clone(),
                        is_subagent,
                        subagent_id.as_deref(),
                        &mut events,
                    );
                } else if btype == "tool_result" {
                    emit_cursor_tool_result(
                        &mut state,
                        block,
                        ts_ms,
                        project_id.clone(),
                        session_id.clone(),
                        is_subagent,
                        subagent_id.as_deref(),
                        &mut events,
                    );
                }
            }
        }

        // Shape B: Flat `tool_use` object or `tool_calls` array on the line itself.
        if let Some(tu) = doc.get("tool_use").filter(|v| v.is_object()) {
            emit_cursor_tool_use(
                &mut state,
                tu,
                0,
                ts_ms,
                project_id.clone(),
                session_id.clone(),
                is_subagent,
                subagent_id.as_deref(),
                &mut events,
            );
        }
        if let Some(calls) = doc.get("tool_calls").and_then(Value::as_array) {
            for (idx, call) in calls.iter().enumerate() {
                emit_cursor_tool_use(
                    &mut state,
                    call,
                    idx,
                    ts_ms,
                    project_id.clone(),
                    session_id.clone(),
                    is_subagent,
                    subagent_id.as_deref(),
                    &mut events,
                );
            }
        }
        if let Some(tr) = doc.get("tool_result").filter(|v| v.is_object()) {
            emit_cursor_tool_result(
                &mut state,
                tr,
                ts_ms,
                project_id,
                session_id,
                is_subagent,
                subagent_id.as_deref(),
                &mut events,
            );
        }

        self.files.insert(file.to_path_buf(), state);
        events
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_cursor_tool_use(
    state: &mut CursorFileState,
    block: &Value,
    idx: usize,
    ts_ms: i64,
    project_id: Option<String>,
    session_id: Option<String>,
    is_subagent: bool,
    subagent_id: Option<&str>,
    out: &mut Vec<NewEvent>,
) {
    let raw_name = block
        .get("name")
        .or_else(|| block.pointer("/function/name"))
        .and_then(Value::as_str)
        .unwrap_or("unknown_tool");
    let input_val = block
        .get("input")
        .or_else(|| block.get("arguments"))
        .or_else(|| block.pointer("/function/arguments"))
        .unwrap_or(&Value::Null);
    let parsed_input_owned: Value;
    let input_ref = if let Some(s) = input_val.as_str() {
        parsed_input_owned = serde_json::from_str::<Value>(s).unwrap_or_else(|_| input_val.clone());
        &parsed_input_owned
    } else {
        input_val
    };

    let call_id = block
        .get("id")
        .or_else(|| block.get("tool_use_id"))
        .or_else(|| block.get("toolCallId"))
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| format!("cursor-t:{}:{idx}", state.line_seq));

    let tool_name = normalize_cursor_tool_name(raw_name, input_ref);
    let (input_blob, hint) = format_cursor_input(&tool_name, input_ref);
    let prefix = if is_subagent { "[subagent] " } else { "" };
    let summary = if hint.is_empty() {
        format!("{prefix}{tool_name}")
    } else {
        format!("{prefix}{tool_name}: {hint}")
    };

    state.pending.insert(
        call_id.clone(),
        PendingCursorCall {
            tool_name: tool_name.clone(),
            started_ms: ts_ms,
            input: input_blob.clone(),
            summary: summary.clone(),
        },
    );

    // Emit as `Completed` with `tool_error = None, output = None` so calls from
    // output-omitting JSONL transcripts never get stuck forever as `Running`,
    // while `Store` monotone terminal enrichment seamlessly attaches outputs,
    // exit codes, and `Failed`/`Denied` verdicts if a `tool_result` or Layer 2
    // `state.vscdb` bubble arrives!
    out.push(NewEvent {
        ts_ms,
        project_id,
        source_kind: SourceKind::Agent,
        source_name: "cursor".into(),
        session_id,
        call_id: Some(call_id),
        parent_call_id: None,
        event_kind: EventKind::ToolCall,
        tool_name: Some(tool_name),
        host_status: Some(HostStatus::Completed),
        tool_error: None,
        exit_code: None,
        duration_ms: None,
        severity: None,
        summary: sanitize_summary(&summary),
        input: input_blob,
        output: None,
        metadata: Some(serde_json::json!({
            "transport": "agent-transcript",
            "surface": "ide",
            "subagent": is_subagent,
            "subagent_id": subagent_id,
            "cwd": state.cwd,
        })),
    });
}

#[allow(clippy::too_many_arguments)]
fn emit_cursor_tool_result(
    state: &mut CursorFileState,
    block: &Value,
    ts_ms: i64,
    project_id: Option<String>,
    session_id: Option<String>,
    is_subagent: bool,
    subagent_id: Option<&str>,
    out: &mut Vec<NewEvent>,
) {
    let Some(call_id) = block
        .get("tool_use_id")
        .or_else(|| block.get("toolCallId"))
        .or_else(|| block.get("id"))
        .and_then(Value::as_str)
    else {
        return;
    };
    let output_blob =
        extract_cursor_result_blob(block.get("content").or_else(|| block.get("output")));
    let text = output_blob
        .as_ref()
        .map(|b| b.content.as_str())
        .unwrap_or("");
    let exit_code = extract_cursor_exit_code(text, Some(block));
    let is_error = block
        .get("is_error")
        .or_else(|| block.get("isError"))
        .and_then(Value::as_bool)
        .unwrap_or(false)
        || exit_code.is_some_and(|c| c != 0);
    let pending = state.pending.remove(call_id);
    let duration_ms = pending
        .as_ref()
        .map(|p| ts_ms.saturating_sub(p.started_ms))
        .filter(|&d| (0..=3_600_000).contains(&d));
    let tool_name = pending.as_ref().map(|p| p.tool_name.clone());
    let mut summary = pending
        .as_ref()
        .map(|p| p.summary.clone())
        .unwrap_or_default();
    if !summary.is_empty() {
        if let Some(code) = exit_code.filter(|&c| c != 0) {
            summary.push_str(&format!(" (exit {code})"));
        } else if is_error {
            summary.push_str(" (error)");
        }
    }

    out.push(NewEvent {
        ts_ms,
        project_id,
        source_kind: SourceKind::Agent,
        source_name: "cursor".into(),
        session_id,
        call_id: Some(call_id.to_string()),
        parent_call_id: None,
        event_kind: EventKind::ToolCall,
        tool_name,
        host_status: Some(HostStatus::Completed),
        tool_error: Some(is_error),
        exit_code,
        duration_ms,
        severity: None,
        summary: sanitize_summary(&summary),
        input: pending.and_then(|p| p.input),
        output: output_blob,
        metadata: Some(serde_json::json!({
            "transport": "agent-transcript",
            "surface": "ide",
            "subagent": is_subagent,
            "subagent_id": subagent_id,
            "cwd": state.cwd,
        })),
    });
}

fn infer_cursor_scope_from_doc(state: &mut CursorFileState, doc: &Value) {
    if state.scope.primary_id().is_some() {
        return;
    }
    if let Some(cwd) = doc.get("cwd").and_then(Value::as_str) {
        let scope = ProjectScope::from_cwd(Path::new(cwd));
        if scope.primary_id().is_some() {
            state.cwd = Some(cwd.to_string());
            state.scope = scope;
            return;
        }
    }
    let mut inputs: Vec<&Value> = Vec::new();
    if let Some(blocks) = doc
        .pointer("/message/content")
        .or_else(|| doc.get("content"))
        .and_then(Value::as_array)
    {
        for b in blocks {
            if let Some(i) = b.get("input") {
                inputs.push(i);
            }
        }
    }
    if let Some(i) = doc.pointer("/tool_use/input") {
        inputs.push(i);
    }
    for inp in inputs {
        if let Some((dir, scope)) = infer_scope_from_cursor_args(inp) {
            state.cwd = Some(dir);
            state.scope = scope;
            return;
        }
    }
}

pub(crate) fn infer_scope_from_cursor_args(args: &Value) -> Option<(String, ProjectScope)> {
    for key in [
        "working_directory",
        "cwd",
        "path",
        "file_path",
        "target_file",
        "relative_workspace_path",
    ] {
        if let Some(raw) = args.get(key).and_then(Value::as_str)
            && let Some(found) = scope_from_abs_path(raw)
        {
            return Some(found);
        }
    }
    None
}

pub(crate) fn infer_scope_from_cursor_result(result: &Value) -> Option<(String, ProjectScope)> {
    for key in ["resultingWorkingDirectory", "cwd", "workingDirectory"] {
        if let Some(raw) = result.get(key).and_then(Value::as_str)
            && let Some(found) = scope_from_abs_path(raw)
        {
            return Some(found);
        }
    }
    None
}

fn scope_from_abs_path(raw: &str) -> Option<(String, ProjectScope)> {
    let p = Path::new(raw.trim());
    if !p.is_absolute() {
        return None;
    }
    let dir = if p.is_dir() {
        Some(p)
    } else {
        p.ancestors().find(|a| a.is_dir())
    }?;
    let scope = ProjectScope::from_cwd(dir);
    if scope.primary_id().is_some() {
        Some((dir.to_string_lossy().into_owned(), scope))
    } else {
        None
    }
}

fn cursor_slug_from_path(path: &Path) -> Option<String> {
    let comps: Vec<String> = path
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    let idx = comps.iter().position(|c| c == "agent-transcripts")?;
    idx.checked_sub(1).map(|i| comps[i].clone())
}

fn cursor_session_id_from_path(path: &Path) -> Option<String> {
    let comps: Vec<String> = path
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    if let Some(sub_idx) = comps.iter().position(|c| c == "subagents") {
        // `<session-uuid>/subagents/<subagent-id>.jsonl` -> parent `<session-uuid>`
        if let Some(parent_idx) = sub_idx.checked_sub(1)
            && comps[parent_idx] != "agent-transcripts"
        {
            return Some(comps[parent_idx].clone());
        }
    }
    path.file_stem().map(|s| s.to_string_lossy().into_owned())
}

fn parse_cursor_ts_ms(doc: &Value) -> Option<i64> {
    let v = doc
        .get("timestamp")
        .or_else(|| doc.get("createdAt"))
        .or_else(|| doc.get("created_at"))?;
    if let Some(s) = v.as_str() {
        return parse_rfc3339_ms(s);
    }
    v.as_i64()
        .map(|n| if n < 10_000_000_000 { n * 1000 } else { n })
}

pub(crate) fn normalize_cursor_tool_name(raw_name: &str, args: &Value) -> String {
    if matches!(raw_name, "call_mcp_tool" | "mcp_call") {
        let server = args
            .get("server")
            .or_else(|| args.get("server_name"))
            .and_then(Value::as_str)
            .unwrap_or("mcp");
        let tool = args
            .get("tool")
            .or_else(|| args.get("tool_name"))
            .or_else(|| args.get("name"))
            .and_then(Value::as_str)
            .unwrap_or("call");
        return format!("mcp.{server}.{tool}");
    }
    raw_name.to_string()
}

pub(crate) fn format_cursor_input(tool_name: &str, args: &Value) -> (Option<RawBlob>, String) {
    match tool_name {
        "Shell" | "run_terminal_cmd" | "run_terminal_command" | "Bash" | "terminal" => {
            if let Some(cmd) = args
                .get("command")
                .or_else(|| args.get("cmd"))
                .and_then(Value::as_str)
            {
                let first = cmd.lines().next().unwrap_or("").to_string();
                return (Some(RawBlob::new(BlobKind::Command, cmd)), first);
            }
        }
        "StrReplace" | "edit_file" | "search_replace" | "MultiEdit" | "apply_patch" => {
            let path = args
                .get("path")
                .or_else(|| args.get("file_path"))
                .or_else(|| args.get("target_file"))
                .or_else(|| args.get("relative_workspace_path"))
                .and_then(Value::as_str)
                .unwrap_or("file");
            if let Some(patch) = args
                .get("patch")
                .or_else(|| args.get("diff"))
                .and_then(Value::as_str)
            {
                return (Some(RawBlob::new(BlobKind::Diff, patch)), short_path(path));
            }
            if let Some(edits) = args.get("edits").and_then(Value::as_array) {
                let mut diff = format!("--- a/{path}\n+++ b/{path}\n");
                for (i, edit) in edits.iter().enumerate() {
                    diff.push_str(&format!("@@ edit {} @@\n", i + 1));
                    let old_s = edit
                        .get("old_string")
                        .or_else(|| edit.get("old_str"))
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let new_s = edit
                        .get("new_string")
                        .or_else(|| edit.get("new_str"))
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    for l in old_s.lines() {
                        diff.push('-');
                        diff.push_str(l);
                        diff.push('\n');
                    }
                    for l in new_s.lines() {
                        diff.push('+');
                        diff.push_str(l);
                        diff.push('\n');
                    }
                }
                return (Some(RawBlob::new(BlobKind::Diff, diff)), short_path(path));
            }
            let old_s = args
                .get("old_string")
                .or_else(|| args.get("old_str"))
                .and_then(Value::as_str);
            let new_s = args
                .get("new_string")
                .or_else(|| args.get("new_str"))
                .or_else(|| args.get("code_edit"))
                .and_then(Value::as_str);
            if let (Some(old_s), Some(new_s)) = (old_s, new_s) {
                let mut diff = format!("--- a/{path}\n+++ b/{path}\n@@ edit @@\n");
                for l in old_s.lines() {
                    diff.push('-');
                    diff.push_str(l);
                    diff.push('\n');
                }
                for l in new_s.lines() {
                    diff.push('+');
                    diff.push_str(l);
                    diff.push('\n');
                }
                return (Some(RawBlob::new(BlobKind::Diff, diff)), short_path(path));
            }
            if let Some(code_edit) = args.get("code_edit").and_then(Value::as_str) {
                let instr = args
                    .get("instructions")
                    .and_then(Value::as_str)
                    .unwrap_or("edit");
                let diff = format!("--- a/{path}\n+++ b/{path}\n@@ {instr} @@\n{code_edit}\n");
                return (Some(RawBlob::new(BlobKind::Diff, diff)), short_path(path));
            }
        }
        "Write" | "write_file" | "create_file" => {
            let path = args
                .get("path")
                .or_else(|| args.get("file_path"))
                .or_else(|| args.get("target_file"))
                .and_then(Value::as_str)
                .unwrap_or("file");
            if let Some(content) = args
                .get("contents")
                .or_else(|| args.get("content"))
                .and_then(Value::as_str)
            {
                let mut diff = format!("--- /dev/null\n+++ b/{path}\n@@ new file @@\n");
                for l in content.lines().take(200) {
                    diff.push('+');
                    diff.push_str(l);
                    diff.push('\n');
                }
                return (Some(RawBlob::new(BlobKind::Diff, diff)), short_path(path));
            }
        }
        "Read" | "read_file" | "Grep" | "grep" | "grep_search" | "Glob" | "LS" | "list_dir"
        | "Delete" | "delete_file" | "codebase_search" | "file_search" | "web_search" => {
            let hint = args
                .get("path")
                .or_else(|| args.get("file_path"))
                .or_else(|| args.get("target_file"))
                .or_else(|| args.get("relative_workspace_path"))
                .or_else(|| args.get("target_directory"))
                .or_else(|| args.get("pattern"))
                .or_else(|| args.get("search_term"))
                .or_else(|| args.get("query"))
                .and_then(Value::as_str)
                .map(|s| {
                    if s.starts_with('/') || s.contains('/') {
                        short_path(s)
                    } else {
                        s.lines().next().unwrap_or("").to_string()
                    }
                })
                .unwrap_or_default();
            let pretty = serde_json::to_string_pretty(args).unwrap_or_default();
            return (Some(RawBlob::new(BlobKind::Json, pretty)), hint);
        }
        _ => {}
    }

    if args.is_null() {
        return (None, String::new());
    }
    let hint = [
        "command",
        "cmd",
        "path",
        "file_path",
        "target_file",
        "relative_workspace_path",
        "target_directory",
        "pattern",
        "search_term",
        "query",
    ]
    .iter()
    .find_map(|k| args.get(k).and_then(Value::as_str))
    .map(|s| {
        if s.starts_with('/') {
            short_path(s)
        } else {
            s.lines().next().unwrap_or("").to_string()
        }
    })
    .unwrap_or_default();
    let pretty = serde_json::to_string_pretty(args).unwrap_or_default();
    (Some(RawBlob::new(BlobKind::Json, pretty)), hint)
}

pub(crate) fn extract_cursor_result_blob(val: Option<&Value>) -> Option<RawBlob> {
    let v = val?;
    match v {
        Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                return None;
            }
            // Cursor `toolFormerData.result` is often a JSON-encoded string!
            if (trimmed.starts_with('{') || trimmed.starts_with('['))
                && let Ok(inner) = serde_json::from_str::<Value>(trimmed)
            {
                return extract_cursor_result_value(&inner);
            }
            Some(RawBlob::new(BlobKind::Output, s.clone()))
        }
        Value::Object(_) | Value::Array(_) => extract_cursor_result_value(v),
        _ => None,
    }
}

fn extract_cursor_result_value(v: &Value) -> Option<RawBlob> {
    match v {
        Value::Object(map) => {
            if map.is_empty() {
                // Empty `{}` carries zero diagnostic content and must never shadow `error`.
                return None;
            }
            let text = extract_cursor_result_object(v);
            if !text.is_empty() {
                return Some(RawBlob::new(BlobKind::Output, text));
            }
            serde_json::to_string_pretty(v)
                .ok()
                .map(|pretty| RawBlob::new(BlobKind::Json, pretty))
        }
        Value::Array(arr) => {
            if arr.is_empty() {
                return None;
            }
            let joined = arr
                .iter()
                .filter_map(|i| i.get("text").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join("\n");
            if !joined.is_empty() {
                Some(RawBlob::new(BlobKind::Output, joined))
            } else {
                serde_json::to_string_pretty(v)
                    .ok()
                    .map(|pretty| RawBlob::new(BlobKind::Json, pretty))
            }
        }
        _ => None,
    }
}

pub(crate) fn extract_cursor_diff_chunks(obj: &Value) -> Option<String> {
    let chunks = obj.pointer("/diff/chunks").and_then(Value::as_array)?;
    let mut out = String::new();
    for chunk in chunks {
        let Some(diff_s) = chunk.get("diffString").and_then(Value::as_str) else {
            continue;
        };
        if diff_s.trim().is_empty() {
            continue;
        }
        if let (Some(old_s), Some(new_s)) = (
            chunk.get("oldStart").and_then(Value::as_i64),
            chunk.get("newStart").and_then(Value::as_i64),
        ) {
            let old_l = chunk.get("oldLines").and_then(Value::as_i64).unwrap_or(0);
            let new_l = chunk.get("newLines").and_then(Value::as_i64).unwrap_or(0);
            out.push_str(&format!("@@ -{old_s},{old_l} +{new_s},{new_l} @@\n"));
        }
        out.push_str(diff_s);
        if !out.ends_with('\n') {
            out.push('\n');
        }
    }
    (!out.is_empty()).then_some(out)
}

pub(crate) fn extract_cursor_error_text(val: Option<&Value>) -> String {
    let Some(v) = val else {
        return String::new();
    };
    match v {
        Value::String(s) => {
            if s.trim_start().starts_with('{')
                && let Ok(inner) = serde_json::from_str::<Value>(s)
            {
                let extracted = extract_cursor_error_object(&inner);
                if !extracted.is_empty() {
                    return extracted;
                }
            }
            s.clone()
        }
        Value::Object(_) => extract_cursor_error_object(v),
        _ => String::new(),
    }
}

fn extract_cursor_error_object(obj: &Value) -> String {
    let model_msg = obj
        .get("modelVisibleErrorMessage")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let client_msg = obj
        .get("clientVisibleErrorMessage")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    match (model_msg, client_msg) {
        (Some(m), Some(c)) if m == c => m.to_string(),
        (Some(m), Some(c)) if m.len() >= c.len() => m.to_string(),
        (Some(m), Some(c)) => format!("{c}\n{m}"),
        (Some(m), None) => m.to_string(),
        (None, Some(c)) => c.to_string(),
        (None, None) => obj
            .get("message")
            .or_else(|| obj.get("error"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
    }
}

fn extract_cursor_result_object(obj: &Value) -> String {
    if let Some(out) = obj
        .get("output")
        .or_else(|| obj.get("aggregatedOutput"))
        .or_else(|| obj.get("result"))
        .and_then(Value::as_str)
        && !out.is_empty()
    {
        return out.to_string();
    }
    if let Some(diff_s) = obj.get("diff").and_then(Value::as_str)
        && !diff_s.is_empty()
    {
        return diff_s.to_string();
    }
    if let Some(diff_chunks) = extract_cursor_diff_chunks(obj) {
        return diff_chunks;
    }
    if let Some(contents) = obj.get("contents").and_then(Value::as_str)
        && !contents.is_empty()
    {
        return contents.to_string();
    }
    if let Some(files) = obj.get("files").and_then(Value::as_array) {
        let names: Vec<String> = files
            .iter()
            .filter_map(|f| {
                let name = f.get("name").and_then(Value::as_str)?;
                let is_dir = f
                    .get("isDirectory")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                Some(if is_dir {
                    format!("{name}/")
                } else {
                    name.to_string()
                })
            })
            .collect();
        if !names.is_empty() {
            return names.join("\n");
        }
    }
    if let Some(results) = obj.get("codeResults").and_then(Value::as_array) {
        let lines: Vec<String> = results
            .iter()
            .take(50)
            .filter_map(|r| {
                let block = r.get("codeBlock").unwrap_or(r);
                let path = block
                    .get("relativeWorkspacePath")
                    .or_else(|| block.get("filePath"))
                    .and_then(Value::as_str)?;
                let range = block.get("range").and_then(|rg| {
                    let s = rg.pointer("/startPosition/line").and_then(Value::as_i64)?;
                    let e = rg.pointer("/endPosition/line").and_then(Value::as_i64)?;
                    Some(format!(" (L{s}-L{e})"))
                });
                Some(format!("{path}{}", range.unwrap_or_default()))
            })
            .collect();
        if !lines.is_empty() {
            return lines.join("\n");
        }
    }
    if let Some(refs) = obj.get("references").and_then(Value::as_array) {
        let lines: Vec<String> = refs
            .iter()
            .take(25)
            .filter_map(|r| {
                let title = r.get("title").and_then(Value::as_str).unwrap_or("").trim();
                let url = r.get("url").and_then(Value::as_str).unwrap_or("").trim();
                match (title.is_empty(), url.is_empty()) {
                    (false, false) => Some(format!("{title} — {url}")),
                    (false, true) => Some(title.to_string()),
                    (true, false) => Some(url.to_string()),
                    (true, true) => None,
                }
            })
            .collect();
        if !lines.is_empty() {
            return lines.join("\n");
        }
    }
    if let Some(deleted) = obj.get("fileDeletedSuccessfully").and_then(Value::as_bool) {
        return if deleted {
            "File deleted.".to_string()
        } else {
            "File delete failed.".to_string()
        };
    }
    if let Some(applied) = obj.get("isApplied").and_then(Value::as_bool) {
        return if applied {
            "Edit applied.".to_string()
        } else {
            "Edit not applied.".to_string()
        };
    }
    let stdout = obj.get("stdout").and_then(Value::as_str).unwrap_or("");
    let stderr = obj.get("stderr").and_then(Value::as_str).unwrap_or("");
    let err = obj.get("error").and_then(Value::as_str).unwrap_or("");
    match (stdout.is_empty(), stderr.is_empty()) {
        (false, false) => format!("{stdout}\n--- stderr ---\n{stderr}"),
        (false, true) => stdout.to_string(),
        (true, false) => stderr.to_string(),
        (true, true) if !err.is_empty() => err.to_string(),
        _ => String::new(),
    }
}

pub(crate) fn extract_cursor_exit_code(text: &str, obj: Option<&Value>) -> Option<i32> {
    if let Some(v) = obj {
        if let Some(code) = v
            .get("exitCode")
            .or_else(|| v.get("exit_code"))
            .or_else(|| v.pointer("/result/exitCode"))
            .or_else(|| v.pointer("/result/exit_code"))
            .and_then(Value::as_i64)
        {
            return Some(code as i32);
        }
        if let Some(res_s) = v.get("result").and_then(Value::as_str)
            && res_s.trim_start().starts_with('{')
            && let Ok(inner) = serde_json::from_str::<Value>(res_s)
            && let Some(code) = inner
                .get("exitCode")
                .or_else(|| inner.get("exit_code"))
                .and_then(Value::as_i64)
        {
            return Some(code as i32);
        }
    }
    for line in text.lines().take(10) {
        let t = line.trim();
        for prefix in [
            "Exit code ",
            "Command exited with code ",
            "exit status ",
            "Process exited with code ",
        ] {
            if let Some(rest) = t.strip_prefix(prefix)
                && let Some(tok) = rest.split_whitespace().next()
                && let Ok(code) = tok.trim_end_matches(['.', ':']).parse::<i32>()
            {
                return Some(code);
            }
        }
    }
    None
}

fn short_path(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        scope::ProjectId,
        store::{QueryFilter, Store},
    };

    #[test]
    fn resolves_hyphenated_cursor_project_slug_via_workspace_json_and_greedy_fs_walk() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("tell-tail-teardown");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        let canon = repo.canonicalize().unwrap();

        let slug = canon
            .to_string_lossy()
            .trim_start_matches('/')
            .replace('/', "-");

        // 1. Greedy FS walk resolves hyphenated directory cleanly with NO workspaceStorage
        let mut r_fs = CursorWorkspaceResolver::new(None);
        assert_eq!(r_fs.resolve_slug(&slug), Some(canon.clone()));

        // 2. `workspaceStorage/*/workspace.json` resolves exact folder URI too
        let ws_root = tmp.path().join("workspaceStorage");
        let ws_entry = ws_root.join("abc123");
        std::fs::create_dir_all(&ws_entry).unwrap();
        std::fs::write(
            ws_entry.join("workspace.json"),
            serde_json::json!({ "folder": format!("file://{}", canon.display()) }).to_string(),
        )
        .unwrap();
        let mut r_ws = CursorWorkspaceResolver::new(Some(ws_root));
        assert_eq!(r_ws.resolve_slug(&slug), Some(canon));
    }

    #[test]
    fn parses_cursor_flat_and_subagent_transcripts_with_diff_shell_and_pruning() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("my-cursor-app");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        let canon = repo.canonicalize().unwrap();
        let slug = canon
            .to_string_lossy()
            .trim_start_matches('/')
            .replace('/', "-");

        let proj_dir = tmp.path().join("projects").join(&slug);
        let transcript = proj_dir.join("agent-transcripts/sess-c1.jsonl");
        let subagent = proj_dir.join("agent-transcripts/sess-c1/subagents/sub-9.jsonl");

        let repo_id = ProjectId::at(&repo).unwrap();
        let store = Store::ephemeral().unwrap();
        let mut parser = CursorTranscriptParser::with_workspace_storage(None);

        // Shape A (Anthropic-style content array) with StrReplace
        let line1 = serde_json::json!({
            "role": "assistant",
            "timestamp": "2026-12-08T14:00:00Z",
            "message": {
                "content": [{
                    "type": "tool_use",
                    "id": "call_cur_1",
                    "name": "StrReplace",
                    "input": {
                        "path": canon.join("src/lib.rs").display().to_string(),
                        "old_string": "let x = 1;",
                        "new_string": "let x = 2;"
                    }
                }]
            }
        });
        // Shape B (flat tool_use) inside a nested subagent transcript
        let line2 = serde_json::json!({
            "role": "assistant",
            "timestamp": "2026-12-08T14:00:02Z",
            "tool_use": {
                "id": "call_cur_2",
                "name": "Shell",
                "input": { "command": "cargo test --lib" }
            }
        });

        for ev in parser.parse_line(&transcript, line1.to_string().as_bytes()) {
            store.ingest(ev).unwrap();
        }
        for ev in parser.parse_line(&subagent, line2.to_string().as_bytes()) {
            store.ingest(ev).unwrap();
        }

        let events = store
            .query(&QueryFilter {
                project_id: Some(repo_id.0),
                source_name: Some("cursor".into()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(events.len(), 2);

        let edit = events
            .iter()
            .find(|e| e.call_id.as_deref() == Some("call_cur_1"))
            .unwrap();
        let edit_detail = store.detail(edit.seq).unwrap().unwrap();
        assert_eq!(edit_detail.input.as_ref().unwrap().kind, BlobKind::Diff);
        assert!(
            edit_detail
                .input
                .as_ref()
                .unwrap()
                .content
                .contains("+let x = 2;")
        );

        let sh = events
            .iter()
            .find(|e| e.call_id.as_deref() == Some("call_cur_2"))
            .unwrap();
        assert!(sh.summary.starts_with("[subagent] Shell:"));
        assert_eq!(sh.session_id.as_deref(), Some("sess-c1"));
        assert_eq!(sh.metadata.as_ref().unwrap()["subagent"], true);

        // Verify non-transcript dirs are pruned
        assert!(parser.should_descend(&proj_dir, 0));
        assert!(parser.should_descend(&proj_dir.join("agent-transcripts"), 1));
        assert!(!parser.should_descend(&proj_dir.join("mcps"), 1));
        assert!(!parser.should_descend(&proj_dir.join("terminals"), 1));
    }

    #[cfg(unix)]
    #[test]
    fn greedy_unmangle_resolves_through_execute_only_0111_ancestor_dir() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::tempdir().unwrap();
        let locked_parent = tmp.path().join("restricted-parent");
        let repo = locked_parent.join("my-hyphen-repo");
        std::fs::create_dir_all(&repo).unwrap();
        let canon = repo.canonicalize().unwrap();
        let slug = canon
            .to_string_lossy()
            .trim_start_matches('/')
            .replace('/', "-");

        // Strip read permission (`0111` execute-only) from the intermediate ancestor.
        std::fs::set_permissions(&locked_parent, std::fs::Permissions::from_mode(0o111)).unwrap();
        let resolved = greedy_unmangle_slug(&slug);
        // Restore permissions before tempdir drops.
        let _ = std::fs::set_permissions(&locked_parent, std::fs::Permissions::from_mode(0o755));

        assert_eq!(
            resolved,
            Some(canon),
            "slug unmangling must succeed via stat() probing even when ancestor lacks +r"
        );
    }
}
