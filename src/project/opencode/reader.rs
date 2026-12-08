//! Events are wakeups. Only bounded messages belonging to a verified local
//! session are projected, including when reconciling a disconnected stream.
use super::{Path, Project, Receiver, Service, Value, invalid, io};
use crate::tool_trace::{agent::Agent, bridge::Event, model::Phase, store::Store};
use std::{path::PathBuf, sync::mpsc::TryRecvError};

pub(crate) struct Reader {
    root: PathBuf,
    home: PathBuf,
    id: Project,
    stream: Option<(Service, Receiver<()>)>,
    refresh: i64,
    gap: bool,
    inspect: bool,
}
impl Reader {
    pub fn new(root: &Path, id: Project, inspect: bool) -> Self {
        Self {
            root: root.into(),
            home: std::env::var_os("HOME").unwrap_or_default().into(),
            id,
            stream: None,
            refresh: 0,
            gap: false,
            inspect,
        }
    }
    pub fn poll(&mut self, store: &mut Store, since: i64, now: i64) -> io::Result<bool> {
        let result = self.read(store, since, now);
        if result.is_err() {
            self.stream = None;
            self.gap = true;
            let _ = store.mark_incomplete();
        }
        result
    }
    fn read(&mut self, store: &mut Store, since: i64, now: i64) -> io::Result<bool> {
        if !self.home.is_absolute() || Project::at(&self.root) != Some(self.id) {
            return Err(invalid());
        }
        if self.stream.is_none() {
            let service = Service::open(&self.home, &self.root)?;
            let events = service.subscribe()?;
            events
                .recv_timeout(std::time::Duration::from_secs(2))
                .map_err(|_| invalid())?;
            self.stream = Some((service, events));
            self.refresh = 0;
        }
        let (service, events) = self.stream.as_ref().unwrap();
        match events.try_recv() {
            Err(TryRecvError::Disconnected) => return Err(invalid()),
            Err(TryRecvError::Empty) if now < self.refresh => return Ok(self.gap),
            _ => {}
        }
        self.refresh = now + 5000;
        let root = self.root.to_str().ok_or_else(invalid)?;
        let sessions = service.get(
            "/api/session",
            &[("directory", root), ("limit", "8"), ("order", "desc")],
        )?;
        let values = sessions["data"].as_array().ok_or_else(invalid)?;
        self.gap |= values.len() > 8 || !sessions["cursor"]["next"].is_null();
        for session in values.iter().take(8) {
            let Some(id) = verified(&self.root, &service.project, session) else {
                continue;
            };
            let page = service.get(
                &format!("/api/session/{id}/message"),
                &[("limit", "12"), ("order", "desc"), ("type", "assistant")],
            )?;
            let messages = page["data"].as_array().ok_or_else(invalid)?;
            self.gap |= messages.len() > 12 || !page["cursor"]["next"].is_null();
            for m in messages.iter().take(12).rev() {
                self.gap |= project(
                    store,
                    (&self.root, self.id, self.inspect),
                    id,
                    m,
                    since,
                    now,
                );
            }
        }
        Ok(self.gap)
    }
}
fn verified<'a>(root: &Path, project: &str, s: &'a Value) -> Option<&'a str> {
    let id = s["id"].as_str()?;
    if id.len() > 128
        || !id.starts_with("ses_")
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
    {
        return None;
    }
    Project::verified_service(
        root,
        Path::new(s["location"]["directory"].as_str()?),
        project,
        s["projectID"].as_str()?,
    )?;
    Some(id)
}

