//! Fact revisions, provenance and ingestion offsets share one SQLite transaction.
use super::{
    DAY, Db, Error, Keys, MIB, Result,
    fact::{Domain, Fact},
};
use rusqlite::{OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};

#[derive(Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct Coverage {
    pub demo: bool,
    pub trace_enabled: bool,
    pub result_only: bool,
    pub projection_gap: bool,
    pub limited_discovery: bool,
    pub missing_roots: bool,
    pub limited_history: bool,
    pub unread_sources: bool,
    pub unsupported: bool,
    pub rejected_trace: bool,
}
impl Coverage {
    pub fn from_live(s: &crate::activity::store::Sources) -> Self {
        Self {
            demo: s.demo,
            trace_enabled: s.trace.enabled,
            result_only: s.trace.result_only,
            projection_gap: s.projection_gaps > 0,
            limited_discovery: s.discovery_limited,
            missing_roots: s.roots.iter().any(|r| r.status != "watching"),
            limited_history: s.files.iter().any(|r| r.0.history_omitted_bytes > 0),
            unread_sources: s.open_failures > 0 || s.rejected_files > 0,
            unsupported: s.unsupported_records > 0 || s.trace.ignored_records > 0,
            rejected_trace: s.trace.rejected_batches > 0,
        }
    }
}
#[derive(Clone)]
pub(crate) struct Entry {
    pub identity: String,
    pub unmatched: bool,
    pub fact: Fact,
}
pub(crate) enum Change {
    Fact(Box<Entry>),
    Coverage(Coverage),
    Gap { count: i64, start: i64, end: i64 },
}
pub(crate) struct Write {
    pub change: Option<Change>,
    pub position: Option<(String, u64)>,
}
fn tick(tx: &Transaction) -> Result<i64> {
    Ok(tx.query_row("UPDATE state SET seq=seq+1 RETURNING seq", [], |r| r.get(0))?)
}
fn ensure(tx: &Transaction, k: &Keys) -> Result<()> {
    let ok: bool = tx.query_row(
        "SELECT enabled AND generation=? AND session=? FROM state",
        params![k.generation, k.session],
        |r| r.get(0),
    )?;
    if ok { Ok(()) } else { Err(Error::Disabled) }
}
// The exporter identifies a conversation/call pair. Two native turns claiming that
// pair invalidate the cross-source match. Split old evidence in the same transaction.
fn put(tx: &Transaction, e: &Entry, now: i64) -> Result<()> {
    let Some(turn) = e
        .fact
        .rollout
        .as_ref()
        .and_then(|r| r.turn.as_ref())
        .filter(|_| e.fact.scope.is_some())
    else {
        return store_entry(tx, e, now);
    };
    let prefix = format!("rollout-unmatched:{}:", e.identity);
    let prior:Option<(i64,Vec<u8>)>=tx.query_row("SELECT r.id,v.fact FROM records r JOIN versions v ON v.id=r.id WHERE r.identity=? ORDER BY v.seq DESC LIMIT 1",[&e.identity],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
    let prior = prior
        .map(|(id, bytes)| {
            serde_json::from_slice::<Fact>(&bytes)
                .map(|f| (id, f))
                .map_err(|_| Error::Storage)
        })
        .transpose()?;
    let prior_turn = prior
        .as_ref()
        .and_then(|(_, f)| f.rollout.as_ref()?.turn.as_ref());
    if !e.unmatched
        && prior_turn.is_none_or(|t| t == turn)
        && !tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM records WHERE identity GLOB ?)",
            [format!("{prefix}*")],
            |r| r.get::<_, bool>(0),
        )?
    {
        return store_entry(tx, e, now);
    }
    if let Some((id, mut canonical)) = prior
        && let Some(mut native) = canonical.rollout.take()
    {
        let old_turn = native.turn.as_ref().ok_or(Error::Storage)?;
        let old_identity = format!("{prefix}{old_turn}");
        let mixed = native.exporter;
        native.exporter = false;
        let old = Fact {
            received: native.received_ms,
            occurred: native
                .fields
                .request_ms
                .or(native.fields.started_ms)
                .or(native.fields.ended_ms)
                .or(native.fields.output_ms),
            domain: native.domain(false),
            rollout: Some(native),
            historical: true,
            workspace: canonical.workspace.clone(),
            scope: canonical.scope.clone(),
        };
        store_entry(
            tx,
            &Entry {
                identity: old_identity,
                unmatched: true,
                fact: old,
            },
            now,
        )?;
        let seq = tick(tx)?;
        if mixed {
            canonical.workspace = None;
            tx.execute(
                "INSERT INTO versions(seq,id,saved,fact) VALUES(?,?,?,?)",
                params![
                    seq,
                    id,
                    now,
                    serde_json::to_vec(&canonical).map_err(|_| Error::Storage)?
                ],
            )?;
        } else {
            tx.execute("DELETE FROM records WHERE id=?", [id])?;
        }
        tx.execute("UPDATE state SET floor=?", [seq])?;
    }
    let mut fact = e.fact.clone();
    if let Domain::Tool { correlated, .. } = &mut fact.domain {
        *correlated = false;
    }
    store_entry(
        tx,
        &Entry {
            identity: format!("{prefix}{turn}"),
            unmatched: true,
            fact,
        },
        now,
    )
}
fn store_entry(tx: &Transaction, e: &Entry, now: i64) -> Result<()> {
    let mut fact = e.fact.clone();
    let mut ids = std::collections::BTreeSet::new();
    let mut aliases = vec![e.identity.as_str()];
    if let Domain::Mcp { edges, .. } = &e.fact.domain {
        aliases.extend(edges.iter().map(|v| v.key.as_str()));
    }
    for key in &aliases {
        if let Some(id) = tx
            .query_row("SELECT id FROM aliases WHERE alias=?", [key], |r| {
                r.get::<_, i64>(0)
            })
            .optional()?
        {
            ids.insert(id);
        }
    }
    let id = match ids.first() {
        Some(&id) => id,
        None => {
            tx.execute(
                "INSERT INTO records(identity,lane,domain) VALUES(?,?,?)",
                params![
                    e.identity,
                    if e.unmatched { "unmatched" } else { "saved" },
                    if matches!(fact.domain, Domain::Tool { .. }) {
                        "tool"
                    } else {
                        "mcp"
                    }
                ],
            )?;
            tx.last_insert_rowid()
        }
    };
    // A Claude execution starts at a file edge. Mirrors may arrive in a
    // different order after a restart. Resolve either edge to the same saved start.
    if matches!(fact.domain, Domain::Mcp { .. })
        && let Some(scope) = &fact.scope
    {
        let anchor = if aliases.contains(&scope.as_str()) {
            Some(id)
        } else {
            tx.query_row("SELECT id FROM aliases WHERE alias=?", [scope], |r| {
                r.get::<_, i64>(0)
            })
            .optional()?
        };
        if let Some(start) = anchor {
            fact.scope = Some(format!("start-{start}"));
        }
    }
    let mut previous = None;
    for old in ids {
        let bytes: Vec<u8> = tx.query_row(
            "SELECT fact FROM versions WHERE id=? ORDER BY seq DESC LIMIT 1",
            [old],
            |r| r.get(0),
        )?;
        let prior: Fact = serde_json::from_slice(&bytes).map_err(|_| Error::Storage)?;
        fact.merge(&prior);
        if old == id {
            previous = Some(bytes)
        } else {
            tx.execute("UPDATE aliases SET id=? WHERE id=?", params![id, old])?;
            tx.execute("DELETE FROM records WHERE id=?", [old])?;
            let floor = tick(tx)?;
            tx.execute("UPDATE state SET floor=?", [floor])?;
        }
    }
    for key in aliases {
        tx.execute(
            "INSERT OR IGNORE INTO aliases(alias,id) VALUES(?,?)",
            params![key, id],
        )?;
    }
    let bytes = serde_json::to_vec(&fact).map_err(|_| Error::Storage)?;
    if previous.as_ref() != Some(&bytes) {
        let seq = tick(tx)?;
        tx.execute(
            "INSERT INTO versions(seq,id,saved,fact) VALUES(?,?,?,?)",
            params![seq, id, now, bytes],
        )?;
    }
    Ok(())
}
impl Fact {
    fn merge(&mut self, old: &Fact) {
        if self.merge_rollout(old) {
            return;
        }
        if old.workspace.is_some() {
            self.workspace.clone_from(&old.workspace);
        }
        self.received = old.received;
        self.occurred = old.occurred;
        self.historical = old.historical;
        if self.scope.is_none() {
            self.scope.clone_from(&old.scope);
        }
        match (&mut self.domain, &old.domain) {
            (
                Domain::Mcp { edges, time, .. },
                Domain::Mcp {
                    edges: prior,
                    time: first,
                    ..
                },
            ) => {
                *time = *first;
                for edge in prior {
                    if !edges.iter().any(|e| e.key == edge.key) {
                        edges.push(edge.clone());
                    }
                }
                edges.sort_by(|a, b| a.key.cmp(&b.key));
            }
            (
                Domain::Tool {
                    status,
                    start,
                    start_seen,
                    end_seen,
                    terminal_received,
                    end,
                    phase,
                    success,
                    tool_error,
                    duration,
                    basis,
                    exit,
                    gap,
                    gap_ms,
                    tool,
                    server,
                    provider,
                    ..
                },
                Domain::Tool {
                    status: prior,
                    start: a,
                    start_seen: s,
                    end_seen: t,
                    terminal_received: prior_receipt,
                    end: b,
                    phase: p,
                    success: h,
                    tool_error: x,
                    duration: d,
                    basis: db,
                    exit: c,
                    gap: g,
                    gap_ms: prior_gap_ms,
                    tool: ot,
                    server: os,
                    provider: op,
                    ..
                },
            ) => {
                use crate::tool_trace::model::{DurationBasis, Status};
                let conflict = *prior == Status::Conflict
                    || *status == Status::Conflict
                    || tool != ot
                    || server != os
                    || provider != op
                    || (*start_seen && *s && start != a)
                    || (*end_seen
                        && *t
                        && (end != b
                            || phase != p
                            || success != h
                            || tool_error != x
                            || (*basis == Some(DurationBasis::SourceReported)
                                && *db == *basis
                                && duration != d)
                            || exit.zip(*c).is_some_and(|(x, y)| x != y)));
                if *s {
                    *start = *a;
                    *start_seen = true;
                }
                if *t {
                    *terminal_received = *prior_receipt;
                    *end = *b;
                    *end_seen = true;
                    *phase = *p;
                    *success = *h;
                    *tool_error = *x;
                    *status = *prior;
                }
                if d.is_some() && (*db == Some(DurationBasis::SourceReported) || duration.is_none())
                {
                    *duration = *d;
                    *basis = *db;
                }
                if duration.is_none()
                    && let Some(ms) = end
                        .zip(*start)
                        .and_then(|(b, a)| b.checked_sub(a))
                        .and_then(|ms| u64::try_from(ms).ok())
                        .filter(|ms| *ms <= 86_400_000)
                {
                    *duration = Some(ms);
                    *basis = Some(DurationBasis::SourceTimestamps);
                }
                if exit.is_none() {
                    *exit = *c;
                }
                *gap |= *g;
                *gap_ms = prior_gap_ms.or(*gap_ms);
                if conflict {
                    *status = Status::Conflict;
                } else if !*end_seen && *gap {
                    *status = Status::Incomplete;
                }
            }
            _ => {}
        }
    }
}
pub(crate) enum Origin {
    Collector,
    Import,
}
impl Db {
    pub(crate) fn commit(
        &mut self,
        origin: Origin,
        k: &Keys,
        batch: &[Write],
        now: i64,
    ) -> Result<()> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        ensure(&tx, k)?;
        for w in batch {
            if let Some(change) = &w.change {
                match change {
                    Change::Fact(e) => put(&tx, e, now)?,
                    Change::Coverage(c) => {
                        let bytes = serde_json::to_vec(c).map_err(|_| Error::Storage)?;
                        let same:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM (SELECT frame FROM coverage ORDER BY seq DESC LIMIT 1) WHERE frame=?)",[&bytes],|r|r.get(0))?;
                        if !same {
                            let seq = tick(&tx)?;
                            tx.execute(
                                "INSERT INTO coverage VALUES(?,?,?)",
                                params![seq, now, bytes],
                            )?;
                        }
                    }
                    Change::Gap { count, start, end } => {
                        let seq = tick(&tx)?;
                        tx.execute(
                            "UPDATE state SET gaps=gaps+?,gap_start=?,gap_end=?",
                            params![count, start, end],
                        )?;
                        tx.execute(
                            "INSERT INTO gaps VALUES(?,?,?,?)",
                            params![seq, now, start, end],
                        )?;
                    }
                }
            }
            if let Some((source, offset)) = &w.position {
                tx.execute("INSERT INTO imports VALUES(?,?,?) ON CONFLICT(source) DO UPDATE SET position=max(position,excluded.position),saved=excluded.saved",params![source,offset,now])?;
            }
        }
        if matches!(origin, Origin::Collector) {
            tx.execute("UPDATE state SET last_commit=?", [now])?;
        }
        tx.commit()?;
        Ok(())
    }
    pub(crate) fn position(&self, source: &str) -> Result<u64> {
        Ok(self
            .conn
            .query_row(
                "SELECT position FROM imports WHERE source=?",
                [source],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or(0))
    }
    pub(crate) fn maintain(&mut self, now: i64) -> Result<()> {
        let (days, mib): (u32, u32) =
            self.conn.query_row("SELECT days,mib FROM state", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?;
        self.ceiling(mib)?;
        let cut = now.saturating_sub(i64::from(days) * DAY);
        let page: u64 = self.conn.query_row("PRAGMA page_size", [], |r| r.get(0))?;
        let soft = u64::from(mib) * MIB / (2 * page + 64) * 9 / 10;
        loop {
            let pages: u64 = self.conn.query_row("PRAGMA page_count", [], |r| r.get(0))?;
            let pressure = pages > soft;
            if !pressure {
                let expired:bool=self.conn.query_row("SELECT EXISTS(SELECT 1 FROM versions WHERE saved<?1) OR EXISTS(SELECT 1 FROM coverage WHERE saved<?1) OR EXISTS(SELECT 1 FROM gaps WHERE saved<?1) OR EXISTS(SELECT 1 FROM imports WHERE saved<?1)",[cut],|r|r.get(0))?;
                if !expired {
                    break;
                }
            }
            let tx = self
                .conn
                .transaction_with_behavior(TransactionBehavior::Immediate)?;
            let mut n = 0;
            for table in ["versions", "coverage", "gaps"] {
                let sql = format!(
                    "DELETE FROM {table} WHERE seq IN (SELECT seq FROM {table} WHERE saved<?1 OR ?2 ORDER BY seq LIMIT 128)"
                );
                n += tx.execute(&sql, params![cut, pressure])?;
            }
            n+=tx.execute("DELETE FROM imports WHERE source IN (SELECT source FROM imports WHERE saved<? OR ? ORDER BY saved LIMIT 128)",params![cut,pressure])?;
            if n == 0 {
                tx.commit()?;
                break;
            }
            tx.execute("DELETE FROM records WHERE NOT EXISTS(SELECT 1 FROM versions v WHERE v.id=records.id)",[])?;
            let floor = tick(&tx)?;
            tx.execute("UPDATE state SET floor=?", [floor])?;
            tx.commit()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tool_trace::model::{Phase, Status};
    fn entry(id: u64) -> Write {
        Write {
            position: Some(("source".into(), id)),
            change: Some(Change::Fact(Box::new(Entry {
                identity: format!("identity-{id}"),
                unmatched: false,
                fact: Fact {
                    workspace: None,
                    rollout: None,
                    scope: None,
                    occurred: Some(3),
                    received: 4,
                    historical: true,
                    domain: Domain::Tool {
                        replay: true,
                        tool: "fixture".into(),
                        server: None,
                        provider: None,
                        correlated: true,
                        status: Status::Completed,
                        phase: Some(Phase::Completed),
                        start: None,
                        end: Some(3),
                        start_seen: false,
                        end_seen: true,
                        terminal_received: None,
                        duration: Some(1),
                        basis: None,
                        success: Some(true),
                        tool_error: None,
                        exit: None,
                        gap: false,
                        gap_ms: None,
                    },
                },
            }))),
        }
    }
    #[test]
    fn reused_call_in_another_turn_splits_cli_witnesses_from_the_exporter() {
        let tmp = tempfile::tempdir().unwrap();
        let mut db = Db::open(&tmp.path().join("db"), true).unwrap();
        db.enable(7, 100).unwrap();
        let k = db.keys().unwrap();
        let mut r = crate::history::rollout::Rollout::read(include_bytes!(
            "../../tests/fixtures/codex-rollout/exec-0.171.jsonl"
        ));
        let entry = r.calls[0].entry(&r, &k, "file", b"source", 100);
        let mut exporter = entry.clone();
        exporter.fact.rollout = None;
        let write = |db: &mut Db, e: Entry| {
            db.commit(
                Origin::Import,
                &k,
                &[Write {
                    change: Some(Change::Fact(Box::new(e))),
                    position: None,
                }],
                100,
            )
            .unwrap()
        };
        write(&mut db, exporter);
        write(&mut db, entry.clone());
        assert_eq!(db.status().unwrap().records, 1);
        r.calls[0].turn = Some("another-turn".into());
        let different = r.calls[0].entry(&r, &k, "file-two", b"second", 101);
        write(&mut db, different.clone());
        write(&mut db, entry);
        write(&mut db, different);
        assert_eq!(db.status().unwrap().records, 3);
        let rows=db.conn.prepare("SELECT lane,fact FROM records r JOIN versions v ON v.seq=(SELECT MAX(seq) FROM versions WHERE id=r.id)").unwrap().query_map([],|r|Ok((r.get::<_,String>(0)?,r.get::<_,Vec<u8>>(1)?))).unwrap().collect::<rusqlite::Result<Vec<_>>>().unwrap();
        assert_eq!(rows.iter().filter(|(l, _)| l == "saved").count(), 1);
        for (lane, bytes) in rows {
            let f: Fact = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(f.rollout.is_none(), lane == "saved");
            assert!(matches!(f.domain,Domain::Tool{correlated,..} if correlated==(lane=="saved")));
        }
    }
    #[test]
    fn atomic_positions_retries_age_and_space() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().join("db");
        let mut db = Db::open(&dir, true).unwrap();
        db.enable(1, 1).unwrap();
        let k = db.keys().unwrap();
        db.commit(Origin::Collector, &k, &[entry(1)], 10).unwrap();
        let at = db.status().unwrap().watermark;
        db.commit(Origin::Collector, &k, &[entry(1)], 12).unwrap();
        assert_eq!(db.status().unwrap().watermark, at);
        db.maintain(DAY + 11).unwrap();
        assert_eq!(db.status().unwrap().records, 0);
        assert!(db.status().unwrap().floor > at);
        for n in 0..90 {
            db.maintain(DAY + 20).unwrap();
            db.commit(
                Origin::Collector,
                &k,
                &(1..=12).map(|i| entry(n * 12 + i)).collect::<Vec<_>>(),
                DAY + 20,
            )
            .unwrap();
        }
        assert!(db.status().unwrap().records < 1080);
        assert!(
            std::fs::read_dir(&dir)
                .unwrap()
                .flatten()
                .map(|e| e.metadata().unwrap().len())
                .sum::<u64>()
                <= MIB
        );
        let pos = db.position("source").unwrap();
        let seq = db.status().unwrap().watermark;
        let pages: i64 = db
            .conn
            .query_row("PRAGMA page_count", [], |r| r.get(0))
            .unwrap();
        db.conn
            .pragma_update(None, "max_page_count", pages)
            .unwrap();
        assert!(matches!(
            db.commit(
                Origin::Collector,
                &k,
                &(2000..3000).map(entry).collect::<Vec<_>>(),
                DAY + 30
            ),
            Err(Error::Full)
        ));
        assert_eq!(db.position("source").unwrap(), pos);
        assert_eq!(db.status().unwrap().watermark, seq);
        db.disable().unwrap();
        assert!(matches!(
            db.commit(Origin::Collector, &k, &[entry(4000)], DAY + 30),
            Err(Error::Disabled)
        ));
    }
}
