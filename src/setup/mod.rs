//! Key-scoped (never whole-file!) agent integration setup, fail-open hook
//! forwarding, clean uninstall, and read-only `tt doctor`.
//!
//! Unlike Tell-Tail v0.7, unrelated edits made by Claude Code or Codex to their
//! own settings files NEVER brick disable or uninstall, and no receiver secrets
//! are ever written into world-readable `0644` configs.

use crate::{
    event::{
        BlobKind, EventKind, HostStatus, NewEvent, RawBlob, SourceKind, now_ms, sanitize_summary,
    },
    ingest::sessions::{
        antigravity::{AntigravitySurface, count_antigravity_sessions, default_antigravity_roots},
        claude::{
            count_desktop_code_manifests, default_claude_desktop_code_sessions_dir,
            default_claude_projects_dir, extract_claude_exit_code, extract_claude_result_text,
            format_claude_input, is_user_denial_text, lookup_desktop_code_session,
        },
        codex::default_codex_sessions_dir,
        cursor::{
            count_cursor_transcripts, default_cursor_global_vscdb_path,
            default_cursor_mcp_config_path, default_cursor_projects_dir,
        },
        hermes::{
            HermesWatchTarget, count_hermes_sessions, default_hermes_config_paths,
            discover_hermes_db_paths, inspect_hermes_mcp_config_detailed,
        },
        opencode::{
            OpenCodeWatchTarget, count_opencode_sessions, default_opencode_config_paths,
            discover_opencode_db_paths, inspect_opencode_mcp_config_detailed,
        },
        pi::{count_pi_sessions, default_pi_mcp_config_path, default_pi_session_roots},
    },
    ipc, platform,
    scope::ProjectScope,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    io::{self, Read},
    path::{Path, PathBuf},
};

const HOOK_MARKER: &str = " hook claude";
const HOOK_EVENTS: &[&str] = &["PreToolUse", "PostToolUse", "PostToolUseFailure"];

/// Resolve a stable `tt` binary path for config hooks and MCP wrappers.
/// Prefers `--binary` if provided, then a stable `tt` on `$PATH`, and falls back
/// to `current_exe()` with a warning if pointing into a volatile Cargo `target/` dir.
pub fn resolve_tt_binary(explicit: Option<&Path>) -> io::Result<(String, Option<String>)> {
    if let Some(bin) = explicit {
        return Ok((bin.display().to_string(), None));
    }
    if let Some(found) = find_tt_on_path() {
        return Ok((found, None));
    }
    let exe = std::env::current_exe()?;
    let exe_str = exe.display().to_string();
    let warn = is_volatile_build_path(&exe_str).then(|| {
        format!(
            "Warning: referencing build artifact '{exe_str}'. Install `tt` onto PATH or pass --binary so `cargo clean` does not break this integration."
        )
    });
    Ok((exe_str, warn))
}

fn find_tt_on_path() -> Option<String> {
    let path_var = std::env::var_os("PATH")?;
    let bin_name = if cfg!(windows) { "tt.exe" } else { "tt" };
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(bin_name);
        if candidate.is_file() {
            let s = candidate.display().to_string();
            if !is_volatile_build_path(&s) {
                return Some(s);
            }
        }
    }
    None
}

fn is_volatile_build_path(p: &str) -> bool {
    p.contains("/target/debug/")
        || p.contains("/target/release/")
        || p.contains("\\target\\debug\\")
        || p.contains("\\target\\release\\")
}

pub fn claude_settings_path() -> io::Result<PathBuf> {
    if let Some(dir) = std::env::var_os("CLAUDE_CONFIG_DIR").filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(dir).join("settings.json"));
    }
    Ok(platform::home_dir()?.join(".claude/settings.json"))
}

/// Key-scoped installation of passive Claude Code hooks into `~/.claude/settings.json`.
/// Zero secrets are written to `settings.json` — hooks deliver directly over the `0600` UDS.
/// Preserves every unrelated setting and third-party hook untouched.
pub fn enable_claude_hooks(settings_path: &Path, tt_binary: &str) -> io::Result<bool> {
    let mut doc: Value = if settings_path.exists() {
        let raw = std::fs::read_to_string(settings_path)?;
        serde_json::from_str(&raw).map_err(|e| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("cannot parse {}: {e}", settings_path.display()),
            )
        })?
    } else {
        serde_json::json!({})
    };

    let root = doc.as_object_mut().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "settings.json must be a JSON object",
        )
    })?;
    let hooks_obj = root
        .entry("hooks")
        .or_insert_with(|| Value::Object(serde_json::Map::new()))
        .as_object_mut()
        .ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidData, "`hooks` must be a JSON object")
        })?;

    let needs_quote = tt_binary
        .chars()
        .any(|c| c.is_whitespace() || matches!(c, '"' | '\'' | '(' | ')' | '&' | ';' | '$' | '`'));
    let command_str = if needs_quote {
        let escaped = tt_binary.replace('\\', "\\\\").replace('"', "\\\"");
        format!("\"{escaped}\"{HOOK_MARKER}")
    } else {
        format!("{tt_binary}{HOOK_MARKER}")
    };
    let mut changed = false;

    for &event_name in HOOK_EVENTS {
        let arr = hooks_obj
            .entry(event_name)
            .or_insert_with(|| Value::Array(Vec::new()))
            .as_array_mut()
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("hooks.{event_name} must be an array"),
                )
            })?;

        let mut found_existing = false;
        for entry in arr.iter_mut() {
            if is_our_claude_hook_entry(entry) {
                found_existing = true;
                if let Some(list) = entry.get_mut("hooks").and_then(Value::as_array_mut) {
                    for h in list.iter_mut() {
                        let is_ours = h
                            .get("command")
                            .and_then(Value::as_str)
                            .is_some_and(|cmd| cmd.ends_with(HOOK_MARKER));
                        if is_ours
                            && h.get("command").and_then(Value::as_str)
                                != Some(command_str.as_str())
                            && let Some(obj) = h.as_object_mut()
                        {
                            obj.insert("command".into(), Value::String(command_str.clone()));
                            changed = true;
                        }
                    }
                }
            }
        }
        if !found_existing {
            arr.push(serde_json::json!({
                "matcher": "*",
                "hooks": [{
                    "type": "command",
                    "command": command_str,
                    "timeout": 2
                }]
            }));
            changed = true;
        }
    }

    if changed {
        if let Some(parent) = settings_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let pretty = serde_json::to_string_pretty(&doc).map_err(io::Error::other)? + "\n";
        atomic_write_json(settings_path, pretty.as_bytes())?;
    }
    Ok(changed)
}

