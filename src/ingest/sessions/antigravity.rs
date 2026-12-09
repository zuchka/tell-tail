//! Zero-mutation passive Antigravity (Desktop 2.0, IDE & `agy` CLI) JSONL transcript watcher.
//!
//! Watches `~/.gemini/{antigravity,antigravity-cli,antigravity-ide}/brain/<conv-id>/.system_generated/logs/`
//! via ONE shared FD-bounded multi-root watcher, pruning `steps/`, `chunks/`, `scratch/`, and
//! `.user_uploaded/`, preferring untruncated `transcript_full.jsonl` over compact `transcript.jsonl`,
//! and unifying all three surfaces under `source_name = "antigravity"` (`metadata.surface = desktop|ide|cli`).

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
    collections::{HashMap, HashSet, VecDeque},
    path::{Path, PathBuf},
    time::SystemTime,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AntigravitySurface {
    Desktop,
    Cli,
    Ide,
}

impl AntigravitySurface {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Desktop => "desktop",
            Self::Cli => "cli",
            Self::Ide => "ide",
        }
    }
}

/// Default Antigravity brain roots across Desktop 2.0, `agy` CLI, and IDE.
/// Supports `ANTIGRAVITY_HOME`, `AGY_HOME`, and `ANTIGRAVITY_IDE_HOME` overrides.
pub fn default_antigravity_roots() -> Vec<(AntigravitySurface, PathBuf)> {
    let mut roots = Vec::new();
    let home = platform::home_dir().ok();

    if let Some(dir) = std::env::var_os("ANTIGRAVITY_HOME").filter(|v| !v.is_empty()) {
        roots.push((
            AntigravitySurface::Desktop,
            PathBuf::from(dir).join("brain"),
        ));
    } else if let Some(h) = &home {
        roots.push((
            AntigravitySurface::Desktop,
            h.join(".gemini/antigravity/brain"),
        ));
    }

    if let Some(dir) = std::env::var_os("AGY_HOME").filter(|v| !v.is_empty()) {
        roots.push((AntigravitySurface::Cli, PathBuf::from(dir).join("brain")));
    } else if let Some(h) = &home {
        roots.push((
            AntigravitySurface::Cli,
            h.join(".gemini/antigravity-cli/brain"),
        ));
    }

    if let Some(dir) = std::env::var_os("ANTIGRAVITY_IDE_HOME").filter(|v| !v.is_empty()) {
        roots.push((AntigravitySurface::Ide, PathBuf::from(dir).join("brain")));
    } else if let Some(h) = &home {
        roots.push((
            AntigravitySurface::Ide,
            h.join(".gemini/antigravity-ide/brain"),
        ));
    }

    roots
}

/// Strictly read-only count of conversations under an Antigravity `brain/` root for `tt doctor`.
pub fn count_antigravity_sessions(brain_root: &Path) -> usize {
    if !brain_root.exists() {
        return 0;
    }
    let Ok(entries) = std::fs::read_dir(brain_root) else {
        return 0;
    };
    let mut total = 0usize;
    for entry in entries.flatten() {
        if total >= 5000 {
            break;
        }
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() || !ft.is_dir() {
            continue;
        }
        let logs = entry.path().join(".system_generated/logs");
        if logs.join("transcript_full.jsonl").is_file() || logs.join("transcript.jsonl").is_file() {
            total += 1;
        }
    }
    total
}

#[derive(Default)]
struct AgFileState {
    session_id: Option<String>,
    model: Option<String>,
    cwd: Option<String>,
    scope: ProjectScope,
    pending_queue: VecDeque<PendingAgCall>,
    /// In-flight background tasks started via `GENERIC:RUNNING` (`task id: <id>`),
    /// awaiting completion via `SYSTEM_MESSAGE` or cancellation via `manage_task`.
    bg_tasks: HashMap<String, PendingAgCall>,
}

const MAX_BG_TASKS_PER_FILE: usize = 128;

#[derive(Clone)]
struct PendingAgCall {
    call_id: String,
    tool_name: String,
    started_ms: i64,
    input: Option<RawBlob>,
    summary: String,
    subagent: bool,
    suppressed: bool,
}

pub struct AntigravityParser {
    project_filter: Option<ProjectId>,
    roots: Vec<(AntigravitySurface, PathBuf)>,
    ignored_prefixes: Vec<PathBuf>,
    files: HashMap<PathBuf, AgFileState>,
}

impl AntigravityParser {
    pub fn new(project_filter: Option<ProjectId>) -> Self {
        Self::with_roots(project_filter, default_antigravity_roots())
    }

    pub fn with_roots(
        project_filter: Option<ProjectId>,
        roots: Vec<(AntigravitySurface, PathBuf)>,
    ) -> Self {
        let mut ignored_prefixes = vec![
            PathBuf::from("/System"),
            PathBuf::from("/Library"),
            PathBuf::from("/usr"),
            PathBuf::from("/bin"),
            PathBuf::from("/sbin"),
            PathBuf::from("/etc"),
            PathBuf::from("/private/etc"),
            PathBuf::from("/var/db"),
            PathBuf::from("/private/var/db"),
            PathBuf::from("/var/log"),
            PathBuf::from("/private/var/log"),
        ];
        if let Ok(home) = platform::home_dir() {
            for agent_dir in [".gemini", ".agents", ".claude", ".codex"] {
                let p = home.join(agent_dir);
                ignored_prefixes.push(p.clone());
                if let Ok(canon) = p.canonicalize() {
                    ignored_prefixes.push(canon);
                }
            }
        }
        for (_, r) in &roots {
            if let Some(parent) = r.parent() {
                ignored_prefixes.push(parent.to_path_buf());
                if let Ok(canon) = parent.canonicalize() {
                    ignored_prefixes.push(canon);
                }
            }
        }
        Self {
            project_filter,
            roots,
            ignored_prefixes,
            files: HashMap::new(),
        }
    }

    fn detect_surface(&self, file: &Path) -> AntigravitySurface {
        for (surface, root) in &self.roots {
            if file.starts_with(root) {
                return *surface;
            }
        }
        let s = file.to_string_lossy();
        if s.contains("antigravity-cli") {
            AntigravitySurface::Cli
        } else if s.contains("antigravity-ide") {
            AntigravitySurface::Ide
        } else {
            AntigravitySurface::Desktop
        }
    }

    fn is_ignored_workspace_path(&self, path: &Path) -> bool {
        if self
            .ignored_prefixes
            .iter()
            .any(|pref| path.starts_with(pref))
        {
            return true;
        }
        if let Ok(canon) = path.canonicalize() {
            if self
                .ignored_prefixes
                .iter()
                .any(|pref| canon.starts_with(pref))
            {
                return true;
            }
        }
        false
    }

    fn try_infer_scope_from_path(&self, state: &mut AgFileState, raw_path: &str) {
        // Once anchored on an actual Git repository, lock scope to avoid unrelated reads drifting it.
        if state.scope.has_git_root() {
            return;
        }
        let trimmed = raw_path.trim();
        if trimmed.is_empty() {
            return;
        }
        let p = Path::new(trimmed);
        if !p.is_absolute() || self.is_ignored_workspace_path(p) {
            return;
        }
        let dir = if p.is_dir() {
            Some(p)
        } else if p.is_file() {
            p.parent()
        } else {
            // Walk up to nearest existing parent directory (handles write_file creating new subdirs).
            p.ancestors().find(|a| a.is_dir())
        };
        let Some(dir) = dir else {
            return;
        };
        if self.is_ignored_workspace_path(dir) {
            return;
        }
        let scope = ProjectScope::from_cwd(dir);
        if scope.primary_id().is_none() {
            return;
        }
        // Ignore non-git scratch files under `/tmp` / `/private/tmp` so temp scripts never
        // hijack project scope (while still allowing real Git repos inside `/tmp`).
        if !scope.has_git_root() && is_temp_scratch_dir(dir) {
            return;
        }
        // Upgrade a previously inferred non-git fallback scope if we discover an actual Git repo;
        // otherwise keep the first non-git directory.
        if state.scope.primary_id().is_none() || scope.has_git_root() {
            state.cwd = Some(dir.to_string_lossy().into_owned());
            state.scope = scope;
        }
    }

