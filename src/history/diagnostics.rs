//! Inspect committed archive state without migration, retention, recovery or creation.
use super::{Connection, Duration, Error, OpenFlags, Path, Result, fs, private, private_files};
use std::{io::Read, time::Instant};

pub struct Health {
    pub enabled: bool,
    pub last_saved_ms: Option<i64>,
    pub gaps: u64,
    pub last_gap_start_ms: Option<i64>,
    pub last_gap_end_ms: Option<i64>,
}
fn read_only(dir: &Path) -> Result<Connection> {
    let path = dir.join("history.sqlite3");
    match fs::symlink_metadata(&path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(Error::Disabled),
        other => other?,
    };
    private(fs::symlink_metadata(dir)?, true)?;
    private_files(dir, &path)?;
    // Tell-Tail uses rollback journals. A read-only SQLite WAL connection can
    // create a shared-memory file, so reject that format before opening it.
    let mut header = [0; 20];
    crate::platform::open_regular(&path)?.read_exact(&mut header)?;
    if &header[..16] != b"SQLite format 3\0" || header[18..20] != [1, 1] {
        return Err(Error::Storage);
    }
    let mut conn = Connection::open_with_flags(
        dir.canonicalize()?.join("history.sqlite3"),
        OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_NO_MUTEX
            | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    conn.busy_timeout(Duration::from_millis(200))?;
    let start = Instant::now();
    conn.progress_handler(
        1000,
        Some(move || start.elapsed() > Duration::from_millis(500)),
    )?;
    conn.execute_batch(
        "PRAGMA trusted_schema=OFF; PRAGMA query_only=ON; PRAGMA temp_store=MEMORY;",
    )?;
    let version: u32 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    if !matches!(version, 1..=3) {
        return Err(Error::Storage);
    }
    Ok(conn)
}

/// The writer publishes its lease only after loading the current archive keys.
#[cfg(any(feature = "web", test))]
pub(crate) fn writer_active(dir: &Path) -> Result<bool> {
    Ok(read_only(dir)?.query_row(
        "SELECT enabled AND active IS NOT NULL FROM state WHERE singleton=1",
        [],
        |row| row.get(0),
    )?)
}

pub fn inspect(dir: &Path) -> Result<Health> {
    let conn = read_only(dir)?;
    Ok(conn.query_row(
        "SELECT enabled,(SELECT max(saved) FROM versions),gaps,gap_start,gap_end FROM state WHERE singleton=1",
        [], |r| Ok(Health { enabled:r.get(0)?, last_saved_ms:r.get(1)?, gaps:r.get(2)?,
                            last_gap_start_ms:r.get(3)?, last_gap_end_ms:r.get(4)? }),
    )?)
}

/// Read the user's retention choice without creating a store, scanning records
/// or expiring evidence just because the project picker opened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Retention {
    pub enabled: bool,
    pub days: u32,
    pub mib: u32,
}

impl Retention {
    pub fn read(dir: &Path) -> Result<Self> {
        let conn = match read_only(dir) {
            Err(Error::Disabled) => {
                return Ok(Self {
                    enabled: false,
                    days: 7,
                    mib: 100,
                });
            }
            other => other?,
        };
        Ok(conn.query_row(
            "SELECT enabled,days,mib FROM state WHERE singleton=1",
            [],
            |r| {
                Ok(Self {
                    enabled: r.get(0)?,
                    days: r.get(1)?,
                    mib: r.get(2)?,
                })
            },
        )?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn toggling_capture_is_explicit_and_preserves_custom_retention() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("history");
        let off = Retention::read(&dir).unwrap();
        assert_eq!(
            off,
            Retention {
                enabled: false,
                days: 7,
                mib: 100
            }
        );
        off.set_enabled(&dir, false).unwrap();
        assert!(!dir.exists());
        off.set_enabled(&dir, true).unwrap();
        assert!(Retention::read(&dir).unwrap().enabled);
        assert!(!writer_active(&dir).unwrap());
        super::super::Db::open(&dir, false)
            .unwrap()
            .enable(3, 25)
            .unwrap();
        let custom = Retention::read(&dir).unwrap();
        assert!(matches!(off.set_enabled(&dir, true), Err(Error::Busy)));
        custom.set_enabled(&dir, false).unwrap();
        let paused = Retention::read(&dir).unwrap();
        assert!(!paused.enabled);
        paused.set_enabled(&dir, true).unwrap();
        assert_eq!(
            Retention::read(&dir).unwrap(),
            Retention {
                enabled: true,
                days: 3,
                mib: 25
            }
        );
    }

    #[test]
    fn inspecting_an_old_archive_preserves_schema_and_expired_evidence() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("history");
        assert!(matches!(inspect(&dir), Err(Error::Disabled)));
        assert!(!dir.exists());
        let mut db = crate::history::Db::open(&dir, true).unwrap();
        db.enable(1, 1).unwrap();
        db.conn.execute_batch("INSERT INTO records(id,identity,lane) VALUES(1,'private','saved');
            INSERT INTO versions VALUES(1,1,100,X'00'); UPDATE state SET gaps=2,gap_start=70,gap_end=80; PRAGMA user_version=1;").unwrap();
        drop(db);
        let path = dir.join("history.sqlite3");
        let before = fs::read(&path).unwrap();
        assert_eq!(Retention::read(&dir).unwrap().days, 1);
        let h = inspect(&dir).unwrap();
        assert!(h.enabled);
        assert_eq!(
            (
                h.last_saved_ms,
                h.gaps,
                h.last_gap_start_ms,
                h.last_gap_end_ms
            ),
            (Some(100), 2, Some(70), Some(80))
        );
        assert_eq!(fs::read(path).unwrap(), before);
        assert_eq!(fs::read_dir(dir).unwrap().count(), 1);
    }
}
