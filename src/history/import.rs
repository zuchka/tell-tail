//! An explicit, bounded normalized-fixture adapter. No host directories are auto-imported.
use super::{
    Db, Error, Result,
    fact::Fact,
    storage::{Change, Entry, Write},
};
use crate::tool_trace::{model::Observation, store::Store};
use clap::Args;
use ring::digest::{SHA256, digest};
use serde::Serialize;
use std::{
    fs,
    io::Read,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::atomic::Ordering,
};
const FILE_LIMIT: u64 = 16 * 1024 * 1024;
#[derive(Args)]
pub struct Selection {
    /// One normalized NDJSON fixture to preview or import.
    #[arg(
        long,
        required_unless_present = "directory",
        conflicts_with = "directory"
    )]
    file: Option<PathBuf>,
    /// Preview up to 16 explicitly selected directory entries ending in .ndjson.
    #[arg(long, conflicts_with = "apply")]
    directory: Option<PathBuf>,
    #[arg(long, conflicts_with = "apply")]
    dry_run: bool,
    /// Commit the selected file. The default is preview only.
    #[arg(long, requires = "file")]
    apply: bool,
    /// Inclusive source time in UTC epoch milliseconds.
    #[arg(long)]
    since: Option<i64>,
    /// Exclusive source time in UTC epoch milliseconds.
    #[arg(long)]
    until: Option<i64>,
}
#[derive(Default, Serialize)]
struct Report {
    adapter: &'static str,
    available: bool,
    observations: u64,
    selected: u64,
    invalid: u64,
    undated: u64,
    first_ms: Option<i64>,
    last_ms: Option<i64>,
    committed_through: u64,
    complete: bool,
}
struct Input {
    bytes: Vec<u8>,
    file_id: [u8; 16],
}
impl Input {
    fn read(path: &Path) -> Result<Self> {
        let f = crate::platform::open_regular(path)?;
        let m = f.metadata()?;
        if m.len() > FILE_LIMIT {
            return Err(Error::Invalid);
        }
        let mut bytes = Vec::new();
        f.take(m.len()).read_to_end(&mut bytes)?;
        if bytes.len() as u64 != m.len() {
            return Err(Error::Invalid);
        }
        let mut id = [0; 16];
        id[..8].copy_from_slice(&m.dev().to_be_bytes());
        id[8..].copy_from_slice(&m.ino().to_be_bytes());
        Ok(Self { bytes, file_id: id })
    }
    fn rows(&self) -> impl Iterator<Item = (u64, &[u8])> {
        self.bytes
            .split_inclusive(|b| *b == b'\n')
            .scan(0u64, |end, line| {
                *end += line.len() as u64;
                Some((*end, line.strip_suffix(b"\n").unwrap_or(line)))
            })
    }
}
impl Selection {
    fn matches(&self, t: Option<i64>) -> bool {
        if self.since.is_none() && self.until.is_none() {
            return true;
        }
        t.is_some_and(|t| self.since.is_none_or(|s| s <= t) && self.until.is_none_or(|e| t < e))
    }
    fn inspect(&self, input: &Input) -> Report {
        let mut r = Report {
            adapter: "normalized_fixture_v1",
            available: true,
            ..Default::default()
        };
        for (_, line) in input.rows() {
            if line.is_empty() {
                continue;
            }
            r.observations += 1;
            let Ok(o) = Observation::parse(line) else {
                r.invalid += 1;
                continue;
            };
            if let Some(t) = o.timestamp_ms {
                r.first_ms = Some(r.first_ms.map_or(t, |s| s.min(t)));
                r.last_ms = Some(r.last_ms.map_or(t, |s| s.max(t)));
            } else {
                r.undated += 1;
            }
            r.selected += u64::from(self.matches(o.timestamp_ms));
        }
        r
    }
    fn save(
        &self,
        db: &mut Db,
        input: &Input,
        report: &mut Report,
        cancel: impl Fn() -> bool,
    ) -> Result<()> {
        if report.invalid != 0 {
            return Err(Error::Invalid);
        }
        let keys = db.keys()?;
        let ledger = keys.digest(
            "fixture-import-ledger-v1",
            &[
                &input.file_id,
                digest(&SHA256, &input.bytes).as_ref(),
                &self.since.unwrap_or(-1).to_be_bytes(),
                &self.until.unwrap_or(-1).to_be_bytes(),
            ],
        );
        let mut pos = db.position(&ledger)?;
        report.committed_through = pos;
        if pos == input.bytes.len() as u64 {
            report.complete = true;
            return Ok(());
        }
        let mut store = Store::default();
        store.fixture_keys = Some(keys.clone());
        let mut writes = Vec::new();
        for (end, line) in input.rows() {
            if cancel() {
                return Ok(());
            }
            let mut change = None;
            if !line.is_empty() {
                let o = Observation::parse(line).map_err(|_| Error::Invalid)?;
                if self.matches(o.timestamp_ms) {
                    // Rebuild the adapter's bounded correlation state while skipping committed writes.
                    if let Some(c) = store
                        .accept(o, crate::mcp::time::now_ms(), true)
                        .map_err(|_| Error::Invalid)?
                        && end > pos
                    {
                        let key = c.history_key.as_ref();
                        let identity = key.map(|k| k.call.clone()).unwrap_or_else(|| {
                            keys.digest(
                                "unmatched-fixture-v1",
                                &[&input.file_id, &end.to_be_bytes(), line],
                            )
                        });
                        change = Some(Change::Fact(Box::new(Entry {
                            identity,
                            unmatched: key.is_none(),
                            fact: Fact::call(&c, true, key, &keys),
                        })));
                    }
                }
            }
            if end <= pos {
                continue;
            }
            writes.push(Write {
                change,
                position: None,
            });
            if writes.len() == 16 || end == input.bytes.len() as u64 {
                writes.last_mut().unwrap().position = Some((ledger.clone(), end));
                let now = crate::mcp::time::now_ms();
                db.maintain(now)?;
                db.commit(&keys, &writes, now)?;
                writes.clear();
                pos = end;
                report.committed_through = end;
            }
        }
        report.complete = true;
        Ok(())
    }
}
pub(super) fn run(dir: &Path, s: Selection) -> Result<()> {
    if s.since.is_some_and(|x| x < 0)
        || s.until.is_some_and(|x| x < 0)
        || s.since.zip(s.until).is_some_and(|(a, b)| a >= b)
    {
        return Err(Error::Invalid);
    }
    let mut limited = false;
    let files = if let Some(path) = &s.file {
        vec![path.clone()]
    } else {
        let mut v = Vec::new();
        for (i, entry) in fs::read_dir(s.directory.as_ref().ok_or(Error::Invalid)?)?.enumerate() {
            if i == 256 || v.len() == 16 {
                limited = true;
                break;
            }
            let entry = entry?;
            if entry.file_type()?.is_file()
                && entry.path().extension().is_some_and(|e| e == "ndjson")
            {
                v.push(entry.path());
            }
        }
        v.sort();
        v
    };
    let mut reports = Vec::new();
    for file in files {
        let input = match Input::read(&file) {
            Ok(v) => v,
            Err(e) if s.apply => return Err(e),
            Err(_) => {
                reports.push(Report {
                    adapter: "normalized_fixture_v1",
                    ..Default::default()
                });
                continue;
            }
        };
        let mut report = s.inspect(&input);
        if s.apply {
            let mut db = Db::open(dir, false)?;
            let signals = crate::runtime::Signals::install()?;
            s.save(&mut db, &input, &mut report, || {
                signals.requested.load(Ordering::Relaxed) != 0
            })?;
        }
        reports.push(report);
    }
    println!(
        "{}",
        serde_json::json!({"dry_run":!s.apply,"discovery_limited":limited,"sources":reports})
    );
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn interrupted_import_resumes_without_duplicating_evidence() {
        let t = tempfile::tempdir().unwrap();
        let mut db = Db::open(&t.path().join("db"), true).unwrap();
        db.enable(7, 100).unwrap();
        let s = Selection {
            file: None,
            directory: None,
            dry_run: false,
            apply: true,
            since: None,
            until: None,
        };
        let bytes=(0..45).map(|n|format!("{{\"schema_version\":1,\"source\":\"test\",\"source_epoch\":\"fixture\",\"execution_id\":\"PRIVATE_CHAT\",\"tool\":\"a\",\"call_id\":\"PRIVATE_{n}\",\"phase\":\"completed\"}}\n")).collect::<String>().into_bytes();
        let i = Input {
            bytes,
            file_id: [1; 16],
        };
        let mut r = s.inspect(&i);
        let ticks = std::cell::Cell::new(0);
        s.save(&mut db, &i, &mut r, || {
            ticks.set(ticks.get() + 1);
            ticks.get() > 20
        })
        .unwrap();
        assert!(!r.complete);
        assert_eq!(db.status().unwrap().records, 16);
        s.save(&mut db, &i, &mut r, || false).unwrap();
        assert!(r.complete);
        assert_eq!(db.status().unwrap().records, 45);
        let at = db.status().unwrap().watermark;
        s.save(&mut db, &i, &mut r, || false).unwrap();
        assert_eq!(db.status().unwrap().watermark, at);
    }
}
