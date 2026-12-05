//! The archive wire format is an allowlist. Never serialize an Activity item or an inspection.
use super::Keys;
use crate::{
    activity::{
        model::{Evidence, Item},
        project,
    },
    mcp::model::{Event, Host, Kind, Reason},
    tool_trace::{
        inspection::Inspection,
        model::{Call, DurationBasis, Observation, Phase, Status},
    },
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

fn label(s: &str) -> Option<String> {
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
        let scope = if replay {
            self.digest(
                "fixture-execution-v1",
                &[
                    o.source.as_bytes(),
                    o.source_epoch.as_bytes(),
                    o.execution_id.as_bytes(),
                ],
            )
        } else {
            self.digest("codex-execution-v1", &[o.execution_id.as_bytes()])
        };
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
    pub received: i64,
    pub historical: bool,
    pub scope: Option<String>,
    pub domain: Domain,
}
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Domain {
    Tool {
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
        duration: Option<u64>,
        basis: Option<DurationBasis>,
        success: Option<bool>,
        tool_error: Option<bool>,
        exit: Option<i32>,
        gap: bool,
    },
    Mcp {
        host: Host,
        server: String,
        kind: Kind,
        reason: Option<Reason>,
        time: Option<i64>,
        edges: Vec<Edge>,
    },
}
impl Fact {
    pub fn call(c: &Call, replay: bool, key: Option<&CallKey>) -> Self {
        Self {
            received: c.received_ms,
            historical: c.historical,
            scope: key.map(|k| k.scope.clone()),
            domain: Domain::Tool {
                replay,
                tool: label(&c.tool).unwrap_or_else(|| "unknown-tool".into()),
                server: c.server.as_deref().and_then(label),
                provider: c.plugin.as_deref().and_then(label),
                correlated: key.is_some(),
                status: c.status,
                phase: c.terminal_phase,
                start: c.started_ms,
                end: c.completed_ms,
                start_seen: c.start_observed,
                end_seen: c.completion_observed,
                duration: c.duration_ms,
                basis: c.duration_basis,
                success: c.execution_success,
                tool_error: c.tool_error,
                exit: c.inspection.as_ref().and_then(|i| i.exit_code),
                gap: c.gap_observed,
            },
        }
    }
    pub fn mcp(e: &Event) -> Self {
        Self {
            received: e.observed_ms,
            historical: e.historical,
            scope: e.saved_scope.clone(),
            domain: Domain::Mcp {
                host: e.host,
                server: label(&e.server).unwrap_or_else(|| "unknown-server".into()),
                kind: e.kind,
                reason: e.reason,
                time: e.timestamp_ms,
                edges: e
                    .evidence
                    .iter()
                    .filter_map(|r| r.archive.clone())
                    .collect(),
            },
        }
    }
    pub fn item(&self, id: u64, revision: u64) -> Item {
        let mut i = match &self.domain {
            Domain::Tool {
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
                duration,
                basis,
                success,
                tool_error,
                exit,
                gap,
            } => project::call(
                &Call {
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
                    received_ms: self.received,
                    duration_ms: *duration,
                    duration_basis: *basis,
                    execution_success: *success,
                    tool_error: *tool_error,
                    start_observed: *start_seen,
                    completion_observed: *end_seen,
                    gap_observed: *gap,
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
                    level: if kind.is_failure() { "error" } else { "info" },
                    kind: *kind,
                    reason: *reason,
                    summary: kind.label().into(),
                    method: None,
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
    fn raw_context_and_native_identity_never_enter_the_archive_codec() {
        let t = tempfile::tempdir().unwrap();
        let mut db = crate::history::Db::open(&t.path().join("saved"), true).unwrap();
        db.enable(7, 100).unwrap();
        let keys = db.keys().unwrap();
        let mut store = crate::tool_trace::store::Store::default();
        store.fixture_keys = Some(keys.clone());
        let mut o=Observation::parse(br#"{"schema_version":1,"source":"PRIVATE_SOURCE","source_epoch":"PRIVATE_EPOCH","execution_id":"PRIVATE_CHAT","call_id":"PRIVATE_CALL","tool":"functions.exec","phase":"completed","timestamp_ms":33}"#).unwrap();
        o.inspection = Some(Arc::new(Inspection {
            chat: Some("PRIVATE_TITLE".into()),
            input: Some("PRIVATE_COMMAND".into()),
            exit_code: Some(7),
            ..Default::default()
        }));
        let call = store.accept(o, 44, false).unwrap().unwrap();
        let fact = Fact::call(&call, true, call.history_key.as_ref());
        let bytes = serde_json::to_string(&fact).unwrap();
        assert!(!bytes.contains("PRIVATE"));
        let restored: Fact = serde_json::from_str(&bytes).unwrap();
        let item = restored.item(7, 22);
        assert_eq!(item.id, 7);
        assert_eq!(item.occurred_ms, Some(33));
        assert_eq!(item.inspection.unwrap().exit_code, Some(7));
        assert!(label("/private/path").is_none());
        assert!(label("foo.sk-private").is_none());
    }
}
