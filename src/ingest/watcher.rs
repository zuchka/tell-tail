//! Kernel event-driven log file watcher (kqueue on macOS, inotify on Linux,
//! ReadDirectoryChangesW on Windows) with rotation/truncation tracking and
//! multiline stack-trace grouping — 0 idle open file handles, 0% idle CPU.

use crate::{
    event::{BlobKind, EventKind, NewEvent, RawBlob, Severity, SourceKind, now_ms},
    ingest::{
        framing::Framer,
        fs_watch::NonRecursiveWatcher,
        parse::{
            Classifier,
            multiline::{GroupedRecord, MultilineGrouper},
        },
    },
    ipc, platform,
    store::Store,
};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex},
    time::{Duration, Instant, SystemTime},
};
use tokio::sync::watch;

const READ_BUF_SIZE: usize = 64 * 1024;
const MAX_LINE_BYTES: usize = 1024 * 1024;
/// Strict FD ceilings so macOS `kqueue` never approaches default `ulimit -n 256`
/// even in repositories containing hundreds of `.log` files.
pub const MAX_DISCOVER_FILES: usize = 16;
const MAX_DISCOVER_DIRS: usize = 12;
const MAX_DISCOVER_DEPTH: usize = 4;
const MAX_KNOWN_OFFSETS: usize = 256;

#[derive(Clone, Debug)]
pub struct WatchLogConfig {
    pub path: PathBuf,
    pub label: String,
    pub project_id: Option<String>,
    pub from_start: bool,
    pub project_root: Option<PathBuf>,
}

impl WatchLogConfig {
    pub fn for_file(path: PathBuf, project_id: Option<String>, from_start: bool) -> Self {
        let label = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        Self {
            path,
            label,
            project_id,
            from_start,
            project_root: None,
        }
    }
}

#[derive(Default)]
struct WakeState {
    woke: bool,
    stopped: bool,
}

/// Stateless-FD file follower: holds ZERO open `File` descriptors when idle
/// (open -> seek -> drain -> close), tracking inode rotation and copytruncate.
struct FileFollower {
    cfg: WatchLogConfig,
    offset: u64,
    line_cursor: u64,
    identity: Option<(u64, u64)>,
    framer: Framer,
    classifier: Classifier,
    grouper: MultilineGrouper,
}

impl FileFollower {
    fn new(cfg: WatchLogConfig) -> Self {
        Self {
            cfg,
            offset: 0,
            line_cursor: 0,
            identity: None,
            framer: Framer::new(MAX_LINE_BYTES),
            classifier: Classifier,
            grouper: MultilineGrouper::default(),
        }
    }

    fn new_at_offset(cfg: WatchLogConfig, identity: (u64, u64), offset: u64) -> Self {
        Self {
            cfg,
            offset,
            line_cursor: offset,
            identity: Some(identity),
            framer: Framer::new(MAX_LINE_BYTES),
            classifier: Classifier,
            grouper: MultilineGrouper::default(),
        }
    }

    fn open_path(&self) -> io::Result<File> {
        if let Some(root) = &self.cfg.project_root {
            platform::open_under_root(root, &self.cfg.path)
        } else {
            platform::open_regular(&self.cfg.path)
        }
    }

    fn init(&mut self) -> Vec<NewEvent> {
        if let Ok(file) = self.open_path()
            && let Ok(meta) = file.metadata()
        {
            self.identity = Some(platform::file_identity(&meta));
            self.offset = if self.cfg.from_start { 0 } else { meta.len() };
            self.line_cursor = self.offset;
            drop(file);
            if self.cfg.from_start {
                return self.drain();
            }
        }
        Vec::new()
    }

    /// Re-check creation/rotation/truncation, drain all newly written bytes, and close `File`.
    fn drain(&mut self) -> Vec<NewEvent> {
        let mut emitted = Vec::new();
        let Ok(mut file) = self.open_path() else {
            return emitted;
        };
        let Ok(meta) = file.metadata() else {
            return emitted;
        };
        let path_id = platform::file_identity(&meta);
        let file_len = meta.len();

        let rotated = self.identity.is_some_and(|cur| cur != path_id);
        if rotated {
            if let Some(last) = self.grouper.flush() {
                emitted.push(self.to_event(last));
            }
            self.framer.clear();
            self.offset = 0;
            self.line_cursor = 0;
            self.identity = Some(path_id);
        } else if self.identity.is_none() {
            self.identity = Some(path_id);
            self.offset = 0;
            self.line_cursor = 0;
        } else if file_len < self.offset {
            // Copytruncate shrinkage
            self.offset = 0;
            self.line_cursor = 0;
            self.framer.clear();
        }

        if file_len == self.offset {
            return emitted;
        }
        if file.seek(SeekFrom::Start(self.offset)).is_err() {
            return emitted;
        }

        let mut raw_records = Vec::new();
        let mut buf = [0u8; READ_BUF_SIZE];
        loop {
            match file.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    self.offset += n as u64;
                    let classifier = &self.classifier;
                    let grouper = &mut self.grouper;
                    let line_cursor = &mut self.line_cursor;
                    self.framer
                        .feed_counted(&buf[..n], |line, oversized, consumed| {
                            let start_offset = *line_cursor;
                            *line_cursor = line_cursor.saturating_add(consumed);
                            if oversized {
                                raw_records.push(GroupedRecord {
                                    severity: Severity::Unknown,
                                    headline: "[oversized log line skipped]".into(),
                                    body: None,
                                    line_count: 1,
                                    start_offset,
                                });
                                return;
                            }
                            let text = String::from_utf8_lossy(line);
                            if text.trim().is_empty() {
                                return;
                            }
                            let sev = classifier.classify(line);
                            raw_records.extend(grouper.push_at(sev, &text, start_offset));
                        });
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(_) => break,
            }
        }
        // `file` drops here immediately — 0 idle FDs held!
        drop(file);

