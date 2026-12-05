use super::{Call, Fields, Rollout, Shape};
use crate::{
    history::{
        Keys,
        fact::{Domain, Fact, label},
        storage::Entry,
    },
    tool_trace::model::{DurationBasis, Phase, Status},
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Debug, Serialize, Deserialize, Eq, PartialEq, PartialOrd, Ord)]
#[serde(deny_unknown_fields)]
pub struct Witness {
    pub file: String,
    pub offset: u64,
    pub shape: Shape,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Evidence {
    pub received_ms: i64,
    pub exporter: bool,
    pub turn: Option<String>,
    pub tool: String,
    pub server: Option<String>,
    pub fields: Fields,
    pub witnesses: BTreeSet<Witness>,
    pub limited: bool,
    pub conflict: bool,
}
pub const MAX_WITNESSES: usize = 24;
impl Evidence {
    fn bound(&mut self) {
        if self.witnesses.len() <= MAX_WITNESSES {
            return;
        }
        // Presence of each observed shape is evidence for the reliability verdict.
        let all = std::mem::take(&mut self.witnesses);
        for shape in [Shape::Request, Shape::Result, Shape::Output] {
            if let Some(w) = all.iter().find(|w| w.shape == shape) {
                self.witnesses.insert(w.clone());
            }
        }
        for w in all {
            if self.witnesses.len() == MAX_WITNESSES {
                break;
            }
            self.witnesses.insert(w);
        }
        self.limited = true;
    }
    fn combine(&mut self, old: &Self) {
        self.received_ms = self.received_ms.min(old.received_ms);
        self.conflict |= old.conflict || self.tool != old.tool;
        self.limited |= old.limited;
        self.witnesses.extend(old.witnesses.iter().cloned());
        self.bound();
        macro_rules! merge{($($field:ident),*)=>{$(super::set(&mut self.fields.$field,old.fields.$field,&mut self.conflict);)*};}
        merge!(
            request_ms,
            output_ms,
            started_ms,
            ended_ms,
            duration_ms,
            exit_code,
            status
        );
    }
    pub(in crate::history) fn domain(&self, correlated: bool) -> Domain {
        let f = &self.fields;
        let start = f.started_ms.or(f.request_ms);
        let end = f.ended_ms.or(f.output_ms);
        let saw = |s| self.witnesses.iter().any(|w| w.shape == s);
        let end_seen = saw(Shape::Result) || saw(Shape::Output);
        let phase = f.status.or(end_seen.then_some(Phase::Completed));
        let status = if self.conflict {
            Status::Conflict
        } else {
            match phase {
                Some(Phase::Completed) => Status::Completed,
                Some(Phase::Failed) => Status::Failed,
                Some(Phase::Denied) => Status::Denied,
                Some(Phase::Cancelled) => Status::Cancelled,
                _ => Status::Incomplete,
            }
        };
        let elapsed = start
            .zip(end)
            .and_then(|(a, b)| b.checked_sub(a))
            .and_then(|n| u64::try_from(n).ok())
            .filter(|n| *n <= 86_400_000);
        let duration = f.duration_ms.or(elapsed);
        Domain::Tool {
            replay: false,
            tool: self.tool.clone(),
            server: self.server.clone(),
            provider: None,
            correlated,
            status,
            phase,
            start,
            end,
            start_seen: start.is_some() || saw(Shape::Request),
            end_seen,
            terminal_received: None,
            duration,
            basis: duration.map(|_| {
                if f.duration_ms.is_some() {
                    DurationBasis::SourceReported
                } else {
                    DurationBasis::SourceTimestamps
                }
            }),
            success: None,
            tool_error: None,
            exit: f.exit_code,
            gap: false,
            gap_ms: None,
        }
    }
    #[cfg(any(feature = "web", test))]
    pub(crate) fn supplement(&self, domain: &mut Domain) {
        if let Domain::Tool {
            exit,
            duration,
            basis,
            start,
            start_seen,
            status,
            ..
        } = domain
        {
            if self.conflict || exit.zip(self.fields.exit_code).is_some_and(|(a, b)| a != b) {
                *status = Status::Conflict;
            }
            *exit = exit.or(self.fields.exit_code);
            if duration.is_none()
                && let Some(ms) = self.fields.duration_ms
            {
                *duration = Some(ms);
                *basis = Some(DurationBasis::SourceReported);
            }
            *start = start.or(self.fields.started_ms.or(self.fields.request_ms));
            *start_seen |= start.is_some();
        }
    }
}
impl Call {
    pub(in crate::history) fn occurred(&self) -> Option<i64> {
        let f = &self.fields;
        f.request_ms.or(f.started_ms).or(f.ended_ms).or(f.output_ms)
    }
    pub(in crate::history) fn entry(
        &self,
        r: &Rollout,
        k: &Keys,
        file: &str,
        source: &[u8],
        now: i64,
    ) -> Entry {
        let key = r
            .session
            .as_ref()
            .zip(self.call.as_ref())
            .filter(|_| !self.ambiguous || (self.reused && self.turn.is_some()))
            .map(|(s, c)| k.native_call_key(s, c));
        let masked = |s: &str| {
            label(s).unwrap_or_else(|| {
                format!("redacted-{}", k.digest("rollout-label", &[s.as_bytes()]))
            })
        };
        let turn = r
            .session
            .as_ref()
            .zip(self.turn.as_ref())
            .map(|(s, t)| k.digest("codex-turn-v1", &[s.as_bytes(), t.as_bytes()]));
        let mut e = Evidence {
            received_ms: now,
            exporter: false,
            turn,
            tool: self
                .tool
                .as_deref()
                .map_or_else(|| "unknown-tool".into(), masked),
            server: self.server.as_deref().map(masked),
            fields: self.fields.clone(),
            limited: false,
            conflict: self.conflict,
            witnesses: self
                .witnesses
                .iter()
                .map(|&(shape, offset)| Witness {
                    file: file.into(),
                    offset,
                    shape,
                })
                .collect(),
        };
        e.bound();
        let same_root = self.cwd == r.root && r.checkout_ms.is_some();
        let mut workspace = self.cwd.as_deref().and_then(|p| {
            k.workspace(
                p.as_ref(),
                r.branch.as_deref().filter(|_| same_root),
                r.revision.as_deref().filter(|_| same_root),
            )
        });
        if same_root && let Some(w) = workspace.as_mut() {
            w.checkout_ms = r.checkout_ms;
        }
        Entry {
            identity: key.as_ref().map(|k| k.call.clone()).unwrap_or_else(|| {
                k.digest(
                    "unmatched-rollout-v1",
                    &[
                        source,
                        &self.witnesses[0].1.to_be_bytes(),
                        &self.first_line_hash,
                    ],
                )
            }),
            unmatched: self.ambiguous,
            fact: Fact {
                workspace,
                scope: key.map(|k| k.scope),
                occurred: self.occurred(),
                received: now,
                historical: true,
                domain: e.domain(!self.ambiguous),
                rollout: Some(e),
            },
        }
    }
}
impl Fact {
    /// Keep native observations alongside the exporter verdict. The two clocks measure different events.
    pub(in crate::history) fn merge_rollout(&mut self, old: &Self) -> bool {
        let native = self.rollout.as_ref().is_some_and(|e| !e.exporter);
        let old_native = old.rollout.as_ref().is_some_and(|e| !e.exporter);
        if native {
            let mut e = self.rollout.take().unwrap();
            if let Some(prior) = &old.rollout {
                e.combine(prior);
            }
            if old_native {
                self.workspace = self.workspace.take().or_else(|| old.workspace.clone());
                let correlated = matches!(
                    self.domain,
                    Domain::Tool {
                        correlated: true,
                        ..
                    }
                );
                self.domain = e.domain(correlated);
                self.occurred = e
                    .fields
                    .request_ms
                    .or(e.fields.started_ms)
                    .or(e.fields.ended_ms)
                    .or(e.fields.output_ms);
                self.received = old.received;
            } else {
                e.exporter = true;
                let context = self.workspace.clone();
                self.clone_from(old);
                self.workspace = self.workspace.take().or(context);
            }
            self.rollout = Some(e);
            true
        } else if old_native {
            self.rollout = old.rollout.clone();
            self.rollout.as_mut().unwrap().exporter = true;
            self.workspace = self.workspace.take().or_else(|| old.workspace.clone());
            true
        } else {
            self.rollout.clone_from(&old.rollout);
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unscoped_rows_survive_append_without_conflating_rewritten_input() {
        let t = tempfile::tempdir().unwrap();
        let mut db = crate::history::Db::open(&t.path().join("db"), true).unwrap();
        db.enable(7, 100).unwrap();
        let k = db.keys().unwrap();
        let fixture = include_str!("../../../tests/fixtures/codex-rollout/exec-0.171.jsonl")
            .replace("call_smoke", "redacted");
        let row = |bytes: &str, version: &str| {
            let r = Rollout::read(bytes.as_bytes());
            r.calls[0].entry(&r, &k, version, b"source", 100)
        };
        let first = row(&fixture, "version1");
        assert!(first.unmatched);
        let append = row(&(fixture.clone() + "\n"), "version2");
        assert_eq!(first.identity, append.identity);
        assert_ne!(
            first.fact.rollout.unwrap().witnesses,
            append.fact.rollout.unwrap().witnesses
        );
        let replaced = row(
            &fixture.replace("PRIVATE_COMMAND", "CHANGED_COMMAND"),
            "version3",
        );
        assert_ne!(first.identity, replaced.identity);
    }

    #[test]
    fn one_native_identity_reconciles_in_either_arrival_order() {
        let t = tempfile::tempdir().unwrap();
        let mut db = crate::history::Db::open(&t.path().join("db"), true).unwrap();
        db.enable(7, 100).unwrap();
        let k = db.keys().unwrap();
        let r = Rollout::read(include_bytes!(
            "../../../tests/fixtures/codex-rollout/exec-0.171.jsonl"
        ));
        let row = r.calls[0].entry(&r, &k, "file", b"source", 100);
        let key = k.native_call_key(r.session.as_ref().unwrap(), "call_smoke");
        assert_eq!(row.identity, key.call);
        let native = row.fact;
        let mut exporter = native.clone();
        exporter.rollout = None;
        if let Domain::Tool { exit, success, .. } = &mut exporter.domain {
            *exit = None;
            *success = Some(true);
        }
        let mut forward = native.clone();
        assert!(forward.merge_rollout(&exporter));
        let mut reverse = exporter.clone();
        assert!(reverse.merge_rollout(&native));
        assert!(forward == reverse);
        let item = forward.item(4, 5);
        assert_eq!(item.execution_success, Some(true));
        assert_eq!(item.inspection.unwrap().exit_code, Some(0));
        let mut evidence = item.rollout.unwrap();
        assert_eq!(evidence.witnesses.len(), 3);
        for offset in 0..40 {
            evidence.witnesses.insert(Witness {
                file: "a".into(),
                offset,
                shape: Shape::Request,
            });
        }
        evidence.bound();
        assert!(evidence.limited);
        assert_eq!(evidence.witnesses.len(), MAX_WITNESSES);
        for shape in [Shape::Request, Shape::Result, Shape::Output] {
            assert!(evidence.witnesses.iter().any(|w| w.shape == shape));
        }
        assert!(!serde_json::to_string(&forward).unwrap().contains("PRIVATE"));
    }
}
