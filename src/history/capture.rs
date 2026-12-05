//! Disk I/O belongs to the writer. Producers only copy allowlisted fields and try_send.
use super::{
    Db, Error, Keys, Result, directory,
    fact::Fact,
    storage::{Change, Coverage, Entry, Origin, Write},
};
use crate::{
    mcp::{model::Event, time::now_ms},
    tool_trace::model::Call,
};
use rusqlite::params;
use std::{
    fs::{File, OpenOptions},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, RwLock,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

struct Envelope {
    generation: String,
    session: i64,
    write: Write,
}
#[derive(Default)]
struct Loss {
    count: i64,
    start: i64,
    end: i64,
}
impl Loss {
    fn add(&mut self, n: i64, t: i64) {
        if self.count == 0 {
            self.start = t;
        } else {
            self.start = self.start.min(t);
        }
        self.count += n;
        self.end = self.end.max(t);
    }
}
struct Missed {
    generation: String,
    session: i64,
    loss: Loss,
}
#[derive(Clone)]
pub struct Sink {
    active: Arc<RwLock<Option<Keys>>>,
    tx: SyncSender<Envelope>,
    loss: Arc<Mutex<Option<Missed>>>,
}
impl Sink {
    pub fn keys(&self) -> Option<Keys> {
        self.active.read().ok()?.clone()
    }
    fn send(&self, k: &Keys, change: Change, pos: Option<(String, u64)>) {
        let env = Envelope {
            generation: k.generation.clone(),
            session: k.session,
            write: Write {
                change: Some(change),
                position: pos,
            },
        };
        if self.tx.try_send(env).is_err() {
            let active = self.active.read().unwrap();
            if active
                .as_ref()
                .is_some_and(|a| a.generation == k.generation && a.session == k.session)
            {
                let mut slot = self.loss.lock().unwrap();
                if slot
                    .as_ref()
                    .is_none_or(|m| m.generation != k.generation || m.session != k.session)
                {
                    *slot = Some(Missed {
                        generation: k.generation.clone(),
                        session: k.session,
                        loss: Loss::default(),
                    });
                }
                if let Some(missed) = slot.as_mut() {
                    missed.loss.add(1, now_ms());
                }
            }
        }
    }
    pub fn call(&self, k: &Keys, epoch: &str, c: &Call, replay: bool) {
        let key = c
            .history_key
            .as_ref()
            .filter(|v| v.generation == k.generation);
        let identity = key.map(|v| v.call.clone()).unwrap_or_else(|| {
            k.digest(
                "uncorrelated-result-v1",
                &[epoch.as_bytes(), &c.id.to_be_bytes()],
            )
        });
        self.send(
            k,
            Change::Fact(Box::new(Entry {
                identity,
                unmatched: false,
                fact: Fact::call(c, replay, key, k),
            })),
            Some((k.digest("trace-position", &[epoch.as_bytes()]), c.revision)),
        );
    }
    pub fn mcp(&self, k: &Keys, epoch: &str, event: &Event, pos: u64) {
        if event.saved_generation.as_deref() != Some(&k.generation) {
            return;
        }
        if let Some(edge) = event.evidence.iter().find_map(|e| e.archive.as_ref()) {
            self.send(
                k,
                Change::Fact(Box::new(Entry {
                    identity: edge.key.clone(),
                    unmatched: false,
                    fact: Fact::mcp(event),
                })),
                Some((k.digest("mcp-position", &[epoch.as_bytes()]), pos)),
            );
        }
    }
    pub fn coverage(&self, c: Coverage) {
        if let Some(k) = self.keys() {
            self.send(&k, Change::Coverage(c), None)
        }
    }
}
struct Writer {
    db: Db,
    keys: Keys,
    _lock: File,
    last_maintenance: Instant,
}
impl Writer {
    fn try_open(dir: Option<&Path>, warned: &mut bool) -> Option<Self> {
        match Self::open(dir?) {
            Ok(writer) => {
                *warned = false;
                Some(writer)
            }
            Err(Error::Disabled) => {
                *warned = false;
                None
            }
            Err(e) => {
                if !*warned {
                    eprintln!("Saved history capture unavailable: {e}. Live collection continues.");
                    *warned = true;
                }
                None
            }
        }
    }
    fn open(dir: &Path) -> Result<Self> {
        let mut db = Db::open(dir, false)?;
        let now = now_ms();
        db.maintain(now)?;
        let keys = db.keys()?;
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .mode(0o600)
            .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
            .open(dir.join("writer.lock"))?;
        rustix::fs::flock(&lock, rustix::fs::FlockOperation::NonBlockingLockExclusive)
            .map_err(|_| Error::Busy)?;
        let status = db.status()?;
        if let Some(start) = status.active_since_ms {
            let last: Option<i64> =
                db.conn
                    .query_row("SELECT last_commit FROM state", [], |r| r.get(0))?;
            db.commit(
                Origin::Collector,
                &keys,
                &[Write {
                    change: Some(Change::Gap {
                        count: 1,
                        start: last.unwrap_or(start),
                        end: now,
                    }),
                    position: None,
                }],
                now,
            )?;
        }
        let n = db.conn.execute(
            "UPDATE state SET active=?,last_commit=? WHERE enabled AND generation=? AND session=?",
            params![now, now, keys.generation, keys.session],
        )?;
        if n != 1 {
            return Err(Error::Disabled);
        }
        Ok(Self {
            db,
            keys,
            _lock: lock,
            last_maintenance: Instant::now(),
        })
    }
    fn flush(&mut self, batch: &[Write], loss: &mut Loss) -> Result<()> {
        let now = now_ms();
        if self.last_maintenance.elapsed() >= Duration::from_secs(1) {
            let current = self.db.keys()?;
            if current.generation != self.keys.generation || current.session != self.keys.session {
                return Err(Error::Disabled);
            }
            self.db.maintain(now)?;
            self.last_maintenance = Instant::now();
        }
        if loss.count != 0 {
            self.db.commit(
                Origin::Collector,
                &self.keys,
                &[Write {
                    change: Some(Change::Gap {
                        count: loss.count,
                        start: loss.start,
                        end: loss.end,
                    }),
                    position: None,
                }],
                now,
            )?;
            *loss = Loss::default();
        }
        if !batch.is_empty() {
            if let Err(e) = self.db.commit(Origin::Collector, &self.keys, batch, now) {
                if !matches!(e, Error::Full) {
                    return Err(e);
                }
                self.db.maintain(now)?;
                self.db.commit(Origin::Collector, &self.keys, batch, now)?;
            }
        }
        Ok(())
    }
    fn close(&self) {
        let _ = self.db.conn.execute(
            "UPDATE state SET active=NULL WHERE generation=? AND session=?",
            params![self.keys.generation, self.keys.session],
        );
    }
}
pub struct Capture {
    pub sink: Sink,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}
impl Capture {
    pub fn start() -> std::io::Result<Self> {
        let dir = directory().ok();
        let mut warned = false;
        let writer = Writer::try_open(dir.as_deref(), &mut warned);
        let (tx, rx) = mpsc::sync_channel(256);
        let sink = Sink {
            active: Arc::new(RwLock::new(writer.as_ref().map(|w| w.keys.clone()))),
            tx,
            loss: Default::default(),
        };
        let stop = Arc::new(AtomicBool::new(false));
        let done = stop.clone();
        let shared = sink.clone();
        let worker = thread::Builder::new()
            .name("tell-tail-history".into())
            .spawn(move || work(dir, writer, rx, shared, done, warned))?;
        Ok(Self {
            sink,
            stop,
            worker: Some(worker),
        })
    }
}
impl Drop for Capture {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
fn work(
    dir: Option<PathBuf>,
    mut writer: Option<Writer>,
    rx: Receiver<Envelope>,
    sink: Sink,
    stop: Arc<AtomicBool>,
    mut warned: bool,
) {
    let mut last = Instant::now();
    let mut loss = Loss::default();
    loop {
        if writer.is_none() && last.elapsed() >= Duration::from_secs(1) {
            writer = Writer::try_open(dir.as_deref(), &mut warned);
            *sink.active.write().unwrap() = writer.as_ref().map(|w| w.keys.clone());
            last = Instant::now();
        }
        let stopping = stop.load(Ordering::Acquire);
        let first = if stopping {
            rx.try_recv().ok()
        } else {
            rx.recv_timeout(Duration::from_millis(100)).ok()
        };
        let empty = first.is_none();
        let mut batch = Vec::new();
        let mut env = first;
        while let Some(e) = env {
            if writer
                .as_ref()
                .is_some_and(|w| e.generation == w.keys.generation && e.session == w.keys.session)
            {
                batch.push(e.write);
            }
            if batch.len() >= 16 {
                break;
            }
            env = rx.try_recv().ok();
        }
        if let Some(missed) = sink.loss.lock().unwrap().take()
            && writer.as_ref().is_some_and(|w| {
                w.keys.generation == missed.generation && w.keys.session == missed.session
            })
        {
            loss.add(missed.loss.count, missed.loss.start);
            loss.end = loss.end.max(missed.loss.end);
        }
        if let Some(w) = &mut writer {
            match w.flush(&batch, &mut loss) {
                Err(Error::Disabled) => {
                    *sink.active.write().unwrap() = None;
                    writer = None;
                    loss = Loss::default();
                }
                Err(_) => {
                    if !batch.is_empty() {
                        loss.add(batch.len() as i64, now_ms());
                    }
                }
                Ok(()) => {}
            }
        }
        if stopping && empty {
            if loss.count == 0
                && let Some(w) = writer
            {
                w.close();
            }
            break;
        }
    }
}