        emitted.extend(raw_records.into_iter().map(|r| self.to_event(r)));
        emitted
    }

    fn flush_idle(&mut self) -> Option<NewEvent> {
        self.grouper.flush_if_idle().map(|r| self.to_event(r))
    }

    fn flush_all(&mut self) -> Vec<NewEvent> {
        let mut out = Vec::new();
        let classifier = &self.classifier;
        let grouper = &mut self.grouper;
        let line_cursor = &mut self.line_cursor;
        self.framer.finish_counted(|line, oversized, consumed| {
            let start_offset = *line_cursor;
            *line_cursor = line_cursor.saturating_add(consumed);
            if !oversized && !line.is_empty() {
                let text = String::from_utf8_lossy(line);
                let sev = classifier.classify(line);
                for rec in grouper.push_at(sev, &text, start_offset) {
                    out.push(rec);
                }
            }
        });
        if let Some(last) = grouper.flush() {
            out.push(last);
        }
        out.into_iter().map(|r| self.to_event(r)).collect()
    }

    fn to_event(&self, rec: GroupedRecord) -> NewEvent {
        let output = rec
            .body
            .map(|b| RawBlob::new(BlobKind::Stacktrace, b))
            .or_else(|| {
                (rec.headline.len() > 200 || rec.severity.is_failure())
                    .then(|| RawBlob::new(BlobKind::Output, rec.headline.clone()))
            });
        // Deterministic `(dev, ino, byte_offset, headline_hash8)` identity lets SQLite
        // deduplicate identical log lines across concurrent `tt watch`/`tt tail` windows
        // without creating a shadow cache or failing on copytruncate reuse of offset 0.
        let call_id = self.identity.map(|(dev, ino)| {
            let hash = blake3::hash(rec.headline.as_bytes()).to_hex();
            format!("log:{dev}:{ino}:{}:{}", rec.start_offset, &hash[..8])
        });
        NewEvent {
            ts_ms: now_ms(),
            project_id: self.cfg.project_id.clone(),
            source_kind: SourceKind::Log,
            source_name: self.cfg.label.clone(),
            session_id: None,
            call_id,
            parent_call_id: None,
            event_kind: EventKind::LogRecord,
            tool_name: None,
            host_status: None,
            tool_error: None,
            exit_code: None,
            duration_ms: None,
            severity: Some(rec.severity),
            summary: rec.headline,
            input: None,
            output,
            metadata: Some(serde_json::json!({
                "path": self.cfg.path.display().to_string(),
                "lines": rec.line_count,
            })),
        }
    }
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

fn spawn_shutdown_bridge(
    mut shutdown: watch::Receiver<bool>,
    signal: Arc<(Mutex<WakeState>, Condvar)>,
) {
    let guard = StopOnDrop(signal);
    tokio::spawn(async move {
        let _guard = guard;
        if !*shutdown.borrow() {
            while shutdown.changed().await.is_ok() {
                if *shutdown.borrow() {
                    break;
                }
            }
        }
    });
}