/// Key-scoped removal of ONLY our Claude Code hook entries.
/// Succeeds cleanly even after Claude Code has edited models, plugins, or other hooks!
pub fn disable_claude_hooks(settings_path: &Path) -> io::Result<bool> {
    if !settings_path.exists() {
        return Ok(false);
    }
    let raw = std::fs::read_to_string(settings_path)?;
    let mut doc: Value = serde_json::from_str(&raw).map_err(|e| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("cannot parse {}: {e}", settings_path.display()),
        )
    })?;

    let Some(hooks_obj) = doc.get_mut("hooks").and_then(Value::as_object_mut) else {
        return Ok(false);
    };

    let mut changed = false;
    for &event_name in HOOK_EVENTS {
        if let Some(arr) = hooks_obj.get_mut(event_name).and_then(Value::as_array_mut) {
            let before = arr.len();
            arr.retain(|entry| !is_our_claude_hook_entry(entry));
            if arr.len() != before {
                changed = true;
            }
        }
    }

    // Clean empty arrays that we emptied.
    for &event_name in HOOK_EVENTS {
        if hooks_obj
            .get(event_name)
            .and_then(Value::as_array)
            .is_some_and(Vec::is_empty)
        {
            hooks_obj.remove(event_name);
        }
    }

    if changed {
        let pretty = serde_json::to_string_pretty(&doc).map_err(io::Error::other)? + "\n";
        atomic_write_json(settings_path, pretty.as_bytes())?;
    }
    Ok(changed)
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ClaudeHookHealth {
    pub installed: bool,
    pub binary_path: Option<String>,
    pub binary_exists: bool,
    pub binary_volatile: bool,
}

pub fn inspect_claude_hooks(settings_path: &Path) -> ClaudeHookHealth {
    let Ok(raw) = std::fs::read_to_string(settings_path) else {
        return ClaudeHookHealth::default();
    };
    let Ok(doc) = serde_json::from_str::<Value>(&raw) else {
        return ClaudeHookHealth::default();
    };
    let Some(hooks_obj) = doc.get("hooks").and_then(Value::as_object) else {
        return ClaudeHookHealth::default();
    };
    for &ev in HOOK_EVENTS {
        if let Some(arr) = hooks_obj.get(ev).and_then(Value::as_array) {
            for entry in arr {
                if let Some(list) = entry.get("hooks").and_then(Value::as_array) {
                    for h in list {
                        if let Some(cmd) = h.get("command").and_then(Value::as_str)
                            && let Some(prefix) = cmd.strip_suffix(HOOK_MARKER)
                        {
                            let bin = prefix
                                .trim()
                                .trim_matches('"')
                                .replace("\\\"", "\"")
                                .replace("\\\\", "\\");
                            let binary_exists = Path::new(&bin).is_file();
                            let binary_volatile = is_volatile_build_path(&bin);
                            return ClaudeHookHealth {
                                installed: true,
                                binary_path: Some(bin),
                                binary_exists,
                                binary_volatile,
                            };
                        }
                    }
                }
            }
        }
    }
    ClaudeHookHealth::default()
}

fn is_our_claude_hook_entry(entry: &Value) -> bool {
    entry
        .get("hooks")
        .and_then(Value::as_array)
        .is_some_and(|list| {
            list.iter().any(|h| {
                h.get("command")
                    .and_then(Value::as_str)
                    .is_some_and(|cmd| cmd.ends_with(HOOK_MARKER))
            })
        })
}

/// Fail-open fast hook receiver (`tt hook claude`).
/// Reads bounded JSON from stdin, converts to canonical `NewEvent`, pushes over
/// `0600` UDS (or local SQLite WAL fallback), prints nothing, and ALWAYS exits 0
/// so it can never interfere with Claude Code execution.
pub fn handle_claude_hook_stdin() -> i32 {
    let mut buf = Vec::with_capacity(8192);
    let _ = io::stdin().take(256 * 1024).read_to_end(&mut buf);
    if let Some(ev) = parse_claude_hook_payload(&buf) {
        ipc::deliver_event_best_effort(ev, None);
    }
    0
}

