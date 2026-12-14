//! Shared strictly-read-only SQLite WAL watch primitive used by SQLite-backed
//! coding-agent adapters (Cursor `state.vscdb`, OpenCode `opencode.db`, and
//! future SQLite harnesses like Hermes `state.db`).
//!
//! Guarantees:
//! - Rejects symlinks and non-regular DB paths (and symlinked `-wal`/`-shm`
//!   sidecars) via `symlink_metadata`.
//! - Never creates `-wal`/`-shm` sidecars when a DB is cleanly closed, has an
//!   orphaned `-wal` without `-shm`, or lives inside a `0500` read-only directory
//!   (uses SQLite URI `mode=ro&immutable=1` whenever no existing non-empty `-shm`
//!   is present).
//! - Guards against SIGBUS when an orphaned 0-byte `-shm` exists beside an
//!   active `-wal` (returns `WouldBlock` for bounded backoff instead of mmap'ing).
//! - Lazily allocates `RecommendedWatcher` only once a target directory or DB
//!   exists (`0` wasted `kqueue`/`inotify` FDs when the harness is not installed),
//!   watching parent dir + `.db` + `.db-wal` with `RecursiveMode::NonRecursive`
//!   and re-attaching automatically when WAL inode rotates after a checkpoint.
//! - Uses `Condvar` + `StopOnDrop` for instant non-blocking shutdown.

use crate::platform;
use notify::{EventKind as NotifyEventKind, RecommendedWatcher, RecursiveMode, Watcher};
use rusqlite::{Connection, OpenFlags};
use std::{
    collections::{HashMap, HashSet},
    io,
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex},
    time::{Duration, Instant, SystemTime},
};
use tokio::sync::watch;

pub const ZERO_RECHECK_MIN_WAIT: Duration = Duration::from_millis(80);

pub fn wal_path_for(db_path: &Path) -> PathBuf {
    let mut wal_os = db_path.as_os_str().to_os_string();
    wal_os.push("-wal");
    PathBuf::from(wal_os)
}

pub fn shm_path_for(db_path: &Path) -> PathBuf {
    let mut shm_os = db_path.as_os_str().to_os_string();
    shm_os.push("-shm");
    PathBuf::from(shm_os)
}

pub fn is_sqlite_busy(err: &rusqlite::Error) -> bool {
    matches!(
        err.sqlite_error_code(),
        Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked)
    )
}

pub fn map_sqlite_io_err(context: &str, err: rusqlite::Error) -> io::Error {
    if is_sqlite_busy(&err) {
        io::Error::new(io::ErrorKind::WouldBlock, format!("{context} busy: {err}"))
    } else {
        io::Error::other(format!("{context}: {err}"))
    }
}

fn sqlite_immutable_uri(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let normalized = if cfg!(windows) {
        let slash = raw.replace('\\', "/");
        if slash.starts_with('/') {
            slash
        } else {
            format!("/{slash}")
        }
    } else {
        raw.into_owned()
    };
    let mut encoded = String::with_capacity(normalized.len() + 32);
    encoded.push_str("file:");
    for ch in normalized.chars() {
        match ch {
            '%' => encoded.push_str("%25"),
            '?' => encoded.push_str("%3F"),
            '#' => encoded.push_str("%23"),
            c => encoded.push(c),
        }
    }
    encoded.push_str("?mode=ro&immutable=1");
    encoded
}