/// Spawn a kernel event-driven watcher following one explicit log file into `Store`.
/// Runs all blocking disk I/O on a dedicated blocking thread with 0 idle FDs held.
pub fn spawn_log_watcher(
    cfg: WatchLogConfig,
    store: Arc<Store>,
    shutdown: watch::Receiver<bool>,
) -> io::Result<tokio::task::JoinHandle<()>> {
    // Reject non-regular files (e.g. FIFOs/named pipes, sockets, device nodes) up front
    // instead of swallowing the error inside `FileFollower::init` and stalling silently.
    if let Ok(meta) = std::fs::metadata(&cfg.path)
        && !meta.is_file()
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "file input must be a regular file; pipe streams through stdin",
        ));
    }

    let parent_dir = cfg
        .path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf();

    let signal = Arc::new((Mutex::new(WakeState::default()), Condvar::new()));
    let notify_sig = signal.clone();
    let mut watcher = NonRecursiveWatcher::new(move || {
        let (lock, cvar) = &*notify_sig;
        if let Ok(mut st) = lock.lock() {
            st.woke = true;
            cvar.notify_one();
        }
    })
    .map_err(|e| io::Error::other(format!("file watcher init failed: {e}")))?;

    let mut watched_parent_identity = std::fs::metadata(&parent_dir)
        .ok()
        .map(|m| platform::file_identity(&m));
    if watched_parent_identity.is_some() {
        watcher.watch(&parent_dir).map_err(|e| {
            io::Error::other(format!("watch failed for {}: {e}", parent_dir.display()))
        })?;
    }
    let mut watched_identity = std::fs::metadata(&cfg.path).ok().and_then(|m| {
        let id = platform::file_identity(&m);
        watcher.watch(&cfg.path).ok().map(|()| id)
    });

    spawn_shutdown_bridge(shutdown, signal.clone());

    Ok(tokio::task::spawn_blocking(move || {
        let mut watcher = watcher;
        let mut follower = FileFollower::new(cfg);
        let mut initial = follower.init();
        if follower.identity != watched_identity {
            let _ = watcher.unwatch(&follower.cfg.path);
            watched_identity = std::fs::metadata(&follower.cfg.path).ok().and_then(|m| {
                let id = platform::file_identity(&m);
                watcher.watch(&follower.cfg.path).ok().map(|()| id)
            });
            initial.extend(follower.drain());
        }
        if !initial.is_empty() {
            let _ = store.ingest_batch(initial);
        }

        let (lock, cvar) = &*signal;
        loop {
            let has_pending_multiline = follower.grouper.has_pending();
            let parent_missing = watched_parent_identity.is_none();
            let (should_stop, woke) = {
                let guard = lock.lock().unwrap();
                let mut st = if has_pending_multiline {
                    cvar.wait_timeout_while(guard, Duration::from_millis(70), |s| {
                        !s.woke && !s.stopped
                    })
                    .unwrap()
                    .0
                } else if parent_missing {
                    // Only poll transiently while the watched parent directory is absent
                    // (e.g. during non-atomic `mv logs logs.old && mkdir logs`); returns to
                    // zero-CPU kernel sleep as soon as `parent_dir` reappears.
                    cvar.wait_timeout_while(guard, Duration::from_millis(100), |s| {
                        !s.woke && !s.stopped
                    })
                    .unwrap()
                    .0
                } else {
                    cvar.wait_while(guard, |s| !s.woke && !s.stopped).unwrap()
                };
                let stopped = st.stopped;
                let woke = st.woke;
                st.woke = false;
                (stopped, woke)
            };

            if should_stop {
                let tail = follower.flush_all();
                if !tail.is_empty() {
                    let _ = store.ingest_batch(tail);
                }
                break;
            }
            if woke || parent_missing {
                let cur_parent_id = std::fs::metadata(&parent_dir)
                    .ok()
                    .map(|m| platform::file_identity(&m));
                if cur_parent_id != watched_parent_identity {
                    let _ = watcher.unwatch(&parent_dir);
                    watched_parent_identity =
                        if cur_parent_id.is_some() && watcher.watch(&parent_dir).is_ok() {
                            cur_parent_id
                        } else {
                            None
                        };
                }
                // Attach the file watch BEFORE draining so bytes written between
                // `open(O_CREAT)` and `write()` can never fall through a watch gap.
                let cur_file_id = std::fs::metadata(&follower.cfg.path)
                    .ok()
                    .map(|m| platform::file_identity(&m));
                if cur_file_id != watched_identity {
                    let _ = watcher.unwatch(&follower.cfg.path);
                    watched_identity =
                        if cur_file_id.is_some() && watcher.watch(&follower.cfg.path).is_ok() {
                            cur_file_id
                        } else {
                            None
                        };
                }
                let mut batch = follower.drain();
                if follower.identity != watched_identity {
                    let _ = watcher.unwatch(&follower.cfg.path);
                    watched_identity = std::fs::metadata(&follower.cfg.path).ok().and_then(|m| {
                        let id = platform::file_identity(&m);
                        watcher.watch(&follower.cfg.path).ok().map(|()| id)
                    });
                    // Re-drain once after rebinding so writes landing during rotation are captured.
                    batch.extend(follower.drain());
                }
                if !batch.is_empty() {
                    let _ = store.ingest_batch(batch);
                }
            }
            if !woke && let Some(flushed) = follower.flush_idle() {
                let _ = store.ingest(flushed);
            }
        }
    }))
}

fn deliver_log_batch(
    batch: Vec<NewEvent>,
    store: &Store,
    is_primary: Option<&watch::Receiver<bool>>,
) {
    if batch.is_empty() {
        return;
    }
    if is_primary.is_some_and(|r| !*r.borrow()) && !store.is_ephemeral() {
        for ev in batch {
            ipc::deliver_event_best_effort(ev, Some(store));
        }
    } else {
        let _ = store.ingest_batch(batch);
    }
}

