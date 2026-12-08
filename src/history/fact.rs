//! The archive wire format is an allowlist. Never serialize an Activity item or an inspection.
use super::Keys;
use crate::tool_trace::agent::{Agent, Origin};
#[cfg(any(feature = "web", test))]
use crate::{
    activity::{
        model::{Evidence, Item},
        project,
    },
    tool_trace::inspection::Inspection,
};
use crate::{
    mcp::model::{Event, Host, Kind, Reason},
    tool_trace::model::{Call, DurationBasis, Observation, Phase, Status},
};
use serde::{Deserialize, Serialize};
#[cfg(any(feature = "web", test))]
use std::sync::Arc;

pub(crate) fn label(s: &str) -> Option<String> {
    (!s.is_empty()
        && s.len() <= 128
        && !s.split('.').any(|part| {
            ["sk-", "sk_", "ghp_", "github_pat_", "eyJ", "xoxb-"]
                .iter()
                .any(|prefix| part.starts_with(prefix))
        })
        && s.bytes()
            .next()
            .is_some_and(|b| b.is_ascii_alphanumeric() || b == b'_')
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)))
    .then(|| s.to_owned())
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallKey {
    pub generation: String,
    pub call: String,
    pub scope: String,
}
impl Keys {
    pub(super) fn native_call_key(&self, session: &str, call: &str) -> CallKey {
        let scope = self.digest("codex-execution-v1", &[session.as_bytes()]);
        CallKey {
            generation: self.generation.clone(),
            call: self.digest("tool-call-v1", &[scope.as_bytes(), call.as_bytes()]),
            scope,
        }
    }
    pub fn call_key(&self, o: &Observation, replay: bool) -> Option<CallKey> {
        let call = o.call_id.as_deref()?;
        if [&o.execution_id, call].iter().any(|v| {
            matches!(
                v.to_ascii_lowercase().as_str(),
                "unscoped" | "unknown" | "redacted" | "[redacted]" | "****"
            )
        }) {
            return None;
        }
        if o.origin.agent != Agent::Codex {
            let scope = self.digest(
                "agent-execution-v1",
                &[
                    o.origin.agent.client().as_bytes(),
                    if replay { o.source.as_bytes() } else { b"live" },
                    if replay {
                        o.source_epoch.as_bytes()
                    } else {
                        b""
                    },
                    o.execution_id.as_bytes(),
                ],
            );
            return Some(CallKey {
                generation: self.generation.clone(),
                call: self.digest("tool-call-v1", &[scope.as_bytes(), call.as_bytes()]),
                scope,
            });
        }
        if !replay {
            return Some(self.native_call_key(&o.execution_id, call));
        }
        let scope = self.digest(
            "fixture-execution-v1",
            &[
                o.source.as_bytes(),
                o.source_epoch.as_bytes(),
                o.execution_id.as_bytes(),
            ],
        );
        Some(CallKey {
            generation: self.generation.clone(),
            call: self.digest("tool-call-v1", &[scope.as_bytes(), call.as_bytes()]),
            scope,
        })
    }
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Edge {
    pub source: String,
    pub generation: u64,
    pub offset: u64,
    pub key: String,
}
impl Keys {
    pub fn edge(&self, r: &crate::mcp::collection::Record) -> Edge {
        let (dev, ino) = r.file_identity;
        let source = self.digest(
            "mcp-file-v1",
            &[
                r.host.label().as_bytes(),
                &dev.to_be_bytes(),
                &ino.to_be_bytes(),
            ],
        );
        let key = self.digest(
            "mcp-line-v1",
            &[
                source.as_bytes(),
                &r.generation.to_be_bytes(),
                &r.offset.to_be_bytes(),
                r.bytes,
            ],
        );
        Edge {
            key,
            source,
            generation: r.generation,
            offset: r.offset,
        }
    }
}
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Fact {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<super::workspace::Workspace>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rollout: Option<super::rollout::Evidence>,
    #[serde(default)]
    pub occurred: Option<i64>,
    pub received: i64,
    pub historical: bool,
    pub scope: Option<String>,
    pub domain: Domain,
}
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Domain {
    #[serde(rename = "tool-result-v1", alias = "Tool")]
    Tool {
        #[serde(default)]
        origin: Origin,
        replay: bool,
        tool: String,
        server: Option<String>,
        provider: Option<String>,
        correlated: bool,
        status: Status,
        phase: Option<Phase>,
        start: Option<i64>,
        end: Option<i64>,
        start_seen: bool,
        end_seen: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        terminal_received: Option<i64>,
        duration: Option<u64>,
        basis: Option<DurationBasis>,
        success: Option<bool>,
        tool_error: Option<bool>,
        exit: Option<i32>,
        gap: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        gap_ms: Option<i64>,
    },
    #[serde(rename = "mcp-log-v1", alias = "Mcp")]
    Mcp {
        host: Host,
        server: String,
        kind: Kind,
        reason: Option<Reason>,
        time: Option<i64>,
        #[serde(default)]
        level: Option<String>,
        #[serde(default)]
        method: Option<String>,
        edges: Vec<Edge>,
    },
}
pub(crate) fn saved_level(value: &str) -> &'static str {
    ["info", "warning", "error", "debug", "unknown"]
        .into_iter()
        .find(|s| *s == value)
        .unwrap_or("unknown")
}
pub(crate) fn saved_method(value: &str) -> Option<&'static str> {
    [
        "initialize",
        "notifications/initialized",
        "tools/list",
        "resources/list",
        "tools/call",
        "ping",
    ]
    .into_iter()
    .find(|s| *s == value)
}
impl Fact {
    pub fn call(c: &Call, replay: bool, key: Option<&CallKey>, keys: &Keys) -> Self {
        let saved_label = |kind: &str, s: &str| {
            label(s).unwrap_or_else(|| {
                format!("redacted-{kind}-{}", keys.digest(kind, &[s.as_bytes()]))
            })
        };
        Self {
            rollout: None,
            workspace: c
                .workspace
                .as_ref()
                .filter(|w| {
                    keys.workspaces
                        .values()
                        .any(|(registered, _)| registered == &w.id)
                })
                .cloned(),
            occurred: c.started_ms.or(c.completed_ms),
            received: c.received_ms,
            historical: c.historical,
            scope: key.map(|k| k.scope.clone()),
            domain: Domain::Tool {
                origin: c.origin,
                replay,
                tool: saved_label("tool", &c.tool),
                server: c.server.as_deref().map(|s| saved_label("server", s)),
                provider: c.plugin.as_deref().map(|s| saved_label("provider", s)),
                correlated: key.is_some(),
                status: c.status,
                phase: c.terminal_phase,
                start: c.started_ms,
                end: c.completed_ms,
                start_seen: c.start_observed,
                end_seen: c.completion_observed,
                terminal_received: c.terminal_received_ms,
                duration: c.duration_ms,
                basis: c.duration_basis,
                success: c.execution_success,
                tool_error: c.tool_error,
                exit: c.inspection.as_ref().and_then(|i| i.exit_code),
                gap: c.gap_observed,
                gap_ms: c.gap_observed_ms,
            },
        }
    }
    pub fn mcp(e: &Event) -> Self {
        Self {
            rollout: None,
            workspace: None,
            occurred: e.timestamp_ms,
            received: e.observed_ms,
            historical: e.historical,
            scope: e.saved_scope.clone(),
            domain: Domain::Mcp {
                host: e.host,
                server: crate::mcp::model::label(&e.server),
                kind: e.kind,
                reason: e.reason,
                time: e.timestamp_ms,
                level: Some(saved_level(e.level).to_owned()),
                method: e.method.and_then(saved_method).map(str::to_owned),
                edges: e
                    .evidence
                    .iter()
                    .filter_map(|r| r.archive.clone())
                    .collect(),
            },
        }
    }
    #[cfg(any(feature = "web", test))]
    pub fn item(&self, id: u64, revision: u64) -> Item {
        let enriched;
        let domain = if let Some(r) = &self.rollout
            && r.exporter
        {
            let mut d = self.domain.clone();
            r.supplement(&mut d);
            enriched = d;
            &enriched
        } else {
            &self.domain
        };
        let mut i = match domain {
            Domain::Tool {
                origin,
                replay,
                tool,
                server,
                provider,
                correlated,
                status,
                phase,
                start,
                end,
                start_seen,
                end_seen,
                terminal_received,
                duration,
                basis,
                success,
                tool_error,
                exit,
                gap,
                gap_ms,
            } => project::call(
                &Call {
                    project: Default::default(),
                    origin: *origin,
                    invocation: None,
                    parent: None,
                    workspace: self.workspace.clone(),
                    id,
                    revision,
                    history_key: None,
                    source: "archive".into(),
                    execution: self.scope.clone().unwrap_or_default(),
                    correlated: *correlated,
                    scope_known: self.scope.is_some(),
                    tool: tool.clone(),
                    server: server.clone(),
                    plugin: provider.clone(),
                    status: *status,
                    terminal_phase: *phase,
                    started_ms: *start,
                    completed_ms: *end,
                    terminal_received_ms: *terminal_received,
                    received_ms: self.received,
                    duration_ms: *duration,
                    duration_basis: *basis,
                    execution_success: *success,
                    tool_error: *tool_error,
                    start_observed: *start_seen,
                    completion_observed: *end_seen,
                    gap_observed: *gap,
                    gap_observed_ms: *gap_ms,
                    historical: self.historical,
                    inspection: exit.map(|n| {
                        Arc::new(Inspection {
                            exit_code: Some(n),
                            ..Default::default()
                        })
                    }),
                },
                *replay,
            ),
            Domain::Mcp {
                host,
                server,
                kind,
                reason,
                time,
                edges,
                level,
                method,
            } => {
                let mut i = project::mcp(&Event {
                    saved_generation: None,
                    id,
                    host: *host,
                    server: server.clone(),
                    scope: self.scope.clone().unwrap_or_default(),
                    scope_known: self.scope.is_some(),
                    timestamp_ms: *time,
                    observed_ms: self.received,
                    historical: self.historical,
                    level: saved_level(level.as_deref().unwrap_or("unknown")),
                    kind: *kind,
                    reason: *reason,
                    summary: reason.map_or_else(
                        || kind.label().to_owned(),
                        |r| format!("{}: {}", kind.label(), r.label()),
                    ),
                    method: method.as_deref().and_then(saved_method),
                    evidence: vec![],
                    payload_available: false,
                    fingerprint: 0,
                    aggregate: false,
                    saved_scope: None,
                });
                i.evidence = edges
                    .iter()
                    .map(|e| Evidence {
                        source: e.source.clone(),
                        generation: e.generation,
                        offset: e.offset,
                    })
                    .collect();
                i.source_ref = i
                    .evidence
                    .first()
                    .map(|e| e.source.clone())
                    .unwrap_or_default();
                i
            }
        };
        // Preserve the stored adapter revision even if the live projection advances.
        i.adapter = match self.domain {
            Domain::Tool { replay: true, .. } => "normalized_fixture_v1",
            Domain::Tool {
                replay: false,
                origin,
                ..
            } => origin.adapter(),
            Domain::Mcp { .. } => "mcp-log-v1",
        };
        if let Some(r) = &self.rollout {
            i.rollout = Some(r.clone());
            if !r.exporter {
                i.client = "codex_cli";
                i.adapter = "codex-rollout-v1";
                i.source = "codex_rollout";
                if let Some(w) = r.witnesses.first() {
                    i.source_ref.clone_from(&w.file);
                }
            }
        }
        i.occurred_ms = self
            .occurred
            .or_else(|| self.rollout.as_ref().and_then(|r| r.fields.occurred()));
        i.id = id;
        i.ordinal = id;
        i.revision = revision;
        i
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn agent_archives_and_incidents_preserve_origin_without_private_context() {
        let home = tempfile::tempdir().unwrap();
        let mut db = crate::history::Db::open(&home.path().join("archive"), true).unwrap();
        db.enable(3, 60).unwrap();
        let keys = db.keys().unwrap();
        let mut distinct = std::collections::HashSet::new();
        for agent in Agent::ALL {
            let mut o=Observation::parse(br#"{"schema_version":1,"source":"PRIVATE_SOURCE","source_epoch":"PRIVATE_EPOCH","execution_id":"PRIVATE_CHAT","call_id":"PRIVATE_CALL","parent_call_id":"PRIVATE_PARENT","tool":"read","phase":"completed","timestamp_ms":33}"#).unwrap();
            o.origin.agent = agent;
            o.inspection = Some(Arc::new(Inspection {
                chat: Some("PRIVATE_CHAT_TITLE".into()),
                input: Some("PRIVATE_COMMAND".into()),
                ..Default::default()
            }));
            let key = keys.call_key(&o, false).unwrap();
            assert!(distinct.insert(key.call.clone()));
            o.source_epoch = "after_restart".into();
            assert_eq!(keys.call_key(&o, false).unwrap(), key);
            o.execution_id = "different_session".into();
            assert_ne!(keys.call_key(&o, false).unwrap(), key);
            o.execution_id = "PRIVATE_CHAT".into();
            let call = crate::tool_trace::store::Store::default()
                .accept(o, 100, false)
                .unwrap()
                .unwrap();
            let fact = Fact::call(&call, false, Some(&key), &keys);
            let raw = serde_json::to_string(&fact).unwrap();
            assert!(!raw.contains("PRIVATE"));
            let item = serde_json::from_str::<Fact>(&raw).unwrap().item(1, 1);
            assert_eq!(item.client, agent.client());
            #[cfg(feature = "web")]
            {
                let bundle = crate::incident::record::normalize(&[&item]).unwrap();
                assert!(!serde_json::to_string(&bundle).unwrap().contains("PRIVATE"));
                assert_eq!(bundle[0].item().unwrap().client, agent.client());
            }
            if agent == Agent::Codex {
                let legacy = raw.replace(
                    &format!(
                        "\"origin\":{},",
                        serde_json::to_string(&call.origin).unwrap()
                    ),
                    "",
                );
                assert!(!legacy.contains("origin"));
                assert_eq!(
                    serde_json::from_str::<Fact>(&legacy)
                        .unwrap()
                        .item(1, 1)
                        .client,
                    "codex_exporter"
                );
            }
        }
    }
    #[test]
    fn raw_context_and_native_identity_never_enter_the_archive_codec() {
        let t = tempfile::tempdir().unwrap();
        let mut db = crate::history::Db::open(&t.path().join("saved"), true).unwrap();
        db.enable(7, 100).unwrap();
        db.register(std::path::Path::new("/PRIVATE_WORK"), "backend", None)
            .unwrap();
        let keys = db.keys().unwrap();
        let mut store = crate::tool_trace::store::Store::default();
        store.import_keys = Some((keys.clone(), true));
        let mut o=Observation::parse(br#"{"schema_version":1,"source":"PRIVATE_SOURCE","source_epoch":"PRIVATE_EPOCH","execution_id":"PRIVATE_CHAT","call_id":"PRIVATE_CALL","tool":"functions.exec","phase":"completed","timestamp_ms":33}"#).unwrap();
        o.workspace = Some(super::super::workspace::ReportedWorkspace {
            cwd: "/PRIVATE_WORK".into(),
            branch: Some("topic/fix".into()),
            revision: None,
        });
        o.inspection = Some(Arc::new(Inspection {
            chat: Some("PRIVATE_TITLE".into()),
            input: Some("PRIVATE_COMMAND".into()),
            exit_code: Some(7),
            ..Default::default()
        }));
        let call = store.accept(o, 44, false).unwrap().unwrap();
        let fact = Fact::call(&call, true, call.history_key.as_ref(), &keys);
        let bytes = serde_json::to_string(&fact).unwrap();
        assert!(!bytes.contains("PRIVATE"));
        assert!(bytes.contains("tool-result-v1"));
        let legacy: Fact = serde_json::from_str(&bytes.replace("tool-result-v1", "Tool")).unwrap();
        assert_eq!(legacy.item(7, 22).adapter, "normalized_fixture_v1");
        let restored: Fact = serde_json::from_str(&bytes).unwrap();
        let item = restored.item(7, 22);
        assert_eq!(item.workspace.as_ref().unwrap().alias, "backend");
        assert_eq!(item.id, 7);
        assert_eq!(item.occurred_ms, Some(33));
        assert_eq!(item.inspection.unwrap().exit_code, Some(7));
        let mut private_call = call.clone();
        private_call.tool = "/PRIVATE_PATH".into();
        let masked = Fact::call(&private_call, true, call.history_key.as_ref(), &keys);
        assert!(masked.item(1, 1).subject.starts_with("redacted-tool-"));
        assert!(!serde_json::to_string(&masked).unwrap().contains("PRIVATE"));
        private_call.tool = "/ANOTHER_PATH".into();
        assert_ne!(
            masked.item(1, 1).subject,
            Fact::call(&private_call, true, call.history_key.as_ref(), &keys)
                .item(1, 1)
                .subject
        );
        db.purge().unwrap();
        db.enable(7, 100).unwrap();
        assert!(
            Fact::call(&call, true, None, &db.keys().unwrap())
                .workspace
                .is_none()
        );
        assert!(label("/private/path").is_none());
        assert!(label("foo.sk-private").is_none());
    }
}