pub fn parse_claude_hook_payload(raw: &[u8]) -> Option<NewEvent> {
    let doc: Value = serde_json::from_slice(raw).ok()?;
    let hook_event = doc.get("hook_event_name").and_then(Value::as_str)?;
    let tool_name = doc.get("tool_name").and_then(Value::as_str)?.to_string();
    let session_id = doc
        .get("session_id")
        .and_then(Value::as_str)
        .map(str::to_string);
    let call_id = doc
        .get("tool_use_id")
        .and_then(Value::as_str)
        .map(str::to_string);
    let cwd = doc.get("cwd").and_then(Value::as_str);
    let transcript_path = doc.get("transcript_path").and_then(Value::as_str);
    let agent_id = doc.get("agent_id").and_then(Value::as_str);
    let agent_type = doc.get("agent_type").and_then(Value::as_str);
    let is_subagent = agent_id.is_some()
        || agent_type.is_some()
        || transcript_path
            .is_some_and(|p| p.contains("/subagents/") || p.contains("\\subagents\\"));

    let desktop_meta = lookup_desktop_code_session(session_id.as_deref(), cwd);
    let mut scope = cwd
        .map(|p| ProjectScope::from_cwd(Path::new(p)))
        .unwrap_or_default();
    if let Some(meta) = desktop_meta.as_ref()
        && let Some(repo) = meta.repo_path.as_deref()
        && (scope.primary_id().is_none() || meta.worktree_path.is_some())
    {
        let wt_name = meta
            .worktree_path
            .as_deref()
            .and_then(|p| Path::new(p).file_name())
            .map(|n| n.to_string_lossy().into_owned());
        scope.merge_origin_repo(Path::new(repo), wt_name);
    }
    let project_id = scope.primary_id();
    let source_name = if desktop_meta.is_some() {
        "claude-desktop".to_string()
    } else {
        "claude-code".to_string()
    };
    let surface = if desktop_meta.is_some() {
        "claude-desktop-code"
    } else {
        "cli"
    };
    let worktree = scope.worktree_name.clone().or_else(|| {
        desktop_meta
            .as_ref()
            .and_then(|m| m.worktree_path.as_deref())
            .and_then(|p| Path::new(p).file_name())
            .map(|n| n.to_string_lossy().into_owned())
    });
    let branch = desktop_meta.as_ref().and_then(|m| m.branch.clone());

    let tool_input = doc.get("tool_input").unwrap_or(&Value::Null);
    let (input, hint) = format_claude_input(&tool_name, tool_input);

    let root_exit_code = doc
        .get("exitCode")
        .or_else(|| doc.get("exit_code"))
        .and_then(Value::as_i64)
        .map(|n| n as i32);

    let (host_status, tool_error, exit_code, output) = match hook_event {
        "PreToolUse" => (HostStatus::Running, None, None, None),
        "PostToolUse" => {
            let resp = doc.get("tool_response");
            let text = extract_claude_result_text(resp, resp);
            let exit_code = root_exit_code.or_else(|| extract_claude_exit_code(&text, resp));
            let is_err = resp
                .and_then(|v| {
                    v.get("is_error")
                        .or_else(|| v.get("isError"))
                        .and_then(Value::as_bool)
                })
                .unwrap_or(false)
                || exit_code.is_some_and(|c| c != 0);
            let interrupted = doc
                .get("is_interrupt")
                .and_then(Value::as_bool)
                .unwrap_or(false)
                || resp
                    .and_then(|v| v.get("interrupted").and_then(Value::as_bool))
                    .unwrap_or(false);
            let out = if !text.is_empty() {
                Some(RawBlob::new(BlobKind::Output, text))
            } else {
                resp.and_then(|v| match v {
                    Value::String(s) if !s.is_empty() => {
                        Some(RawBlob::new(BlobKind::Output, s.clone()))
                    }
                    other if !other.is_null() => serde_json::to_string_pretty(other)
                        .ok()
                        .map(|s| RawBlob::new(BlobKind::Json, s)),
                    _ => None,
                })
            };
            let status = if interrupted {
                HostStatus::Cancelled
            } else if is_err
                && out
                    .as_ref()
                    .is_some_and(|b| is_user_denial_text(&b.content))
            {
                HostStatus::Denied
            } else {
                HostStatus::Completed
            };
            (status, Some(is_err), exit_code, out)
        }
        "PostToolUseFailure" => {
            let resp = doc.get("tool_response");
            let err_text = doc
                .get("error")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .or_else(|| {
                    let extracted = extract_claude_result_text(resp, resp);
                    if !extracted.is_empty() {
                        Some(extracted)
                    } else {
                        resp.and_then(|v| serde_json::to_string_pretty(v).ok())
                    }
                });
            let text_ref = err_text.as_deref().unwrap_or("");
            let exit_code = root_exit_code.or_else(|| extract_claude_exit_code(text_ref, resp));
            let interrupted = doc
                .get("is_interrupt")
                .and_then(Value::as_bool)
                .unwrap_or(false)
                || resp
                    .and_then(|v| v.get("interrupted").and_then(Value::as_bool))
                    .unwrap_or(false);
            let status = if interrupted {
                HostStatus::Cancelled
            } else if is_user_denial_text(text_ref) {
                HostStatus::Denied
            } else {
                HostStatus::Failed
            };
            (
                status,
                Some(true),
                exit_code,
                err_text.map(|t| RawBlob::new(BlobKind::Output, t)),
            )
        }
        _ => return None,
    };

    let prefix = if is_subagent { "[subagent] " } else { "" };
    let mut summary = if hint.is_empty() {
        format!("{prefix}{tool_name} ({})", host_status.as_str())
    } else {
        format!("{prefix}{tool_name}: {hint}")
    };
    if let Some(code) = exit_code.filter(|&c| c != 0) {
        summary.push_str(&format!(" (exit {code})"));
    }

    Some(NewEvent {
        ts_ms: now_ms(),
        project_id,
        source_kind: SourceKind::Agent,
        source_name,
        session_id,
        call_id,
        parent_call_id: None,
        event_kind: EventKind::ToolCall,
        tool_name: Some(tool_name),
        host_status: Some(host_status),
        tool_error,
        exit_code,
        duration_ms: None,
        severity: None,
        summary: sanitize_summary(&summary),
        input,
        output,
        metadata: Some(serde_json::json!({
            "transport": "claude-hook",
            "surface": surface,
            "hook_event": hook_event,
            "subagent": is_subagent,
            "agent_id": agent_id,
            "cwd": cwd,
            "transcript_path": transcript_path,
            "worktree": worktree,
            "branch": branch,
        })),
    })
}