/// Unified, FD-bounded project `.log` watcher:
/// Uses ONE `NonRecursiveWatcher` on ONE blocking thread, capping watched
/// directories (`<= 12`) and watched `.log` files (`<= 16`, newest mtime first),
/// holding ZERO open `File` handles when idle, confining opens with `O_NOFOLLOW`,
/// and preserving byte offsets across `>16` eviction churn so files never replay byte 0.
pub fn spawn_project_log_watcher_with_role(
    root: PathBuf,
    project_id: Option<String>,
    from_start: bool,
    store: Arc<Store>,
    is_primary: Option<watch::Receiver<bool>>,
    shutdown: watch::Receiver<bool>,
) -> io::Result<(usize, tokio::task::JoinHandle<()>)> {
    let initial_all = discover_project_logs_detailed(&root, MAX_KNOWN_OFFSETS);
    let initial_count = initial_all.len().min(MAX_DISCOVER_FILES);
    let mut has_overflow = initial_all.len() > MAX_DISCOVER_FILES;

    let signal = Arc::new((Mutex::new(WakeState::default()), Condvar::new()));
    let notify_sig = signal.clone();
    let mut watcher = NonRecursiveWatcher::new(move || {
        let (lock, cvar) = &*notify_sig;
        if let Ok(mut st) = lock.lock() {
            st.woke = true;
            cvar.notify_one();
        }
    })
    .map_err(|e| io::Error::other(format!("project log watcher init failed: {e}")))?;

    spawn_shutdown_bridge(shutdown, signal.clone());

    let handle = tokio::task::spawn_blocking(move || {
        let mut followers: HashMap<PathBuf, FileFollower> = HashMap::new();
        let mut known_offsets: HashMap<PathBuf, ((u64, u64), u64)> = HashMap::new();
        let mut watched_dirs: HashMap<PathBuf, (u64, u64)> = HashMap::new();
        let mut watched_files: HashMap<PathBuf, (u64, u64)> = HashMap::new();

        // Seed pre-startup EOF offsets for ALL discovered `.log` files (0 extra FDs!)
        // so files beyond the top-16 watch cap never replay pre-startup history if promoted.
        if !from_start {
            for (path, id, len) in &initial_all {
                known_offsets.insert(path.clone(), (*id, *len));
            }
        }

        // Register initial top <= 16 discovered `.log` files.
        for (path, _, _) in initial_all.into_iter().take(MAX_DISCOVER_FILES) {
            let mut cfg = WatchLogConfig::for_file(path.clone(), project_id.clone(), from_start);
            cfg.project_root = Some(root.clone());
            let mut follower = FileFollower::new(cfg);
            let init_events = follower.init();
            deliver_log_batch(init_events, &store, is_primary.as_ref());
            if let Some(id) = follower.identity {
                known_offsets.insert(path.clone(), (id, follower.line_cursor));
            }
            followers.insert(path, follower);
        }
        sync_project_watches(
            &root,
            &followers,
            &mut watcher,
            &mut watched_dirs,
            &mut watched_files,
        );

        let mut last_rescan = Instant::now();
        let rescan_debounce = Duration::from_millis(200);
        let overflow_poll = Duration::from_secs(2);
        let mut rescan_pending = false;
        let (lock, cvar) = &*signal;

        loop {
            let has_pending_multiline = followers.values().any(|f| f.grouper.has_pending());
            let mut timeout = match (has_pending_multiline, rescan_pending) {
                (true, true) => Some(
                    Duration::from_millis(70)
                        .min(rescan_debounce.saturating_sub(last_rescan.elapsed())),
                ),
                (true, false) => Some(Duration::from_millis(70)),
                (false, true) => Some(rescan_debounce.saturating_sub(last_rescan.elapsed())),
                (false, false) => None,
            };
            if has_overflow {
                let rem = overflow_poll.saturating_sub(last_rescan.elapsed());
                timeout = Some(match timeout {
                    Some(cur) => cur.min(rem),
                    None => rem,
                });
            }
            let (should_stop, woke) = {
                let guard = lock.lock().unwrap();
                let mut st = if let Some(dur) = timeout {
                    cvar.wait_timeout_while(guard, dur, |s| !s.woke && !s.stopped)
                        .unwrap()
                        .0
                } else {
                    cvar.wait_while(guard, |s| !s.woke && !s.stopped).unwrap()
                };
                let stopped = st.stopped;
                let woke = st.woke;
                st.woke = false;
                (stopped, woke)
            };

            if should_stop {
                let mut tail = Vec::new();
                for follower in followers.values_mut() {
                    tail.extend(follower.flush_all());
                }
                deliver_log_batch(tail, &store, is_primary.as_ref());
                break;
            }

            let overflow_due = has_overflow && last_rescan.elapsed() >= overflow_poll;
            let due_rescan = ((woke || rescan_pending) && last_rescan.elapsed() >= rescan_debounce)
                || overflow_due;
            if woke && !due_rescan {
                rescan_pending = true;
            }

            if woke || due_rescan {
                // Leading + trailing debounced discovery of newly created `.log` files:
                // events arriving inside the 200ms cooldown schedule a trailing rescan so
                // files created right after startup or a burst are never dropped.
                if due_rescan {
                    rescan_pending = false;
                    last_rescan = Instant::now();
                    let discovered_all = discover_project_logs_detailed(&root, MAX_KNOWN_OFFSETS);
                    has_overflow = discovered_all.len() > MAX_DISCOVER_FILES;
                    let top: Vec<_> = discovered_all
                        .into_iter()
                        .take(MAX_DISCOVER_FILES)
                        .collect();
                    let desired_set: HashSet<PathBuf> =
                        top.iter().map(|(p, _, _)| p.clone()).collect();

                    // Save exact byte offsets before evicting displaced followers so
                    // re-admitted files resume cleanly instead of replaying from byte 0.
                    let evicted: Vec<PathBuf> = followers
                        .keys()
                        .filter(|p| !desired_set.contains(*p))
                        .cloned()
                        .collect();
                    let mut evict_flushed = Vec::new();
                    for p in evicted {
                        if let Some(mut f) = followers.remove(&p) {
                            if let Some(ev) = f.grouper.flush().map(|r| f.to_event(r)) {
                                evict_flushed.push(ev);
                            }
                            if let Some(id) = f.identity {
                                if known_offsets.len() >= MAX_KNOWN_OFFSETS
                                    && !known_offsets.contains_key(&p)
                                    && let Some(first) = known_offsets.keys().next().cloned()
                                {
                                    known_offsets.remove(&first);
                                }
                                known_offsets.insert(p, (id, f.line_cursor));
                            }
                        }
                    }
                    deliver_log_batch(evict_flushed, &store, is_primary.as_ref());

                    for (path, cur_id, cur_len) in top {
                        if let std::collections::hash_map::Entry::Vacant(e) =
                            followers.entry(path.clone())
                        {
                            let mut cfg =
                                WatchLogConfig::for_file(path.clone(), project_id.clone(), true);
                            cfg.project_root = Some(root.clone());
                            let follower = match known_offsets.get(&path) {
                                Some(&(saved_id, saved_off))
                                    if saved_id == cur_id && saved_off <= cur_len =>
                                {
                                    FileFollower::new_at_offset(cfg, saved_id, saved_off)
                                }
                                _ => {
                                    // Brand-new file created after startup (or rotated/truncated):
                                    // read from byte 0 so initial lines are never lost.
                                    FileFollower::new(cfg)
                                }
                            };
                            e.insert(follower);
                        }
                    }
                    sync_project_watches(
                        &root,
                        &followers,
                        &mut watcher,
                        &mut watched_dirs,
                        &mut watched_files,
                    );
                }

                // Drain all tracked project logs and re-attach file watch if inode rotated.
                let mut batch = Vec::new();
                let mut rotated_paths = Vec::new();
                for (path, follower) in followers.iter_mut() {
                    let prev_id = follower.identity;
                    batch.extend(follower.drain());
                    if let Some(id) = follower.identity {
                        known_offsets.insert(path.clone(), (id, follower.line_cursor));
                    }
                    if follower.identity != prev_id {
                        rotated_paths.push(path.clone());
                    }
                }
                for path in rotated_paths {
                    let _ = watcher.unwatch(&path);
                    watched_files.remove(&path);
                    if let Ok(meta) = std::fs::metadata(&path)
                        && watcher.watch(&path).is_ok()
                    {
                        watched_files.insert(path.clone(), platform::file_identity(&meta));
                        if let Some(follower) = followers.get_mut(&path) {
                            batch.extend(follower.drain());
                            if let Some(id) = follower.identity {
                                known_offsets.insert(path, (id, follower.line_cursor));
                            }
                        }
                    }
                }
                deliver_log_batch(batch, &store, is_primary.as_ref());
            }
            if !woke {
                let mut flushed = Vec::new();
                for follower in followers.values_mut() {
                    if let Some(ev) = follower.flush_idle() {
                        flushed.push(ev);
                    }
                }
                deliver_log_batch(flushed, &store, is_primary.as_ref());
            }
        }
    });

    Ok((initial_count, handle))
}

