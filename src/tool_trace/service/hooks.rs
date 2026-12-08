//! Passive user-level result hooks. No permission responses or project code.
use super::{clients::Client, *};
use crate::tool_trace::{
    agent::Agent,
    bridge::{Event, Grant},
    model::Phase,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub fn editor(root: &Path, home: &Path) -> io::Result<Client> {
    Client::read(Agent::CursorEditor, home.join(".cursor/hooks.json"), root)
}

fn command(c: &Client) -> io::Result<String> {
    let path = c.binary();
    let path = path
        .to_str()
        .filter(|s| !s.chars().any(char::is_control))
        .ok_or_else(|| io::Error::other("Invalid observer path"))?;
    Ok(format!(
        "'{}' --internal-observe-{}",
        path.replace('\'', "'\"'\"'"),
        c.grant.agent.client()
    ))
}

pub fn settings(c: &Client, _: bool) -> io::Result<String> {
    let command = command(c)?;
    let raw = c.original().unwrap_or("{}");
    if raw.contains("--internal-observe-") {
        return Err(io::Error::other("Existing observer left unchanged"));
    }
    let mut edited =
        change::insert_json(raw, &[], &BTreeMap::from([("version".into(), json!(1))]))?;
    for name in ["postToolUse", "postToolUseFailure"] {
        edited = change::append_hook(&edited, name, json!({"command":command,"timeout":1}))?;
    }
    Ok(edited)
}

pub fn terminal(root: &Path, home: &Path) -> io::Result<Client> {
    Client::read(
        Agent::CursorTerminal,
        home.join(".grok/hooks/tell-tail.json"),
        root,
    )
}
pub fn terminal_settings(c: &Client, _: bool) -> io::Result<String> {
    if c.original().is_some() {
        return Err(io::Error::other("Existing Grok hook left unchanged"));
    }
    let entry = json!([{"hooks":[{"type":"command","command":command(c)?,"timeout":1}]}]);
    Ok(serde_json::to_string_pretty(
        &json!({"hooks":{"PostToolUse":entry,"PostToolUseFailure":entry,"PermissionDenied":entry}}),
    )?)
}
fn terminal_event(v: &Value, inspect: bool) -> Option<Event> {
    let phase = match v["hookEventName"].as_str()? {
        "PostToolUse" => Phase::Completed,
        "PermissionDenied" => Phase::Denied,
        "PostToolUseFailure" if v["isInterrupt"] == true => Phase::Cancelled,
        "PostToolUseFailure" if v["failureType"] == "timeout" => Phase::TimedOut,
        "PostToolUseFailure" => Phase::Failed,
        _ => return None,
    };
    // Do not synthesize IDs from commands, subagent names or timestamps.
    Some(Event {
        version: 1,
        session: v["sessionId"].as_str()?.into(),
        call: v["toolUseId"]
            .as_str()
            .or_else(|| v["toolCallId"].as_str())
            .unwrap_or_default()
            .into(),
        tool: v["toolName"].as_str()?.into(),
        parent: inspect
            .then(|| v["parentToolCallId"].as_str())
            .flatten()
            .map(Into::into),
        cwd: v["workspaceRoot"]
            .as_str()
            .or_else(|| v["cwd"].as_str())
            .map(Into::into),
        phase,
        time_ms: None,
        duration_ms: if phase == Phase::Denied {
            None
        } else {
            v["durationMs"].as_u64()
        },
        success: (phase == Phase::TimedOut).then_some(false),
        command: inspect
            .then(|| v["toolInput"]["command"].as_str())
            .flatten()
            .map(|s| s.chars().take(1536).collect()),
    })
}

fn editor_event(v: &Value, inspect: bool) -> Option<Event> {
    let phase = match v["hook_event_name"].as_str()? {
        "postToolUse" => Phase::Completed,
        "postToolUseFailure" if v["is_interrupt"] == true => Phase::Cancelled,
        "postToolUseFailure" => match v["failure_type"].as_str() {
            Some("permission_denied") => Phase::Denied,
            Some("timeout") => Phase::TimedOut,
            _ => Phase::Failed,
        },
        _ => return None,
    };
    // A command may run outside the workspace. Never infer a workspace
    // from a tool argument, transcript path or first of several roots.
    let cwd = match v["workspace_roots"].as_array().map(Vec::as_slice) {
        Some([one]) => one.as_str(),
        None => v["cwd"].as_str(),
        _ => None,
    };
    Some(Event {
        version: 1,
        session: v["conversation_id"]
            .as_str()
            .or_else(|| v["session_id"].as_str())?
            .into(),
        call: v["tool_use_id"].as_str()?.into(),
        tool: v["tool_name"].as_str()?.into(),
        parent: None,
        cwd: cwd.map(Into::into),
        phase,
        time_ms: None,
        duration_ms: if phase == Phase::Denied {
            None
        } else {
            v["duration"].as_u64()
        },
        success: (phase == Phase::TimedOut).then_some(false),
        command: inspect
            .then(|| v["tool_input"]["command"].as_str())
            .flatten()
            .map(|s| s.chars().take(1536).collect()),
    })
}

fn deliver(agent: Agent, dir: &Path, input: &[u8]) -> Option<()> {
    let grant = Grant::read(dir, agent).ok()?;
    if input.len() > 256 * 1024 {
        return None;
    }
    let raw: Value = serde_json::from_slice(input).ok()?;
    let event = match agent {
        Agent::CursorTerminal => terminal_event(&raw, grant.inspect)?,
        Agent::CursorEditor if std::env::var_os("GROK_HOOK_EVENT").is_none() => {
            editor_event(&raw, grant.inspect)?
        }
        _ => return None,
    };
    let body = serde_json::to_vec(&event).ok()?;
    if body.len() > 16384 {
        return None;
    }
    let client: ureq::Agent = ureq::Agent::config_builder()
        .proxy(None)
        .max_redirects(0)
        .timeout_global(Some(Duration::from_millis(150)))
        .build()
        .into();
    client
        .post(format!(
            "http://127.0.0.1:{}/v1/agents/{}",
            grant.port,
            agent.client()
        ))
        .content_type("application/json")
        .header("x-tell-tail-probe-key", &grant.token)
        .send(&body)
        .ok()?;
    Some(())
}

/// Internal entry point of the installed copy. A bounded worker prevents
/// a hanging input pipe or stalled receiver from holding up the host.
pub fn observer() -> bool {
    let agent = match std::env::args_os()
        .nth(1)
        .as_deref()
        .and_then(|s| s.to_str())
    {
        Some("--internal-observe-cursor_editor") => Agent::CursorEditor,
        Some("--internal-observe-cursor_terminal") => Agent::CursorTerminal,
        _ => return false,
    };
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let _ = thread::Builder::new().spawn(move || {
        let mut data = vec![];
        if let Ok(bin) = std::env::current_exe()
            && let Some(dir) = bin.parent()
            && io::stdin()
                .take(256 * 1024 + 1)
                .read_to_end(&mut data)
                .is_ok()
        {
            deliver(agent, &dir.join("trace.agents"), &data);
        }
        let _ = tx.send(());
    });
    let _ = rx.recv_timeout(Duration::from_millis(350));
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn terminal_events_do_not_turn_subagents_into_calls() {
        let mut v = json!({"hookEventName":"PostToolUse","sessionId":"session","toolName":"bash","toolInput":{"command":"PRIVATE"},"parentToolCallId":"parent","transcriptPath":"/ignored"});
        let call = terminal_event(&v, false)
            .unwrap()
            .observation(Agent::CursorTerminal, false, "test")
            .unwrap();
        assert!(
            call.call_id.is_none() && call.inspection.is_none() && call.parent_call_id.is_none()
        );
        v["toolCallId"] = json!("child");
        let event = terminal_event(&v, true).unwrap();
        assert_eq!(event.parent.as_deref(), Some("parent"));
        assert_eq!(event.command.as_deref(), Some("PRIVATE"));
        for name in ["PreToolUse", "SubagentStart", "SubagentStop", "postToolUse"] {
            v["hookEventName"] = json!(name);
            assert!(terminal_event(&v, true).is_none());
        }
        let dir = tempfile::tempdir().unwrap();
        let c = Client::at(
            dir.path(),
            Agent::CursorTerminal,
            dir.path().join("file"),
            4567,
        )
        .unwrap();
        let settings = terminal_settings(&c, true).unwrap();
        assert!(settings.contains("PostToolUseFailure") && !settings.contains("PreToolUse"));
    }
    #[test]
    fn editor_merge_restores_foreign_hooks_and_never_gates() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let path = dir.join("hooks.json");
        let original = r#"{ "hooks": {"postToolUse": [ {"command":"other"} ],"preToolUse":[]}}"#;
        fs::write(&path, original).unwrap();
        let read = || Client::at(dir, Agent::CursorEditor, path.clone(), 7890).unwrap();
        let c = read();
        let updated = settings(&c, false).unwrap();
        let v: Value = serde_json::from_str(&updated).unwrap();
        assert_eq!(v["hooks"]["postToolUse"].as_array().unwrap().len(), 2);
        assert_eq!(v["hooks"]["preToolUse"], json!([]));
        clients::transaction(&c.plan(Some(updated.clone()), false).unwrap(), || Ok(())).unwrap();
        assert_eq!(settings(&read(), true).unwrap(), updated);
        clients::transaction(&read().plan(None, false).unwrap(), || Ok(())).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
    }
    #[test]
    fn editor_distinguishes_timeout_denial_interrupt_and_error() {
        let mut v = json!({"hook_event_name":"postToolUseFailure","tool_name":"Shell","tool_use_id":"a","conversation_id":"b","duration":100,"workspace_roots":["/first","/second"],"tool_input":{"command":"PRIVATE"},"transcript_path":"/ignore"});
        for (kind, phase) in [
            ("timeout", Phase::TimedOut),
            ("permission_denied", Phase::Denied),
            ("error", Phase::Failed),
        ] {
            v["failure_type"] = json!(kind);
            let e = editor_event(&v, false).unwrap();
            assert_eq!(e.phase, phase);
            assert!(e.cwd.is_none() && e.command.is_none());
            assert!(e.observation(Agent::CursorEditor, false, "epoch").is_ok());
        }
        v["is_interrupt"] = json!(true);
        assert_eq!(editor_event(&v, true).unwrap().phase, Phase::Cancelled);
        assert_eq!(editor_event(&v, true).unwrap().command.unwrap(), "PRIVATE");
        v["hook_event_name"] = json!("preToolUse");
        assert!(editor_event(&v, true).is_none());
    }
}