/// Open an external agent SQLite database strictly read-only without ever creating
/// `-wal`/`-shm` sidecars on cleanly closed DBs or read-only (`0500`) directories,
/// and without mmap'ing a 0-byte `-shm` file.
pub fn open_sqlite_read_only(db_path: &Path, busy_ms: u64) -> io::Result<Connection> {
    let meta = std::fs::symlink_metadata(db_path)?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "sqlite target must be a regular non-symlink file",
        ));
    }

    let wal_meta = std::fs::symlink_metadata(wal_path_for(db_path)).ok();
    let shm_meta = std::fs::symlink_metadata(shm_path_for(db_path)).ok();
    if wal_meta
        .as_ref()
        .is_some_and(|m| m.file_type().is_symlink())
        || shm_meta
            .as_ref()
            .is_some_and(|m| m.file_type().is_symlink())
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "sqlite sidecar (-wal/-shm) must not be a symlink",
        ));
    }
    let wal_nonempty = wal_meta
        .as_ref()
        .is_some_and(|m| m.is_file() && m.len() > 0);
    let shm_exists = shm_meta.as_ref().is_some_and(|m| m.is_file());
    let shm_empty = shm_meta
        .as_ref()
        .is_some_and(|m| m.is_file() && m.len() == 0);
    let shm_nonempty = shm_exists && !shm_empty;

    if wal_nonempty && shm_empty {
        // Avoid SIGBUS from mmap'ing an orphaned 0-byte `-shm` read-only.
        return Err(io::Error::new(
            io::ErrorKind::WouldBlock,
            "sqlite -shm is 0 bytes beside active -wal",
        ));
    }

    // Only open in normal WAL read-only mode when a non-empty `-shm` ALREADY exists
    // on disk; if `-shm` is absent (cleanly closed DB OR orphaned `-wal` without `-shm`),
    // use `?mode=ro&immutable=1` so `tt` NEVER creates a `-shm` file in a foreign dir.
    if shm_nonempty {
        match Connection::open_with_flags(
            db_path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        ) {
            Ok(conn) => {
                let _ = conn.busy_timeout(Duration::from_millis(busy_ms));
                let _ = conn.execute_batch("PRAGMA query_only = ON;");
                return Ok(conn);
            }
            Err(e) if is_sqlite_busy(&e) => {
                return Err(map_sqlite_io_err("sqlite open", e));
            }
            Err(e) if wal_nonempty => {
                return Err(map_sqlite_io_err("sqlite open", e));
            }
            Err(_) => {
                // No active WAL bytes and regular open failed (e.g. `0500` dir with stale `-shm`):
                // fall through to `immutable=1` read-only URI.
            }
        }
    }

    let uri = sqlite_immutable_uri(db_path);
    let conn = Connection::open_with_flags(
        &uri,
        OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_URI
            | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| map_sqlite_io_err("sqlite immutable open", e))?;
    let _ = conn.busy_timeout(Duration::from_millis(busy_ms));
    let _ = conn.execute_batch("PRAGMA query_only = ON;");
    Ok(conn)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DbFileStamp {
    pub db_len: u64,
    pub db_mtime: Option<SystemTime>,
    pub wal_len: u64,
    pub wal_mtime: Option<SystemTime>,
}

pub fn read_db_stamp(db_path: &Path) -> Option<DbFileStamp> {
    let db_meta = std::fs::symlink_metadata(db_path).ok()?;
    if db_meta.file_type().is_symlink() || !db_meta.is_file() {
        return None;
    }
    let wal_meta = std::fs::symlink_metadata(wal_path_for(db_path))
        .ok()
        .filter(|m| !m.file_type().is_symlink() && m.is_file());
    Some(DbFileStamp {
        db_len: db_meta.len(),
        db_mtime: db_meta.modified().ok(),
        wal_len: wal_meta.as_ref().map(|m| m.len()).unwrap_or(0),
        wal_mtime: wal_meta.and_then(|m| m.modified().ok()),
    })
}

/// Tracks `(db, -wal)` file stamps and suppresses duplicate `<80ms` inotify/kqueue
/// wakes before `-shm` publishes a WAL commit.
#[derive(Default)]
pub struct StampGate {
    pub last_stamp: Option<DbFileStamp>,
    pub pending_zero_recheck: Option<(DbFileStamp, Instant)>,
}

impl StampGate {
    /// Run `drain` only when the DB or `-wal` stamp changed (or `force` is true).
    /// Returns `true` if the caller should schedule an exponential retry.
    pub fn drain_if_changed(
        &mut self,
        db_path: &Path,
        force: bool,
        drain: impl FnOnce() -> io::Result<(usize, bool)>,
    ) -> bool {
        let Some(stamp) = read_db_stamp(db_path) else {
            return false;
        };
        if !force && self.last_stamp == Some(stamp) {
            return false;
        }
        match drain() {
            Ok((ingested, true)) => {
                if ingested > 0 || self.last_stamp.is_none() {
                    self.last_stamp = Some(stamp);
                    self.pending_zero_recheck = None;
                    false
                } else {
                    match self.pending_zero_recheck {
                        Some((prev, started))
                            if prev == stamp && started.elapsed() >= ZERO_RECHECK_MIN_WAIT =>
                        {
                            self.last_stamp = Some(stamp);
                            self.pending_zero_recheck = None;
                            false
                        }
                        Some((prev, _)) if prev == stamp => true,
                        _ => {
                            self.pending_zero_recheck = Some((stamp, Instant::now()));
                            true
                        }
                    }
                }
            }
            Ok((_, false)) | Err(_) => {
                self.pending_zero_recheck = None;
                true
            }
        }
    }
}

#[derive(Default)]
struct WakeState {
    woke: bool,
    stopped: bool,
}

struct StopOnDrop(Arc<(Mutex<WakeState>, Condvar)>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        let (lock, cvar) = &*self.0;
        if let Ok(mut st) = lock.lock() {
            st.stopped = true;
            cvar.notify_all();
        }
    }
}