fn sync_project_watches(
    root: &Path,
    followers: &HashMap<PathBuf, FileFollower>,
    watcher: &mut NonRecursiveWatcher,
    watched_dirs: &mut HashMap<PathBuf, (u64, u64)>,
    watched_files: &mut HashMap<PathBuf, (u64, u64)>,
) {
    let mut desired_dirs: HashSet<PathBuf> = HashSet::new();
    desired_dirs.insert(root.to_path_buf());
    for sub in ["logs", "log", "tmp", "var/log"] {
        if desired_dirs.len() >= MAX_DISCOVER_DIRS {
            break;
        }
        let p = root.join(sub);
        if p.is_dir()
            && !p
                .symlink_metadata()
                .is_ok_and(|m| m.file_type().is_symlink())
        {
            desired_dirs.insert(p);
        }
    }
    for path in followers.keys() {
        if desired_dirs.len() >= MAX_DISCOVER_DIRS {
            break;
        }
        if let Some(parent) = path.parent() {
            desired_dirs.insert(parent.to_path_buf());
        }
    }
    sync_watch_set(watcher, watched_dirs, &desired_dirs);

    let desired_files: HashSet<PathBuf> = followers.keys().cloned().collect();
    sync_watch_set(watcher, watched_files, &desired_files);
}

fn sync_watch_set(
    watcher: &mut NonRecursiveWatcher,
    current: &mut HashMap<PathBuf, (u64, u64)>,
    desired: &HashSet<PathBuf>,
) {
    let to_remove: Vec<PathBuf> = current
        .keys()
        .filter(|p| !desired.contains(*p))
        .cloned()
        .collect();
    for p in to_remove {
        let _ = watcher.unwatch(&p);
        current.remove(&p);
    }
    for p in desired {
        let Ok(meta) = std::fs::metadata(p) else {
            if current.remove(p).is_some() {
                let _ = watcher.unwatch(p);
            }
            continue;
        };
        let id = platform::file_identity(&meta);
        if current.get(p) != Some(&id) {
            if current.remove(p).is_some() {
                let _ = watcher.unwatch(p);
            }
            if watcher.watch(p).is_ok() {
                current.insert(p.clone(), id);
            }
        }
    }
}