    fn update_scope_from_doc(&self, state: &mut AgFileState, doc: &Value) {
        if let Some(cwd) = doc
            .get("cwd")
            .and_then(Value::as_str)
            .or_else(|| doc.pointer("/workspacePaths/0").and_then(Value::as_str))
        {
            if state.cwd.as_deref() != Some(cwd) {
                let scope = ProjectScope::from_cwd(Path::new(cwd));
                if scope.primary_id().is_some() {
                    state.cwd = Some(cwd.to_string());
                    state.scope = scope;
                }
            }
        }
        if state.scope.has_git_root() {
            return;
        }
        if let Some(calls) = doc.get("tool_calls").and_then(Value::as_array) {
            for call in calls {
                if let Some(args) = call.get("args") {
                    for key in [
                        "Path",
                        "TargetFile",
                        "Cwd",
                        "Directory",
                        "SearchPath",
                        "ScriptPath",
                    ] {
                        if let Some(val) = args.get(key).and_then(unwrap_arg_str) {
                            self.try_infer_scope_from_path(state, &val);
                            if state.scope.has_git_root() {
                                return;
                            }
                        }
                    }
                }
            }
        }
    }
}

impl SessionParser for AntigravityParser {
    fn is_session_file(&self, path: &Path) -> bool {
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            return false;
        };
        if !matches!(name, "transcript_full.jsonl" | "transcript.jsonl") {
            return false;
        }
        let Some(logs_dir) = path.parent() else {
            return false;
        };
        let Some(sys_dir) = logs_dir.parent() else {
            return false;
        };
        logs_dir.file_name().and_then(|n| n.to_str()) == Some("logs")
            && sys_dir.file_name().and_then(|n| n.to_str()) == Some(".system_generated")
    }

    fn should_descend(&self, dir: &Path, depth: usize) -> bool {
        let Some(name) = dir.file_name().and_then(|n| n.to_str()) else {
            return false;
        };
        match depth {
            // `<brain>/<conversation-id>`
            0 => !name.starts_with('.'),
            // `<brain>/<conversation-id>/.system_generated`
            1 => name == ".system_generated",
            // `<brain>/<conversation-id>/.system_generated/logs`
            2 => name == "logs",
            // Never descend into `logs/chunks/` or deeper
            _ => false,
        }
    }

    fn select_active_files(
        &self,
        candidates: Vec<(SystemTime, PathBuf)>,
    ) -> Vec<(SystemTime, PathBuf)> {
        let full_parents: HashSet<PathBuf> = candidates
            .iter()
            .filter(|(_, p)| {
                p.file_name().and_then(|n| n.to_str()) == Some("transcript_full.jsonl")
            })
            .filter_map(|(_, p)| p.parent().map(Path::to_path_buf))
            .collect();
        candidates
            .into_iter()
            .filter(|(_, p)| {
                if p.file_name().and_then(|n| n.to_str()) == Some("transcript.jsonl") {
                    !p.parent()
                        .is_some_and(|parent| full_parents.contains(parent))
                } else {
                    true
                }
            })
            .collect()
    }

    fn evict(&mut self, file: &Path) {
        self.files.remove(file);
    }

    fn prime_line(&mut self, file: &Path, line: &[u8]) {
        let Ok(doc) = serde_json::from_slice::<Value>(line) else {
            return;
        };
        let mut state = self.files.remove(file).unwrap_or_default();
        if state.session_id.is_none() {
            state.session_id = conversation_id_from_path(file);
        }
        if let Some(m) = doc.get("model").and_then(Value::as_str) {
            state.model = Some(m.to_string());
        }
        self.update_scope_from_doc(&mut state, &doc);
        self.files.insert(file.to_path_buf(), state);
    }

    fn needs_tail_prime(&self) -> bool {
        true
    }

    fn prime_tail_line(&mut self, file: &Path, line: &[u8]) {
        let Ok(doc) = serde_json::from_slice::<Value>(line) else {
            return;
        };
        let ts_ms = doc
            .get("created_at")
            .or_else(|| doc.get("timestamp"))
            .and_then(Value::as_str)
            .and_then(parse_rfc3339_ms)
            .unwrap_or_else(now_ms);
        let rec_type = doc.get("type").and_then(Value::as_str).unwrap_or("");
        let mut state = self.files.remove(file).unwrap_or_default();
        if state.session_id.is_none() {
            state.session_id = conversation_id_from_path(file);
        }
        if let Some(m) = doc.get("model").and_then(Value::as_str) {
            state.model = Some(m.to_string());
        }
        self.update_scope_from_doc(&mut state, &doc);
        match rec_type {
            "USER_INPUT" => state.pending_queue.clear(),
            "PLANNER_RESPONSE" => {
                let _ = enqueue_planner_calls(&mut state, &doc, ts_ms);
            }
            "GENERIC" => {
                let raw_content = doc.get("content").and_then(Value::as_str).unwrap_or("");
                let (body, _) = strip_timestamp_headers(raw_content);
                if let Some(pending) = state.pending_queue.pop_front() {
                    let status_s = doc.get("status").and_then(Value::as_str).unwrap_or("DONE");
                    if !pending.suppressed
                        && matches!(status_s, "RUNNING" | "PENDING" | "IN_PROGRESS")
                    {
                        if let Some(tid) = extract_background_task_id(&body) {
                            record_bg_task(&mut state.bg_tasks, tid, pending);
                        }
                    }
                }
                if let Some(cancelled_tid) = extract_cancelled_task_id(&body) {
                    state.bg_tasks.remove(&cancelled_tid);
                }
            }
            "SYSTEM_MESSAGE" => {
                let raw_content = doc.get("content").and_then(Value::as_str).unwrap_or("");
                for notif in parse_system_task_notifications(raw_content) {
                    match notif.kind {
                        SysTaskKind::Finished | SysTaskKind::Cancelled => {
                            state.bg_tasks.remove(&notif.task_id);
                        }
                        SysTaskKind::SenderPrompt => {
                            if state
                                .bg_tasks
                                .get(&notif.task_id)
                                .is_some_and(|bg| bg.tool_name == "schedule")
                            {
                                state.bg_tasks.remove(&notif.task_id);
                            }
                        }
                    }
                }
            }
            _ => {}
        }
        self.files.insert(file.to_path_buf(), state);
    }

    fn restore_meta(&mut self, file: &Path, session_id: Option<String>, cwd: Option<String>) {
        let state = self.files.entry(file.to_path_buf()).or_default();
        if let Some(id) = session_id {
            state.session_id = Some(id);
        } else if state.session_id.is_none() {
            state.session_id = conversation_id_from_path(file);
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
            .unwrap_or_else(|| (conversation_id_from_path(file), None))
    }

    fn parse_line(&mut self, file: &Path, line: &[u8]) -> Vec<NewEvent> {
        let Ok(doc) = serde_json::from_slice::<Value>(line) else {
            return Vec::new();
        };
        let ts_ms = doc
            .get("created_at")
            .or_else(|| doc.get("timestamp"))
            .and_then(Value::as_str)
            .and_then(parse_rfc3339_ms)
            .unwrap_or_else(now_ms);
        let rec_type = doc.get("type").and_then(Value::as_str).unwrap_or("");
        let surface = self.detect_surface(file);

        let mut state = self.files.remove(file).unwrap_or_default();
        if state.session_id.is_none() {
            state.session_id = conversation_id_from_path(file);
        }
        if let Some(m) = doc.get("model").and_then(Value::as_str) {
            state.model = Some(m.to_string());
        }
        self.update_scope_from_doc(&mut state, &doc);

        if rec_type == "USER_INPUT" {
            // Reset any leftover unmatched queue at explicit user turn boundary.
            state.pending_queue.clear();
            self.files.insert(file.to_path_buf(), state);
            return Vec::new();
        }

        if self.project_filter.is_some()
            && !matches_project(self.project_filter.as_ref(), &state.scope)
        {
            // Keep FIFO queue aligned even when filtered out so scope discovery later stays synced.
            sync_queue_without_emitting(&mut state, rec_type, &doc, ts_ms);
            self.files.insert(file.to_path_buf(), state);
            return Vec::new();
        }

        let project_id = state.scope.primary_id();
        let session_id = state.session_id.clone();
        let mut events = Vec::new();

        match rec_type {
            "PLANNER_RESPONSE" => {
                for queued in enqueue_planner_calls(&mut state, &doc, ts_ms) {
                    if !queued.suppressed {
                        events.push(NewEvent {
                            ts_ms,
                            project_id: project_id.clone(),
                            source_kind: SourceKind::Agent,
                            source_name: "antigravity".into(),
                            session_id: session_id.clone(),
                            call_id: Some(queued.call_id),
                            parent_call_id: None,
                            event_kind: EventKind::ToolCall,
                            tool_name: Some(queued.tool_name),
                            host_status: Some(HostStatus::Running),
                            tool_error: None,
                            exit_code: None,
                            duration_ms: None,
                            severity: None,
                            summary: sanitize_summary(&queued.summary),
                            input: queued.input,
                            output: None,
                            metadata: Some(serde_json::json!({
                                "transport": "transcript-jsonl",
                                "surface": surface.as_str(),
                                "model": state.model,
                                "subagent": queued.subagent,
                                "cwd": state.cwd,
                            })),
                        });
                    }
                }
            }
            "GENERIC" => {
                let raw_content = doc.get("content").and_then(Value::as_str).unwrap_or("");
                let (body, hdr_dur_ms) = strip_timestamp_headers(raw_content);
                if let Some(pending) = state.pending_queue.pop_front() {
                    if !pending.suppressed {
                        let exit_code = extract_antigravity_exit_code(&body);
                        let status_s = doc.get("status").and_then(Value::as_str).unwrap_or("DONE");
                        let host_status = match status_s {
                            "RUNNING" | "PENDING" | "IN_PROGRESS" => HostStatus::Running,
                            "ERROR" | "FAILED" => HostStatus::Failed,
                            "CANCELLED" | "CANCELED" => HostStatus::Cancelled,
                            "DENIED" | "REJECTED" => HostStatus::Denied,
                            _ => HostStatus::Completed,
                        };
                        if host_status == HostStatus::Running {
                            if let Some(tid) = extract_background_task_id(&body) {
                                record_bg_task(&mut state.bg_tasks, tid, pending.clone());
                            }
                        }
                        let explicit_err = matches!(host_status, HostStatus::Failed)
                            || exit_code.is_some_and(|c| c != 0)
                            || looks_like_tool_error(&body);

                        let (tool_error, duration_ms) = if host_status == HostStatus::Running {
                            (None, None)
                        } else {
                            let dur = hdr_dur_ms.or_else(|| {
                                Some(ts_ms.saturating_sub(pending.started_ms))
                                    .filter(|&d| (0..=3_600_000).contains(&d))
                            });
                            (Some(explicit_err), dur)
                        };

                        let mut summary = pending.summary;
                        if let Some(code) = exit_code.filter(|&c| c != 0) {
                            summary.push_str(&format!(" (exit {code})"));
                        } else if explicit_err && host_status == HostStatus::Completed {
                            summary.push_str(" (error)");
                        }

                        events.push(NewEvent {
                            ts_ms,
                            project_id: project_id.clone(),
                            source_kind: SourceKind::Agent,
                            source_name: "antigravity".into(),
                            session_id: session_id.clone(),
                            call_id: Some(pending.call_id),
                            parent_call_id: None,
                            event_kind: EventKind::ToolCall,
                            tool_name: Some(pending.tool_name),
                            host_status: Some(host_status),
                            tool_error,
                            exit_code,
                            duration_ms,
                            severity: None,
                            summary: sanitize_summary(&summary),
                            input: pending.input,
                            output: (!body.is_empty())
                                .then(|| RawBlob::new(BlobKind::Output, body.clone())),
                            metadata: Some(serde_json::json!({
                                "transport": "transcript-jsonl",
                                "surface": surface.as_str(),
                                "model": state.model,
                                "subagent": pending.subagent,
                                "cwd": state.cwd,
                            })),
                        });
                    }
                }
                // If `manage_task` killed/cancelled a previously backgrounded command, transition
                // the original background call from `Running` -> `Cancelled`.
                if let Some(cancelled_tid) = extract_cancelled_task_id(&body) {
                    if let Some(bg) = state.bg_tasks.remove(&cancelled_tid) {
                        let dur = Some(ts_ms.saturating_sub(bg.started_ms))
                            .filter(|&d| (0..=3_600_000).contains(&d));
                        events.push(NewEvent {
                            ts_ms,
                            project_id: project_id.clone(),
                            source_kind: SourceKind::Agent,
                            source_name: "antigravity".into(),
                            session_id: session_id.clone(),
                            call_id: Some(bg.call_id),
                            parent_call_id: None,
                            event_kind: EventKind::ToolCall,
                            tool_name: Some(bg.tool_name),
                            host_status: Some(HostStatus::Cancelled),
                            tool_error: Some(false),
                            exit_code: None,
                            duration_ms: dur,
                            severity: None,
                            summary: sanitize_summary(&bg.summary),
                            input: bg.input,
                            output: Some(RawBlob::new(BlobKind::Output, body)),
                            metadata: Some(serde_json::json!({
                                "transport": "transcript-jsonl",
                                "surface": surface.as_str(),
                                "model": state.model,
                                "subagent": bg.subagent,
                                "task_id": cancelled_tid,
                                "cwd": state.cwd,
                            })),
                        });
                    }
                }
            }
            "SYSTEM_MESSAGE" => {
                let raw_content = doc.get("content").and_then(Value::as_str).unwrap_or("");
                for notif in parse_system_task_notifications(raw_content) {
                    let should_complete = match notif.kind {
                        SysTaskKind::Finished | SysTaskKind::Cancelled => true,
                        SysTaskKind::SenderPrompt => state
                            .bg_tasks
                            .get(&notif.task_id)
                            .is_some_and(|bg| bg.tool_name == "schedule"),
                    };
                    if !should_complete {
                        continue;
                    }
                    if let Some(bg) = state.bg_tasks.remove(&notif.task_id) {
                        let (host_status, exit_code, explicit_err, duration_ms, summary) =
                            match notif.kind {
                                SysTaskKind::Cancelled => {
                                    let dur = Some(ts_ms.saturating_sub(bg.started_ms))
                                        .filter(|&d| (0..=3_600_000).contains(&d));
                                    (HostStatus::Cancelled, None, false, dur, bg.summary)
                                }
                                SysTaskKind::SenderPrompt => {
                                    let dur = Some(ts_ms.saturating_sub(bg.started_ms))
                                        .filter(|&d| (0..=3_600_000).contains(&d));
                                    (HostStatus::Completed, None, false, dur, bg.summary)
                                }
                                SysTaskKind::Finished => {
                                    let exit_code = extract_antigravity_exit_code(&notif.body);
                                    let explicit_err = exit_code.is_some_and(|c| c != 0)
                                        || looks_like_tool_error(&notif.body);
                                    let dur =
                                        parse_antigravity_duration_ms(&notif.body).or_else(|| {
                                            Some(ts_ms.saturating_sub(bg.started_ms))
                                                .filter(|&d| (0..=3_600_000).contains(&d))
                                        });
                                    let mut summary = bg.summary;
                                    if let Some(code) = exit_code.filter(|&c| c != 0) {
                                        summary.push_str(&format!(" (exit {code})"));
                                    } else if explicit_err {
                                        summary.push_str(" (error)");
                                    }
                                    (HostStatus::Completed, exit_code, explicit_err, dur, summary)
                                }
                            };
                        events.push(NewEvent {
                            ts_ms,
                            project_id: project_id.clone(),
                            source_kind: SourceKind::Agent,
                            source_name: "antigravity".into(),
                            session_id: session_id.clone(),
                            call_id: Some(bg.call_id),
                            parent_call_id: None,
                            event_kind: EventKind::ToolCall,
                            tool_name: Some(bg.tool_name),
                            host_status: Some(host_status),
                            tool_error: Some(explicit_err),
                            exit_code,
                            duration_ms,
                            severity: None,
                            summary: sanitize_summary(&summary),
                            input: bg.input,
                            output: (!notif.body.is_empty())
                                .then(|| RawBlob::new(BlobKind::Output, notif.body)),
                            metadata: Some(serde_json::json!({
                                "transport": "transcript-jsonl",
                                "surface": surface.as_str(),
                                "model": state.model,
                                "subagent": bg.subagent,
                                "task_id": notif.task_id,
                                "cwd": state.cwd,
                            })),
                        });
                    }
                }
            }
            _ => {}
        }

        self.files.insert(file.to_path_buf(), state);
        events
    }
}

