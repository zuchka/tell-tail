//! Private, explicitly enabled SQLite history for reliability evidence.
use ring::hmac;
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde::Serialize;
use std::{
    fmt, fs, io,
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    time::Duration,
};

pub mod capabilities;
pub mod capture;
pub mod cli;
pub mod diagnostics;
pub mod fact;
mod import;
#[cfg(feature = "web")]
pub(crate) mod reader;
pub mod rollout;
pub(crate) mod storage;
pub mod workspace;
const MIB: u64 = 1024 * 1024;
const DAY: i64 = 86_400_000;
type Result<T> = std::result::Result<T, Error>;
#[derive(Debug, Clone, Copy)]
pub enum Error {
    Disabled,
    Expired,
    Busy,
    Storage,
    Privacy,
    Invalid,
    Full,
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Disabled => "History is disabled",
            Self::Expired => "Saved evidence expired",
            Self::Busy => "History store is busy",
            Self::Storage => "History storage operation failed",
            Self::Privacy => "History needs a private, owner-controlled directory and regular file",
            Self::Invalid => "Invalid history selection or input",
            Self::Full => "History storage is full",
        })
    }
}
impl std::error::Error for Error {}
impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        use rusqlite::ErrorCode::*;
        match e.sqlite_error_code() {
            Some(DatabaseBusy | DatabaseLocked | OperationInterrupted) => Self::Busy,
            Some(DiskFull) => Self::Full,
            _ => Self::Storage,
        }
    }
}
impl From<io::Error> for Error {
    fn from(_: io::Error) -> Self {
        Self::Storage
    }
}

pub fn directory() -> Result<PathBuf> {
    if let Some(p) = std::env::var_os("TELL_TAIL_HISTORY_DIR") {
        return Ok(p.into());
    }
    let home = std::env::var_os("HOME").ok_or(Error::Privacy)?;
    #[cfg(target_os = "macos")]
    let base = PathBuf::from(home).join("Library/Application Support/Tell-Tail");
    #[cfg(not(target_os = "macos"))]
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(home).join(".local/share"))
        .join("tell-tail");
    Ok(base.join("history"))
}

#[derive(Clone)]
pub struct Keys {
    pub generation: String,
    session: i64,
    key: hmac::Key,
    workspaces: std::sync::Arc<workspace::Registry>,
}
impl Keys {
    pub fn digest(&self, domain: &str, parts: &[&[u8]]) -> String {
        let mut c = hmac::Context::with_key(&self.key);
        for part in std::iter::once(domain.as_bytes()).chain(parts.iter().copied()) {
            c.update(&(part.len() as u64).to_be_bytes());
            c.update(part);
        }
        c.sign()
            .as_ref()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }
}
#[derive(Serialize)]
pub struct Status {
    pub enabled: bool,
    pub generation: String,
    pub watermark: i64,
    pub floor: i64,
    pub days: u32,
    pub mib: u32,
    pub gaps: i64,
    pub last_gap_start_ms: Option<i64>,
    pub last_gap_end_ms: Option<i64>,
    pub active_since_ms: Option<i64>,
    pub records: i64,
}

impl diagnostics::Retention {
    /// A toggle preserves custom retention limits, including after a pause.
    pub fn set_enabled(self, dir: &Path, enabled: bool) -> Result<()> {
        if self.enabled == enabled {
            return Ok(());
        }
        if Self::read(dir)? != self {
            return Err(Error::Busy);
        }
        let mut db = Db::open(dir, enabled)?;
        if enabled {
            db.enable(self.days, self.mib)
        } else {
            db.disable()
        }
    }
}

pub struct Db {
    conn: Connection,
}
const SCHEMA: &str = r#"
CREATE TABLE state(singleton INTEGER PRIMARY KEY CHECK(singleton=1), enabled INTEGER NOT NULL,
 generation TEXT NOT NULL, secret BLOB NOT NULL, session INTEGER NOT NULL DEFAULT 1,
 seq INTEGER NOT NULL DEFAULT 0, floor INTEGER NOT NULL DEFAULT 0, days INTEGER NOT NULL, mib INTEGER NOT NULL,
 active INTEGER, last_commit INTEGER, gaps INTEGER NOT NULL DEFAULT 0, gap_start INTEGER, gap_end INTEGER);