/// Read an entire log file or stdin stream once (synchronously) into `Store`,
/// invoking `on_event(event, output_body)` for every committed record (zero broadcast lag!).
pub fn scan_reader_once_with_hook<R: Read, F>(
    mut reader: R,
    source_name: &str,
    project_id: Option<String>,
    store: &Store,
    mut on_event: F,
) -> io::Result<usize>
where
    F: FnMut(&crate::event::Event, Option<&str>),
{
    let mut framer = Framer::new(MAX_LINE_BYTES);
    let classifier = Classifier;
    let mut grouper = MultilineGrouper::default();
    let mut buf = [0u8; READ_BUF_SIZE];
    let mut count = 0usize;

    let commit_batch = |batch: Vec<NewEvent>, on_event: &mut F| -> io::Result<usize> {
        if batch.is_empty() {
            return Ok(0);
        }
        let bodies: Vec<Option<String>> = batch
            .iter()
            .map(|e| e.output.as_ref().map(|b| b.content.clone()))
            .collect();
        let committed = store.ingest_batch(batch)?;
        for (ev, body) in committed.iter().zip(bodies.iter()) {
            on_event(ev, body.as_deref());
        }
        Ok(committed.len())
    };

    loop {
        let n = match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        let mut batch = Vec::new();
        framer.feed(&buf[..n], |line, oversized| {
            if oversized || line.is_empty() {
                return;
            }
            let text = String::from_utf8_lossy(line);
            if text.trim().is_empty() {
                return;
            }
            let sev = classifier.classify(line);
            for rec in grouper.push(sev, &text) {
                batch.push(grouped_to_event(rec, source_name, project_id.clone()));
            }
        });
        count += commit_batch(batch, &mut on_event)?;
    }
    let mut tail = Vec::new();
    framer.finish(|line, oversized| {
        if !oversized && !line.is_empty() {
            let text = String::from_utf8_lossy(line);
            let sev = classifier.classify(line);
            for rec in grouper.push(sev, &text) {
                tail.push(grouped_to_event(rec, source_name, project_id.clone()));
            }
        }
    });
    if let Some(rec) = grouper.flush() {
        tail.push(grouped_to_event(rec, source_name, project_id));
    }
    count += commit_batch(tail, &mut on_event)?;
    Ok(count)
}

fn grouped_to_event(rec: GroupedRecord, source_name: &str, project_id: Option<String>) -> NewEvent {
    let output = rec
        .body
        .map(|b| RawBlob::new(BlobKind::Stacktrace, b))
        .or_else(|| {
            (rec.headline.len() > 200 || rec.severity.is_failure())
                .then(|| RawBlob::new(BlobKind::Output, rec.headline.clone()))
        });
    NewEvent {
        ts_ms: now_ms(),
        project_id,
        source_kind: SourceKind::Log,
        source_name: source_name.to_string(),
        session_id: None,
        call_id: None,
        parent_call_id: None,
        event_kind: EventKind::LogRecord,
        tool_name: None,
        host_status: None,
        tool_error: None,
        exit_code: None,
        duration_ms: None,
        severity: Some(rec.severity),
        summary: rec.headline,
        input: None,
        output,
        metadata: Some(serde_json::json!({ "lines": rec.line_count })),
    }
}

const MAX_DISCOVER_WALK_DIRS: usize = 512;

fn is_apple_bundle(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".musiclibrary")
        || lower.ends_with(".photoslibrary")
        || lower.ends_with(".tvlibrary")
        || lower.ends_with(".photolibrary")
        || lower.ends_with(".aplibrary")
        || lower.ends_with(".fcpbundle")
        || lower.ends_with(".app")
        || lower.ends_with(".framework")
        || lower.ends_with(".xcodeproj")
        || lower.ends_with(".xcworkspace")
}