fn enqueue_planner_calls(state: &mut AgFileState, doc: &Value, ts_ms: i64) -> Vec<PendingAgCall> {
    let mut added = Vec::new();
    let step_index = doc.get("step_index").and_then(Value::as_u64).unwrap_or(0);
    if let Some(calls) = doc.get("tool_calls").and_then(Value::as_array) {
        for (idx, call) in calls.iter().enumerate() {
            let tool_name = call
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("unknown_tool")
                .to_string();
            let args = call.get("args").unwrap_or(&Value::Null);
            let call_id = format!("ag:{step_index}:{idx}");
            let suppressed = is_bookkeeping_tool(&tool_name);
            let subagent = is_subagent_tool(&tool_name);

            let (input_blob, hint) = if suppressed {
                (None, String::new())
            } else {
                format_antigravity_input(&tool_name, args)
            };
            let summary = if hint.is_empty() {
                tool_name.clone()
            } else {
                format!("{tool_name}: {hint}")
            };

            let pending = PendingAgCall {
                call_id,
                tool_name,
                started_ms: ts_ms,
                input: input_blob,
                summary,
                subagent,
                suppressed,
            };
            state.pending_queue.push_back(pending.clone());
            added.push(pending);
        }
    }
    added
}

fn record_bg_task(
    bg_tasks: &mut HashMap<String, PendingAgCall>,
    tid: String,
    pending: PendingAgCall,
) {
    if bg_tasks.len() >= MAX_BG_TASKS_PER_FILE && !bg_tasks.contains_key(&tid) {
        if let Some(first) = bg_tasks.keys().next().cloned() {
            bg_tasks.remove(&first);
        }
    }
    bg_tasks.insert(tid, pending);
}