fn create_watcher(
    signal: &Arc<(Mutex<WakeState>, Condvar)>,
    label: &'static str,
) -> io::Result<RecommendedWatcher> {
    let notify_sig = signal.clone();
    notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        if let Ok(ev) = res
            && matches!(
                ev.kind,
                NotifyEventKind::Create(_) | NotifyEventKind::Modify(_) | NotifyEventKind::Any
            )
        {
            let (lock, cvar) = &*notify_sig;
            if let Ok(mut st) = lock.lock() {
                st.woke = true;
                cvar.notify_one();
            }
        }
    })
    .map_err(|e| io::Error::other(format!("{label} watcher init failed: {e}")))
}

fn sync_watches_lazy(
    watcher: &mut Option<RecommendedWatcher>,
    signal: &Arc<(Mutex<WakeState>, Condvar)>,
    label: &'static str,
    parent_dirs: &[PathBuf],
    dbs: &[PathBuf],
    watched_targets: &mut HashMap<PathBuf, (u64, u64)>,
) -> io::Result<()> {
    let mut desired: HashSet<PathBuf> = HashSet::with_capacity(parent_dirs.len() + dbs.len() * 2);
    for parent in parent_dirs {
        desired.insert(parent.clone());
    }
    for db in dbs {
        desired.insert(db.clone());
        desired.insert(wal_path_for(db));
    }

    let existing: Vec<(PathBuf, (u64, u64))> = desired
        .iter()
        .filter_map(|p| {
            let meta = std::fs::symlink_metadata(p).ok()?;
            if meta.file_type().is_symlink() {
                return None;
            }
            Some((p.clone(), platform::file_identity(&meta)))
        })
        .collect();

    if existing.is_empty() {
        // Harness is dormant/uninstalled: release the OS watcher so it holds 0 kqueue/inotify FDs.
        *watcher = None;
        watched_targets.clear();
        return Ok(());
    }

    if watcher.is_none() {
        *watcher = Some(create_watcher(signal, label)?);
    }
    let w = watcher.as_mut().expect("watcher initialized");

    let existing_paths: HashSet<&PathBuf> = existing.iter().map(|(p, _)| p).collect();
    let stale: Vec<PathBuf> = watched_targets
        .keys()
        .filter(|p| !existing_paths.contains(*p))
        .cloned()
        .collect();
    for p in stale {
        let _ = w.unwatch(&p);
        watched_targets.remove(&p);
    }

    for (p, id) in existing {
        if watched_targets.get(&p) != Some(&id) {
            if watched_targets.remove(&p).is_some() {
                let _ = w.unwatch(&p);
            }
            if w.watch(&p, RecursiveMode::NonRecursive).is_ok() {
                watched_targets.insert(p, id);
            }
        }
    }
    Ok(())
}