fn atomic_write_json(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let perms = std::fs::metadata(path).ok().map(|m| m.permissions());
    let mut tmp = tempfile::Builder::new()
        .prefix(".tt-set-")
        .tempfile_in(parent)?;
    use std::io::Write;
    tmp.write_all(bytes)?;
    tmp.flush()?;
    if let Some(p) = perms {
        let _ = tmp.as_file().set_permissions(p);
    }
    tmp.persist(path).map_err(|e| e.error)?;
    Ok(())
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct McpConfigStatus {
    pub label: String,
    pub path: String,
    pub servers_total: usize,
    pub servers_wrapped: usize,
    #[serde(default)]
    pub servers_stdio: usize,
    #[serde(default)]
    pub servers_http: usize,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct DoctorReport {
    pub version: &'static str,
    pub data_dir: String,
    pub db_exists: bool,
    pub db_bytes: u64,
    pub total_events: u64,
    pub uds_socket: String,
    pub daemon_running: bool,
    pub codex_sessions_dir: Option<String>,
    pub codex_sessions_found: usize,
    pub claude_projects_dir: Option<String>,
    pub claude_sessions_found: usize,
    pub claude_hooks_installed: bool,
    pub claude_hook_health: ClaudeHookHealth,
    pub claude_desktop_code_dir: Option<String>,
    pub claude_desktop_code_sessions_found: usize,
    pub antigravity_desktop_dir: Option<String>,
    pub antigravity_desktop_sessions_found: usize,
    pub antigravity_cli_dir: Option<String>,
    pub antigravity_cli_sessions_found: usize,
    pub antigravity_ide_dir: Option<String>,
    pub antigravity_ide_sessions_found: usize,
    pub cursor_projects_dir: Option<String>,
    pub cursor_transcripts_found: usize,
    pub cursor_vscdb_path: Option<String>,
    pub cursor_vscdb_bytes: u64,
    pub opencode_db_path: Option<String>,
    pub opencode_dbs_found: usize,
    pub opencode_db_bytes: u64,
    pub opencode_sessions_found: usize,
    pub hermes_db_path: Option<String>,
    pub hermes_dbs_found: usize,
    pub hermes_db_bytes: u64,
    pub hermes_sessions_found: usize,
    pub pi_sessions_dir: Option<String>,
    pub pi_sessions_found: usize,
    pub mcp_configs_found: Vec<McpConfigStatus>,
}

/// Strictly read-only diagnostic report (`tt doctor`). Never creates files or mutates SQLite.
pub async fn run_doctor() -> io::Result<DoctorReport> {
    let data_dir = platform::data_dir()?;
    let db_path = data_dir.join("events.sqlite3");
    let db_exists = db_path.exists();
    let db_bytes = std::fs::metadata(&db_path).map(|m| m.len()).unwrap_or(0);

    let total_events = if db_exists {
        crate::store::Store::open_read_only_if_initialized(&db_path)
            .ok()
            .flatten()
            .and_then(|s| s.health().ok())
            .map(|h| h.total_events)
            .unwrap_or(0)
    } else {
        0
    };

    let sock = platform::socket_path()?;
    let daemon_running = ipc::send_request(&sock, &ipc::Request::Ping).await.is_ok();

    let codex_dir = default_codex_sessions_dir();
    let codex_sessions_found = codex_dir.as_deref().map(count_jsonl_files).unwrap_or(0);

    let claude_dir = default_claude_projects_dir();
    let claude_sessions_found = claude_dir.as_deref().map(count_jsonl_files).unwrap_or(0);

    let claude_hook_health = claude_settings_path()
        .ok()
        .map(|p| inspect_claude_hooks(&p))
        .unwrap_or_default();
    let claude_hooks_installed = claude_hook_health.installed;

    let claude_desktop_code_dir = default_claude_desktop_code_sessions_dir();
    let claude_desktop_code_sessions_found = claude_desktop_code_dir
        .as_deref()
        .map(count_desktop_code_manifests)
        .unwrap_or(0);

    let mut antigravity_desktop_dir = None;
    let mut antigravity_desktop_sessions_found = 0usize;
    let mut antigravity_cli_dir = None;
    let mut antigravity_cli_sessions_found = 0usize;
    let mut antigravity_ide_dir = None;
    let mut antigravity_ide_sessions_found = 0usize;
    for (surface, root) in default_antigravity_roots() {
        let count = count_antigravity_sessions(&root);
        let disp = root.display().to_string();
        match surface {
            AntigravitySurface::Desktop => {
                antigravity_desktop_dir = Some(disp);
                antigravity_desktop_sessions_found = count;
            }
            AntigravitySurface::Cli => {
                antigravity_cli_dir = Some(disp);
                antigravity_cli_sessions_found = count;
            }
            AntigravitySurface::Ide => {
                antigravity_ide_dir = Some(disp);
                antigravity_ide_sessions_found = count;
            }
        }
    }

    let cursor_projects_dir = default_cursor_projects_dir();
    let cursor_transcripts_found = cursor_projects_dir
        .as_deref()
        .map(count_cursor_transcripts)
        .unwrap_or(0);
    let cursor_vscdb = default_cursor_global_vscdb_path();
    let cursor_vscdb_bytes = cursor_vscdb
        .as_deref()
        .and_then(|p| std::fs::metadata(p).ok())
        .filter(|m| m.is_file())
        .map(|m| m.len())
        .unwrap_or(0);

    let opencode_dbs = discover_opencode_db_paths();
    let opencode_dbs_found = opencode_dbs.len();
    let opencode_primary = opencode_dbs
        .first()
        .cloned()
        .or_else(|| OpenCodeWatchTarget::resolve_default().map(|t| t.display_root()));
    let opencode_db_bytes: u64 = opencode_dbs
        .iter()
        .filter_map(|p| std::fs::symlink_metadata(p).ok())
        .filter(|m| !m.file_type().is_symlink() && m.is_file())
        .map(|m| m.len())
        .sum();
    let opencode_sessions_found: usize = opencode_dbs
        .iter()
        .map(|p| count_opencode_sessions(p))
        .sum();

    let hermes_dbs = discover_hermes_db_paths();
    let hermes_dbs_found = hermes_dbs.len();
    let hermes_primary = hermes_dbs
        .first()
        .cloned()
        .or_else(|| HermesWatchTarget::resolve_default().map(|t| t.display_root()));
    let hermes_db_bytes: u64 = hermes_dbs
        .iter()
        .filter_map(|p| std::fs::symlink_metadata(p).ok())
        .filter(|m| !m.file_type().is_symlink() && m.is_file())
        .map(|m| m.len())
        .sum();
    let hermes_sessions_found: usize = hermes_dbs.iter().map(|p| count_hermes_sessions(p)).sum();

    let pi_roots = default_pi_session_roots();
    let pi_sessions_found = count_pi_sessions(&pi_roots);
    let pi_sessions_dir = pi_roots
        .iter()
        .find(|p| p.exists())
        .or_else(|| pi_roots.first())
        .map(|p| p.display().to_string());

    let mcp_configs_found = discover_mcp_configs_read_only();

    Ok(DoctorReport {
        version: env!("CARGO_PKG_VERSION"),
        data_dir: data_dir.display().to_string(),
        db_exists,
        db_bytes,
        total_events,
        uds_socket: sock.display().to_string(),
        daemon_running,
        codex_sessions_dir: codex_dir.map(|p| p.display().to_string()),
        codex_sessions_found,
        claude_projects_dir: claude_dir.map(|p| p.display().to_string()),
        claude_sessions_found,
        claude_hooks_installed,
        claude_hook_health,
        claude_desktop_code_dir: claude_desktop_code_dir.map(|p| p.display().to_string()),
        claude_desktop_code_sessions_found,
        antigravity_desktop_dir,
        antigravity_desktop_sessions_found,
        antigravity_cli_dir,
        antigravity_cli_sessions_found,
        antigravity_ide_dir,
        antigravity_ide_sessions_found,
        cursor_projects_dir: cursor_projects_dir.map(|p| p.display().to_string()),
        cursor_transcripts_found,
        cursor_vscdb_path: cursor_vscdb.map(|p| p.display().to_string()),
        cursor_vscdb_bytes,
        opencode_db_path: opencode_primary.map(|p| p.display().to_string()),
        opencode_dbs_found,
        opencode_db_bytes,
        opencode_sessions_found,
        hermes_db_path: hermes_primary.map(|p| p.display().to_string()),
        hermes_dbs_found,
        hermes_db_bytes,
        hermes_sessions_found,
        pi_sessions_dir,
        pi_sessions_found,
        mcp_configs_found,
    })
}

fn default_claude_desktop_config_path() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        platform::home_dir()
            .ok()
            .map(|h| h.join("Library/Application Support/Claude/claude_desktop_config.json"))
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
            return Some(PathBuf::from(xdg).join("Claude/claude_desktop_config.json"));
        }
        platform::home_dir()
            .ok()
            .map(|h| h.join(".config/Claude/claude_desktop_config.json"))
    }
    #[cfg(windows)]
    {
        std::env::var_os("APPDATA")
            .filter(|v| !v.is_empty())
            .map(|d| PathBuf::from(d).join("Claude\\claude_desktop_config.json"))
    }
}