fn extract_background_task_id(body: &str) -> Option<String> {
    for line in body.lines().take(5) {
        if let Some(pos) = line.find("task id:") {
            let rest = line[pos + "task id:".len()..].trim();
            if let Some(tok) = rest.split_whitespace().next() {
                let cleaned = tok.trim_matches(|c: char| matches!(c, '"' | '\'' | '.' | ',' | ')'));
                if !cleaned.is_empty() {
                    return Some(cleaned.to_string());
                }
            }
        }
    }
    None
}

fn extract_cancelled_task_id(body: &str) -> Option<String> {
    for line in body.lines().take(5) {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("Task \"") {
            if let Some((tid, after)) = rest.split_once('"') {
                let after_low = after.trim().to_ascii_lowercase();
                if (after_low.starts_with("cancelled")
                    || after_low.starts_with("canceled")
                    || after_low.starts_with("killed"))
                    && !tid.is_empty()
                {
                    return Some(tid.to_string());
                }
            }
        }
    }
    None
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SysTaskKind {
    Finished,
    Cancelled,
    SenderPrompt,
}

struct SystemTaskNotification {
    task_id: String,
    kind: SysTaskKind,
    body: String,
}

/// Parse `[Message] ... sender=<tid> ... content=...` blocks (and `Task id "<tid>" finished
/// with result:` fallbacks) from an Antigravity `SYSTEM_MESSAGE` record. Ignores periodic
/// `"is still running"` heartbeats so genuinely running commands stay `Running`.
fn parse_system_task_notifications(content: &str) -> Vec<SystemTaskNotification> {
    const FINISHED_SUF: &str = "\" finished with result:";
    const TASK_PREFIX: &str = "Task id \"";
    let mut out = Vec::new();
    let mut matched_tids = HashSet::new();

    // 1. Parse structured `[Message] ... sender=<tid> ... content=<body>` entries.
    let mut search_from = 0usize;
    while let Some(rel) = content[search_from..].find("[Message] ") {
        let msg_start = search_from + rel + "[Message] ".len();
        let rest = &content[msg_start..];
        let msg_end = rest
            .find("\n[Message] ")
            .or_else(|| rest.find("\n</SYSTEM_MESSAGE>"))
            .or_else(|| rest.find("</SYSTEM_MESSAGE>"))
            .unwrap_or(rest.len());
        let block = &rest[..msg_end];
        search_from = msg_start + msg_end;

        let sender = block.find("sender=").and_then(|p| {
            let tok = block[p + "sender=".len()..].split_whitespace().next()?;
            (!tok.is_empty()).then(|| tok.to_string())
        });
        let raw_body = block
            .find("content=")
            .map(|p| block[p + "content=".len()..].trim())
            .unwrap_or("");
        if raw_body.is_empty() {
            continue;
        }
        let body_low = raw_body.to_ascii_lowercase();
        if body_low.contains("is still running") {
            continue;
        }

        if let Some(p) = raw_body.find(TASK_PREFIX) {
            let tid_start = p + TASK_PREFIX.len();
            if let Some(suf_rel) = raw_body[tid_start..].find(FINISHED_SUF) {
                let tid = raw_body[tid_start..tid_start + suf_rel].trim().to_string();
                let res_body = raw_body[tid_start + suf_rel + FINISHED_SUF.len()..]
                    .trim()
                    .to_string();
                if !tid.is_empty() {
                    matched_tids.insert(tid.clone());
                    out.push(SystemTaskNotification {
                        task_id: tid,
                        kind: SysTaskKind::Finished,
                        body: res_body,
                    });
                }
                continue;
            }
            if let Some((tid, after)) = raw_body[tid_start..].split_once('"') {
                let after_low = after.trim().to_ascii_lowercase();
                if after_low.contains("cancelled")
                    || after_low.contains("canceled")
                    || after_low.contains("killed")
                {
                    let tid = tid.trim().to_string();
                    if !tid.is_empty() {
                        matched_tids.insert(tid.clone());
                        out.push(SystemTaskNotification {
                            task_id: tid,
                            kind: SysTaskKind::Cancelled,
                            body: raw_body.to_string(),
                        });
                    }
                    continue;
                }
            }
        }

        if let Some(tid) = sender {
            if !matched_tids.contains(&tid) {
                out.push(SystemTaskNotification {
                    task_id: tid,
                    kind: SysTaskKind::SenderPrompt,
                    body: raw_body.to_string(),
                });
            }
        }
    }

    // 2. Fallback for bare `Task id "<tid>" finished with result:` blocks without `[Message] `.
    if out.is_empty() {
        let mut cursor = 0usize;
        while let Some(rel) = content[cursor..].find(TASK_PREFIX) {
            let tid_start = cursor + rel + TASK_PREFIX.len();
            let Some(suf_rel) = content[tid_start..].find(FINISHED_SUF) else {
                break;
            };
            let tid = content[tid_start..tid_start + suf_rel].trim().to_string();
            let body_start = tid_start + suf_rel + FINISHED_SUF.len();
            let rest = &content[body_start..];
            let body_end = rest
                .find("\n</SYSTEM_MESSAGE>")
                .or_else(|| rest.find("</SYSTEM_MESSAGE>"))
                .unwrap_or(rest.len());
            let body = rest[..body_end].trim().to_string();
            if !tid.is_empty() {
                out.push(SystemTaskNotification {
                    task_id: tid,
                    kind: SysTaskKind::Finished,
                    body,
                });
            }
            cursor = body_start + body_end;
        }
    }

    out
}

/// Parse `Duration: 12s` / `Duration: 450ms` / `Duration: 1m 15s` from a task result body.
fn parse_antigravity_duration_ms(body: &str) -> Option<i64> {
    for line in body.lines().take(5) {
        let Some(rest) = line.trim().strip_prefix("Duration:") else {
            continue;
        };
        let mut total_ms: i64 = 0;
        let mut matched = false;
        for tok in rest.split_whitespace() {
            let tok = tok.trim_end_matches([',', '.']);
            if let Some(ms_s) = tok.strip_suffix("ms") {
                if let Ok(v) = ms_s.parse::<i64>() {
                    total_ms += v;
                    matched = true;
                }
            } else if let Some(s_s) = tok.strip_suffix('s') {
                if let Ok(v) = s_s.parse::<f64>() {
                    total_ms += (v * 1000.0).round() as i64;
                    matched = true;
                }
            } else if let Some(m_s) = tok.strip_suffix('m') {
                if let Ok(v) = m_s.parse::<i64>() {
                    total_ms += v * 60_000;
                    matched = true;
                }
            }
        }
        if matched && (0..=3_600_000).contains(&total_ms) {
            return Some(total_ms);
        }
    }
    None
}

fn is_temp_scratch_dir(dir: &Path) -> bool {
    dir.starts_with("/tmp") || dir.starts_with("/private/tmp")
}

fn sync_queue_without_emitting(state: &mut AgFileState, rec_type: &str, doc: &Value, ts_ms: i64) {
    match rec_type {
        "PLANNER_RESPONSE" => {
            let step_index = doc.get("step_index").and_then(Value::as_u64).unwrap_or(0);
            if let Some(calls) = doc.get("tool_calls").and_then(Value::as_array) {
                for (idx, call) in calls.iter().enumerate() {
                    let tool_name = call
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("unknown_tool")
                        .to_string();
                    state.pending_queue.push_back(PendingAgCall {
                        call_id: format!("ag:{step_index}:{idx}"),
                        tool_name,
                        started_ms: ts_ms,
                        input: None,
                        summary: String::new(),
                        subagent: false,
                        suppressed: true,
                    });
                }
            }
        }
        "GENERIC" => {
            let _ = state.pending_queue.pop_front();
        }
        _ => {}
    }
}

fn conversation_id_from_path(path: &Path) -> Option<String> {
    // `<brain>/<conv-id>/.system_generated/logs/transcript_full.jsonl`
    path.parent()?
        .parent()?
        .parent()?
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
}

fn is_bookkeeping_tool(name: &str) -> bool {
    matches!(name, "update_focus" | "update_steps")
}

fn is_subagent_tool(name: &str) -> bool {
    matches!(
        name,
        "invoke_subagent" | "send_message" | "run_workflow" | "swarm"
    )
}

/// Unwrap an argument string from either `transcript_full.jsonl` (clean string)
/// or compact `transcript.jsonl` (extra JSON-quoted string like `"\"git status\""`).
fn unwrap_arg_str(val: &Value) -> Option<String> {
    match val {
        Value::String(s) => {
            if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
                if let Ok(unquoted) = serde_json::from_str::<String>(s) {
                    return Some(unquoted);
                }
            }
            Some(s.clone())
        }
        _ => None,
    }
}