/// Discover safe regular `.log` files under a project directory,
/// skipping broad/system roots (`$HOME`, `/`, macOS user/TCC folders, `~/Library/**`),
/// hidden dirs, build caches, Apple bundles, nested child git repos (when `root` itself
/// is not a git repo), symlinks, and `.jsonl` data fixtures
/// (pass `.jsonl`/`.ndjson` explicitly via `--add` if desired).
fn discover_project_logs_detailed(root: &Path, limit: usize) -> Vec<(PathBuf, (u64, u64), u64)> {
    if crate::scope::is_broad_non_project_dir(root) {
        return Vec::new();
    }
    let root_is_git = root.join(".git").exists();
    let mut candidates: Vec<(SystemTime, PathBuf, (u64, u64), u64)> = Vec::new();
    let skip_dirs = [
        ".git",
        "node_modules",
        "target",
        "dist",
        "build",
        "vendor",
        "__pycache__",
        "venv",
        ".venv",
        "Pods",
        "DerivedData",
        "coverage",
    ];
    let mut queue = VecDeque::from([(root.to_path_buf(), 0usize)]);
    let mut dirs_visited = 0usize;
    while let Some((dir, depth)) = queue.pop_front() {
        if dirs_visited >= MAX_DISCOVER_WALK_DIRS {
            break;
        }
        dirs_visited += 1;
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() {
                continue;
            }
            let name = entry.file_name();
            let name_s = name.to_string_lossy();
            if name_s.starts_with('.') {
                continue;
            }
            if ft.is_dir() {
                if depth < MAX_DISCOVER_DEPTH
                    && !skip_dirs.contains(&name_s.as_ref())
                    && !is_apple_bundle(&name_s)
                    && (root_is_git || !path.join(".git").exists())
                {
                    queue.push_back((path, depth + 1));
                }
            } else if ft.is_file() {
                let ext = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if ext == "log"
                    && let Ok(meta) = entry.metadata()
                {
                    let mtime = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
                    let id = platform::file_identity(&meta);
                    let len = meta.len();
                    candidates.push((mtime, path, id, len));
                }
            }
        }
    }
    candidates.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    candidates.truncate(limit);
    candidates
        .into_iter()
        .map(|(_, p, id, len)| (p, id, len))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::QueryFilter;
    use std::io::Write;

    #[tokio::test]
    async fn kernel_watcher_captures_live_append_rotation_and_multiline_stacktrace() {
        let tmp = tempfile::tempdir().unwrap();
        let log_path = tmp.path().join("api.log");
        std::fs::write(&log_path, "INFO boot\n").unwrap();

        let store = Store::ephemeral().unwrap();
        let mut rx = store.subscribe();
        let (stop_tx, stop_rx) = watch::channel(false);

        let handle = spawn_log_watcher(
            WatchLogConfig::for_file(log_path.clone(), Some("p1".into()), true),
            store.clone(),
            stop_rx,
        )
        .unwrap();

        tokio::time::sleep(Duration::from_millis(50)).await;
        {
            let mut f = std::fs::OpenOptions::new()
                .append(true)
                .open(&log_path)
                .unwrap();
            writeln!(f, "ERROR checkout failed").unwrap();
            writeln!(f, "    at charge (/app/pay.js:42:9)").unwrap();
            writeln!(f, "Caused by: ETIMEDOUT upstream").unwrap();
            f.flush().unwrap();
        }

        let mut saw_error = None;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        while tokio::time::Instant::now() < deadline {
            if let Ok(Ok(ev)) = tokio::time::timeout(Duration::from_millis(300), rx.recv()).await
                && ev.severity == Some(Severity::Error)
            {
                saw_error = Some(ev);
                break;
            }
        }

        let _ = stop_tx.send(true);
        let _ = handle.await;

        let err = saw_error.expect("expected live pushed error event");
        let detail = store.detail(err.seq).unwrap().unwrap();
        let trace = detail.output.expect("stack trace blob must be attached");
        assert!(trace.content.contains("at charge (/app/pay.js:42:9)"));
        assert!(trace.content.contains("ETIMEDOUT upstream"));

        let all = store.query(&QueryFilter::default()).unwrap();
        assert!(all.len() >= 2);
    }

    #[tokio::test]
    async fn unified_project_log_watcher_caps_64_logs_and_captures_dynamic_creation() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        for i in 0..64 {
            std::fs::write(
                root.join(format!("svc_{i:02}.log")),
                format!("ERROR boot_{i}\n"),
            )
            .unwrap();
        }
        let discovered = discover_project_logs_detailed(&root, MAX_DISCOVER_FILES);
        assert_eq!(discovered.len(), MAX_DISCOVER_FILES);

        // Also test dynamic creation inside an initially empty project.
        let tmp2 = tempfile::tempdir().unwrap();
        let root2 = tmp2.path().canonicalize().unwrap();
        let store = Store::ephemeral().unwrap();
        let mut rx = store.subscribe();
        let (stop_tx, stop_rx) = watch::channel(false);

        let (init_cnt, handle) = spawn_project_log_watcher_with_role(
            root2.clone(),
            Some("proj_dyn".into()),
            true,
            store.clone(),
            None,
            stop_rx,
        )
        .unwrap();
        assert_eq!(init_cnt, 0);

        // Create inside the 200ms debounce cooldown (<50ms after startup) to prove
        // the trailing-edge rescan timer discovers and drains newly created logs!
        tokio::time::sleep(Duration::from_millis(20)).await;
        std::fs::create_dir_all(root2.join("logs")).unwrap();
        std::fs::write(root2.join("logs/dev.log"), "ERROR freshly created log\n").unwrap();

        let mut saw = false;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        while tokio::time::Instant::now() < deadline {
            if let Ok(Ok(ev)) = tokio::time::timeout(Duration::from_millis(300), rx.recv()).await
                && ev.source_name == "dev.log"
                && ev.summary.contains("freshly created log")
            {
                saw = true;
                break;
            }
        }
        let _ = stop_tx.send(true);
        let _ = handle.await;
        assert!(saw, "expected dynamically created logs/dev.log event");
    }

    #[tokio::test]
    async fn project_log_watcher_over_16_files_never_replays_history_on_churn() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        // Create 17 `.log` files with 3 pre-existing lines each (ordered oldest svc_00 -> newest svc_16).
        for i in 0..17 {
            let p = root.join(format!("svc_{i:02}.log"));
            std::fs::write(
                &p,
                format!("ERROR svc_{i:02} old_0\nERROR svc_{i:02} old_1\nERROR svc_{i:02} old_2\n"),
            )
            .unwrap();
            let ts = filetime_unix(1_700_000_000 + i as i64 * 10);
            set_mtime(&p, ts);
        }

        let store = Store::ephemeral().unwrap();
        let (stop_tx, stop_rx) = watch::channel(false);
        let (init_cnt, handle) = spawn_project_log_watcher_with_role(
            root.clone(),
            Some("proj_17".into()),
            false,
            store.clone(),
            None,
            stop_rx,
        )
        .unwrap();
        assert_eq!(init_cnt, MAX_DISCOVER_FILES);
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(store.query(&QueryFilter::default()).unwrap().is_empty());

        // Append 1 live line to unwatched #17 (`svc_00.log`) + 1 live line to watched `svc_01.log`
        // (triggering rescan promotion of `svc_00.log` and eviction of `svc_02.log`).
        {
            let mut f = std::fs::OpenOptions::new()
                .append(true)
                .open(root.join("svc_00.log"))
                .unwrap();
            writeln!(f, "ERROR svc_00 live_1").unwrap();
        }
        {
            let mut f = std::fs::OpenOptions::new()
                .append(true)
                .open(root.join("svc_01.log"))
                .unwrap();
            writeln!(f, "ERROR svc_01 live_1").unwrap();
        }
        tokio::time::sleep(Duration::from_millis(450)).await;

        // Now append 1 live line to evicted `svc_02.log` + 1 live line to `svc_03.log`.
        {
            let mut f = std::fs::OpenOptions::new()
                .append(true)
                .open(root.join("svc_02.log"))
                .unwrap();
            writeln!(f, "ERROR svc_02 live_1").unwrap();
        }
        {
            let mut f = std::fs::OpenOptions::new()
                .append(true)
                .open(root.join("svc_03.log"))
                .unwrap();
            writeln!(f, "ERROR svc_03 live_1").unwrap();
        }
        tokio::time::sleep(Duration::from_millis(450)).await;

        let _ = stop_tx.send(true);
        let _ = handle.await;

        let events = store.query(&QueryFilter::default()).unwrap();
        let summaries: Vec<&str> = events.iter().map(|e| e.summary.as_str()).collect();
        assert_eq!(
            events.len(),
            4,
            "must capture ONLY the 4 live lines with zero historical byte-0 replay: {summaries:?}"
        );
        assert!(
            summaries.iter().all(|s| !s.contains("old_")),
            "historical pre-startup lines must never replay: {summaries:?}"
        );
    }

    #[test]
    fn project_log_discovery_skips_broad_roots_and_apple_media_bundles() {
        #[cfg(unix)]
        {
            assert!(discover_project_logs_detailed(Path::new("/"), MAX_DISCOVER_FILES).is_empty());
            assert!(
                discover_project_logs_detailed(Path::new("/tmp"), MAX_DISCOVER_FILES).is_empty()
            );
        }
        if let Ok(home) = platform::home_dir() {
            assert!(discover_project_logs_detailed(&home, MAX_DISCOVER_FILES).is_empty());
        }

        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        std::fs::create_dir_all(root.join("logs")).unwrap();
        std::fs::write(root.join("logs/api.log"), "INFO ready\n").unwrap();
        for bundle in [
            "Music Library.musiclibrary",
            "Photos Library.photoslibrary",
            "TV Library.tvlibrary",
            "TellTail.app",
            "Demo.xcodeproj",
            "Pods",
            "DerivedData",
            "coverage",
        ] {
            let bdir = root.join(bundle);
            std::fs::create_dir_all(&bdir).unwrap();
            std::fs::write(bdir.join("internal.log"), "ERROR should not crawl\n").unwrap();
        }
        // Child git repo inside a non-git workspace root must not be crawled across `.git` boundaries.
        let child_repo = root.join("child-repo");
        std::fs::create_dir_all(child_repo.join(".git")).unwrap();
        std::fs::write(child_repo.join("child.log"), "ERROR child repo log\n").unwrap();

        let found = discover_project_logs_detailed(&root, MAX_DISCOVER_FILES);
        let paths: Vec<PathBuf> = found.into_iter().map(|(p, _, _)| p).collect();
        assert_eq!(paths, vec![root.join("logs/api.log")]);
    }

    #[test]
    fn bfs_discovery_finds_all_shallow_app_logs_despite_deep_noise_exceeding_dir_cap() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        std::fs::create_dir_all(root.join(".git")).unwrap();

        // 20 depth-1 noise folders × 60 depth-2 subdirs = 1,200 dirs (> MAX_DISCOVER_WALK_DIRS = 512)
        for k in 0..20 {
            let base = root.join(format!("noise_{k:02}"));
            for i in 0..60 {
                std::fs::create_dir_all(base.join(format!("sub_{i:02}"))).unwrap();
            }
        }
        let mut expected = Vec::new();
        for k in 0..10 {
            let app_dir = root.join(format!("app_{k:02}"));
            std::fs::create_dir_all(&app_dir).unwrap();
            let log_path = app_dir.join("api.log");
            std::fs::write(&log_path, format!("ERROR app_{k:02}\n")).unwrap();
            expected.push(log_path);
        }

        let found = discover_project_logs_detailed(&root, MAX_DISCOVER_FILES);
        let found_set: HashSet<PathBuf> = found.into_iter().map(|(p, _, _)| p).collect();
        for path in expected {
            assert!(
                found_set.contains(&path),
                "BFS must discover depth-1 log {path:?} before deep noise exhausts MAX_DISCOVER_WALK_DIRS"
            );
        }
    }

    fn filetime_unix(secs: i64) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(secs.max(0) as u64)
    }

    fn set_mtime(path: &Path, t: SystemTime) {
        let f = std::fs::OpenOptions::new().write(true).open(path).unwrap();
        let _ = f.set_modified(t);
    }
}
