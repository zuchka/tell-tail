//! The route selects a private grant. The body cannot choose its origin,
//! capture permissions, adapter, source epoch or chat lookup path.
use super::{
    agent::{Agent, Method, Origin, Surface},
    inspection::Inspection,
    model::{Observation, Phase},
    otlp::Invalid,
};
use crate::project::scope::Evidence;
use serde::{Deserialize, Serialize};
use std::{
    io::{self, Read},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Grant {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub projects: Option<PathBuf>,
    pub agent: Agent,
    pub port: u16,
    pub token: String,
    pub inspect: bool,
}
impl Grant {
    pub fn path(dir: &Path, agent: Agent) -> PathBuf {
        dir.join(format!("{}.grant", agent.client()))
    }
    pub fn read(dir: &Path, agent: Agent) -> io::Result<Self> {
        let path = Self::path(dir, agent);
        let bad = || io::Error::other("Invalid agent grant");
        let m = path.symlink_metadata()?;
        if !m.is_file() || m.permissions().mode() & 0o077 != 0 || m.len() > 1024 {
            return Err(bad());
        }
        let mut bytes = vec![];
        crate::platform::open_regular(&path)?
            .take(1025)
            .read_to_end(&mut bytes)?;
        let grant: Self = serde_json::from_slice(&bytes).map_err(|_| bad())?;
        if grant.agent != agent
            || grant.port == 0
            || grant.token.len() != 64
            || !grant.token.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(bad());
        }
        Ok(grant)
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Event {
    pub version: u8,
    pub session: String,
    pub call: String,
    pub parent: Option<String>,
    pub cwd: Option<String>,
    pub tool: String,
    pub phase: Phase,
    pub time_ms: Option<i64>,
    pub duration_ms: Option<u64>,
    pub success: Option<bool>,
    pub command: Option<String>,
}

impl Event {
    pub fn observation(
        self,
        agent: Agent,
        inspect: bool,
        epoch: &str,
    ) -> Result<Observation, Invalid> {
        let (method, surface) = match agent {
            Agent::Pi => (Method::Extension, None),
            Agent::CursorEditor => (Method::Hook, Some(Surface::Editor)),
            Agent::CursorTerminal => (Method::Hook, Some(Surface::Terminal)),
            Agent::ClaudeCode => (Method::Hook, None),
            Agent::OpenCode => (Method::Service, None),
            _ => return Err(Invalid("wrong_agent")),
        };
        if self.version != 1
            || self.session == "unscoped"
            || crate::history::fact::label(&self.tool).is_none()
        {
            return Err(Invalid("invalid_bridge_event"));
        }
        let inspection = if inspect {
            self.command.as_deref().map(|s| {
                let mut end = s.len().min(1536);
                while !s.is_char_boundary(end) {
                    end -= 1
                }
                Arc::new(Inspection {
                    input: Some(s[..end].into()),
                    input_kind: Some("command"),
                    truncated: end < s.len(),
                    ..Default::default()
                })
            })
        } else {
            None
        };
        let o = Observation {
            origin: Origin {
                agent,
                method,
                surface,
            },
            project: self
                .cwd
                .as_deref()
                .map_or_else(Evidence::default, |p| Evidence::local(Path::new(p))),
            schema_version: 1,
            source: agent.client().into(),
            source_epoch: epoch.into(),
            workspace: None,
            inspection,
            execution_id: self.session,
            call_id: if agent == Agent::CursorTerminal && self.call.is_empty() {
                None
            } else {
                Some(self.call)
            },
            event_id: None,
            parent_call_id: if inspect { self.parent } else { None },
            tool: self.tool,
            server: None,
            plugin: None,
            phase: self.phase,
            timestamp_ms: self.time_ms,
            duration_ms: self.duration_ms,
            execution_success: self.success,
            tool_error: (agent == Agent::Pi
                && matches!(self.phase, Phase::Failed | Phase::Completed))
            .then_some(self.phase == Phase::Failed),
        };
        o.validate().map_err(|_| Invalid("invalid_bridge_event"))?;
        Ok(o)
    }
}

#[cfg(feature = "web")]
pub(super) fn decode(
    bytes: &[u8],
    grant: &Grant,
    epoch: &str,
) -> Result<super::otlp::Batch, Invalid> {
    if bytes.len() > 16 * 1024 {
        return Err(Invalid("bridge_size"));
    }
    let event: Event =
        serde_json::from_slice(bytes).map_err(|_| Invalid("invalid_bridge_event"))?;
    Ok(super::otlp::Batch {
        observations: vec![event.observation(grant.agent, grant.inspect, epoch)?],
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pi_finalization_and_saved_replay_share_only_proven_identity() {
        let mut store = super::super::store::Store::default();
        let event = |session: &str, id: &str, phase: Phase, inspect| {
            Event {
                version: 1,
                session: session.into(),
                call: id.into(),
                tool: "bash".into(),
                cwd: None,
                parent: Some("root".into()),
                command: Some("PRIVATE".into()),
                phase,
                time_ms: Some(if phase == Phase::Started { 1 } else { 10 }),
                duration_ms: None,
                success: None,
            }
            .observation(Agent::Pi, inspect, "epoch")
            .unwrap()
        };
        for id in ["left", "right"] {
            store
                .accept(event("a", id, Phase::Started, true), 1, false)
                .unwrap();
        }
        for id in ["right", "left"] {
            let mut saved = event("a", id, Phase::Failed, false);
            saved.origin.method = Method::Session;
            saved.timestamp_ms = Some(15);
            store.accept(saved, 16, false).unwrap();
            store
                .accept(event("a", id, Phase::Failed, true), 17, false)
                .unwrap();
        }
        store
            .accept(event("b", "left", Phase::Started, false), 18, false)
            .unwrap();
        store.mark_incomplete().unwrap();
        let calls = store.updates_after(0);
        assert_eq!(calls.len(), 3);
        for c in &calls[..2] {
            assert_eq!(c.status, super::super::model::Status::Failed);
            assert!(c.duration_ms.is_none() && c.parent.is_some());
            assert!(!serde_json::to_string(c).unwrap().contains("PRIVATE"));
        }
        assert_eq!(calls[0].parent, calls[1].parent);
        assert!(
            calls[2].inspection.is_none() && calls[2].parent.is_none() && calls[2].gap_observed
        );
    }
}