fn unwrap_arg_array(val: &Value) -> Option<Vec<Value>> {
    match val {
        Value::Array(arr) => Some(arr.clone()),
        Value::String(s) => serde_json::from_str::<Vec<Value>>(s).ok(),
        _ => None,
    }
}

fn format_antigravity_input(tool_name: &str, args: &Value) -> (Option<RawBlob>, String) {
    match tool_name {
        "run_command" => {
            if let Some(cmd) = args
                .get("CommandLine")
                .or_else(|| args.get("command"))
                .and_then(unwrap_arg_str)
            {
                let hint = cmd
                    .lines()
                    .next()
                    .filter(|l| !l.trim().is_empty())
                    .map(str::to_string)
                    .or_else(|| args.get("toolSummary").and_then(unwrap_arg_str))
                    .unwrap_or_default();
                return (Some(RawBlob::new(BlobKind::Command, cmd)), hint);
            }
        }
        "edit_file" | "replace_file_content" | "multi_replace_file_content" => {
            let path = args
                .get("Path")
                .or_else(|| args.get("TargetFile"))
                .and_then(unwrap_arg_str)
                .unwrap_or_else(|| "file".into());
            let edits_opt = args
                .get("Edits")
                .or_else(|| args.get("ReplacementChunks"))
                .and_then(unwrap_arg_array);
            if let Some(edits) = edits_opt {
                let mut diff = format!("--- a/{path}\n+++ b/{path}\n");
                for (i, edit) in edits.iter().enumerate() {
                    diff.push_str(&format!("@@ edit {} @@\n", i + 1));
                    let old_s = edit
                        .get("Target")
                        .or_else(|| edit.get("TargetContent"))
                        .and_then(unwrap_arg_str)
                        .unwrap_or_default();
                    let new_s = edit
                        .get("Replacement")
                        .or_else(|| edit.get("ReplacementContent"))
                        .and_then(unwrap_arg_str)
                        .unwrap_or_default();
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
                return (Some(RawBlob::new(BlobKind::Diff, diff)), short_path(&path));
            }
            let old_s = args
                .get("Target")
                .or_else(|| args.get("TargetContent"))
                .and_then(unwrap_arg_str);
            let new_s = args
                .get("Replacement")
                .or_else(|| args.get("ReplacementContent"))
                .and_then(unwrap_arg_str);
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
                return (Some(RawBlob::new(BlobKind::Diff, diff)), short_path(&path));
            }
        }
        "write_file" | "write_to_file" => {
            let path = args
                .get("Path")
                .or_else(|| args.get("TargetFile"))
                .and_then(unwrap_arg_str)
                .unwrap_or_else(|| "file".into());
            if let Some(content) = args
                .get("Content")
                .or_else(|| args.get("CodeContent"))
                .and_then(unwrap_arg_str)
            {
                let mut diff = format!("--- /dev/null\n+++ b/{path}\n@@ new file @@\n");
                for l in content.lines().take(200) {
                    diff.push('+');
                    diff.push_str(l);
                    diff.push('\n');
                }
                return (Some(RawBlob::new(BlobKind::Diff, diff)), short_path(&path));
            }
        }
        "read_file" | "view_file" => {
            let hint = args
                .get("Path")
                .or_else(|| args.get("AbsolutePath"))
                .and_then(unwrap_arg_str)
                .map(|p| short_path(&p))
                .unwrap_or_default();
            let pretty = serde_json::to_string_pretty(args).unwrap_or_default();
            return (Some(RawBlob::new(BlobKind::Json, pretty)), hint);
        }
        "search_web" => {
            let hint = args
                .get("query")
                .and_then(unwrap_arg_str)
                .unwrap_or_default();
            let pretty = serde_json::to_string_pretty(args).unwrap_or_default();
            return (Some(RawBlob::new(BlobKind::Json, pretty)), hint);
        }
        "invoke_subagent" => {
            let hint = args
                .get("Role")
                .or_else(|| args.get("TypeName"))
                .and_then(unwrap_arg_str)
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
        "Path",
        "TargetFile",
        "query",
        "Query",
        "Description",
        "toolSummary",
        "CommandLine",
        "Action",
    ]
    .iter()
    .find_map(|k| args.get(k).and_then(unwrap_arg_str))
    .map(|s| {
        if s.starts_with('/') {
            short_path(&s)
        } else {
            s.lines().next().unwrap_or("").to_string()
        }
    })
    .unwrap_or_default();
    let pretty = serde_json::to_string_pretty(args).unwrap_or_default();
    (Some(RawBlob::new(BlobKind::Json, pretty)), hint)
}

fn short_path(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string())
}

