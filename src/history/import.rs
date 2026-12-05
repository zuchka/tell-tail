//! Explicit, bounded file adapters. No host directories are auto-imported.
use super::{
    Db, Error, Result,
    fact::Fact,
    storage::{Change, Entry, Origin, Write},
};
use crate::tool_trace::{model::Observation, otlp, store::Store};
use clap::{Args, ValueEnum};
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
#[derive(Clone, Copy, Default, PartialEq, ValueEnum)]
enum Format {
    #[default]
    Normalized,
    Otlp,
}
impl Format {
    fn name(self) -> &'static str {
        match self {
            Self::Normalized => "normalized_fixture_v1",
            Self::Otlp => "codex_otlp_logs_v1",
        }
    }
    fn unit(self) -> &'static str {
        match self {
            Self::Normalized => "bytes",
            Self::Otlp => "tool_observations",
        }
    }
}
#[derive(Args)]
pub struct Selection {
    /// Adapter used to decode the selected files.
    #[arg(long, value_enum, default_value_t)]
    format: Format,
    /// One normalized NDJSON file or OTLP ExportLogsServiceRequest protobuf.
    #[arg(
        long,
        required_unless_present = "directory",
        conflicts_with = "directory"
    )]
    file: Option<PathBuf>,
    /// Preview up to 16 explicitly selected directory files for this adapter (.ndjson or .pb/.otlp).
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
    position_unit: &'static str,
    ignored: usize,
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
    data: Data,
    hash: ring::digest::Digest,
    file_id: [u8; 16],
}
enum Data {
    Normalized(Vec<u8>),
    Otlp(otlp::Batch),
}
struct Row<'a> {
    end: u64,
    fingerprint: &'a [u8],
    observation: Result<Option<Observation>>,
}
impl Input {
    fn read(path: &Path, format: Format) -> Result<Self> {
        let f = crate::platform::open_regular(path)?;
        let m = f.metadata()?;
        if m.len()
            > match format {
                Format::Normalized => FILE_LIMIT,
                Format::Otlp => otlp::MAX_BODY as u64,
            }
        {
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
        let hash = digest(&SHA256, &bytes);
        let data = match format {
            Format::Normalized => Data::Normalized(bytes),
            Format::Otlp => {
                Data::Otlp(otlp::decode(&bytes, "file-import").map_err(|_| Error::Invalid)?)
            }
        };
        Ok(Self {
            data,
            hash,
            file_id: id,
        })
    }
    fn end(&self) -> u64 {
        match &self.data {
            Data::Normalized(bytes) => bytes.len() as u64,
            Data::Otlp(batch) => batch.observations.len() as u64,
        }
    }
    fn rows(&self) -> Box<dyn Iterator<Item = Row<'_>> + '_> {
        match &self.data {
            Data::Normalized(bytes) => Box::new(bytes.split_inclusive(|b| *b == b'\n').scan(
                0u64,
                |end, line| {
                    *end += line.len() as u64;
                    let line = line.strip_suffix(b"\n").unwrap_or(line);
                    let observation = if line.is_empty() {
                        Ok(None)
                    } else {
                        Observation::parse(line)
                            .map(Some)
                            .map_err(|_| Error::Invalid)
                    };
                    Some(Row {
                        end: *end,
                        fingerprint: line,
                        observation,
                    })
                },
            )),
            Data::Otlp(batch) => {
                Box::new(batch.observations.iter().enumerate().map(|(i, o)| Row {
                    end: i as u64 + 1,
                    fingerprint: self.hash.as_ref(),
                    observation: Ok(Some(o.clone())),
                }))
            }
        }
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
            adapter: self.format.name(),
            position_unit: self.format.unit(),
            available: true,
            ignored: match &input.data {
                Data::Otlp(b) => b.ignored,
                _ => 0,
            },
            ..Default::default()
        };
        for row in input.rows() {
            let o = match row.observation {
                Ok(Some(o)) => o,
                Ok(None) => continue,
                Err(_) => {
                    r.observations += 1;
                    r.invalid += 1;
                    continue;
                }
            };
            r.observations += 1;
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
            "file-import-ledger-v1",
            &[
                self.format.name().as_bytes(),
                &input.file_id,
                input.hash.as_ref(),
                &self.since.unwrap_or(-1).to_be_bytes(),
                &self.until.unwrap_or(-1).to_be_bytes(),
            ],
        );
        let ledger = if keys.workspaces.is_empty() {
            ledger
        } else {
            keys.digest(
                "workspace-import-ledger-v1",
                &[
                    ledger.as_bytes(),
                    &serde_json::to_vec(keys.workspaces.as_ref()).map_err(|_| Error::Storage)?,
                ],
            )
        };
        db.maintain(crate::mcp::time::now_ms())?;
        let mut pos = db.position(&ledger)?;
        report.committed_through = pos;
        if pos == input.end() {
            report.complete = true;
            return Ok(());
        }
        let mut store = Store::default();
        let replay = matches!(self.format, Format::Normalized);
        store.import_keys = Some((keys.clone(), replay));
        let mut writes = Vec::new();
        for row in input.rows() {
            let end = row.end;
            if cancel() {
                return Ok(());
            }
            let mut change = None;
            if let Some(o) = row.observation? {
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
                                "unmatched-import-v1",
                                &[
                                    self.format.name().as_bytes(),
                                    &input.file_id,
                                    &end.to_be_bytes(),
                                    row.fingerprint,
                                ],
                            )
                        });
                        change = Some(Change::Fact(Box::new(Entry {
                            identity,
                            unmatched: key.is_none(),
                            fact: Fact::call(&c, replay, key, &keys),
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
            if writes.len() == 16 || end == input.end() {
                writes.last_mut().unwrap().position = Some((ledger.clone(), end));
                let now = crate::mcp::time::now_ms();
                db.maintain(now)?;
                db.commit(Origin::Import, &keys, &writes, now)?;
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
                && entry.path().extension().is_some_and(|e| match s.format {
                    Format::Normalized => e == "ndjson",
                    Format::Otlp => e == "pb" || e == "otlp",
                })
            {
                v.push(entry.path());
            }
        }
        v.sort();
        v
    };
    let mut reports = Vec::new();
    for file in files {
        let input = match Input::read(&file, s.format) {
            Ok(v) => v,
            Err(e) if s.apply => return Err(e),
            Err(_) => {
                reports.push(Report {
                    adapter: s.format.name(),
                    position_unit: s.format.unit(),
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
            format: Format::Normalized,
            file: None,
            directory: None,
            dry_run: false,
            apply: true,
            since: None,
            until: None,
        };
        let bytes=(0..45).map(|n|format!("{{\"schema_version\":1,\"source\":\"test\",\"source_epoch\":\"fixture\",\"execution_id\":\"PRIVATE_CHAT\",\"tool\":\"a\",\"call_id\":\"PRIVATE_{n}\",\"phase\":\"completed\"}}\n")).collect::<String>().into_bytes();
        let i = Input {
            hash: digest(&SHA256, &bytes),
            data: Data::Normalized(bytes),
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
