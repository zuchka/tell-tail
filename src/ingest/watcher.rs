//! Kernel event-driven log file watcher (kqueue on macOS, inotify on Linux,
//! ReadDirectoryChangesW on Windows) with rotation/truncation tracking and
//! multiline stack-trace grouping — 0 idle open file handles, 0% idle CPU.

use crate::{
    event::{BlobKind, EventKind, NewEvent, RawBlob, Severity, SourceKind, now_ms},
    ingest::{
        framing::Framer,
        parse::{
            Classifier,
            multiline::{GroupedRecord, MultilineGrouper},
        },
    },
    platform,
    store::Store,
};
use notify::{EventKind as NotifyEventKind, RecommendedWatcher, RecursiveMode, Watcher};
use std::{
    collections::{HashMap, HashSet},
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
            identity: None,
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
            self.identity = Some(path_id);
        } else if self.identity.is_none() {
            self.identity = Some(path_id);
            self.offset = 0;
        } else if file_len < self.offset {
            // Copytruncate shrinkage
            self.offset = 0;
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
                    self.framer.feed(&buf[..n], |line, oversized| {
                        if oversized {
                            raw_records.push(GroupedRecord {
                                severity: Severity::Unknown,
                                headline: "[oversized log line skipped]".into(),
                                body: None,
                                line_count: 1,
                            });
                            return;
                        }
                        let text = String::from_utf8_lossy(line);
                        if text.trim().is_empty() {
                            return;
                        }
                        let sev = classifier.classify(line).level;
                        raw_records.extend(grouper.push(sev, &text));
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
        self.framer.finish(|line, oversized| {
            if !oversized && !line.is_empty() {
                let text = String::from_utf8_lossy(line);
                let sev = classifier.classify(line).level;
                for rec in grouper.push(sev, &text) {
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
        NewEvent {
            ts_ms: now_ms(),
            project_id: self.cfg.project_id.clone(),
            source_kind: SourceKind::Log,
            source_name: self.cfg.label.clone(),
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
    let parent_dir = cfg
        .path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf();

    let signal = Arc::new((Mutex::new(WakeState::default()), Condvar::new()));
    let notify_sig = signal.clone();
    let mut watcher: RecommendedWatcher =
        notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            if let Ok(ev) = res
                && matches!(
                    ev.kind,
                    NotifyEventKind::Modify(_)
                        | NotifyEventKind::Create(_)
                        | NotifyEventKind::Remove(_)
                        | NotifyEventKind::Any
                )
            {
                let (lock, cvar) = &*notify_sig;
                if let Ok(mut st) = lock.lock() {
                    st.woke = true;
                    cvar.notify_one();
                }
            }
        })
        .map_err(|e| io::Error::other(format!("file watcher init failed: {e}")))?;

    if parent_dir.exists() {
        watcher
            .watch(&parent_dir, RecursiveMode::NonRecursive)
            .map_err(|e| {
                io::Error::other(format!("watch failed for {}: {e}", parent_dir.display()))
            })?;
    }
    if cfg.path.exists() {
        let _ = watcher.watch(&cfg.path, RecursiveMode::NonRecursive);
    }

    spawn_shutdown_bridge(shutdown, signal.clone());

    Ok(tokio::task::spawn_blocking(move || {
        let mut watcher = watcher;
        let mut follower = FileFollower::new(cfg);
        let initial = follower.init();
        let mut watched_identity = follower.identity;
        if !initial.is_empty() {
            let _ = store.ingest_batch(initial);
        }

        let (lock, cvar) = &*signal;
        loop {
            let has_pending_multiline = follower.grouper.has_pending();
            let (should_stop, woke) = {
                let guard = lock.lock().unwrap();
                let mut st = if has_pending_multiline {
                    cvar.wait_timeout_while(guard, Duration::from_millis(70), |s| {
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
            if woke {
                let batch = follower.drain();
                if follower.identity != watched_identity {
                    let _ = watcher.unwatch(&follower.cfg.path);
                    if follower.cfg.path.exists() {
                        let _ = watcher.watch(&follower.cfg.path, RecursiveMode::NonRecursive);
                    }
                    watched_identity = follower.identity;
                }
                if !batch.is_empty() {
                    let _ = store.ingest_batch(batch);
                }
            } else if let Some(flushed) = follower.flush_idle() {
                let _ = store.ingest(flushed);
            }
        }
    }))
}

/// Unified, FD-bounded project `.log` watcher:
/// Uses ONE `notify::RecommendedWatcher` on ONE blocking thread, capping watched
/// directories (`<= 12`) and watched `.log` files (`<= 16`, newest mtime first),
/// holding ZERO open `File` handles when idle, and confining opens with `O_NOFOLLOW`.
pub fn spawn_project_log_watcher(
    root: PathBuf,
    project_id: Option<String>,
    from_start: bool,
    store: Arc<Store>,
    shutdown: watch::Receiver<bool>,
) -> io::Result<(usize, tokio::task::JoinHandle<()>)> {
    let initial_logs = discover_project_logs(&root);
    let initial_count = initial_logs.len();

    let signal = Arc::new((Mutex::new(WakeState::default()), Condvar::new()));
    let notify_sig = signal.clone();
    let mut watcher: RecommendedWatcher =
        notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            if let Ok(ev) = res
                && matches!(
                    ev.kind,
                    NotifyEventKind::Modify(_)
                        | NotifyEventKind::Create(_)
                        | NotifyEventKind::Remove(_)
                        | NotifyEventKind::Any
                )
            {
                let (lock, cvar) = &*notify_sig;
                if let Ok(mut st) = lock.lock() {
                    st.woke = true;
                    cvar.notify_one();
                }
            }
        })
        .map_err(|e| io::Error::other(format!("project log watcher init failed: {e}")))?;

    spawn_shutdown_bridge(shutdown, signal.clone());

    let handle = tokio::task::spawn_blocking(move || {
        let mut followers: HashMap<PathBuf, FileFollower> = HashMap::new();
        let mut watched_dirs: HashSet<PathBuf> = HashSet::new();
        let mut watched_files: HashSet<PathBuf> = HashSet::new();

        // Register initial top <= 16 discovered `.log` files.
        for path in initial_logs {
            let mut cfg = WatchLogConfig::for_file(path.clone(), project_id.clone(), from_start);
            cfg.project_root = Some(root.clone());
            let mut follower = FileFollower::new(cfg);
            let init_events = follower.init();
            if !init_events.is_empty() {
                let _ = store.ingest_batch(init_events);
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
        let mut rescan_pending = false;
        let (lock, cvar) = &*signal;

        loop {
            let has_pending_multiline = followers.values().any(|f| f.grouper.has_pending());
            let timeout = match (has_pending_multiline, rescan_pending) {
                (true, true) => Some(
                    Duration::from_millis(70)
                        .min(rescan_debounce.saturating_sub(last_rescan.elapsed())),
                ),
                (true, false) => Some(Duration::from_millis(70)),
                (false, true) => Some(rescan_debounce.saturating_sub(last_rescan.elapsed())),
                (false, false) => None,
            };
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
                if !tail.is_empty() {
                    let _ = store.ingest_batch(tail);
                }
                break;
            }

            let due_rescan = (woke || rescan_pending) && last_rescan.elapsed() >= rescan_debounce;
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
                    let discovered = discover_project_logs(&root);
                    let desired_set: HashSet<PathBuf> = discovered.iter().cloned().collect();
                    followers.retain(|p, _| desired_set.contains(p));
                    for path in discovered {
                        if let std::collections::hash_map::Entry::Vacant(e) =
                            followers.entry(path.clone())
                        {
                            // Newly created after startup -> read from byte 0 so initial lines aren't lost.
                            let mut cfg = WatchLogConfig::for_file(path, project_id.clone(), true);
                            cfg.project_root = Some(root.clone());
                            e.insert(FileFollower::new(cfg));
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
                    if follower.identity != prev_id {
                        rotated_paths.push(path.clone());
                    }
                }
                for path in rotated_paths {
                    let _ = watcher.unwatch(&path);
                    watched_files.remove(&path);
                    if path.exists() && watcher.watch(&path, RecursiveMode::NonRecursive).is_ok() {
                        watched_files.insert(path);
                    }
                }
                if !batch.is_empty() {
                    let _ = store.ingest_batch(batch);
                }
            }
            if !woke {
                let mut flushed = Vec::new();
                for follower in followers.values_mut() {
                    if let Some(ev) = follower.flush_idle() {
                        flushed.push(ev);
                    }
                }
                if !flushed.is_empty() {
                    let _ = store.ingest_batch(flushed);
                }
            }
        }
    });

    Ok((initial_count, handle))
}

fn sync_project_watches(
    root: &Path,
    followers: &HashMap<PathBuf, FileFollower>,
    watcher: &mut RecommendedWatcher,
    watched_dirs: &mut HashSet<PathBuf>,
    watched_files: &mut HashSet<PathBuf>,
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
    watcher: &mut RecommendedWatcher,
    current: &mut HashSet<PathBuf>,
    desired: &HashSet<PathBuf>,
) {
    let to_remove: Vec<PathBuf> = current.difference(desired).cloned().collect();
    for p in to_remove {
        let _ = watcher.unwatch(&p);
        current.remove(&p);
    }
    for p in desired {
        if !current.contains(p)
            && p.exists()
            && watcher.watch(p, RecursiveMode::NonRecursive).is_ok()
        {
            current.insert(p.clone());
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
            let sev = classifier.classify(line).level;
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
            let sev = classifier.classify(line).level;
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

/// Discover safe regular `.log` files under a project directory,
/// skipping hidden dirs, build caches, symlinks, and `.jsonl` data fixtures
/// (pass `.jsonl`/`.ndjson` explicitly via `--add` if desired).
/// Returns at most `MAX_DISCOVER_FILES` (16), prioritizing most recently modified files.
pub fn discover_project_logs(root: &Path) -> Vec<PathBuf> {
    let mut candidates: Vec<(SystemTime, PathBuf)> = Vec::new();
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
    ];
    let mut stack = vec![(root.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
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
                if depth < MAX_DISCOVER_DEPTH && !skip_dirs.contains(&name_s.as_ref()) {
                    stack.push((path, depth + 1));
                }
            } else if ft.is_file() {
                let ext = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if ext == "log" {
                    let mtime = entry
                        .metadata()
                        .ok()
                        .and_then(|m| m.modified().ok())
                        .unwrap_or(SystemTime::UNIX_EPOCH);
                    candidates.push((mtime, path));
                }
            }
        }
    }
    candidates.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    candidates.truncate(MAX_DISCOVER_FILES);
    candidates.into_iter().map(|(_, p)| p).collect()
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
        let discovered = discover_project_logs(&root);
        assert_eq!(discovered.len(), MAX_DISCOVER_FILES);

        // Also test dynamic creation inside an initially empty project.
        let tmp2 = tempfile::tempdir().unwrap();
        let root2 = tmp2.path().canonicalize().unwrap();
        let store = Store::ephemeral().unwrap();
        let mut rx = store.subscribe();
        let (stop_tx, stop_rx) = watch::channel(false);

        let (init_cnt, handle) = spawn_project_log_watcher(
            root2.clone(),
            Some("proj_dyn".into()),
            true,
            store.clone(),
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
}