/// Strip leading `Created At: ...` / `Completed At: ...` metadata header lines
/// from Antigravity `GENERIC` tool outputs, computing exact `duration_ms` if present.
fn strip_timestamp_headers(raw: &str) -> (String, Option<i64>) {
    let mut created_ms: Option<i64> = None;
    let mut completed_ms: Option<i64> = None;
    let mut rest = raw;

    for _ in 0..3 {
        if let Some((line, after)) = split_first_line(rest) {
            if let Some(ts) = line.strip_prefix("Created At:") {
                created_ms = parse_rfc3339_ms(ts);
                rest = after;
                continue;
            }
            if let Some(ts) = line.strip_prefix("Completed At:") {
                completed_ms = parse_rfc3339_ms(ts);
                rest = after;
                continue;
            }
        }
        break;
    }

    let dur = match (created_ms, completed_ms) {
        (Some(start), Some(end)) if end >= start => {
            let d = end.saturating_sub(start);
            (d <= 3_600_000).then_some(d)
        }
        _ => None,
    };
    (rest.trim_start_matches('\n').to_string(), dur)
}

fn split_first_line(s: &str) -> Option<(&str, &str)> {
    match s.find('\n') {
        Some(idx) => Some((s[..idx].trim_end_matches('\r'), &s[idx + 1..])),
        None => (!s.is_empty()).then_some((s.trim_end_matches('\r'), "")),
    }
}

fn extract_antigravity_exit_code(body: &str) -> Option<i32> {
    for line in body.lines().take(10) {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("Command exited with code ") {
            if let Some(tok) = rest.split_whitespace().next() {
                if let Ok(code) = tok.trim_end_matches(['.', ':']).parse::<i32>() {
                    return Some(code);
                }
            }
        }
    }
    None
}

