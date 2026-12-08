//! Project only diagnostic facts; all record, revision, scope and file names are local to this bundle.
use crate::{
    activity::model::{Facts, Item},
    history::fact::{self, Domain, Edge, Fact},
    mcp::model::Host,
    tool_trace::model::DurationBasis,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const MAX_ROWS: usize = 2048;
pub const MAX_TIME: i64 = 253_402_300_799_999;
pub type Result<T> = std::result::Result<T, &'static str>;
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Record {
    pub id: u64,
    pub revision: u64,
    source: u64,
    fact: Fact,
}
fn alias<K: Ord>(map: &mut BTreeMap<K, u64>, key: K) -> u64 {
    let next = map.len() as u64 + 1;
    *map.entry(key).or_insert(next)
}
#[derive(Default)]
struct Names {
    scopes: BTreeMap<String, u64>,
    turns: BTreeMap<String, u64>,
    projects: BTreeMap<String, u64>,
    sources: BTreeMap<String, u64>,
    generations: BTreeMap<(u64, u64), u64>,
    labels: BTreeMap<String, u64>,
}
fn displayable(s: &str) -> bool {
    !s.starts_with("redacted-")
        && s.split(['.', ' ', '(', ')']).all(|p| {
            !["sk-", "sk_", "ghp_", "github_pat_", "eyJ", "xoxb-"]
                .iter()
                .any(|prefix| p.starts_with(prefix))
        })
        && (fact::label(s).is_some()
            || (s.bytes().any(|b| b" ()".contains(&b)) && crate::mcp::model::label(s) == s))
}
impl Names {
    fn label(&mut self, s: &str) -> String {
        if displayable(s) {
            s.to_owned()
        } else {
            format!("~label-{}", alias(&mut self.labels, s.to_owned()))
        }
    }
    fn row(&mut self, i: &Item, id: u64, revision: u64) -> Result<Record> {
        let scope = i
            .scope_ref
            .as_ref()
            .map(|s| format!("scope-{}", alias(&mut self.scopes, s.clone())));
        let source = alias(&mut self.sources, i.source_ref.clone());
        let domain = match i.facts.ok_or("Missing incident facts")? {
            Facts::Tool {
                correlated,
                status,
                terminal_phase,
                ..
            } => Domain::Tool {
                origin: i.origin.unwrap_or_default(),
                replay: i.client == "synthetic_replay",
                tool: self.label(&i.subject),
                server: i.server.as_deref().map(|s| self.label(s)),
                provider: i.plugin.as_deref().map(|s| self.label(s)),
                correlated,
                status,
                phase: terminal_phase,
                start: None,
                end: i.completed_ms,
                terminal_received: i.terminal_received_ms,
                start_seen: i.start_observed,
                end_seen: i.completion_observed,
                duration: i.duration_ms,
                basis: match i.duration_basis {
                    Some("source_reported") => Some(DurationBasis::SourceReported),
                    Some("source_timestamps") => Some(DurationBasis::SourceTimestamps),
                    None => None,
                    _ => return Err("Unknown timing basis"),
                },
                success: i.execution_success,
                tool_error: i.tool_error,
                exit: i.inspection.as_ref().and_then(|v| v.exit_code),
                gap: i.gap_observed,
                gap_ms: i.gap_observed_ms,
            },
            Facts::Mcp { kind, reason, .. } => Domain::Mcp {
                host: match i.client {
                    "chatgpt_codex_desktop" => Host::CodexDesktop,
                    "claude_desktop" => Host::ClaudeDesktop,
                    _ => return Err("Unknown incident host"),
                },
                server: self.label(i.server.as_deref().ok_or("Missing MCP server")?),
                kind,
                reason,
                time: i.occurred_ms,
                level: Some(fact::saved_level(i.source_level).into()),
                method: i.method.and_then(fact::saved_method).map(str::to_owned),
                edges: i
                    .evidence
                    .iter()
                    .map(|e| {
                        let source = alias(&mut self.sources, e.source.clone());
                        Edge {
                            source: format!("source-{source}"),
                            generation: alias(&mut self.generations, (source, e.generation)),
                            offset: e.offset,
                            key: String::new(),
                        }
                    })
                    .collect(),
            },
        };
        Ok(Record {
            id,
            revision,
            source,
            fact: Fact {
                rollout: i.rollout.as_ref().map(|r| {
                    let mut r = r.clone();
                    r.tool = self.label(&r.tool);
                    r.server = r.server.as_deref().map(|s| self.label(s));
                    r.turn = r
                        .turn
                        .map(|t| format!("turn-{}", alias(&mut self.turns, t)));
                    r.witnesses = r
                        .witnesses
                        .into_iter()
                        .map(|mut w| {
                            w.file = format!("source-{}", alias(&mut self.sources, w.file));
                            w
                        })
                        .collect();
                    r
                }),
                workspace: i.workspace.as_ref().map(|w| {
                    let mut w = w.clone();
                    w.id = format!("project-{}", alias(&mut self.projects, w.id));
                    w
                }),
                occurred: i.occurred_ms,
                received: i.received_ms,
                historical: i.historical,
                scope,
                domain,
            },
        })
    }
}
fn sorted_aliases(keys: impl Iterator<Item = u64>) -> BTreeMap<u64, u64> {
    let sorted: std::collections::BTreeSet<_> = keys.collect();
    sorted
        .into_iter()
        .enumerate()
        .map(|(n, k)| (k, n as u64 + 1))
        .collect()
}
pub fn normalize(rows: &[&Item]) -> Result<Vec<Record>> {
    if rows.len() > MAX_ROWS {
        return Err(super::TOO_LARGE);
    }
    let ids = sorted_aliases(rows.iter().map(|i| i.id));
    let revisions = sorted_aliases(rows.iter().map(|i| i.revision));
    let mut names = Names::default();
    rows.iter()
        .map(|i| names.row(i, ids[&i.id], revisions[&i.revision]))
        .collect()
}
pub(super) fn alias_ok(s: &str, prefix: &str) -> bool {
    s.strip_prefix(prefix)
        .and_then(|n| n.parse::<usize>().ok())
        .is_some_and(|n| (1..=MAX_ROWS * 16).contains(&n) && s == format!("{prefix}{n}"))
}
impl Record {
    pub(super) fn extended(&self) -> bool {
        self.fact.workspace.is_some() || self.fact.rollout.is_some()
    }
    pub fn item(&self) -> Result<Item> {
        let f = &self.fact;
        let time = |t: i64| (0..=MAX_TIME).contains(&t);
        let label = |s: &str| displayable(s) || alias_ok(s, "~label-");
        let valid = f.occurred.is_none_or(time)
            && f.rollout.as_ref().is_none_or(|r| {
                time(r.received_ms)
                    && matches!(f.domain, Domain::Tool { replay: false, .. })
                    && label(&r.tool)
                    && r.server.as_deref().is_none_or(label)
                    && r.turn.as_deref().is_none_or(|t| alias_ok(t, "turn-"))
                    && !r.witnesses.is_empty()
                    && r.witnesses.len() <= crate::history::rollout::MAX_WITNESSES
                    && r.witnesses
                        .iter()
                        .all(|w| alias_ok(&w.file, "source-") && w.offset < 16 * 1024 * 1024)
                    && [
                        r.fields.started_ms,
                        r.fields.ended_ms,
                        r.fields.request_ms,
                        r.fields.output_ms,
                        r.fields.result_ms,
                    ]
                    .into_iter()
                    .flatten()
                    .all(time)
                    && r.fields.duration_ms.is_none_or(|ms| ms <= 86_400_000)
                    && r.fields.status != Some(crate::tool_trace::model::Phase::Started)
            })
            && f.workspace.as_ref().is_none_or(|w| {
                use crate::history::workspace::{valid_alias, valid_branch, valid_revision};
                alias_ok(&w.id, "project-")
                    && w.checkout_ms.is_none_or(time)
                    && valid_alias(&w.alias)
                    && w.branch.as_deref().is_none_or(valid_branch)
                    && w.revision.as_deref().is_none_or(valid_revision)
            })
            && time(f.received)
            && f.scope.as_ref().is_none_or(|s| alias_ok(s, "scope-"))
            && (1..=(MAX_ROWS * 16) as u64).contains(&self.source)
            && match &f.domain {
                Domain::Tool {
                    tool,
                    server,
                    provider,
                    start,
                    end,
                    terminal_received,
                    end_seen,
                    duration,
                    basis,
                    gap,
                    gap_ms,
                    ..
                } => {
                    label(tool)
                        && server.as_deref().is_none_or(label)
                        && provider.as_deref().is_none_or(label)
                        && start.is_none()
                        && end.is_none_or(|t| *end_seen && time(t))
                        && terminal_received.is_none_or(|t| *end_seen && time(t))
                        && duration.is_none_or(|ms| ms <= 86_400_000)
                        && duration.is_some() == basis.is_some()
                        && gap_ms.is_none_or(|ms| *gap && time(ms))
                }
                Domain::Mcp {
                    server,
                    time,
                    level,
                    method,
                    edges,
                    ..
                } => {
                    label(server)
                        && *time == f.occurred
                        && level.as_deref().is_some_and(|s| fact::saved_level(s) == s)
                        && method
                            .as_deref()
                            .is_none_or(|s| fact::saved_method(s).is_some())
                        && edges.iter().all(|e| {
                            e.key.is_empty()
                                && alias_ok(&e.source, "source-")
                                && (1..=(MAX_ROWS * 16) as u64).contains(&e.generation)
                        })
                }
            };
        if !valid {
            return Err("Invalid normalized incident record");
        }
        let mut i = f.item(self.id, self.revision);
        i.source_ref = format!("source-{}", self.source);
        Ok(i)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        activity::model::Category,
        tool_trace::{inspection::Inspection, model::Status},
    };
    #[test]
    fn projection_rekeys_private_context_but_preserves_evidence_and_tie_order() {
        let mut i = Item::observation(Category::Tools, "tool_call", "PRIVATE_SUMMARY");
        i.id = 99;
        i.revision = 1002;
        i.source_ref = "PRIVATE_SOURCE".into();
        i.scope_ref = Some("PRIVATE_SCOPE".into());
        i.subject = "/PRIVATE_PATH".into();
        i.server = Some("docs".into());
        i.client = "codex_exporter";
        i.completion_observed = true;
        i.facts = Some(Facts::Tool {
            call_id: 13000,
            correlated: true,
            status: Status::Completed,
            terminal_phase: None,
        });
        i.inspection = Some(std::sync::Arc::new(Inspection {
            chat: Some("PRIVATE_TITLE".into()),
            input: Some("PRIVATE_COMMAND".into()),
            exit_code: Some(7),
            ..Default::default()
        }));
        let mut earlier = i.clone();
        earlier.id = 20;
        earlier.revision = 15;
        let rows = normalize(&[&i, &earlier]).unwrap();
        let json = serde_json::to_string(&rows).unwrap();
        assert!(!json.contains("PRIVATE"));
        assert!(!json.contains("13000"));
        let first = rows[0].item().unwrap();
        assert_eq!((first.id, first.revision), (2, 2));
        assert_eq!(first.inspection.unwrap().exit_code, Some(7));
        assert_eq!(first.subject, "~label-1");
        assert_eq!(first.scope_ref, rows[1].item().unwrap().scope_ref);
    }
}