CREATE TABLE records(id INTEGER PRIMARY KEY AUTOINCREMENT, identity TEXT NOT NULL UNIQUE, lane TEXT NOT NULL);
CREATE TABLE versions(seq INTEGER PRIMARY KEY,id INTEGER NOT NULL REFERENCES records(id) ON DELETE CASCADE,
 saved INTEGER NOT NULL, fact BLOB NOT NULL);
CREATE INDEX versions_record ON versions(id,seq DESC);
CREATE INDEX versions_age ON versions(saved);
CREATE TABLE coverage(seq INTEGER PRIMARY KEY,saved INTEGER NOT NULL,frame BLOB NOT NULL);
CREATE TABLE imports(source TEXT PRIMARY KEY, position INTEGER NOT NULL, saved INTEGER NOT NULL);
PRAGMA user_version=1;
"#;
fn private(m: fs::Metadata, dir: bool) -> Result<()> {
    if (if dir {
        !m.is_dir()
    } else {
        !m.is_file() || m.nlink() != 1
    }) || m.mode() & 0o077 != 0
        || m.uid() != rustix::process::geteuid().as_raw()
    {
        return Err(Error::Privacy);
    }
    Ok(())
}
fn private_files(dir: &Path, path: &Path) -> Result<()> {
    private(fs::symlink_metadata(path)?, false)?;
    for suffix in ["-journal", "-wal", "-shm"] {
        let side = dir.join(format!("history.sqlite3{suffix}"));
        match fs::symlink_metadata(&side) {
            Ok(m) => private(m, false)?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}
impl Db {
    pub fn open(dir: &Path, create: bool) -> Result<Self> {
        let path = dir.join("history.sqlite3");
        if !create && !path.try_exists()? {
            return Err(Error::Disabled);
        }
        if create {
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(dir)?;
        }
        private(fs::symlink_metadata(dir)?, true)?;
        if create {
            match fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&path)
            {
                Ok(_) => (),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
                Err(e) => return Err(e.into()),
            }
        }
        private_files(dir, &path)?;
        let mut conn = Connection::open_with_flags(
            dir.canonicalize()?.join("history.sqlite3"),
            OpenFlags::SQLITE_OPEN_READ_WRITE
                | OpenFlags::SQLITE_OPEN_NO_MUTEX
                | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?;
        conn.busy_timeout(Duration::from_millis(250))?;
        conn.execute_batch("PRAGMA foreign_keys=ON; PRAGMA trusted_schema=OFF; PRAGMA secure_delete=ON; PRAGMA cache_spill=OFF; PRAGMA temp_store=MEMORY;")?;
        let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if version == 0 && create {
            conn.execute_batch("PRAGMA auto_vacuum=FULL; PRAGMA journal_mode=DELETE;")?;
            let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            if tx.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? == 0 {
                tx.execute_batch(SCHEMA)?;
                tx.execute("INSERT INTO state(singleton,enabled,generation,secret,days,mib) VALUES(1,0,lower(hex(randomblob(16))),randomblob(32),7,100)",[])?;
            }
            tx.commit()?;
        } else if !(1..=3).contains(&version) {
            return Err(Error::Storage);
        }
        if version < 2 {
            let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            if tx.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? == 1 {
                tx.execute_batch("ALTER TABLE records ADD COLUMN domain TEXT NOT NULL DEFAULT 'tool';
                   CREATE TABLE aliases(alias TEXT PRIMARY KEY,id INTEGER NOT NULL REFERENCES records(id) ON DELETE CASCADE);
                   CREATE INDEX aliases_record ON aliases(id);
                   CREATE TABLE gaps(seq INTEGER PRIMARY KEY,saved INTEGER NOT NULL,start INTEGER,end INTEGER);
                   PRAGMA user_version=2;")?;
            }
            tx.commit()?;
        }
        if version < 3 {
            let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            if tx.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? == 2 {
                tx.execute_batch("CREATE TABLE workspaces(path TEXT PRIMARY KEY,project TEXT NOT NULL,alias TEXT NOT NULL); PRAGMA user_version=3;")?;
            }
            tx.commit()?;
        }
        let db = Self { conn };
        let mib = db
            .conn
            .query_row("SELECT mib FROM state", [], |r| r.get(0))?;
        db.ceiling(mib)?;
        Ok(db)
    }
    fn ceiling(&self, mib: u32) -> Result<()> {
        let size: u64 = self.conn.query_row("PRAGMA page_size", [], |r| r.get(0))?;
        // DELETE journal can hold one preimage of each database page plus headers.
        let pages = u64::from(mib) * MIB / (2 * size + 64);
        self.conn.pragma_update(None, "max_page_count", pages)?;
        Ok(())
    }
    fn keys(&self) -> Result<Keys> {
        let tx = self.conn.unchecked_transaction()?;
        let registry = workspace::registry(&tx)?;
        let keys = tx
            .query_row(
                "SELECT generation,session,secret FROM state WHERE enabled=1",
                [],
                |r| {
                    let secret: Vec<u8> = r.get(2)?;
                    Ok(Keys {
                        workspaces: registry.into(),
                        generation: r.get(0)?,
                        session: r.get(1)?,
                        key: hmac::Key::new(hmac::HMAC_SHA256, &secret),
                    })
                },
            )
            .optional()?
            .ok_or(Error::Disabled)?;
        tx.commit()?;
        Ok(keys)
    }
    pub fn status(&self) -> Result<Status> {
        Ok(self.conn.query_row("SELECT enabled,generation,seq,floor,days,mib,gaps,gap_start,gap_end,active,(SELECT count(*) FROM records) FROM state",[],|r|Ok(Status{enabled:r.get(0)?,generation:r.get(1)?,watermark:r.get(2)?,floor:r.get(3)?,days:r.get(4)?,mib:r.get(5)?,gaps:r.get(6)?,last_gap_start_ms:r.get(7)?,last_gap_end_ms:r.get(8)?,active_since_ms:r.get(9)?,records:r.get(10)?}))?)
    }
    fn enable(&mut self, days: u32, mib: u32) -> Result<()> {
        if !(1..=365).contains(&days) || !(1..=1024).contains(&mib) {
            return Err(Error::Invalid);
        }
        self.conn.execute(
            "UPDATE state SET active=CASE WHEN days=?1 AND mib=?2 THEN active END,session=session+(days!=?1 OR mib!=?2),enabled=1,days=?1,mib=?2",
            params![days, mib],
        )?;
        self.maintain(crate::mcp::time::now_ms())
    }
    fn disable(&self) -> Result<()> {
        self.conn.execute(
            "UPDATE state SET enabled=0,session=session+1,active=NULL WHERE enabled=1",
            [],
        )?;
        Ok(())
    }
    fn purge(&mut self) -> Result<()> {
        let tx = self
            .conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        tx.execute_batch("DELETE FROM workspaces; DELETE FROM gaps; DELETE FROM versions; DELETE FROM records; DELETE FROM coverage; DELETE FROM imports;
        UPDATE state SET enabled=0,generation=lower(hex(randomblob(16))),secret=randomblob(32),session=session+1,
        seq=0,floor=0,active=NULL,last_commit=NULL,gaps=0,gap_start=NULL,gap_end=NULL;")?;
        tx.commit()?;
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn admin_rotates_identity_and_leaves_disabled_installs_untouched() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().join("private");
        assert!(matches!(Db::open(&dir, false), Err(Error::Disabled)));
        assert!(!dir.exists());
        let mut db = Db::open(&dir, true).unwrap();
        db.enable(7, 100).unwrap();
        let first = db.keys().unwrap();
        db.disable().unwrap();
        assert!(db.keys().is_err());
        db.enable(7, 100).unwrap();
        assert_ne!(first.session, db.keys().unwrap().session);
        db.purge().unwrap();
        db.enable(7, 100).unwrap();
        let next = db.keys().unwrap();
        assert_ne!(first.generation, next.generation);
        assert_ne!(
            first.digest("call", &[b"id"]),
            next.digest("call", &[b"id"])
        );
        assert_eq!(
            fs::metadata(dir.join("history.sqlite3")).unwrap().mode() & 0o777,
            0o600
        );
    }
}