fn codex_config_path() -> io::Result<PathBuf> {
    if let Some(dir) = std::env::var_os("CODEX_HOME").filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(dir).join("config.toml"));
    }
    Ok(platform::home_dir()?.join(".codex/config.toml"))
}

fn known_json_mcp_config_paths() -> Vec<(&'static str, PathBuf)> {
    let mut json_candidates = Vec::new();
    if let Some(p) = default_claude_desktop_config_path() {
        json_candidates.push(("Claude Desktop", p));
    }
    if let Ok(h) = platform::home_dir() {
        json_candidates.push(("Claude Code", h.join(".claude.json")));
        json_candidates.push(("Antigravity", h.join(".gemini/config/mcp_config.json")));
        json_candidates.push(("Antigravity", h.join(".gemini/antigravity/mcp_config.json")));
    }
    if let Some(p) = default_cursor_mcp_config_path() {
        json_candidates.push(("Cursor", p));
    }
    if let Some(p) = default_pi_mcp_config_path() {
        json_candidates.push(("Pi", p));
    }
    json_candidates
}

fn discover_mcp_configs_read_only() -> Vec<McpConfigStatus> {
    let mut out = Vec::new();
    for (label, path) in known_json_mcp_config_paths() {
        if !path.is_file() {
            continue;
        }
        if let Some((total, wrapped, stdio, http)) = inspect_json_mcp_config(&path)
            && total > 0
        {
            out.push(McpConfigStatus {
                label: label.to_string(),
                path: path.display().to_string(),
                servers_total: total,
                servers_wrapped: wrapped,
                servers_stdio: stdio,
                servers_http: http,
            });
        }
    }

    if let Ok(toml_path) = codex_config_path()
        && toml_path.is_file()
        && let Some((total, wrapped, stdio, http)) = inspect_codex_toml_mcp(&toml_path)
        && total > 0
    {
        out.push(McpConfigStatus {
            label: "Codex".to_string(),
            path: toml_path.display().to_string(),
            servers_total: total,
            servers_wrapped: wrapped,
            servers_stdio: stdio,
            servers_http: http,
        });
    }

    for cfg_path in default_opencode_config_paths() {
        if !cfg_path.is_file() {
            continue;
        }
        if let Some((total, wrapped, stdio, http)) = inspect_opencode_mcp_config_detailed(&cfg_path)
            && total > 0
        {
            out.push(McpConfigStatus {
                label: "OpenCode".to_string(),
                path: cfg_path.display().to_string(),
                servers_total: total,
                servers_wrapped: wrapped,
                servers_stdio: stdio,
                servers_http: http,
            });
        }
    }

    for (label, cfg_path) in default_hermes_config_paths() {
        if let Some((total, wrapped, stdio, http)) = inspect_hermes_mcp_config_detailed(&cfg_path)
            && total > 0
        {
            out.push(McpConfigStatus {
                label,
                path: cfg_path.display().to_string(),
                servers_total: total,
                servers_wrapped: wrapped,
                servers_stdio: stdio,
                servers_http: http,
            });
        }
    }

    out
}