fn project(
    store: &mut Store,
    (root, project, inspect): (&Path, Project, bool),
    session: &str,
    m: &Value,
    since: i64,
    now: i64,
) -> bool {
    if m["type"] != "assistant" {
        return false;
    }
    let (Some(message), Some(parts)) = (m["id"].as_str(), m["content"].as_array()) else {
        return true;
    };
    let mut partial = parts.len() > 128;
    for part in parts.iter().take(128).filter(|p| p["type"] == "tool") {
        let state = &part["state"];
        let (Some(call), Some(tool), Some(status)) = (
            part["id"].as_str(),
            part["name"].as_str(),
            state["status"].as_str(),
        ) else {
            partial = true;
            continue;
        };
        let phase = match status {
            "running" => Phase::Started,
            "completed" => Phase::Completed,
            "error"
                if matches!(
                    state["error"]["name"].as_str(),
                    Some("Interrupted" | "AbortError" | "MessageAbortedError")
                ) =>
            {
                Phase::Cancelled
            }
            "error" => Phase::Failed,
            "streaming" => continue,
            _ => {
                partial = true;
                continue;
            }
        };
        let time = &part["time"];
        let start = time["ran"].as_i64().or_else(|| time["created"].as_i64());
        let end = time["completed"].as_i64();
        let at = if phase == Phase::Started { start } else { end };
        let historical = at.is_none_or(|t| t < since || t > now + 5000);
        if phase == Phase::Started && historical {
            continue;
        }
        let event = Event {
            version: 1,
            session: session.into(),
            call: format!("{}:{message}{call}", message.len()),
            tool: tool.into(),
            parent: None,
            cwd: root.to_str().map(Into::into),
            command: inspect
                .then(|| state["input"]["command"].as_str())
                .flatten()
                .map(|s| s.chars().take(1537).collect()),
            phase,
            time_ms: at,
            duration_ms: if phase == Phase::Started {
                None
            } else {
                end.zip(time["ran"].as_i64())
                    .and_then(|(e, s)| e.checked_sub(s))
                    .and_then(|n| n.try_into().ok())
            },
            success: if part["executed"] == false {
                None
            } else {
                match phase {
                    Phase::Completed => Some(true),
                    Phase::Failed => Some(false),
                    _ => None,
                }
            },
        };
        let Ok(obs) = event.observation(Agent::OpenCode, inspect, "service") else {
            partial = true;
            continue;
        };
        partial |= store.accept_project(project, obs, now, historical).is_err();
    }
    partial
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn reconcile_session_fork_retry_and_stale_messages() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path();
        let root = Project::at(path).unwrap();
        let mut s = json!({"id":"ses_a","projectID":"repo","location":{"directory":path}});
        assert!(verified(path, "other", &s).is_none());
        assert!(verified(path, "repo", &s).is_some());
        s["id"] = json!("ses_../secret");
        assert!(verified(path, "repo", &s).is_none());
        let mut store = Store::default();
        let sample = |session: &str, mid: &str, status: &str, store: &mut Store| {
            let m = json!({"type":"assistant","id":mid,"content":[{"type":"tool","id":"call","name":"bash","state":{"status":status,"input":{"command":"PRIVATE"},"content":["PRIVATE"]},"time":{"ran":10,"completed":30}}]});
            assert!(!project(store, (path, root, false), session, &m, 5, 40));
        };
        for state in ["running", "completed", "completed", "running"] {
            sample("s", "a", state, &mut store)
        }
        sample("fork", "a", "error", &mut store);
        sample("s", "retry", "error", &mut store);
        let calls = store.updates_after(0);
        assert_eq!(calls.len(), 3);
        assert_eq!(calls[0].duration_ms, Some(20));
        assert_eq!(calls[0].execution_success, Some(true));
        assert!(!serde_json::to_string(&calls).unwrap().contains("PRIVATE"));
        assert!(calls.iter().all(|c| c.inspection.is_none()));
        let m = json!({"type":"assistant","id":"other","content":[{"type":"tool","id":"x","name":"bash","state":{"status":"completed","input":{"command":"PRIVATE"}},"time":{"ran":100,"completed":102}}]});
        assert!(!project(&mut store, (path, root, true), "s", &m, 5, 105));
        let call = store.updates_after(0).pop().unwrap();
        assert!(!serde_json::to_string(&call).unwrap().contains("PRIVATE"));
        assert_eq!(call.inspection.unwrap().input.as_deref(), Some("PRIVATE"));
    }
}
