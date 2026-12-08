//! Portable, versioned evidence. Membership is checked against the Rust reliability selectors on save and open.
pub mod record;
use crate::activity::{
    model::Item,
    reliability::{
        investigation::{Dimensions, Highlights, Metrics, RecoveryWitness, is_mcp},
        mcp::{ReadyOrder, Recovery},
    },
};
use record::{MAX_ROWS, MAX_TIME, Record, Result, normalize};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const MAX_BYTES: usize = 1024 * 1024;
pub const TOO_LARGE: &str =
    "Incident exceeds the export limit; narrow the time range or select a smaller group";
const INVALID: &str = "Invalid incident selection or evidence";
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Selection {
    pub by: String,
    pub clock: String,
    pub since: Option<i64>,
    pub until: Option<i64>,
    pub client: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    pub historical: Option<bool>,
    pub dataset: String,
}
impl Selection {
    fn validate(&self) -> bool {
        matches!(
            self.by.as_str(),
            "tool" | "execution" | "transport" | "mcp" | "mcp_execution"
        ) && matches!(self.clock.as_str(), "source" | "receipt")
            && matches!(self.dataset.as_str(), "live" | "saved" | "unmatched")
            && self.client.as_deref().is_none_or(|s| {
                matches!(
                    s,
                    "codex_exporter"
                        | "claude_code"
                        | "pi"
                        | "cursor_editor"
                        | "cursor_terminal"
                        | "opencode"
                        | "synthetic_replay"
                        | "codex_cli"
                        | "chatgpt_codex_desktop"
                        | "claude_desktop"
                )
            })
            && self
                .project
                .as_deref()
                .is_none_or(|p| p == "unknown" || record::alias_ok(p, "project-"))
            && match (self.since, self.until) {
                (None, None) => true,
                (Some(s), Some(u)) => s >= 0 && s < u && u <= MAX_TIME,
                _ => false,
            }
    }
    fn selected(&self, i: &Item) -> bool {
        let t = if self.clock == "receipt" {
            Some(i.received_ms)
        } else {
            i.occurred_ms
        };
        self.since
            .zip(self.until)
            .is_none_or(|(a, b)| t.is_some_and(|v| a <= v && v < b))
    }
}
const FLAGS: &[&str] = &[
    "demo",
    "trace_enabled",
    "result_only",
    "projection_gap",
    "limited_discovery",
    "missing_roots",
    "limited_history",
    "unread_sources",
    "unsupported",
    "rejected_trace",
    "evicted",
    "archive_gap",
];
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Coverage {
    pub flags: BTreeSet<String>,
    pub trace: String,
    pub last_gap_ms: Option<[i64; 2]>,
}
impl Coverage {
    pub fn from_frame(v: &serde_json::Value) -> Result<Self> {
        Ok(Self {
            flags: FLAGS
                .iter()
                .filter(|&&k| v[k] == true)
                .map(|k| (*k).into())
                .collect(),
            trace: v["trace"].as_str().ok_or(INVALID)?.to_owned(),
            last_gap_ms: serde_json::from_value(v["last_gap_ms"].clone()).map_err(|_| INVALID)?,
        })
    }
    fn valid(&self) -> bool {
        self.flags.iter().all(|s| FLAGS.contains(&s.as_str()))
            && matches!(
                self.trace.as_str(),
                "saved"
                    | "disabled"
                    | "synthetic_replay"
                    | "stopped"
                    | "waiting_for_exporter"
                    | "quiet"
                    | "receiving"
                    | "unavailable"
            )
            && self
                .last_gap_ms
                .is_none_or(|[a, b]| a >= 0 && b >= a && b <= MAX_TIME)
    }
}
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Group {
    pub failures: Vec<u64>,
    pub status: String,
    pub ready: Option<u64>,
}
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rank {
    pub rank: usize,
    pub record: u64,
}
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Relationships {
    pub members: BTreeMap<String, Vec<u64>>,
    pub groups: BTreeMap<u64, Group>,
    pub percentiles: BTreeMap<String, Option<Rank>>,
    pub highlights: Highlights,
}
impl Relationships {
    fn calculate(
        s: &Selection,
        rows: &[&Item],
        order: ReadyOrder,
        alias: impl Fn(u64) -> u64,
    ) -> Result<(Self, bool)> {
        let mut selected = vec![];
        let mut undated = vec![];
        let first = rows.first().ok_or(INVALID)?;
        let group = Dimensions::for_item(&s.by, first);
        for &i in rows {
            if Dimensions::for_item(&s.by, i) != group
                || (i.category == crate::activity::model::Category::Mcp) != is_mcp(&s.by)
                || !i.matches_evidence(s.client.as_deref(), s.historical)
                || !crate::history::workspace::matches(s.project.as_deref(), i.workspace.as_ref())
            {
                return Err(INVALID);
            }
            let included = s.selected(i);
            let missing = i.occurred_ms.is_none() && (s.clock == "source" || included);
            if !included && !missing {
                return Err(INVALID);
            }
            if included {
                selected.push(i);
            }
            if missing {
                undated.push(alias(i.id));
            }
        }
        let metrics = Metrics::ordered(is_mcp(&s.by), &selected, order);
        let mut members = metrics
            .members
            .iter()
            .map(|(k, ids)| (k.to_owned(), ids.iter().copied().map(&alias).collect()))
            .collect::<BTreeMap<_, _>>();
        let mut all: Vec<_> = rows.iter().map(|i| alias(i.id)).collect();
        all.sort_unstable();
        members.insert("incident_records".into(), all);
        members.insert("undated".into(), undated);
        members.insert(
            "investigation".into(),
            selected.iter().map(|i| alias(i.id)).collect(),
        );
        let mut percentiles = BTreeMap::new();
        if !is_mcp(&s.by) {
            for p in [50, 95] {
                percentiles.insert(
                    format!("p{p}"),
                    metrics.members.percentile(p).map(|(rank, id)| Rank {
                        rank,
                        record: alias(id),
                    }),
                );
            }
        }
        let h = metrics.highlights(&selected, s.clock == "receipt");
        let highlights = Highlights {
            first_failure: h.first_failure.map(&alias),
            undated_failure: h.undated_failure.map(&alias),
            slowest: h.slowest.map(&alias),
            first_gap: h.first_gap.map(&alias),
            undated_gap: h.undated_gap.map(&alias),
            recovery: h.recovery.map(|r| RecoveryWitness {
                group: alias(r.group),
                ready: alias(r.ready),
            }),
        };
        let groups = metrics
            .issues
            .into_iter()
            .map(|(id, g)| {
                let (status, ready) = match g.recovery {
                    Recovery::Ready(id) => ("recovered", Some(alias(id))),
                    Recovery::NoReadyObserved => ("no_ready", None),
                    Recovery::Indeterminate => ("indeterminate", None),
                };
                (
                    alias(id),
                    Group {
                        failures: g.failures.into_iter().map(&alias).collect(),
                        status: status.into(),
                        ready,
                    },
                )
            })
            .collect();
        Ok((
            Self {
                members,
                groups,
                percentiles,
                highlights,
            },
            metrics.tied_ready,
        ))
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bundle {
    schema_version: u32,
    metric_version: u32,
    pub selection: Selection,
    pub coverage: Coverage,
    pub records: Vec<Record>,
    pub relationships: Relationships,
}
impl Bundle {
    pub(crate) fn ready_order(&self) -> ReadyOrder {
        if self.metric_version == 1 {
            ReadyOrder::LegacyAtOrAfter
        } else {
            ReadyOrder::Later
        }
    }

    pub fn build(mut selection: Selection, coverage: Coverage, rows: &[&Item]) -> Result<Self> {
        let records = normalize(rows)?;
        let ids: BTreeMap<_, _> = rows
            .iter()
            .zip(&records)
            .map(|(i, r)| (i.id, r.id))
            .collect();
        let (relationships, tied) =
            Relationships::calculate(&selection, rows, ReadyOrder::Later, |id| ids[&id])?;
        if selection.project.as_ref().is_some_and(|p| p != "unknown") {
            selection.project = Some("project-1".into());
        }
        let extended = selection.project.is_some()
            || rows
                .iter()
                .any(|i| i.workspace.is_some() || i.rollout.is_some());
        let b = Self {
            schema_version: if extended { 2 } else { 1 },
            // Leave ordinary files readable by older binaries. Only a tied
            // Ready changes the graph that a v1 reader would reconstruct.
            metric_version: if tied { 2 } else { 1 },
            selection,
            coverage,
            records,
            relationships,
        };
        b.verify()?;
        Ok(b)
    }
    pub fn encode(&self) -> Result<Vec<u8>> {
        let bytes = serde_json::to_vec(self).map_err(|_| INVALID)?;
        if bytes.len() > MAX_BYTES {
            return Err(TOO_LARGE);
        }
        Ok(bytes)
    }
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        if bytes.len() > MAX_BYTES {
            return Err(TOO_LARGE);
        }
        let b: Self =
            serde_json::from_slice(bytes).map_err(|_| "Invalid incident bundle format")?;
        // The archive-compatible fact codec tolerates additive fields. Portable
        // incidents require its precise allowlist, including every nested object.
        if serde_json::to_value(&b).map_err(|_| INVALID)?
            != serde_json::from_slice::<serde_json::Value>(bytes).map_err(|_| INVALID)?
        {
            return Err("Unexpected incident fields");
        }
        b.verify()?;
        Ok(b)
    }
    pub fn items(&self) -> Result<Vec<Item>> {
        self.records.iter().map(Record::item).collect()
    }
    fn verify(&self) -> Result<()> {
        if !matches!(self.schema_version, 1 | 2)
            || !matches!(self.metric_version, 1 | 2)
            || (self.schema_version == 1
                && (self.selection.project.is_some() || self.records.iter().any(|r| r.extended())))
        {
            return Err("Unsupported incident schema or metric version");
        }
        let n = self.records.len();
        if n == 0 || n > MAX_ROWS || !self.selection.validate() || !self.coverage.valid() {
            return Err(INVALID);
        }
        let ids: BTreeSet<_> = self.records.iter().map(|r| r.id).collect();
        let revisions: BTreeSet<_> = self.records.iter().map(|r| r.revision).collect();
        if [ids, revisions]
            .iter()
            .any(|set| set.iter().copied().ne(1..=n as u64))
        {
            return Err("Invalid incident identities");
        }
        let items = self.items()?;
        let rows = items.iter().collect::<Vec<_>>();
        let (expected, tied) =
            Relationships::calculate(&self.selection, &rows, self.ready_order(), |id| id)?;
        if (self.metric_version == 2 && !tied) || expected != self.relationships {
            return Err("Incident evidence relationships do not match the records");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        activity::model::{Category, Facts},
        tool_trace::model::Status,
    };
    #[test]
    fn pinned_members_and_ranks_survive_normalization_and_invalid_graphs_fail_closed() {
        let rows: Vec<_> = [(44, Some(25)), (9, Some(20)), (31, None)]
            .into_iter()
            .map(|(id, time)| {
                let mut i = Item::observation(Category::Tools, "tool_call", "test");
                i.id = id;
                i.revision = id + 1;
                i.subject = "search".into();
                i.client = "codex_exporter";
                i.occurred_ms = time;
                i.received_ms = 50;
                i.duration_ms = Some(5);
                i.duration_basis = Some("source_reported");
                i.completion_observed = true;
                i.facts = Some(Facts::Tool {
                    call_id: id,
                    correlated: true,
                    status: Status::Completed,
                    terminal_phase: None,
                });
                i
            })
            .collect();
        let b = Bundle::build(
            Selection {
                by: "tool".into(),
                clock: "source".into(),
                since: Some(20),
                until: Some(30),
                client: None,
                project: None,
                historical: None,
                dataset: "live".into(),
            },
            Coverage {
                flags: Default::default(),
                trace: "quiet".into(),
                last_gap_ms: None,
            },
            &rows.iter().collect::<Vec<_>>(),
        )
        .unwrap();
        let bytes = b.encode().unwrap();
        let mut attributed = rows.clone();
        let project = "a".repeat(64);
        for i in &mut attributed {
            i.workspace = Some(crate::history::workspace::Workspace {
                id: project.clone(),
                alias: "backend".into(),
                checkout_ms: None,
                branch: None,
                revision: None,
            });
        }
        let mut selection: Selection =
            serde_json::from_value(serde_json::to_value(&b.selection).unwrap()).unwrap();
        selection.project = Some(project.clone());
        let copy = Bundle::build(
            selection,
            Coverage {
                flags: Default::default(),
                trace: "quiet".into(),
                last_gap_ms: None,
            },
            &attributed.iter().collect::<Vec<_>>(),
        )
        .unwrap();
        let encoded = copy.encode().unwrap();
        assert!(!String::from_utf8_lossy(&encoded).contains(&project));
        let reopened = Bundle::decode(&encoded).unwrap();
        assert_eq!(reopened.selection.project.as_deref(), Some("project-1"));
        assert_eq!(b.relationships, reopened.relationships);
        let b = Bundle::decode(&bytes).unwrap();
        assert_eq!(b.relationships.members["investigation"], [3, 1]);
        assert_eq!(b.relationships.members["undated"], [2]);
        assert_eq!(
            b.relationships.percentiles["p95"],
            Some(Rank { rank: 2, record: 3 })
        );
        for (pointer, bad) in [
            (
                "/relationships/percentiles/p95/record",
                serde_json::json!(1),
            ),
            ("/relationships/members/calls", serde_json::json!([])),
            ("/metric_version", serde_json::json!(2)),
            ("/selection/until", serde_json::json!(i64::MAX)),
            ("/records/1/revision", serde_json::json!(3)),
        ] {
            let mut v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            *v.pointer_mut(pointer).unwrap() = bad;
            assert!(Bundle::decode(&serde_json::to_vec(&v).unwrap()).is_err());
        }
        let mut v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        v["records"][0]["fact"]["private_input"] = "forbidden".into();
        assert!(Bundle::decode(&serde_json::to_vec(&v).unwrap()).is_err());
        assert!(Bundle::decode(&vec![0; MAX_BYTES + 1]).is_err());
    }
}
