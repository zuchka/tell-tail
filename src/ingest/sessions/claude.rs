//! Zero-mutation passive Claude Code CLI & Claude Desktop Code channel JSONL
//! session watcher (including nested subagents and Claude-managed worktrees).
//!
//! Fixes every limitation in Tell-Tail v0.7:
//! - Works cross-platform (macOS, Linux, Windows) with zero global settings.json edits.
//! - Watches ALL project directories and `subagents/*.jsonl` (no 128-dir cap!).
//! - Pairs `tool_use` + `tool_result` by `tool_use_id`, extracting Bash commands,
//!   synthesized unified diffs for Edit/MultiEdit/Write, MCP arguments, exact errors, and durations.
//! - Attributes Claude Desktop Code sessions (`claude-code-sessions/*/*/local_*.json`)
//!   to `source_name = "claude-desktop"` while explicitly ignoring Chat and Cowork.
//! - True project scoping via verified `cwd` + Claude-managed worktree resolution.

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
    time::{Duration, Instant, SystemTime},
};

pub fn default_claude_projects_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("CLAUDE_CONFIG_DIR").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(dir).join("projects"));
    }
    platform::home_dir()
        .ok()
        .map(|h| h.join(".claude/projects"))
}

/// Platform directory where Claude Desktop stores **Code tab** session manifests
/// (`claude-code-sessions/<account>/<org>/local_*.json`).
/// Explicitly ignores Chat logs and Cowork (`local-agent-mode-sessions/`).
pub fn default_claude_desktop_code_sessions_dir() -> Option<PathBuf> {
    if let Some(dir) =
        std::env::var_os("CLAUDE_DESKTOP_CODE_SESSIONS_DIR").filter(|v| !v.is_empty())
    {
        return Some(PathBuf::from(dir));
    }
    #[cfg(target_os = "macos")]
    {
        platform::home_dir()
            .ok()
            .map(|h| h.join("Library/Application Support/Claude/claude-code-sessions"))
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
            return Some(PathBuf::from(xdg).join("Claude/claude-code-sessions"));
        }
        platform::home_dir()
            .ok()
            .map(|h| h.join(".config/Claude/claude-code-sessions"))
    }
    #[cfg(windows)]
    {
        std::env::var_os("APPDATA")
            .filter(|v| !v.is_empty())
            .map(|d| PathBuf::from(d).join("Claude\\claude-code-sessions"))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct DesktopCodeMeta {
    pub cli_session_id: String,
    pub repo_path: Option<String>,
    pub worktree_path: Option<String>,
    pub branch: Option<String>,
    pub title: Option<String>,
}

const MAX_DESKTOP_MANIFESTS: usize = 256;
const HOOK_MAX_DESKTOP_MANIFESTS: usize = 32;
const MANIFEST_REFRESH_TTL: Duration = Duration::from_secs(2);

/// Lightweight, read-only index over Claude Desktop's `claude-code-sessions/*/*/local_*.json`
/// manifests. Holds zero idle file descriptors and strictly ignores Cowork/Chat directories.
#[derive(Default)]
struct DesktopCodeManifestIndex {
    root: Option<PathBuf>,
    last_refresh: Option<Instant>,
    by_session_id: HashMap<String, DesktopCodeMeta>,
    by_worktree_path: HashMap<String, DesktopCodeMeta>,
}

impl DesktopCodeManifestIndex {
    fn new(root: Option<PathBuf>) -> Self {
        Self {
            root,
            last_refresh: None,
            by_session_id: HashMap::new(),
            by_worktree_path: HashMap::new(),
        }
    }

    fn lookup(&mut self, session_id: Option<&str>, cwd: Option<&str>) -> Option<DesktopCodeMeta> {
        self.refresh_if_stale();
        if let Some(sid) = session_id
            && let Some(meta) = self.by_session_id.get(sid)
        {
            return Some(meta.clone());
        }
        if let Some(c) = cwd {
            if let Some(meta) = self.by_worktree_path.get(c) {
                return Some(meta.clone());
            }
            if let Ok(canon) = Path::new(c).canonicalize() {
                let s = canon.to_string_lossy();
                if let Some(meta) = self.by_worktree_path.get(s.as_ref()) {
                    return Some(meta.clone());
                }
            }
        }
        None
    }

    fn refresh_if_stale(&mut self) {
        if self
            .last_refresh
            .is_some_and(|t| t.elapsed() < MANIFEST_REFRESH_TTL)
        {
            return;
        }
        self.last_refresh = Some(Instant::now());
        self.by_session_id.clear();
        self.by_worktree_path.clear();

        let Some(root) = self.root.as_deref() else {
            return;
        };
        if !root.exists() {
            return;
        }
        let manifests = collect_desktop_code_manifests(root, MAX_DESKTOP_MANIFESTS);
        for path in manifests {
            let Ok(raw) = platform::read_regular_under_root(root, &path, 512 * 1024) else {
                continue;
            };
            let Ok(doc) = serde_json::from_slice::<Value>(&raw) else {
                continue;
            };
            if let Some(meta) = parse_desktop_code_manifest(&doc) {
                if let Some(wt) = &meta.worktree_path {
                    self.by_worktree_path.insert(wt.clone(), meta.clone());
                    if let Ok(canon) = Path::new(wt).canonicalize() {
                        self.by_worktree_path
                            .insert(canon.to_string_lossy().into_owned(), meta.clone());
                    }
                }
                self.by_session_id.insert(meta.cli_session_id.clone(), meta);
            }
        }
    }
}

/// Fast one-shot lookup for `tt hook claude`. Scans newest manifests first and
/// returns immediately on the first matching `cliSessionId` or `worktree_path`,
/// bounding synchronous I/O to at most `HOOK_MAX_DESKTOP_MANIFESTS` files.
pub(crate) fn lookup_desktop_code_session(
    session_id: Option<&str>,
    cwd: Option<&str>,
) -> Option<DesktopCodeMeta> {
    let root = default_claude_desktop_code_sessions_dir()?;
    lookup_desktop_code_session_in(&root, session_id, cwd)
}

fn lookup_desktop_code_session_in(
    root: &Path,
    session_id: Option<&str>,
    cwd: Option<&str>,
) -> Option<DesktopCodeMeta> {
    if !root.exists() || (session_id.is_none() && cwd.is_none()) {
        return None;
    }
    let canon_cwd = cwd
        .and_then(|c| Path::new(c).canonicalize().ok())
        .map(|p| p.to_string_lossy().into_owned());
    let manifests = collect_desktop_code_manifests(root, HOOK_MAX_DESKTOP_MANIFESTS);
    for path in manifests {
        let Ok(raw) = platform::read_regular_under_root(root, &path, 512 * 1024) else {
            continue;
        };
        let Ok(doc) = serde_json::from_slice::<Value>(&raw) else {
            continue;
        };
        let Some(meta) = parse_desktop_code_manifest(&doc) else {
            continue;
        };
        if session_id.is_some_and(|sid| meta.cli_session_id == sid) {
            return Some(meta);
        }
        if let Some(wt) = meta.worktree_path.as_deref() {
            if cwd.is_some_and(|c| c == wt || Path::new(c).starts_with(Path::new(wt))) {
                return Some(meta);
            }
            if let Some(cc) = canon_cwd.as_deref() {
                let cc_path = Path::new(cc);
                if cc == wt
                    || cc_path.starts_with(Path::new(wt))
                    || Path::new(wt)
                        .canonicalize()
                        .ok()
                        .is_some_and(|p| cc_path.starts_with(&p))
                {
                    return Some(meta);
                }
            }
        }
    }
    None
}

/// Resolve the effective `ProjectScope` for a target directory, anchoring
/// Claude Desktop Code custom worktrees (even outside `.claude/worktrees/`)
/// onto the manifest's `originCwd` so `tt watch <worktree>` and
/// `tt query --project <worktree>` match events emitted by `ClaudeParser`.
pub fn resolve_target_scope(dir: &Path) -> ProjectScope {
    resolve_target_scope_with_desktop_dir(
        dir,
        default_claude_desktop_code_sessions_dir().as_deref(),
    )
}

fn resolve_target_scope_with_desktop_dir(dir: &Path, desktop_root: Option<&Path>) -> ProjectScope {
    let mut scope = ProjectScope::from_cwd(dir);
    let dir_s = dir.to_string_lossy();
    if let Some(root) = desktop_root
        && let Some(meta) = lookup_desktop_code_session_in(root, None, Some(dir_s.as_ref()))
        && let Some(repo) = meta.repo_path.as_deref()
    {
        let wt_name = meta
            .worktree_path
            .as_deref()
            .and_then(|p| Path::new(p).file_name())
            .map(|n| n.to_string_lossy().into_owned());
        scope.merge_origin_repo(Path::new(repo), wt_name);
    }
    scope
}

/// Read-only count of Claude Desktop Code manifests for `tt doctor`.
pub fn count_desktop_code_manifests(root: &Path) -> usize {
    if !root.exists() {
        return 0;
    }
    collect_desktop_code_manifests(root, 5000).len()
}

fn collect_desktop_code_manifests(root: &Path, limit: usize) -> Vec<PathBuf> {
    let mut found: Vec<(SystemTime, PathBuf)> = Vec::new();
    let mut stack = vec![(root.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        if depth > 4 || found.len() >= limit * 2 {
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
            let name = entry.file_name();
            let name_s = name.to_string_lossy();
            if ft.is_dir() {
                // Explicitly ignore Cowork (`local-agent-mode-sessions`) and hidden dirs.
                if name_s == "local-agent-mode-sessions" || name_s.starts_with('.') {
                    continue;
                }
                stack.push((path, depth + 1));
            } else if ft.is_file() && name_s.starts_with("local_") && name_s.ends_with(".json") {
                let mtime = entry
                    .metadata()
                    .ok()
                    .and_then(|m| m.modified().ok())
                    .unwrap_or(SystemTime::UNIX_EPOCH);
                found.push((mtime, path));
            }
        }
    }
    found.sort_by(|a, b| b.0.cmp(&a.0));
    found.truncate(limit);
    found.into_iter().map(|(_, p)| p).collect()
}

fn parse_desktop_code_manifest(doc: &Value) -> Option<DesktopCodeMeta> {
    let cli_session_id = doc
        .get("cliSessionId")
        .or_else(|| doc.get("cli_session_id"))
        .or_else(|| doc.get("sessionId"))
        .or_else(|| doc.get("session_id"))
        .and_then(Value::as_str)?
        .trim()
        .to_string();
    if cli_session_id.is_empty() {
        return None;
    }
    let origin_cwd = doc
        .get("originCwd")
        .or_else(|| doc.get("repoPath"))
        .or_else(|| doc.get("repositoryPath"))
        .or_else(|| doc.get("projectPath"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    let cwd = doc
        .get("cwd")
        .or_else(|| doc.get("workingDirectory"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    let repo_path = origin_cwd.or(cwd).map(str::to_string);
    let worktree_path = doc
        .get("worktreePath")
        .or_else(|| doc.get("worktree_path"))
        .or_else(|| doc.get("worktreeDir"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            // In Claude Desktop Code manifests, when a session runs in a worktree,
            // `originCwd` is the main repo and `cwd` is the worktree path.
            match (origin_cwd, cwd) {
                (Some(o), Some(c)) if o != c => Some(c),
                _ => None,
            }
        })
        .map(str::to_string);
    let branch = doc
        .get("gitBranch")
        .or_else(|| doc.get("branch"))
        .or_else(|| doc.get("branchName"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let title = doc
        .get("title")
        .or_else(|| doc.get("name"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    Some(DesktopCodeMeta {
        cli_session_id,
        repo_path,
        worktree_path,
        branch,
        title,
    })
}

#[derive(Default)]
struct ClaudeFileState {
    session_id: Option<String>,
    agent_id: Option<String>,
    cwd: Option<String>,
    merged_origin_repo: Option<String>,
    scope: ProjectScope,
    pending: HashMap<String, PendingToolUse>,
}

struct PendingToolUse {
    tool_name: String,
    started_ms: i64,
    input: Option<RawBlob>,
    summary: String,
}

pub struct ClaudeParser {
    files: HashMap<PathBuf, ClaudeFileState>,
    desktop_index: DesktopCodeManifestIndex,
}

impl Default for ClaudeParser {
    fn default() -> Self {
        Self::new()
    }
}

impl ClaudeParser {
    pub fn new() -> Self {
        Self::with_desktop_dir(default_claude_desktop_code_sessions_dir())
    }

    pub(crate) fn with_desktop_dir(desktop_code_sessions_dir: Option<PathBuf>) -> Self {
        Self {
            files: HashMap::new(),
            desktop_index: DesktopCodeManifestIndex::new(desktop_code_sessions_dir),
        }
    }
}

impl SessionParser for ClaudeParser {
    fn is_session_file(&self, path: &Path) -> bool {
        path.extension().and_then(|e| e.to_str()) == Some("jsonl")
    }

    fn should_descend(&self, dir: &Path, _depth: usize) -> bool {
        let Some(name) = dir.file_name().and_then(|n| n.to_str()) else {
            return false;
        };
        !name.starts_with('.') && name != "memory"
    }

    fn evict(&mut self, file: &Path) {
        self.files.remove(file);
    }

    fn prime_line(&mut self, file: &Path, line: &[u8]) {
        let Ok(doc) = serde_json::from_slice::<Value>(line) else {
            return;
        };
        let state = self.files.entry(file.to_path_buf()).or_default();
        if let Some(sid) = doc.get("sessionId").and_then(Value::as_str) {
            state.session_id = Some(sid.to_string());
        }
        if let Some(aid) = doc.get("agentId").and_then(Value::as_str) {
            state.agent_id = Some(aid.to_string());
        }
        if let Some(cwd) = doc.get("cwd").and_then(Value::as_str)
            && state.cwd.as_deref() != Some(cwd)
        {
            state.cwd = Some(cwd.to_string());
            state.scope = ProjectScope::from_cwd(Path::new(cwd));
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

        let state = self.files.entry(file.to_path_buf()).or_default();
        if let Some(sid) = doc.get("sessionId").and_then(Value::as_str) {
            state.session_id = Some(sid.to_string());
        }
        if let Some(aid) = doc.get("agentId").and_then(Value::as_str) {
            state.agent_id = Some(aid.to_string());
        }
        if let Some(cwd) = doc.get("cwd").and_then(Value::as_str)
            && state.cwd.as_deref() != Some(cwd)
        {
            state.cwd = Some(cwd.to_string());
            state.merged_origin_repo = None;
            state.scope = ProjectScope::from_cwd(Path::new(cwd));
        }

        let session_id = state
            .session_id
            .clone()
            .or_else(|| file.file_stem().map(|s| s.to_string_lossy().into_owned()));

        let desktop_meta = self
            .desktop_index
            .lookup(session_id.as_deref(), state.cwd.as_deref());
        // Anchor Claude Desktop Code worktrees (including custom worktree locations outside
        // `.claude/worktrees/` or already-deleted worktree dirs) onto the manifest's `originCwd`
        // while keeping any existing worktree ProjectId in `state.scope.ids`.
        // Cached per file/repo so we never repeat `canonicalize` + `.git` walks on every line.
        if let Some(meta) = desktop_meta.as_ref()
            && let Some(repo) = meta.repo_path.as_deref()
            && (state.scope.primary_id().is_none() || meta.worktree_path.is_some())
            && state.merged_origin_repo.as_deref() != Some(repo)
        {
            let wt_name = meta
                .worktree_path
                .as_deref()
                .and_then(|p| Path::new(p).file_name())
                .map(|n| n.to_string_lossy().into_owned());
            state.scope.merge_origin_repo(Path::new(repo), wt_name);
            state.merged_origin_repo = Some(repo.to_string());
        }

        let project_id = state.scope.primary_id();
        let source_name: String = if desktop_meta.is_some() {
            "claude-desktop".into()
        } else {
            "claude-code".into()
        };
        let surface = if desktop_meta.is_some() {
            "claude-desktop-code"
        } else {
            "cli"
        };
        let worktree = state.scope.worktree_name.clone().or_else(|| {
            desktop_meta
                .as_ref()
                .and_then(|m| m.worktree_path.as_deref())
                .and_then(|p| Path::new(p).file_name())
                .map(|n| n.to_string_lossy().into_owned())
        });
        let branch = desktop_meta.as_ref().and_then(|m| m.branch.clone());
        let is_subagent = doc
            .get("isSidechain")
            .and_then(Value::as_bool)
            .unwrap_or(false)
            || state.agent_id.is_some()
            || file.components().any(|c| c.as_os_str() == "subagents");

        let Some(content) = doc.pointer("/message/content").and_then(Value::as_array) else {
            return Vec::new();
        };

        let mut events = Vec::new();
        let rec_type = doc.get("type").and_then(Value::as_str).unwrap_or("");
        let tool_use_result = doc.get("toolUseResult");

        for block in content {
            let block_type = block.get("type").and_then(Value::as_str).unwrap_or("");
            if rec_type == "assistant" && block_type == "tool_use" {
                let Some(call_id) = block.get("id").and_then(Value::as_str) else {
                    continue;
                };
                let tool_name = block
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown_tool")
                    .to_string();
                let input_val = block.get("input").unwrap_or(&Value::Null);
                let (input_blob, hint) = format_claude_input(&tool_name, input_val);
                let prefix = if is_subagent { "[subagent] " } else { "" };
                let summary = if hint.is_empty() {
                    format!("{prefix}{tool_name}")
                } else {
                    format!("{prefix}{tool_name}: {hint}")
                };

                state.pending.insert(
                    call_id.to_string(),
                    PendingToolUse {
                        tool_name: tool_name.clone(),
                        started_ms: ts_ms,
                        input: input_blob.clone(),
                        summary: summary.clone(),
                    },
                );

                events.push(NewEvent {
                    ts_ms,
                    project_id: project_id.clone(),
                    source_kind: SourceKind::Agent,
                    source_name: source_name.clone(),
                    session_id: session_id.clone(),
                    call_id: Some(call_id.to_string()),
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
                    metadata: Some(serde_json::json!({
                        "transport": "session-jsonl",
                        "surface": surface,
                        "subagent": is_subagent,
                        "agent_id": state.agent_id,
                        "cwd": state.cwd,
                        "worktree": worktree,
                        "branch": branch,
                    })),
                });
            } else if rec_type == "user" && block_type == "tool_result" {
                let Some(call_id) = block.get("tool_use_id").and_then(Value::as_str) else {
                    continue;
                };
                let is_error = block
                    .get("is_error")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let text = extract_claude_result_text(block.get("content"), tool_use_result);
                let exit_code = extract_claude_exit_code(&text, tool_use_result);
                let interrupted = tool_use_result
                    .and_then(|r| r.get("interrupted"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false);

                let host_status = if interrupted {
                    HostStatus::Cancelled
                } else if is_error && is_user_denial_text(&text) {
                    HostStatus::Denied
                } else {
                    HostStatus::Completed
                };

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

                events.push(NewEvent {
                    ts_ms,
                    project_id: project_id.clone(),
                    source_kind: SourceKind::Agent,
                    source_name: source_name.clone(),
                    session_id: session_id.clone(),
                    call_id: Some(call_id.to_string()),
                    parent_call_id: None,
                    event_kind: EventKind::ToolCall,
                    tool_name,
                    host_status: Some(host_status),
                    tool_error: Some(is_error || exit_code.is_some_and(|c| c != 0)),
                    exit_code,
                    duration_ms,
                    severity: None,
                    summary: sanitize_summary(&summary),
                    input: pending.and_then(|p| p.input),
                    output: (!text.is_empty()).then(|| RawBlob::new(BlobKind::Output, text)),
                    metadata: Some(serde_json::json!({
                        "transport": "session-jsonl",
                        "surface": surface,
                        "subagent": is_subagent,
                        "agent_id": state.agent_id,
                        "cwd": state.cwd,
                        "worktree": worktree,
                        "branch": branch,
                    })),
                });
            }
        }
        events
    }
}

pub(crate) fn is_user_denial_text(text: &str) -> bool {
    let low = text.to_ascii_lowercase();
    low.contains("user doesn't want to proceed")
        || low.contains("rejected tool use")
        || low.contains("permission denied by user")
}

pub(crate) fn format_claude_input(tool_name: &str, input: &Value) -> (Option<RawBlob>, String) {
    match tool_name {
        "Bash" => {
            if let Some(cmd) = input.get("command").and_then(Value::as_str) {
                let first = cmd.lines().next().unwrap_or("").to_string();
                return (Some(RawBlob::new(BlobKind::Command, cmd)), first);
            }
        }
        "Edit" | "MultiEdit" => {
            let path = input
                .get("file_path")
                .and_then(Value::as_str)
                .unwrap_or("file");
            if let Some(edits) = input.get("edits").and_then(Value::as_array) {
                let mut diff = format!("--- a/{path}\n+++ b/{path}\n");
                for (i, edit) in edits.iter().enumerate() {
                    diff.push_str(&format!("@@ edit {} @@\n", i + 1));
                    let old_s = edit.get("old_string").and_then(Value::as_str).unwrap_or("");
                    let new_s = edit.get("new_string").and_then(Value::as_str).unwrap_or("");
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
            let old_s = input
                .get("old_string")
                .and_then(Value::as_str)
                .unwrap_or("");
            let new_s = input
                .get("new_string")
                .and_then(Value::as_str)
                .unwrap_or("");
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
        "Write" => {
            let path = input
                .get("file_path")
                .and_then(Value::as_str)
                .unwrap_or("file");
            let content = input.get("content").and_then(Value::as_str).unwrap_or("");
            let mut diff = format!("--- /dev/null\n+++ b/{path}\n@@ new file @@\n");
            for l in content.lines().take(200) {
                diff.push('+');
                diff.push_str(l);
                diff.push('\n');
            }
            return (Some(RawBlob::new(BlobKind::Diff, diff)), short_path(path));
        }
        "Read" | "Glob" | "Grep" => {
            let hint = input
                .get("file_path")
                .or_else(|| input.get("pattern"))
                .or_else(|| input.get("path"))
                .and_then(Value::as_str)
                .map(short_path)
                .unwrap_or_default();
            let pretty = serde_json::to_string_pretty(input).unwrap_or_default();
            return (Some(RawBlob::new(BlobKind::Json, pretty)), hint);
        }
        _ => {}
    }
    if input.is_null() {
        (None, String::new())
    } else {
        let hint = input
            .get("description")
            .or_else(|| input.get("command"))
            .or_else(|| input.get("file_path"))
            .or_else(|| input.get("query"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .lines()
            .next()
            .unwrap_or("")
            .to_string();
        let pretty = serde_json::to_string_pretty(input).unwrap_or_default();
        (Some(RawBlob::new(BlobKind::Json, pretty)), hint)
    }
}

fn short_path(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string())
}

pub(crate) fn extract_claude_result_text(
    content: Option<&Value>,
    tool_use_result: Option<&Value>,
) -> String {
    if let Some(res) = tool_use_result {
        if let Some(s) = res.as_str()
            && !s.is_empty()
        {
            return s.to_string();
        }
        let stdout = res.get("stdout").and_then(Value::as_str).unwrap_or("");
        let stderr = res.get("stderr").and_then(Value::as_str).unwrap_or("");
        if !stdout.is_empty() || !stderr.is_empty() {
            if stderr.is_empty() {
                return stdout.to_string();
            } else if stdout.is_empty() {
                return stderr.to_string();
            } else {
                return format!("{stdout}\n--- stderr ---\n{stderr}");
            }
        }
    }
    match content {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(arr)) => arr
            .iter()
            .filter_map(|item| {
                (item.get("type").and_then(Value::as_str) == Some("text"))
                    .then(|| item.get("text").and_then(Value::as_str))
                    .flatten()
            })
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

pub(crate) fn extract_claude_exit_code(text: &str, tool_use_result: Option<&Value>) -> Option<i32> {
    if let Some(code) = tool_use_result
        .and_then(|r| r.get("exitCode").or_else(|| r.get("exit_code")))
        .and_then(Value::as_i64)
    {
        return Some(code as i32);
    }
    for line in text.lines().take(8) {
        let t = line.trim();
        for prefix in [
            "Exit code ",
            "Command exited with non-zero status code ",
            "exit status ",
        ] {
            if let Some(rest) = t.strip_prefix(prefix)
                && let Some(tok) = rest.split_whitespace().next()
                && let Ok(code) = tok.trim_end_matches([':', '.']).parse::<i32>()
            {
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
    use crate::scope::ProjectId;
    use crate::store::{QueryFilter, Store};

    #[test]
    fn parses_claude_bash_edit_diff_and_subagent_calls_scoped_to_project() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("web-api");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        let repo_id = ProjectId::at(&repo).unwrap();

        let store = Store::ephemeral().unwrap();
        let mut parser = ClaudeParser::new();
        let subagent_file = tmp.path().join("proj/sess-1/subagents/agent-a1.jsonl");

        let lines = [
            serde_json::json!({
                "type": "assistant",
                "sessionId": "sess-1",
                "agentId": "agent-a1",
                "isSidechain": true,
                "cwd": repo.display().to_string(),
                "timestamp": "2026-12-08T11:00:00.000Z",
                "message": {
                    "content": [
                        {
                            "type": "tool_use",
                            "id": "toolu_01",
                            "name": "Edit",
                            "input": {
                                "file_path": "/src/server.rs",
                                "old_string": "let port = 8080;",
                                "new_string": "let port = 0;"
                            }
                        },
                        {
                            "type": "tool_use",
                            "id": "toolu_02",
                            "name": "Bash",
                            "input": { "command": "pytest tests/test_auth.py" }
                        }
                    ]
                }
            }),
            serde_json::json!({
                "type": "user",
                "sessionId": "sess-1",
                "agentId": "agent-a1",
                "isSidechain": true,
                "cwd": repo.display().to_string(),
                "timestamp": "2026-12-08T11:00:00.420Z",
                "toolUseResult": {
                    "stderr": "AssertionError: expected 200 got 401",
                    "exitCode": 1
                },
                "message": {
                    "content": [{
                        "type": "tool_result",
                        "tool_use_id": "toolu_02",
                        "is_error": true,
                        "content": "Exit code 1\nAssertionError: expected 200 got 401"
                    }]
                }
            }),
        ];

        for line in &lines {
            for ev in parser.parse_line(&subagent_file, line.to_string().as_bytes()) {
                store.ingest(ev).unwrap();
            }
        }

        let events = store
            .query(&QueryFilter {
                project_id: Some(repo_id.0),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(events.len(), 2);

        let bash = events
            .iter()
            .find(|e| e.tool_name.as_deref() == Some("Bash"))
            .unwrap();
        assert_eq!(bash.verdict, Verdict::Failed);
        assert_eq!(bash.exit_code, Some(1));
        assert_eq!(bash.duration_ms, Some(420));
        assert_eq!(bash.metadata.as_ref().unwrap()["subagent"], true);
        let bash_detail = store.detail(bash.seq).unwrap().unwrap();
        assert_eq!(
            bash_detail.input.unwrap().content,
            "pytest tests/test_auth.py"
        );
        assert!(
            bash_detail
                .output
                .unwrap()
                .content
                .contains("AssertionError")
        );

        let edit = events
            .iter()
            .find(|e| e.tool_name.as_deref() == Some("Edit"))
            .unwrap();
        let edit_detail = store.detail(edit.seq).unwrap().unwrap();
        assert_eq!(edit_detail.input.as_ref().unwrap().kind, BlobKind::Diff);
        assert!(
            edit_detail
                .input
                .as_ref()
                .unwrap()
                .content
                .contains("+let port = 0;")
        );
        assert!(edit.summary.starts_with("[subagent] "));
        assert!(
            edit.parent_call_id.is_none(),
            "never conflate parentUuid branch with parent_call_id"
        );
        assert_eq!(
            extract_claude_exit_code("Command exited with non-zero status code 2.\nboom", None),
            Some(2)
        );
    }

    #[test]
    fn attributes_claude_desktop_code_manifest_and_worktree_to_claude_desktop_ignoring_cowork() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("web-api");
        let git_wt_dir = repo.join(".git/worktrees/desktop-wt-1");
        std::fs::create_dir_all(&git_wt_dir).unwrap();
        let wt = repo.join(".claude/worktrees/desktop-wt-1");
        std::fs::create_dir_all(&wt).unwrap();
        std::fs::write(
            wt.join(".git"),
            format!("gitdir: {}\n", git_wt_dir.display()),
        )
        .unwrap();

        let desktop_root = tmp.path().join("claude-code-sessions");
        let manifest_dir = desktop_root.join("acct-1/org-1");
        let cowork_dir = desktop_root.join("local-agent-mode-sessions/acct-1/org-1");
        std::fs::create_dir_all(&manifest_dir).unwrap();
        std::fs::create_dir_all(&cowork_dir).unwrap();
        std::fs::write(
            manifest_dir.join("local_desk_1.json"),
            serde_json::json!({
                "cliSessionId": "sess-desk-1",
                "originCwd": repo.display().to_string(),
                "worktreePath": wt.display().to_string(),
                "gitBranch": "feat/desktop-code",
                "title": "Fix API auth"
            })
            .to_string(),
        )
        .unwrap();
        // Cowork manifest must be ignored even if placed under the root!
        std::fs::write(
            cowork_dir.join("local_cowork_1.json"),
            serde_json::json!({ "cliSessionId": "sess-cli-only" }).to_string(),
        )
        .unwrap();

        let repo_id = ProjectId::at(&repo).unwrap();
        let store = Store::ephemeral().unwrap();
        let mut parser = ClaudeParser::with_desktop_dir(Some(desktop_root));

        let desktop_jsonl = tmp.path().join("projects/-wt/sess-desk-1.jsonl");
        let cli_jsonl = tmp.path().join("projects/-repo/sess-cli-only.jsonl");

        let desk_line = serde_json::json!({
            "type": "assistant",
            "sessionId": "sess-desk-1",
            "cwd": wt.display().to_string(),
            "timestamp": "2026-12-08T12:00:00Z",
            "message": {
                "content": [{
                    "type": "tool_use",
                    "id": "tu_desk",
                    "name": "Bash",
                    "input": { "command": "cargo test" }
                }]
            }
        });
        let cli_line = serde_json::json!({
            "type": "assistant",
            "sessionId": "sess-cli-only",
            "cwd": repo.display().to_string(),
            "timestamp": "2026-12-08T12:00:01Z",
            "message": {
                "content": [{
                    "type": "tool_use",
                    "id": "tu_cli",
                    "name": "Bash",
                    "input": { "command": "cargo check" }
                }]
            }
        });

        for ev in parser.parse_line(&desktop_jsonl, desk_line.to_string().as_bytes()) {
            store.ingest(ev).unwrap();
        }
        for ev in parser.parse_line(&cli_jsonl, cli_line.to_string().as_bytes()) {
            store.ingest(ev).unwrap();
        }

        let events = store
            .query(&QueryFilter {
                project_id: Some(repo_id.0),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(
            events.len(),
            2,
            "both Desktop Code worktree and CLI session must scope to main repo"
        );
        let desk_ev = events
            .iter()
            .find(|e| e.call_id.as_deref() == Some("tu_desk"))
            .unwrap();
        assert_eq!(desk_ev.source_name, "claude-desktop");
        assert_eq!(
            desk_ev.metadata.as_ref().unwrap()["surface"],
            "claude-desktop-code"
        );
        assert_eq!(
            desk_ev.metadata.as_ref().unwrap()["branch"],
            "feat/desktop-code"
        );
        assert_eq!(
            desk_ev.metadata.as_ref().unwrap()["worktree"],
            "desktop-wt-1"
        );

        let cli_ev = events
            .iter()
            .find(|e| e.call_id.as_deref() == Some("tu_cli"))
            .unwrap();
        assert_eq!(cli_ev.source_name, "claude-code");
    }

    #[test]
    fn custom_desktop_worktree_anchors_on_origin_cwd_and_skips_memory_dirs() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("main-repo");
        let git_wt_dir = repo.join(".git/worktrees/custom-wt");
        std::fs::create_dir_all(&git_wt_dir).unwrap();

        // Worktree intentionally placed OUTSIDE `.claude/worktrees/`!
        let custom_wt = tmp.path().join("custom-wt-outside");
        std::fs::create_dir_all(&custom_wt).unwrap();
        std::fs::write(
            custom_wt.join(".git"),
            format!("gitdir: {}\n", git_wt_dir.display()),
        )
        .unwrap();

        let desktop_root = tmp.path().join("claude-code-sessions");
        let manifest_dir = desktop_root.join("acct/org");
        std::fs::create_dir_all(&manifest_dir).unwrap();
        std::fs::write(
            manifest_dir.join("local_custom_wt.json"),
            serde_json::json!({
                "cliSessionId": "sess-custom-wt",
                "originCwd": repo.display().to_string(),
                "cwd": custom_wt.display().to_string(),
                "gitBranch": "feat/custom-wt"
            })
            .to_string(),
        )
        .unwrap();

        // Verify one-shot hook lookup finds the session cleanly too.
        let found = lookup_desktop_code_session_in(
            &desktop_root,
            Some("sess-custom-wt"),
            Some(&custom_wt.display().to_string()),
        )
        .unwrap();
        assert_eq!(
            found.repo_path.as_deref(),
            Some(repo.to_string_lossy().as_ref())
        );
        assert_eq!(
            found.worktree_path.as_deref(),
            Some(custom_wt.to_string_lossy().as_ref())
        );

        let repo_id = ProjectId::at(&repo).unwrap();
        let store = Store::ephemeral().unwrap();

        // Watching main repo MUST see events from the custom Desktop worktree!
        let mut parser = ClaudeParser::with_desktop_dir(Some(desktop_root.clone()));
        assert!(!parser.should_descend(Path::new("/tmp/proj/memory"), 1));
        assert!(parser.should_descend(Path::new("/tmp/proj/subagents"), 1));

        let jsonl = tmp.path().join("projects/-custom-wt/sess-custom-wt.jsonl");
        let line = serde_json::json!({
            "type": "assistant",
            "sessionId": "sess-custom-wt",
            "cwd": custom_wt.display().to_string(),
            "timestamp": "2026-12-09T09:00:00Z",
            "message": {
                "content": [{
                    "type": "tool_use",
                    "id": "tu_custom_wt",
                    "name": "Bash",
                    "input": { "command": "cargo test" }
                }]
            }
        });
        for ev in parser.parse_line(&jsonl, line.to_string().as_bytes()) {
            store.ingest(ev).unwrap();
        }

        let in_repo = store
            .query(&QueryFilter {
                project_id: Some(repo_id.0.clone()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(in_repo.len(), 1);
        assert_eq!(in_repo[0].source_name, "claude-desktop");
        assert_eq!(
            in_repo[0].metadata.as_ref().unwrap()["worktree"],
            "custom-wt-outside"
        );

        // Watching or querying from inside the custom worktree itself ALSO resolves to repo_id!
        let wt_scope = resolve_target_scope_with_desktop_dir(&custom_wt, Some(&desktop_root));
        assert_eq!(
            wt_scope.primary_id().as_deref(),
            Some(repo_id.0.as_str()),
            "tt watch / tt query on a custom Claude Desktop worktree must resolve to origin repo"
        );
        let in_wt = store
            .query(&QueryFilter {
                project_id: wt_scope.primary_id(),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(in_wt.len(), 1);
        assert_eq!(in_wt[0].call_id.as_deref(), Some("tu_custom_wt"));
    }
}