fn inspect_json_mcp_config(path: &Path) -> Option<(usize, usize, usize, usize)> {
    let parent = path.parent()?;
    let buf = platform::read_regular_under_root(parent, path, 1024 * 1024).ok()?;
    let raw = std::str::from_utf8(&buf).ok()?;
    let stripped = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let doc: Value = serde_json::from_str(stripped).ok()?;
    let map = doc.get("mcpServers").and_then(Value::as_object)?;
    let mut total = 0usize;
    let mut wrapped = 0usize;
    let mut stdio = 0usize;
    let mut http = 0usize;
    for entry in map.values() {
        let has_command = entry.get("command").and_then(Value::as_str).is_some();
        let has_url = entry.get("url").and_then(Value::as_str).is_some()
            || entry.get("serverUrl").and_then(Value::as_str).is_some()
            || entry.get("httpUrl").and_then(Value::as_str).is_some();
        if !has_command && !has_url {
            continue;
        }
        total += 1;
        if has_command {
            stdio += 1;
            let is_wrapped = entry
                .get("args")
                .and_then(Value::as_array)
                .and_then(|a| a.first())
                .and_then(Value::as_str)
                == Some("mcp-proxy");
            if is_wrapped {
                wrapped += 1;
            }
        } else {
            http += 1;
        }
    }
    Some((total, wrapped, stdio, http))
}

fn inspect_codex_toml_mcp(path: &Path) -> Option<(usize, usize, usize, usize)> {
    let raw = std::fs::read_to_string(path).ok()?;
    let doc: toml_edit::DocumentMut = raw.parse().ok()?;
    let tbl = doc
        .get("mcp_servers")
        .and_then(toml_edit::Item::as_table_like)?;
    let mut total = 0usize;
    let mut wrapped = 0usize;
    let mut stdio = 0usize;
    let mut http = 0usize;
    for (_, item) in tbl.iter() {
        if let Some(sub) = item.as_table_like() {
            let has_command = sub
                .get("command")
                .and_then(toml_edit::Item::as_str)
                .is_some();
            let has_url = sub.get("url").and_then(toml_edit::Item::as_str).is_some();
            if !has_command && !has_url {
                continue;
            }
            total += 1;
            if has_command {
                stdio += 1;
                let is_wrapped = sub
                    .get("args")
                    .and_then(toml_edit::Item::as_array)
                    .and_then(|a| a.get(0))
                    .and_then(toml_edit::Value::as_str)
                    == Some("mcp-proxy");
                if is_wrapped {
                    wrapped += 1;
                }
            } else {
                http += 1;
            }
        }
    }
    Some((total, wrapped, stdio, http))
}