/// Spawn a non-recursive, inode-aware SQLite WAL watcher on a dedicated blocking thread.
/// Initial OS watches are attached synchronously before returning when the target exists
/// (so immediate commits after spawn cannot race watch setup), and lazily deferred when
/// the target directory is absent (`0` wasted `kqueue`/`inotify` FDs while dormant).
pub fn spawn_sqlite_wal_watcher<R, D>(
    label: &'static str,
    mut resolve_targets: R,
    mut on_tick: D,
    mut shutdown: watch::Receiver<bool>,
) -> io::Result<tokio::task::JoinHandle<()>>
where
    R: FnMut() -> (Vec<PathBuf>, Vec<PathBuf>) + Send + 'static,
    D: FnMut(&[PathBuf]) -> bool + Send + 'static,
{
    let signal = Arc::new((Mutex::new(WakeState::default()), Condvar::new()));

    let stop_guard = StopOnDrop(signal.clone());
    let shutdown_poll = shutdown.clone();
    tokio::spawn(async move {
        let _guard = stop_guard;
        if !*shutdown.borrow() {
            while shutdown.changed().await.is_ok() {
                if *shutdown.borrow() {
                    break;
                }
            }
        }
    });

    let mut watcher: Option<RecommendedWatcher> = None;
    let mut watched_targets: HashMap<PathBuf, (u64, u64)> = HashMap::new();
    let (init_parents, init_dbs) = resolve_targets();
    sync_watches_lazy(
        &mut watcher,
        &signal,
        label,
        &init_parents,
        &init_dbs,
        &mut watched_targets,
    )?;

    Ok(tokio::task::spawn_blocking(move || {
        let mut retry_ms: u64 = 0;

        if on_tick(&init_dbs) {
            retry_ms = 100;
        }

        let (lock, cvar) = &*signal;
        loop {
            let wait_dur = if retry_ms > 0 {
                Duration::from_millis(retry_ms)
            } else {
                Duration::from_secs(5)
            };
            let should_stop = {
                let guard = lock.lock().unwrap();
                let (mut st, _) = cvar
                    .wait_timeout_while(guard, wait_dur, |s| {
                        !s.woke
                            && !s.stopped
                            && !*shutdown_poll.borrow()
                            && shutdown_poll.has_changed().is_ok()
                    })
                    .unwrap();
                let stopped =
                    st.stopped || *shutdown_poll.borrow() || shutdown_poll.has_changed().is_err();
                st.woke = false;
                stopped
            };
            if should_stop {
                break;
            }
            let (parents, dbs) = resolve_targets();
            let _ = sync_watches_lazy(
                &mut watcher,
                &signal,
                label,
                &parents,
                &dbs,
                &mut watched_targets,
            );
            if on_tick(&dbs) {
                retry_ms = if retry_ms == 0 {
                    100
                } else {
                    (retry_ms * 2).min(5_000)
                };
            } else {
                retry_ms = 0;
            }
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orphaned_wal_without_shm_creates_zero_sidecars_and_rejects_sidecar_symlinks() {
        let tmp = tempfile::tempdir().unwrap();
        let src_dir = tmp.path().join("src");
        std::fs::create_dir_all(&src_dir).unwrap();
        let src_db = src_dir.join("test.db");
        {
            let conn = Connection::open(&src_db).unwrap();
            conn.execute_batch(
                "PRAGMA journal_mode = WAL;
                 CREATE TABLE items (id INTEGER PRIMARY KEY);
                 INSERT INTO items VALUES (1);
                 PRAGMA wal_checkpoint(TRUNCATE);
                 INSERT INTO items VALUES (2);",
            )
            .unwrap();
            let orphan_dir = tmp.path().join("orphan");
            std::fs::create_dir_all(&orphan_dir).unwrap();
            std::fs::copy(&src_db, orphan_dir.join("test.db")).unwrap();
            let src_wal = wal_path_for(&src_db);
            assert!(src_wal.is_file() && std::fs::metadata(&src_wal).unwrap().len() > 0);
            std::fs::copy(&src_wal, orphan_dir.join("test.db-wal")).unwrap();

            // Open with orphaned `-wal` and NO `-shm`: MUST NOT create `test.db-shm`!
            let ro = open_sqlite_read_only(&orphan_dir.join("test.db"), 100).unwrap();
            let count: i64 = ro
                .query_row("SELECT COUNT(*) FROM items", [], |r| r.get(0))
                .unwrap();
            assert!(count >= 1);
            drop(ro);
            assert!(
                !orphan_dir.join("test.db-shm").exists(),
                "read-only open must NEVER create -shm beside an orphaned -wal"
            );

            // Symlinked `-shm` or `-wal` MUST be rejected before touching SQLite.
            #[cfg(unix)]
            {
                let victim = tmp.path().join("victim.bin");
                std::fs::write(&victim, vec![b'A'; 32768]).unwrap();
                std::os::unix::fs::symlink(&victim, orphan_dir.join("test.db-shm")).unwrap();
                let err = open_sqlite_read_only(&orphan_dir.join("test.db"), 100).unwrap_err();
                assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
                assert_eq!(std::fs::read(&victim).unwrap(), vec![b'A'; 32768]);
            }
        }
    }

    #[test]
    fn dormant_sync_watches_holds_zero_watcher_until_dir_appears() {
        let tmp = tempfile::tempdir().unwrap();
        let missing = tmp.path().join("not-installed");
        let signal = Arc::new((Mutex::new(WakeState::default()), Condvar::new()));
        let mut watcher: Option<RecommendedWatcher> = None;
        let mut targets = HashMap::new();

        sync_watches_lazy(
            &mut watcher,
            &signal,
            "test",
            std::slice::from_ref(&missing),
            &[],
            &mut targets,
        )
        .unwrap();
        assert!(
            watcher.is_none(),
            "dormant target must allocate zero OS watcher"
        );
        assert!(targets.is_empty());

        std::fs::create_dir_all(&missing).unwrap();
        sync_watches_lazy(
            &mut watcher,
            &signal,
            "test",
            std::slice::from_ref(&missing),
            &[],
            &mut targets,
        )
        .unwrap();
        assert!(
            watcher.is_some(),
            "appearing directory must activate OS watcher"
        );
        assert!(targets.contains_key(&missing));

        std::fs::remove_dir_all(&missing).unwrap();
        sync_watches_lazy(
            &mut watcher,
            &signal,
            "test",
            std::slice::from_ref(&missing),
            &[],
            &mut targets,
        )
        .unwrap();
        assert!(
            watcher.is_none(),
            "removed directory must release OS watcher"
        );
    }
}