fn looks_like_tool_error(body: &str) -> bool {
    let head = body.trim_start();
    head.starts_with("Encountered error in tool execution:")
        || head.starts_with("Encountered error in step execution:")
        || head.starts_with("Error:")
        || head.starts_with("Failed to ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::Verdict;
    use crate::store::{QueryFilter, Store};

    #[test]
    fn parses_antigravity_desktop_and_agy_cli_transcripts_with_diff_exit_duration_and_safe_scoping()
    {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("my-service");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::create_dir_all(repo.join("src")).unwrap();
        let main_rs = repo.join("src/main.rs");
        std::fs::write(&main_rs, "fn main() {}\n").unwrap();

        let desk_brain = tmp.path().join("antigravity/brain");
        let cli_brain = tmp.path().join("antigravity-cli/brain");
        let skill_dir = tmp.path().join("antigravity/builtin/skills/demo");
        std::fs::create_dir_all(&skill_dir).unwrap();
        let skill_file = skill_dir.join("SKILL.md");
        std::fs::write(&skill_file, "# skill\n").unwrap();

        let repo_id = ProjectId::at(&repo).unwrap();
        let store = Store::ephemeral().unwrap();
        let mut parser = AntigravityParser::with_roots(
            Some(repo_id.clone()),
            vec![
                (AntigravitySurface::Desktop, desk_brain.clone()),
                (AntigravitySurface::Cli, cli_brain.clone()),
            ],
        );

        let desk_transcript =
            desk_brain.join("conv-desk-1/.system_generated/logs/transcript_full.jsonl");
        let cli_transcript = cli_brain.join("conv-cli-2/.system_generated/logs/transcript.jsonl");

        // 1. Desktop full transcript: reads built-in skill FIRST (must NOT hijack scope!),
        //    then reads repo file, runs failing command with bookkeeping `update_focus`, and edits file.
        let desk_lines = [
            serde_json::json!({
                "step_index": 0,
                "type": "USER_INPUT",
                "created_at": "2026-12-09T07:15:38Z",
                "content": "Fix build"
            }),
            serde_json::json!({
                "step_index": 1,
                "type": "PLANNER_RESPONSE",
                "created_at": "2026-12-09T07:15:39Z",
                "model": "gemini-4-neon-xhigh",
                "tool_calls": [
                    { "name": "read_file", "args": { "Path": skill_file.display().to_string() } },
                    { "name": "update_focus", "args": { "focus": "Running tests" } },
                    { "name": "read_file", "args": { "Path": main_rs.display().to_string() } },
                    { "name": "run_command", "args": { "CommandLine": "cargo test --lib", "toolSummary": "Run tests" } },
                    { "name": "edit_file", "args": {
                        "Path": main_rs.display().to_string(),
                        "Target": "fn main() {}",
                        "Replacement": "fn main() { println!(\"ok\"); }"
                    }}
                ]
            }),
            serde_json::json!({
                "step_index": 2,
                "type": "GENERIC",
                "status": "DONE",
                "created_at": "2026-12-09T07:15:40Z",
                "content": "Created At: 2026-12-08T23:15:40-08:00\nCompleted At: 2026-12-08T23:15:40-08:00\n# skill"
            }),
            serde_json::json!({
                "step_index": 3,
                "type": "GENERIC",
                "status": "DONE",
                "created_at": "2026-12-09T07:15:40Z",
                "content": "Created At: 2026-12-08T23:15:40-08:00\nCompleted At: 2026-12-08T23:15:41-08:00\nOK"
            }),
            serde_json::json!({
                "step_index": 4,
                "type": "GENERIC",
                "status": "DONE",
                "created_at": "2026-12-09T07:15:41Z",
                "content": "Created At: 2026-12-08T23:15:41-08:00\nCompleted At: 2026-12-08T23:15:41-08:00\nfn main() {}"
            }),
            serde_json::json!({
                "step_index": 5,
                "type": "GENERIC",
                "status": "DONE",
                "created_at": "2026-12-09T07:15:44Z",
                "content": "Created At: 2026-12-08T23:15:41-08:00\nCompleted At: 2026-12-08T23:15:43-08:00\nCommand exited with code 101.\n\nCommand output:\nFAILED auth_check\n"
            }),
            serde_json::json!({
                "step_index": 6,
                "type": "GENERIC",
                "status": "DONE",
                "created_at": "2026-12-09T07:15:45Z",
                "content": "Created At: 2026-12-08T23:15:44-08:00\nCompleted At: 2026-12-08T23:15:45-08:00\nApplied 1 edit"
            }),
        ];

        for line in &desk_lines {
            for ev in parser.parse_line(&desk_transcript, line.to_string().as_bytes()) {
                store.ingest(ev).unwrap();
            }
        }

        // 2. `agy` CLI compact transcript (extra JSON-quoted arg values!) unified under `antigravity`
        let cli_lines = [
            serde_json::json!({
                "step_index": 1,
                "type": "PLANNER_RESPONSE",
                "created_at": "2026-12-09T07:16:00Z",
                "tool_calls": [
                    { "name": "read_file", "args": { "Path": format!("\"{}\"", main_rs.display()) } },
                    { "name": "run_command", "args": { "CommandLine": "\"cargo clippy\"" } }
                ]
            }),
            serde_json::json!({
                "step_index": 2,
                "type": "GENERIC",
                "status": "DONE",
                "created_at": "2026-12-09T07:16:01Z",
                "content": "Created At: 2026-12-08T23:16:00-08:00\nCompleted At: 2026-12-08T23:16:01-08:00\nfn main() {}"
            }),
            serde_json::json!({
                "step_index": 3,
                "type": "GENERIC",
                "status": "DONE",
                "created_at": "2026-12-09T07:16:02Z",
                "content": "Created At: 2026-12-08T23:16:01-08:00\nCompleted At: 2026-12-08T23:16:02-08:00\nCommand exited with code 0.\n\nCommand output:\nok"
            }),
        ];
        for line in &cli_lines {
            for ev in parser.parse_line(&cli_transcript, line.to_string().as_bytes()) {
                store.ingest(ev).unwrap();
            }
        }

        let events = store
            .query(&QueryFilter {
                project_id: Some(repo_id.0),
                ..Default::default()
            })
            .unwrap();
        // 4 desktop calls (`update_focus` suppressed) + 2 cli calls = 6 events, all under `antigravity`
        assert_eq!(events.len(), 6);
        assert!(events.iter().all(|e| e.source_name == "antigravity"));

        let failed_cmd = events
            .iter()
            .find(|e| e.tool_name.as_deref() == Some("run_command") && e.verdict == Verdict::Failed)
            .unwrap();
        assert_eq!(failed_cmd.exit_code, Some(101));
        assert_eq!(failed_cmd.duration_ms, Some(2000));
        assert_eq!(failed_cmd.metadata.as_ref().unwrap()["surface"], "desktop");
        let cmd_detail = store.detail(failed_cmd.seq).unwrap().unwrap();
        assert_eq!(cmd_detail.input.unwrap().content, "cargo test --lib");
        assert!(
            cmd_detail
                .output
                .unwrap()
                .content
                .contains("FAILED auth_check")
        );

        let edit = events
            .iter()
            .find(|e| e.tool_name.as_deref() == Some("edit_file"))
            .unwrap();
        let edit_detail = store.detail(edit.seq).unwrap().unwrap();
        assert_eq!(edit_detail.input.as_ref().unwrap().kind, BlobKind::Diff);
        assert!(
            edit_detail
                .input
                .as_ref()
                .unwrap()
                .content
                .contains("+fn main() { println!")
        );

        let cli_cmd = events
            .iter()
            .find(|e| {
                e.metadata.as_ref().unwrap()["surface"] == "cli"
                    && e.tool_name.as_deref() == Some("run_command")
            })
            .unwrap();
        assert_eq!(cli_cmd.verdict, Verdict::Ok);
        assert_eq!(cli_cmd.exit_code, Some(0));
        let cli_detail = store.detail(cli_cmd.seq).unwrap().unwrap();
        assert_eq!(cli_detail.input.unwrap().content, "cargo clippy");
    }

    #[test]
    fn select_active_files_prefers_full_transcript_over_compact_sibling() {
        let parser = AntigravityParser::new(None);
        let logs = PathBuf::from("/tmp/brain/c1/.system_generated/logs");
        let now = SystemTime::now();
        let selected = parser.select_active_files(vec![
            (now, logs.join("transcript.jsonl")),
            (now, logs.join("transcript_full.jsonl")),
        ]);
        assert_eq!(selected.len(), 1);
        assert!(selected[0].1.ends_with("transcript_full.jsonl"));
        assert!(parser.should_descend(Path::new("/tmp/brain/c1"), 0));
        assert!(parser.should_descend(Path::new("/tmp/brain/c1/.system_generated"), 1));
        assert!(!parser.should_descend(Path::new("/tmp/brain/c1/scratch"), 1));
        assert!(parser.should_descend(Path::new("/tmp/brain/c1/.system_generated/logs"), 2));
        assert!(!parser.should_descend(Path::new("/tmp/brain/c1/.system_generated/steps"), 2));
        assert!(
            !parser.should_descend(Path::new("/tmp/brain/c1/.system_generated/logs/chunks"), 3)
        );
    }

    #[test]
    fn generic_running_stays_running_and_step_execution_error_marks_failed() {
        let tmp = tempfile::tempdir().unwrap();
        let brain = tmp.path().join("antigravity/brain");
        let transcript = brain.join("conv-bg/.system_generated/logs/transcript_full.jsonl");
        let store = Store::ephemeral().unwrap();
        let mut parser =
            AntigravityParser::with_roots(None, vec![(AntigravitySurface::Desktop, brain)]);

        let lines = [
            serde_json::json!({
                "step_index": 1,
                "type": "PLANNER_RESPONSE",
                "created_at": "2026-12-09T09:10:00Z",
                "tool_calls": [
                    { "name": "run_command", "args": { "CommandLine": "npm run dev" } },
                    { "name": "edit_file", "args": { "Path": "/nonexistent/file.rs", "Target": "a", "Replacement": "b" } }
                ]
            }),
            serde_json::json!({
                "step_index": 2,
                "type": "GENERIC",
                "status": "RUNNING",
                "created_at": "2026-12-09T09:10:01Z",
                "content": "Created At: 2026-12-09T09:10:00Z\nTool is running as a background task with task id: .../task-193"
            }),
            serde_json::json!({
                "step_index": 3,
                "type": "GENERIC",
                "status": "DONE",
                "created_at": "2026-12-09T09:10:02Z",
                "content": "Created At: 2026-12-09T09:10:01Z\nCompleted At: 2026-12-09T09:10:02Z\nEncountered error in step execution: file not found"
            }),
        ];

        for line in &lines {
            for ev in parser.parse_line(&transcript, line.to_string().as_bytes()) {
                store.ingest(ev).unwrap();
            }
        }

        let events = store.query(&QueryFilter::default()).unwrap();
        assert_eq!(events.len(), 2);

        let bg = events
            .iter()
            .find(|e| e.tool_name.as_deref() == Some("run_command"))
            .unwrap();
        assert_eq!(bg.host_status, Some(HostStatus::Running));
        assert_eq!(bg.verdict, Verdict::Running);
        assert_eq!(bg.tool_error, None);
        assert_eq!(bg.duration_ms, None);
        let bg_detail = store.detail(bg.seq).unwrap().unwrap();
        assert!(
            bg_detail
                .output
                .unwrap()
                .content
                .contains("background task")
        );

        let step_err = events
            .iter()
            .find(|e| e.tool_name.as_deref() == Some("edit_file"))
            .unwrap();
        assert_eq!(step_err.verdict, Verdict::Failed);
        assert_eq!(step_err.tool_error, Some(true));
    }

    #[test]
    fn non_git_scratch_does_not_lock_scope_before_real_git_repo() {
        let tmp = tempfile::tempdir().unwrap();
        let non_git = tmp.path().join("notes");
        std::fs::create_dir_all(&non_git).unwrap();
        let note_file = non_git.join("scratch.md");
        std::fs::write(&note_file, "hi\n").unwrap();

        let repo = tmp.path().join("real-repo");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        let repo_file = repo.join("lib.rs");
        std::fs::write(&repo_file, "pub fn ok() {}\n").unwrap();
        let repo_id = ProjectId::at(&repo).unwrap();

        let brain = tmp.path().join("antigravity/brain");
        let transcript = brain.join("conv-scope/.system_generated/logs/transcript_full.jsonl");
        let mut parser =
            AntigravityParser::with_roots(None, vec![(AntigravitySurface::Desktop, brain)]);

        let line1 = serde_json::json!({
            "step_index": 1,
            "type": "PLANNER_RESPONSE",
            "created_at": "2026-12-09T09:11:00Z",
            "tool_calls": [
                { "name": "read_file", "args": { "Path": note_file.display().to_string() } }
            ]
        });
        let ev1 = parser.parse_line(&transcript, line1.to_string().as_bytes());
        assert_eq!(ev1.len(), 1);
        assert_ne!(ev1[0].project_id.as_deref(), Some(repo_id.0.as_str()));

        let line2 = serde_json::json!({
            "step_index": 2,
            "type": "PLANNER_RESPONSE",
            "created_at": "2026-12-09T09:11:01Z",
            "tool_calls": [
                { "name": "read_file", "args": { "Path": repo_file.display().to_string() } }
            ]
        });
        let ev2 = parser.parse_line(&transcript, line2.to_string().as_bytes());
        assert_eq!(ev2.len(), 1);
        assert_eq!(
            ev2[0].project_id.as_deref(),
            Some(repo_id.0.as_str()),
            "reading a non-git note must upgrade to the actual Git repository when later touched"
        );
    }

    #[test]
    fn background_generic_running_correlates_with_system_message_and_cancellation() {
        let tmp = tempfile::tempdir().unwrap();
        let brain = tmp.path().join("antigravity/brain");
        let transcript = brain.join("conv-bg-sys/.system_generated/logs/transcript_full.jsonl");
        let store = Store::ephemeral().unwrap();
        let mut parser =
            AntigravityParser::with_roots(None, vec![(AntigravitySurface::Desktop, brain)]);

        let lines = [
            serde_json::json!({
                "step_index": 10,
                "type": "PLANNER_RESPONSE",
                "created_at": "2026-12-09T09:10:00Z",
                "tool_calls": [
                    { "name": "run_command", "args": { "CommandLine": "cargo test --all" } },
                    { "name": "run_command", "args": { "CommandLine": "npm run dev" } }
                ]
            }),
            serde_json::json!({
                "step_index": 11,
                "type": "GENERIC",
                "status": "RUNNING",
                "created_at": "2026-12-09T09:10:01Z",
                "content": "Created At: 2026-12-09T09:10:00Z\nTool is running as a background task with task id: conv-bg-sys/task-193\nTask logs..."
            }),
            serde_json::json!({
                "step_index": 12,
                "type": "GENERIC",
                "status": "RUNNING",
                "created_at": "2026-12-09T09:10:02Z",
                "content": "Created At: 2026-12-09T09:10:01Z\nTool is running as a background task with task id: conv-bg-sys/task-257\nTask logs..."
            }),
            // A user turn in between must NOT discard in-flight background tasks!
            serde_json::json!({
                "step_index": 13,
                "type": "USER_INPUT",
                "created_at": "2026-12-09T09:10:05Z",
                "content": "still waiting"
            }),
            // Task 193 finishes asynchronously with exit 101 via SYSTEM_MESSAGE
            serde_json::json!({
                "step_index": 14,
                "type": "SYSTEM_MESSAGE",
                "status": "DONE",
                "created_at": "2026-12-09T09:10:12Z",
                "content": "<SYSTEM_MESSAGE>\n[Message] timestamp=2026-12-09T09:10:12Z sender=conv-bg-sys/task-193 priority=MESSAGE_PRIORITY_HIGH content=Task id \"conv-bg-sys/task-193\" finished with result:\nDuration: 12s\nCommand exited with code 101.\n\nCommand output:\nFAILED auth_guard\n</SYSTEM_MESSAGE>"
            }),
            // Task 257 is cancelled via manage_task
            serde_json::json!({
                "step_index": 15,
                "type": "PLANNER_RESPONSE",
                "created_at": "2026-12-09T09:10:20Z",
                "tool_calls": [
                    { "name": "manage_task", "args": { "Action": "kill", "TaskId": "conv-bg-sys/task-257" } }
                ]
            }),
            serde_json::json!({
                "step_index": 16,
                "type": "GENERIC",
                "status": "DONE",
                "created_at": "2026-12-09T09:10:21Z",
                "content": "Created At: 2026-12-09T09:10:20Z\nCompleted At: 2026-12-09T09:10:21Z\nTask \"conv-bg-sys/task-257\" cancelled."
            }),
        ];

        for line in &lines {
            for ev in parser.parse_line(&transcript, line.to_string().as_bytes()) {
                store.ingest(ev).unwrap();
            }
        }

        let failed = store.find_by_call_id("ag:10:0").unwrap().unwrap();
        assert_eq!(failed.event.verdict, Verdict::Failed);
        assert_eq!(failed.event.exit_code, Some(101));
        assert_eq!(failed.event.duration_ms, Some(12_000));
        assert!(failed.output.unwrap().content.contains("FAILED auth_guard"));

        let cancelled = store.find_by_call_id("ag:10:1").unwrap().unwrap();
        assert_eq!(cancelled.event.verdict, Verdict::Cancelled);
        assert_eq!(cancelled.event.host_status, Some(HostStatus::Cancelled));

        // One-shot `schedule` timer fires via `[Message] ... sender=<tid> ... content=<prompt>`
        // while `"is still running"` heartbeats must NOT mark running commands completed!
        let timer_lines = [
            serde_json::json!({
                "step_index": 20,
                "type": "PLANNER_RESPONSE",
                "created_at": "2026-12-09T09:20:00Z",
                "tool_calls": [
                    { "name": "schedule", "args": { "DurationSeconds": 60, "Prompt": "Check build" } },
                    { "name": "run_command", "args": { "CommandLine": "sleep 100" } }
                ]
            }),
            serde_json::json!({
                "step_index": 21,
                "type": "GENERIC",
                "status": "RUNNING",
                "created_at": "2026-12-09T09:20:01Z",
                "content": "Created At: 2026-12-09T09:20:00Z\nTool is running as a background task with task id: conv-bg-sys/task-996"
            }),
            serde_json::json!({
                "step_index": 22,
                "type": "GENERIC",
                "status": "RUNNING",
                "created_at": "2026-12-09T09:20:02Z",
                "content": "Created At: 2026-12-09T09:20:01Z\nTool is running as a background task with task id: conv-bg-sys/task-997"
            }),
            serde_json::json!({
                "step_index": 23,
                "type": "SYSTEM_MESSAGE",
                "status": "DONE",
                "created_at": "2026-12-09T09:21:00Z",
                "content": "<SYSTEM_MESSAGE>\n[Message] timestamp=2026-12-09T09:21:00Z sender=conv-bg-sys/task-996 priority=MESSAGE_PRIORITY_HIGH content=Check build\n[Message] timestamp=2026-12-09T09:21:00Z sender=conv-bg-sys/task-997 priority=MESSAGE_PRIORITY_LOW content=Task id \"conv-bg-sys/task-997\" is still running.\n</SYSTEM_MESSAGE>"
            }),
        ];
        for line in &timer_lines {
            for ev in parser.parse_line(&transcript, line.to_string().as_bytes()) {
                store.ingest(ev).unwrap();
            }
        }
        let sched = store.find_by_call_id("ag:20:0").unwrap().unwrap();
        assert_eq!(sched.event.verdict, Verdict::Ok);
        assert_eq!(sched.output.unwrap().content, "Check build");
        let still_running = store.find_by_call_id("ag:20:1").unwrap().unwrap();
        assert_eq!(
            still_running.event.verdict,
            Verdict::Running,
            "still-running heartbeat must not complete an active command"
        );
    }
}
