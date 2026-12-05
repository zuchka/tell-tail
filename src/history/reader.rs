//! Read a committed generation and release SQLite before aggregating or serving JSON.
use super::{Db, Error, Keys, Result, directory, fact::Fact, storage::Coverage};
use crate::activity::model::Item;
use rusqlite::{OptionalExtension, params};
use std::time::{Duration, Instant};

pub struct Selection<'a> {
    pub dataset: &'a str,
    pub epoch: Option<&'a str>,
    pub at: Option<u64>,
    pub floor: Option<u64>,
}
pub struct Snapshot {
    pub generation: String,
    pub at: u64,
    pub floor: u64,
    pub keys: Keys,
    pub items: Vec<Item>,
    pub coverage: serde_json::Value,
}
impl Selection<'_> {
    pub fn read(
        &self,
        domain: &str,
        id: Option<u64>,
        include: impl Fn(&Item) -> bool,
    ) -> Result<Snapshot> {
        if !matches!(self.dataset, "saved" | "unmatched")
            || self.epoch.is_some() != self.at.is_some()
            || self.at.is_some() != self.floor.is_some()
        {
            return Err(Error::Invalid);
        }
        let mut db = Db::open(&directory()?, false)?;
        let start = Instant::now();
        let budget = Duration::from_secs(5);
        db.conn
            .progress_handler(2048, Some(move || start.elapsed() > budget))?;
        db.maintain(crate::mcp::time::now_ms())?;
        let tx = db.conn.transaction()?;
        let (generation, seq, floor, secret): (String, u64, u64, Vec<u8>) =
            tx.query_row("SELECT generation,seq,floor,secret FROM state", [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })?;
        let at = self.at.unwrap_or(seq);
        if self.epoch.is_some_and(|v| v != generation)
            || at < floor
            || self.floor.is_some_and(|f| f != floor)
        {
            return Err(Error::Expired);
        }
        if at > seq {
            return Err(Error::Invalid);
        }
        let keys = Keys {
            generation: generation.clone(),
            session: 0,
            workspaces: Default::default(),
            key: ring::hmac::Key::new(ring::hmac::HMAC_SHA256, &secret),
        };
        let frame: Option<Vec<u8>> = tx
            .query_row(
                "SELECT frame FROM coverage WHERE seq<=? ORDER BY seq DESC LIMIT 1",
                [at],
                |r| r.get(0),
            )
            .optional()?;
        let coverage: Coverage = frame
            .map(|b| serde_json::from_slice(&b).map_err(|_| Error::Storage))
            .transpose()?
            .unwrap_or_default();
        let gap: Option<(i64, i64)> = tx
            .query_row(
                "SELECT start,end FROM gaps WHERE seq<=? ORDER BY seq DESC LIMIT 1",
                [at],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let mut coverage = serde_json::to_value(coverage).map_err(|_| Error::Storage)?;
        coverage["trace"] = "saved".into();
        coverage["evicted"] = (floor > 0).into();
        coverage["archive_gap"] = gap.is_some().into();
        coverage["last_gap_ms"] = serde_json::json!(gap);
        let mut items = Vec::new();
        {
            let sql = if id.is_some() {
                "SELECT r.id,v.seq,v.fact FROM records r JOIN versions v ON r.id=v.id WHERE r.lane=?1 AND r.id=?2 AND v.seq<=?3 ORDER BY v.seq DESC LIMIT 1"
            } else {
                "SELECT r.id,v.seq,v.fact FROM records r JOIN versions v ON v.seq=(SELECT seq FROM versions WHERE id=r.id AND seq<=?3 ORDER BY seq DESC LIMIT 1) WHERE r.lane=?1 AND r.domain=?2 ORDER BY r.id DESC"
            };
            let mut stmt = tx.prepare(sql)?;
            let mut rows = if let Some(id) = id {
                stmt.query(params![self.dataset, id, at])?
            } else {
                stmt.query(params![self.dataset, domain, at])?
            };
            while let Some(row) = rows.next()? {
                if start.elapsed() > budget {
                    return Err(Error::Busy);
                }
                let bytes: Vec<u8> = row.get(2)?;
                let fact: Fact = serde_json::from_slice(&bytes).map_err(|_| Error::Storage)?;
                let i = fact.item(row.get(0)?, row.get(1)?);
                if include(&i) {
                    items.push(i);
                }
            }
        }
        tx.commit()?;
        if id.is_some() && items.is_empty() {
            return Err(Error::Expired);
        }
        Ok(Snapshot {
            generation,
            at,
            floor,
            keys,
            items,
            coverage,
        })
    }
}