fn count_jsonl_files(root: &Path) -> usize {
    if !root.exists() {
        return 0;
    }
    let mut total = 0usize;
    let mut stack = vec![(root.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        if depth > 5 || total >= 5000 {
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
            if ft.is_dir() {
                stack.push((entry.path(), depth + 1));
            } else if ft.is_file()
                && entry.path().extension().and_then(|e| e.to_str()) == Some("jsonl")
            {
                total += 1;
            }
        }
    }
    total
}

/// Clean uninstall: removes our key-scoped Claude hooks, unwraps any `tt mcp-wrap`
/// MCP server entries across known client configs, and optionally purges the local SQLite database.
pub fn run_uninstall(purge_data: bool) -> io::Result<Vec<String>> {
    let mut actions = Vec::new();
    if let Ok(settings) = claude_settings_path()
        && disable_claude_hooks(&settings)?
    {
        actions.push(format!("Removed tt hooks from {}", settings.display()));
    }
    unwrap_all_known_mcp_configs(&mut actions)?;
    if purge_data {
        let dir = platform::data_dir()?;
        for name in [
            "events.sqlite3",
            "events.sqlite3-wal",
            "events.sqlite3-shm",
            "run.sock",
        ] {
            let p = dir.join(name);
            if p.exists() {
                std::fs::remove_file(&p)?;
                actions.push(format!("Removed {}", p.display()));
            }
        }
        if let Ok(sock) = platform::socket_path()
            && sock.exists()
        {
            std::fs::remove_file(&sock)?;
            actions.push(format!("Removed {}", sock.display()));
        }
    }
    Ok(actions)
}

fn unwrap_all_known_mcp_configs(actions: &mut Vec<String>) -> io::Result<()> {
    for (_, path) in known_json_mcp_config_paths() {
        let Some(parent) = path.parent() else {
            continue;
        };
        let Ok(buf) = platform::read_regular_under_root(parent, &path, 1024 * 1024) else {
            continue;
        };
        let Ok(raw) = std::str::from_utf8(&buf) else {
            continue;
        };
        let stripped = raw.strip_prefix('\u{feff}').unwrap_or(raw);
        let Ok(doc) = serde_json::from_str::<Value>(stripped) else {
            continue;
        };
        let Some(map) = doc.get("mcpServers").and_then(Value::as_object) else {
            continue;
        };
        let wrapped_servers: Vec<String> = map
            .iter()
            .filter_map(|(name, entry)| {
                let is_wrapped = entry
                    .get("args")
                    .and_then(Value::as_array)
                    .and_then(|a| a.first())
                    .and_then(Value::as_str)
                    == Some("mcp-proxy");
                is_wrapped.then(|| name.clone())
            })
            .collect();
        for server in wrapped_servers {
            if crate::ingest::mcp_proxy::unwrap_mcp_json_config(&path, &server)? {
                actions.push(format!(
                    "Unwrapped MCP server '{server}' in {}",
                    path.display()
                ));
            }
        }
    }

    if let Ok(toml_path) = codex_config_path()
        && toml_path.is_file()
        && let Ok(raw) = std::fs::read_to_string(&toml_path)
        && let Ok(doc) = raw.parse::<toml_edit::DocumentMut>()
        && let Some(tbl) = doc
            .get("mcp_servers")
            .and_then(toml_edit::Item::as_table_like)
    {
        let wrapped_servers: Vec<String> = tbl
            .iter()
            .filter_map(|(name, item)| {
                let is_wrapped = item
                    .as_table_like()
                    .and_then(|sub| sub.get("args"))
                    .and_then(toml_edit::Item::as_array)
                    .and_then(|a| a.get(0))
                    .and_then(toml_edit::Value::as_str)
                    == Some("mcp-proxy");
                is_wrapped.then(|| name.to_string())
            })
            .collect();
        for server in wrapped_servers {
            if crate::ingest::mcp_proxy::unwrap_codex_mcp_toml(&toml_path, &server)? {
                actions.push(format!(
                    "Unwrapped MCP server '{server}' in {}",
                    toml_path.display()
                ));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_key_scoped_hooks_survive_unrelated_settings_mutations_on_uninstall() {
        let tmp = tempfile::tempdir().unwrap();
        let settings = tmp.path().join("settings.json");
        std::fs::write(
            &settings,
            r#"{
  "model": "claude-sonnet-4-6",
  "hooks": {
    "PreToolUse": [
      { "matcher": "Bash", "hooks": [{ "type": "command", "command": "my-custom-guard" }] }
    ]
  }
}"#,
        )
        .unwrap();

        assert!(enable_claude_hooks(&settings, "/usr/local/bin/tt").unwrap());
        assert!(inspect_claude_hooks(&settings).installed);
        assert!(
            !enable_claude_hooks(&settings, "/usr/local/bin/tt").unwrap(),
            "idempotent"
        );

        // Simulate Claude Code mutating its own settings.json after our install!
        // In Tell-Tail v0.7, this permanently bricked disable and uninstall.
        let mut mutated: Value =
            serde_json::from_str(&std::fs::read_to_string(&settings).unwrap()).unwrap();
        mutated["model"] = Value::String("claude-opus-4-6".into());
        mutated["permissions"] = serde_json::json!({ "allow": ["Read"] });
        std::fs::write(&settings, serde_json::to_string_pretty(&mutated).unwrap()).unwrap();

        // Key-scoped uninstall STILL succeeds cleanly and preserves all Claude edits & other hooks!
        assert!(disable_claude_hooks(&settings).unwrap());
        assert!(!inspect_claude_hooks(&settings).installed);

        let final_doc: Value =
            serde_json::from_str(&std::fs::read_to_string(&settings).unwrap()).unwrap();
        assert_eq!(final_doc["model"], "claude-opus-4-6");
        assert_eq!(final_doc["permissions"]["allow"][0], "Read");
        assert_eq!(
            final_doc["hooks"]["PreToolUse"][0]["hooks"][0]["command"],
            "my-custom-guard"
        );
    }

    #[test]
    fn parses_claude_pre_and_post_failure_hooks() {
        let pre = serde_json::json!({
            "hook_event_name": "PreToolUse",
            "session_id": "s_42",
            "tool_use_id": "tu_9",
            "tool_name": "Bash",
            "tool_input": { "command": "cargo check" }
        });
        let ev1 = parse_claude_hook_payload(pre.to_string().as_bytes()).unwrap();
        assert_eq!(ev1.host_status, Some(HostStatus::Running));
        assert_eq!(ev1.input.unwrap().content, "cargo check");

        let fail = serde_json::json!({
            "hook_event_name": "PostToolUseFailure",
            "session_id": "s_42",
            "tool_use_id": "tu_9",
            "tool_name": "Bash",
            "tool_input": { "command": "cargo check" },
            "error": "error[E0308]: mismatched types"
        });
        let ev2 = parse_claude_hook_payload(fail.to_string().as_bytes()).unwrap();
        assert_eq!(ev2.host_status, Some(HostStatus::Failed));
        assert_eq!(ev2.tool_error, Some(true));
        assert!(ev2.output.unwrap().content.contains("E0308"));
    }

    #[test]
    fn detects_volatile_target_build_paths_and_respects_explicit_binary() {
        assert!(is_volatile_build_path("/Users/me/repo/target/release/tt"));
        assert!(is_volatile_build_path("/Users/me/repo/target/debug/tt"));
        assert!(!is_volatile_build_path("/usr/local/bin/tt"));
        let (bin, warn) = resolve_tt_binary(Some(Path::new("/usr/local/bin/tt"))).unwrap();
        assert_eq!(bin, "/usr/local/bin/tt");
        assert!(warn.is_none());
    }

    #[test]
    fn claude_hooks_refresh_stale_binary_quote_spaces_and_have_full_payload_parity() {
        let tmp = tempfile::tempdir().unwrap();
        let settings = tmp.path().join("settings.json");

        // 1. Install with volatile build path, then re-run setup with stable spaced path -> refreshes in place!
        assert!(enable_claude_hooks(&settings, "/tmp/repo/target/debug/tt").unwrap());
        let h1 = inspect_claude_hooks(&settings);
        assert!(h1.installed);
        assert!(h1.binary_volatile);

        assert!(enable_claude_hooks(&settings, "/Users/Jane Doe/bin/tt").unwrap());
        let h2 = inspect_claude_hooks(&settings);
        assert!(h2.installed);
        assert_eq!(h2.binary_path.as_deref(), Some("/Users/Jane Doe/bin/tt"));
        assert!(!h2.binary_volatile);
        // Re-running with the same path is idempotent
        assert!(!enable_claude_hooks(&settings, "/Users/Jane Doe/bin/tt").unwrap());
        assert!(disable_claude_hooks(&settings).unwrap());
        assert!(!inspect_claude_hooks(&settings).installed);

        // 2. Write / MultiEdit / Bash / subagent / denial / root exitCode hook payload parity
        let write_hook = serde_json::json!({
            "hook_event_name": "PreToolUse",
            "session_id": "s_w",
            "tool_use_id": "tu_w",
            "agent_id": "sub_1",
            "tool_name": "Write",
            "tool_input": { "file_path": "/src/new.rs", "content": "fn main() {}\n" }
        });
        let ev_w = parse_claude_hook_payload(write_hook.to_string().as_bytes()).unwrap();
        assert_eq!(ev_w.input.as_ref().unwrap().kind, BlobKind::Diff);
        assert!(ev_w.summary.starts_with("[subagent] Write: new.rs"));

        let post_bash = serde_json::json!({
            "hook_event_name": "PostToolUse",
            "session_id": "s_b",
            "tool_use_id": "tu_b",
            "tool_name": "Bash",
            "exitCode": 2,
            "tool_input": { "command": "cargo test" },
            "tool_response": { "stdout": "running 1 test", "stderr": "FAILED auth" }
        });
        let ev_b = parse_claude_hook_payload(post_bash.to_string().as_bytes()).unwrap();
        assert_eq!(ev_b.exit_code, Some(2));
        assert_eq!(ev_b.tool_error, Some(true));
        assert!(ev_b.output.unwrap().content.contains("FAILED auth"));

        let denied = serde_json::json!({
            "hook_event_name": "PostToolUseFailure",
            "session_id": "s_d",
            "tool_use_id": "tu_d",
            "tool_name": "Bash",
            "tool_input": { "command": "rm -rf /" },
            "error": "The user doesn't want to proceed with this tool use."
        });
        let ev_d = parse_claude_hook_payload(denied.to_string().as_bytes()).unwrap();
        assert_eq!(ev_d.host_status, Some(HostStatus::Denied));
    }

    #[test]
    fn json_mcp_inspector_skips_override_only_empty_and_symlinks() {
        let tmp = tempfile::tempdir().unwrap();
        let mcp = tmp.path().join("mcp.json");
        std::fs::write(
            &mcp,
            "\u{feff}{\"mcpServers\":{\"real\":{\"command\":\"npx\",\"args\":[\"srv\"]},\"http\":{\"url\":\"https://x.test/mcp\"},\"override_only\":{\"enabled\":false}}}",
        )
        .unwrap();
        assert_eq!(inspect_json_mcp_config(&mcp), Some((2, 0, 1, 1)));

        let empty = tmp.path().join("empty.json");
        std::fs::write(&empty, r#"{"mcpServers":{}}"#).unwrap();
        assert_eq!(inspect_json_mcp_config(&empty), Some((0, 0, 0, 0)));

        let codex = tmp.path().join("config.toml");
        std::fs::write(
            &codex,
            "[mcp_servers.fs]\ncommand = \"npx\"\nargs = [\"-y\", \"@mcp/fs\"]\n\n[mcp_servers.remote]\nurl = \"https://mcp.example.com/mcp\"\n",
        )
        .unwrap();
        assert_eq!(inspect_codex_toml_mcp(&codex), Some((2, 0, 1, 1)));

        #[cfg(unix)]
        {
            let link = tmp.path().join("link-mcp.json");
            std::os::unix::fs::symlink(&mcp, &link).unwrap();
            assert_eq!(
                inspect_json_mcp_config(&link),
                None,
                "inspect_json_mcp_config must reject symlinks"
            );
        }
    }
}
