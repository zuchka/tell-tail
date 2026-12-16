//! Zero-mutation, FD-bounded passive session parsers for Codex (CLI & Desktop),
//! Claude Code CLI & Claude Desktop Code (including nested subagents),
//! Antigravity (Desktop 2.0, IDE & `agy` CLI), Cursor IDE, OpenCode, Hermes, and Pi.
//!
//! Key guarantees:
//! - NEVER calls `RecursiveMode::Recursive` on `macos_kqueue` (prevents `EMFILE`
//!   FD exhaustion when `~/.codex/sessions`, `~/.claude/projects`, or `~/.pi/agent/sessions`
//!   has hundreds of historical files under macOS's default `ulimit -n 256`).
//! - Allocates `RecommendedWatcher` lazily (`0` FDs when all watched roots are absent)
//!   and multiplexes all JSONL session parsers onto ONE shared watcher with fair
//!   per-source floors and a hard global FD ceiling.
//! - Holds ZERO open `File` descriptors when idle (open -> seek -> drain -> close).
//! - Persists `(dev, ino, offset)` checkpoints in SQLite so restarts never
//!   duplicate history, while priming `session_meta`/`cwd` from file headers.
//! - Runs filesystem walks on a dedicated blocking thread, never stalling Tokio.

pub mod antigravity;
pub mod claude;
pub mod codex;
pub mod cursor;
pub mod cursor_vscdb;
pub mod hermes;
pub mod opencode;
pub mod pi;
pub(crate) mod sqlite_watch;

use crate::{
    event::NewEvent,
    ingest::{framing::Framer, fs_watch::NonRecursiveWatcher},
    platform,
    store::{SessionCheckpoint, Store},
};
use std::{
    collections::{HashMap, HashSet},
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex},
    time::{Duration, SystemTime},
};
use time::format_description::well_known::Rfc3339;
use tokio::sync::watch;

const MAX_JSONL_LINE_BYTES: usize = 4 * 1024 * 1024;
const READ_BUF: usize = 64 * 1024;
const PRIME_HEAD_BYTES: u64 = 64 * 1024;
const PRIME_TAIL_BYTES: u64 = 2 * 1024 * 1024;
/// Only track session files modified within the last 24h (enforced on EVERY scan,
/// never bypassed on periodic ticks).
const RECENT_FILE_WINDOW: Duration = Duration::from_secs(24 * 3600);
/// Default per-watcher FD ceilings sized so Codex + Claude + Antigravity + Cursor + Pi
/// (plus macOS `notify` kqueue FDs and project `.log` discovery) all coexist
/// comfortably under stock macOS `ulimit -n 256`.
pub const DEFAULT_MAX_WATCHED_FILES: usize = 12;
pub const DEFAULT_MAX_WATCHED_DIRS: usize = 10;
/// Global FD ceilings for the shared multiplexed JSONL session watcher across all
/// file-based coding-agent parsers (Codex, Claude, Antigravity, Cursor transcripts, Pi).
pub const DEFAULT_MULTIPLEXED_MAX_FILES: usize = 44;
pub const DEFAULT_MULTIPLEXED_MAX_DIRS: usize = 36;

#[derive(Clone, Copy, Debug)]
pub struct SessionWatchLimits {
    pub max_watched_files: usize,
    pub max_watched_dirs: usize,
}

impl Default for SessionWatchLimits {
    fn default() -> Self {
        Self {
            max_watched_files: DEFAULT_MAX_WATCHED_FILES,
            max_watched_dirs: DEFAULT_MAX_WATCHED_DIRS,
        }
    }
}

impl SessionWatchLimits {
    pub const fn multiplexed_default() -> Self {
        Self {
            max_watched_files: DEFAULT_MULTIPLEXED_MAX_FILES,
            max_watched_dirs: DEFAULT_MULTIPLEXED_MAX_DIRS,
        }
    }
}

/// One passive JSONL session source registered on a multiplexed watcher.
pub struct SessionSource {
    pub roots: Vec<PathBuf>,
    pub parser: Box<dyn SessionParser>,
    pub limits: SessionWatchLimits,
}

impl SessionSource {
    pub fn new<P: SessionParser>(
        roots: Vec<PathBuf>,
        parser: P,
        limits: SessionWatchLimits,
    ) -> Self {
        Self {
            roots,
            parser: Box::new(parser),
            limits,
        }
    }
}

pub trait SessionParser: Send + 'static {
    fn is_session_file(&self, path: &Path) -> bool;
    fn parse_line(&mut self, file: &Path, line: &[u8]) -> Vec<NewEvent>;

    /// Return `false` to skip recursing into noisy or irrelevant subdirectories
    /// (e.g. Antigravity `steps/` / `chunks/` or Cursor `mcps/` / `terminals/`).
    fn should_descend(&self, _dir: &Path, _depth: usize) -> bool {
        true
    }

    /// Optional pre-truncation filter over recent candidate files (e.g. preferring
    /// `transcript_full.jsonl` over sibling `transcript.jsonl` to prevent duplicates).
    fn select_active_files(
        &self,
        candidates: Vec<(SystemTime, PathBuf)>,
    ) -> Vec<(SystemTime, PathBuf)> {
        candidates
    }

    /// Prime parser metadata (e.g. `session_meta` / `cwd`) when resuming a file
    /// from a persisted byte offset without emitting historical events.
    fn prime_line(&mut self, file: &Path, line: &[u8]) {
        let _ = self.parse_line(file, line);
    }

    /// Return `true` if resuming from a persisted checkpoint requires re-reading
    /// the file header (e.g. `parentSession`, `header.timestamp`, `model_change`)
    /// lazily right before draining newly appended bytes, even when `cwd` was saved.
    fn needs_head_prime_on_resume(&self) -> bool {
        false
    }

    /// Return `true` if this parser keeps cross-line in-flight turn state (such as a
    /// positional FIFO queue) that must be rebuilt from the trailing bytes before
    /// `offset` when resuming a checkpointed file after restart.
    fn needs_tail_prime(&self) -> bool {
        false
    }

    /// Replay a historical line from the trailing window before a resumed byte offset
    /// purely to rebuild in-flight turn state without emitting historical events.
    fn prime_tail_line(&mut self, _file: &Path, _line: &[u8]) {}

    /// Restore persisted `(session_id, cwd)` from SQLite checkpoints so restarts
    /// never lose project scoping even when `cwd` appeared deep inside the rollout.
    fn restore_meta(&mut self, _file: &Path, _session_id: Option<String>, _cwd: Option<String>) {}

    /// Export current `(session_id, cwd)` to persist alongside the byte offset.
    fn current_meta(&self, _file: &Path) -> (Option<String>, Option<String>) {
        (None, None)
    }

    /// Drop cached per-file state when a session file ages out of the active set.
    fn evict(&mut self, _file: &Path) {}
}

struct TrackedState {
    offset: u64,
    identity: (u64, u64),
    framer: Framer,
    primed: bool,
    head_primed: bool,
    tail_primed: bool,
}

struct SourceRuntime {
    roots: Vec<PathBuf>,
    parser: Box<dyn SessionParser>,
    limits: SessionWatchLimits,
    tracked: HashMap<PathBuf, TrackedState>,
}

#[derive(Default)]
struct WakeState {
    woke: bool,
    stopped: bool,
}

pub fn parse_rfc3339_ms(s: &str) -> Option<i64> {
    let dt = time::OffsetDateTime::parse(s.trim(), &Rfc3339).ok()?;
    Some((dt.unix_timestamp_nanos() / 1_000_000) as i64)
}

/// Spawn ONE shared lazy `kqueue`/`inotify` watcher multiplexed across multiple JSONL
/// session sources (e.g. Codex, Claude, Antigravity, Cursor transcripts, Pi).
///
/// Allocates zero OS watcher FDs while all configured roots are absent, enforces each
/// source's per-source cap first, and then applies `global_limits` via fair round-robin
/// across active sources so a burst in one agent can never starve another.
pub fn spawn_multiplexed_session_watcher(
    sources: Vec<SessionSource>,
    global_limits: SessionWatchLimits,
    store: Arc<Store>,
    mut shutdown: watch::Receiver<bool>,
) -> io::Result<tokio::task::JoinHandle<()>> {
    // Condvar + Mutex wake/stop pair: guaranteed non-blocking shutdown even under
    // arbitrary filesystem notify bursts (never fills or drops a stop signal!).
    let signal = Arc::new((Mutex::new(WakeState::default()), Condvar::new()));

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

    // Bridge async shutdown signal into the blocking watcher thread immediately,
    // and guarantee wake even if the async runtime drops/cancels the bridge task.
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

    let mut runtimes: Vec<SourceRuntime> = sources
        .into_iter()
        .map(|s| SourceRuntime {
            roots: s.roots,
            parser: s.parser,
            limits: s.limits,
            tracked: HashMap::new(),
        })
        .collect();

    Ok(tokio::task::spawn_blocking(move || {
        let mut watcher: Option<NonRecursiveWatcher> = None;
        let mut watched_files: HashMap<PathBuf, (u64, u64)> = HashMap::new();
        let mut watched_dirs: HashMap<PathBuf, (u64, u64)> = HashMap::new();

        scan_and_drain_sources(
            &mut runtimes,
            global_limits,
            &signal,
            &mut watcher,
            &mut watched_files,
            &mut watched_dirs,
            &store,
        );

        let (lock, cvar) = &*signal;
        loop {
            let should_stop = {
                let guard = lock.lock().unwrap();
                let (mut st, _) = cvar
                    .wait_timeout_while(guard, Duration::from_secs(5), |s| {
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
            scan_and_drain_sources(
                &mut runtimes,
                global_limits,
                &signal,
                &mut watcher,
                &mut watched_files,
                &mut watched_dirs,
                &store,
            );
        }
    }))
}

fn create_lazy_watcher(signal: &Arc<(Mutex<WakeState>, Condvar)>) -> Option<NonRecursiveWatcher> {
    let notify_sig = signal.clone();
    NonRecursiveWatcher::new(move || {
        let (lock, cvar) = &*notify_sig;
        if let Ok(mut st) = lock.lock() {
            st.woke = true;
            cvar.notify_one();
        }
    })
    .ok()
}

/// Fair round-robin selection across active sources up to `global_cap`.
/// Within each round, sources with newer candidate items are visited first so
/// recency breaks ties cleanly while no single high-volume source can starve others.
fn select_fair_files(
    per_source: Vec<Vec<(SystemTime, PathBuf)>>,
    global_cap: usize,
) -> Vec<Vec<PathBuf>> {
    let n = per_source.len();
    let mut selected: Vec<Vec<PathBuf>> = vec![Vec::new(); n];
    if global_cap == 0 || n == 0 {
        return selected;
    }
    let mut total = 0usize;
    let max_rounds = per_source.iter().map(Vec::len).max().unwrap_or(0);
    for round in 0..max_rounds {
        if total >= global_cap {
            break;
        }
        let mut order: Vec<(SystemTime, usize)> = per_source
            .iter()
            .enumerate()
            .filter_map(|(idx, items)| items.get(round).map(|(ts, _)| (*ts, idx)))
            .collect();
        order.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        for (_, idx) in order {
            if total >= global_cap {
                break;
            }
            selected[idx].push(per_source[idx][round].1.clone());
            total += 1;
        }
    }
    selected
}

fn select_fair_dirs(per_source: Vec<Vec<PathBuf>>, global_cap: usize) -> HashSet<PathBuf> {
    let mut desired = HashSet::new();
    if global_cap == 0 {
        return desired;
    }
    let max_rounds = per_source.iter().map(Vec::len).max().unwrap_or(0);
    for round in 0..max_rounds {
        if desired.len() >= global_cap {
            break;
        }
        for items in &per_source {
            if desired.len() >= global_cap {
                break;
            }
            if let Some(dir) = items.get(round) {
                desired.insert(dir.clone());
            }
        }
    }
    desired
}

fn scan_and_drain_sources(
    runtimes: &mut [SourceRuntime],
    global_limits: SessionWatchLimits,
    signal: &Arc<(Mutex<WakeState>, Condvar)>,
    watcher: &mut Option<NonRecursiveWatcher>,
    watched_files: &mut HashMap<PathBuf, (u64, u64)>,
    watched_dirs: &mut HashMap<PathBuf, (u64, u64)>,
    store: &Store,
) {
    let now = SystemTime::now();
    let mut per_source_candidates: Vec<Vec<(SystemTime, PathBuf)>> =
        Vec::with_capacity(runtimes.len());
    let mut per_source_roots: Vec<Vec<PathBuf>> = Vec::with_capacity(runtimes.len());
    let mut per_source_recent_dirs: Vec<Vec<(SystemTime, PathBuf)>> =
        Vec::with_capacity(runtimes.len());

    for src in runtimes.iter() {
        if signal.0.lock().is_ok_and(|s| s.stopped) {
            return;
        }
        let mut candidates: Vec<(SystemTime, PathBuf)> = Vec::new();
        let mut recent_dirs: Vec<(SystemTime, PathBuf)> = Vec::new();
        let mut existing_roots: Vec<PathBuf> = Vec::new();
        for root in &src.roots {
            if root.exists() {
                existing_roots.push(root.clone());
                collect_recent(
                    root,
                    0,
                    now,
                    &*src.parser,
                    &mut candidates,
                    &mut recent_dirs,
                );
            }
        }
        // Allow parser-specific deduplication (e.g. preferring `transcript_full.jsonl`
        // over sibling `transcript.jsonl`) before enforcing active file ceilings.
        candidates = src.parser.select_active_files(candidates);
        candidates.sort_by(|a, b| b.0.cmp(&a.0));
        candidates.truncate(src.limits.max_watched_files);
        recent_dirs.sort_by(|a, b| b.0.cmp(&a.0));

        per_source_candidates.push(candidates);
        per_source_roots.push(existing_roots);
        per_source_recent_dirs.push(recent_dirs);
    }

    let selected_files_per_source =
        select_fair_files(per_source_candidates, global_limits.max_watched_files);

    // Build per-source ordered desired directory lists (roots -> active parents -> recent dirs),
    // capped per source, then fairly merged up to `global_limits.max_watched_dirs`.
    let mut per_source_dirs: Vec<Vec<PathBuf>> = Vec::with_capacity(runtimes.len());
    for (idx, src) in runtimes.iter().enumerate() {
        let cap = src.limits.max_watched_dirs;
        let mut seen: HashSet<PathBuf> = HashSet::new();
        let mut ordered: Vec<PathBuf> = Vec::new();
        let mut push_dir = |d: PathBuf| {
            if ordered.len() < cap && seen.insert(d.clone()) {
                ordered.push(d);
            }
        };
        for root in &per_source_roots[idx] {
            push_dir(root.clone());
        }
        for file_path in &selected_files_per_source[idx] {
            if let Some(parent) = file_path.parent() {
                push_dir(parent.to_path_buf());
            }
        }
        for (_, dir_path) in &per_source_recent_dirs[idx] {
            push_dir(dir_path.clone());
        }
        per_source_dirs.push(ordered);
    }

    let desired_dirs = select_fair_dirs(per_source_dirs, global_limits.max_watched_dirs);
    let desired_files: HashSet<PathBuf> = selected_files_per_source
        .iter()
        .flatten()
        .cloned()
        .collect();

    if desired_dirs.is_empty() && desired_files.is_empty() {
        // Dormant: hold ZERO OS kqueue/inotify watcher FDs when no roots exist.
        if watcher.is_some() {
            *watcher = None;
            watched_dirs.clear();
            watched_files.clear();
        }
    } else {
        if watcher.is_none() {
            *watcher = create_lazy_watcher(signal);
        }
        if let Some(w) = watcher.as_mut() {
            sync_watches(w, watched_dirs, &desired_dirs);
            sync_watches(w, watched_files, &desired_files);
        }
    }

    // Evict aged-out files and drain active files per source.
    for (src, active_files) in runtimes.iter_mut().zip(selected_files_per_source) {
        let active_set: HashSet<&PathBuf> = active_files.iter().collect();
        let aged_out: Vec<PathBuf> = src
            .tracked
            .keys()
            .filter(|p| !active_set.contains(p))
            .cloned()
            .collect();
        for p in aged_out {
            src.tracked.remove(&p);
            src.parser.evict(&p);
        }
        for path in active_files {
            if signal.0.lock().is_ok_and(|s| s.stopped) {
                return;
            }
            drain_one_file(&path, &mut *src.parser, &mut src.tracked, store);
        }
    }
}

fn sync_watches(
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

fn drain_one_file(
    path: &Path,
    parser: &mut dyn SessionParser,
    tracked: &mut HashMap<PathBuf, TrackedState>,
    store: &Store,
) {
    let Ok(meta) = std::fs::metadata(path) else {
        return;
    };
    let identity = platform::file_identity(&meta);
    let file_len = meta.len();

    // Initialize state (restoring persisted SQLite checkpoint + metadata if inode matches).
    let state = tracked.entry(path.to_path_buf()).or_insert_with(|| {
        let loaded = store
            .load_checkpoint(path)
            .ok()
            .flatten()
            .filter(|cp| (cp.dev, cp.ino) == identity && cp.offset <= file_len);
        let resumed_offset = loaded.as_ref().map(|cp| cp.offset).unwrap_or(0);
        let mut has_saved_cwd = false;
        if let Some(cp) = loaded {
            has_saved_cwd = cp.cwd.is_some();
            parser.restore_meta(path, cp.session_id, cp.cwd);
        }
        TrackedState {
            offset: resumed_offset,
            identity,
            framer: Framer::new(MAX_JSONL_LINE_BYTES),
            primed: resumed_offset == 0 || has_saved_cwd,
            head_primed: resumed_offset == 0 || !parser.needs_head_prime_on_resume(),
            tail_primed: resumed_offset == 0 || !parser.needs_tail_prime(),
        }
    });

    // Handle inode rotation or copytruncate shrinkage.
    if state.identity != identity || file_len < state.offset {
        parser.evict(path);
        state.identity = identity;
        state.offset = 0;
        state.framer.clear();
        state.primed = true;
        state.head_primed = true;
        state.tail_primed = true;
    }

    // Fast path: nothing new to read (0 file opens!).
    if file_len == state.offset && state.primed {
        return;
    }

    let Ok(mut file) = platform::open_regular(path) else {
        return;
    };

    // If resuming mid-file after restart, prime parser metadata from the head of
    // the file without re-emitting historical events. When `needs_head_prime_on_resume`
    // is set, also run lazily right before draining newly appended bytes even if `cwd`
    // was restored from SQLite (so `parentSession`, `header.timestamp`, `model`, etc. load).
    if (!state.primed || (!state.head_primed && file_len > state.offset)) && state.offset > 0 {
        let mut head = Vec::new();
        if (&mut file)
            .take(PRIME_HEAD_BYTES.min(state.offset))
            .read_to_end(&mut head)
            .is_ok()
        {
            for line in head.split(|&b| b == b'\n').take(16) {
                let line = line.strip_suffix(b"\r").unwrap_or(line);
                if !line.is_empty() {
                    parser.prime_line(path, line);
                }
            }
        }
        state.primed = true;
        state.head_primed = true;
    }

    if file_len == state.offset {
        return;
    }

    // Lazily rebuild cross-line in-flight turn state (e.g. Antigravity FIFO queue)
    // right before draining newly appended bytes after a restart or eviction.
    if !state.tail_primed && state.offset > 0 {
        let start = state.offset.saturating_sub(PRIME_TAIL_BYTES);
        let to_read = state.offset - start;
        if file.seek(SeekFrom::Start(start)).is_ok() {
            let mut tail = Vec::new();
            if (&mut file).take(to_read).read_to_end(&mut tail).is_ok() {
                let slice = if start > 0 {
                    match tail.iter().position(|&b| b == b'\n') {
                        Some(pos) => &tail[pos + 1..],
                        None => &[],
                    }
                } else {
                    tail.as_slice()
                };
                for line in slice.split(|&b| b == b'\n') {
                    let line = line.strip_suffix(b"\r").unwrap_or(line);
                    if !line.is_empty() {
                        parser.prime_tail_line(path, line);
                    }
                }
            }
        }
        state.tail_primed = true;
    }

    if file.seek(SeekFrom::Start(state.offset)).is_err() {
        return;
    }

    let mut batch = Vec::new();
    let mut buf = [0u8; READ_BUF];
    loop {
        match file.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                state.offset += n as u64;
                state.framer.feed(&buf[..n], |line, oversized| {
                    if !oversized && !line.is_empty() {
                        batch.extend(parser.parse_line(path, line));
                    }
                });
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    // File handle drops here immediately — 0 idle FDs held!
    drop(file);

    if !batch.is_empty() {
        let _ = store.ingest_batch(batch);
    }
    // Persist ONLY up to the last complete `\n`-terminated line so restarting
    // mid-write never skips over an incomplete line prefix!
    let safe_offset = state.offset.saturating_sub(state.framer.pending_bytes());
    let (session_id, cwd) = parser.current_meta(path);
    let _ = store.save_checkpoint(
        path,
        &SessionCheckpoint {
            dev: identity.0,
            ino: identity.1,
            offset: safe_offset,
            session_id,
            cwd,
        },
    );
}

fn collect_recent(
    dir: &Path,
    depth: usize,
    now: SystemTime,
    parser: &dyn SessionParser,
    files_out: &mut Vec<(SystemTime, PathBuf)>,
    dirs_out: &mut Vec<(SystemTime, PathBuf)>,
) {
    if depth > 6 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        let mtime = entry
            .metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .unwrap_or(SystemTime::UNIX_EPOCH);
        if ft.is_dir() {
            if !parser.should_descend(&path, depth) {
                continue;
            }
            if now.duration_since(mtime).unwrap_or_default() <= RECENT_FILE_WINDOW || depth <= 2 {
                dirs_out.push((mtime, path.clone()));
            }
            collect_recent(&path, depth + 1, now, parser, files_out, dirs_out);
        } else if ft.is_file()
            && parser.is_session_file(&path)
            && now.duration_since(mtime).unwrap_or_default() <= RECENT_FILE_WINDOW
        {
            files_out.push((mtime, path));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct PruningTestParser;

    impl SessionParser for PruningTestParser {
        fn is_session_file(&self, path: &Path) -> bool {
            matches!(
                path.file_name().and_then(|n| n.to_str()),
                Some("transcript_full.jsonl" | "transcript.jsonl")
            )
        }

        fn should_descend(&self, dir: &Path, _depth: usize) -> bool {
            !matches!(
                dir.file_name().and_then(|n| n.to_str()),
                Some("steps" | "chunks" | "scratch")
            )
        }

        fn select_active_files(
            &self,
            candidates: Vec<(SystemTime, PathBuf)>,
        ) -> Vec<(SystemTime, PathBuf)> {
            let full_parents: HashSet<PathBuf> = candidates
                .iter()
                .filter(|(_, p)| {
                    p.file_name().and_then(|n| n.to_str()) == Some("transcript_full.jsonl")
                })
                .filter_map(|(_, p)| p.parent().map(Path::to_path_buf))
                .collect();
            candidates
                .into_iter()
                .filter(|(_, p)| {
                    if p.file_name().and_then(|n| n.to_str()) == Some("transcript.jsonl") {
                        !p.parent()
                            .is_some_and(|parent| full_parents.contains(parent))
                    } else {
                        true
                    }
                })
                .collect()
        }

        fn parse_line(&mut self, _file: &Path, _line: &[u8]) -> Vec<NewEvent> {
            Vec::new()
        }
    }

    #[test]
    fn collect_recent_respects_should_descend_and_select_active_files() {
        let tmp = tempfile::tempdir().unwrap();
        let logs = tmp.path().join("conv-1/.system_generated/logs");
        let chunks = logs.join("chunks");
        let steps = tmp.path().join("conv-1/.system_generated/steps/1");
        std::fs::create_dir_all(&chunks).unwrap();
        std::fs::create_dir_all(&steps).unwrap();
        std::fs::write(logs.join("transcript.jsonl"), "{}\n").unwrap();
        std::fs::write(logs.join("transcript_full.jsonl"), "{}\n").unwrap();
        std::fs::write(chunks.join("transcript_full.jsonl"), "{}\n").unwrap();
        std::fs::write(steps.join("transcript.jsonl"), "{}\n").unwrap();

        let parser = PruningTestParser;
        let mut files = Vec::new();
        let mut dirs = Vec::new();
        collect_recent(
            tmp.path(),
            0,
            SystemTime::now(),
            &parser,
            &mut files,
            &mut dirs,
        );

        assert_eq!(files.len(), 2);
        let selected = parser.select_active_files(files);
        assert_eq!(selected.len(), 1);
        assert_eq!(
            selected[0].1.file_name().and_then(|n| n.to_str()),
            Some("transcript_full.jsonl")
        );
    }

    #[test]
    fn antigravity_mid_turn_restart_rebuilds_fifo_queue_and_captures_exit_failure() {
        use crate::event::{HostStatus, Verdict};
        use crate::ingest::sessions::antigravity::{AntigravityParser, AntigravitySurface};
        use crate::store::QueryFilter;
        use std::io::Write;

        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("my-repo");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        let main_rs = repo.join("src/main.rs");
        std::fs::create_dir_all(main_rs.parent().unwrap()).unwrap();
        std::fs::write(&main_rs, "fn main() {}\n").unwrap();

        let brain = tmp.path().join("antigravity/brain");
        let transcript = brain.join("conv-restart/.system_generated/logs/transcript_full.jsonl");
        std::fs::create_dir_all(transcript.parent().unwrap()).unwrap();

        let planner_line = serde_json::json!({
            "step_index": 1,
            "type": "PLANNER_RESPONSE",
            "created_at": "2026-12-09T09:00:00Z",
            "tool_calls": [
                { "name": "read_file", "args": { "Path": main_rs.display().to_string() } },
                { "name": "run_command", "args": { "CommandLine": "cargo test --lib" } }
            ]
        });
        std::fs::write(&transcript, format!("{planner_line}\n")).unwrap();

        let store = Store::ephemeral().unwrap();

        // Run 1: ingest PLANNER_RESPONSE and persist byte-offset checkpoint.
        {
            let mut parser =
                AntigravityParser::with_roots(vec![(AntigravitySurface::Desktop, brain.clone())]);
            let mut tracked = HashMap::new();
            drain_one_file(&transcript, &mut parser, &mut tracked, &store);
        }

        let before = store.query(&QueryFilter::default()).unwrap();
        assert_eq!(before.len(), 2);
        assert!(before.iter().all(|e| e.verdict == Verdict::Running));

        // Append GENERIC outputs while daemon is stopped (simulating crash/restart mid-turn).
        {
            let mut f = std::fs::OpenOptions::new()
                .append(true)
                .open(&transcript)
                .unwrap();
            let g1 = serde_json::json!({
                "step_index": 2,
                "type": "GENERIC",
                "status": "DONE",
                "created_at": "2026-12-09T09:00:01Z",
                "content": "Created At: 2026-12-09T09:00:00Z\nCompleted At: 2026-12-09T09:00:01Z\nfn main() {}"
            });
            let g2 = serde_json::json!({
                "step_index": 3,
                "type": "GENERIC",
                "status": "DONE",
                "created_at": "2026-12-09T09:00:03Z",
                "content": "Created At: 2026-12-09T09:00:01Z\nCompleted At: 2026-12-09T09:00:03Z\nCommand exited with code 101.\n\nFAILED critical_test"
            });
            writeln!(f, "{g1}").unwrap();
            writeln!(f, "{g2}").unwrap();
        }

        // Run 2: completely fresh parser + fresh tracked map resuming from SQLite checkpoint.
        {
            let mut parser =
                AntigravityParser::with_roots(vec![(AntigravitySurface::Desktop, brain)]);
            let mut tracked = HashMap::new();
            drain_one_file(&transcript, &mut parser, &mut tracked, &store);
        }

        let after = store.query(&QueryFilter::default()).unwrap();
        assert_eq!(
            after.len(),
            2,
            "must update existing rows in place without duplicates"
        );
        let cmd = after
            .iter()
            .find(|e| e.tool_name.as_deref() == Some("run_command"))
            .unwrap();
        assert_eq!(cmd.verdict, Verdict::Failed);
        assert_eq!(cmd.host_status, Some(HostStatus::Completed));
        assert_eq!(cmd.exit_code, Some(101));
        assert_eq!(cmd.duration_ms, Some(2000));
        let detail = store.detail(cmd.seq).unwrap().unwrap();
        assert!(
            detail
                .output
                .unwrap()
                .content
                .contains("FAILED critical_test")
        );

        let rf = after
            .iter()
            .find(|e| e.tool_name.as_deref() == Some("read_file"))
            .unwrap();
        assert_eq!(rf.verdict, Verdict::Ok);
        assert_eq!(rf.host_status, Some(HostStatus::Completed));
    }

    #[test]
    fn antigravity_restart_mid_background_task_correlates_system_message_completion() {
        use crate::event::Verdict;
        use crate::ingest::sessions::antigravity::{AntigravityParser, AntigravitySurface};
        use std::io::Write;

        let tmp = tempfile::tempdir().unwrap();
        let brain = tmp.path().join("antigravity/brain");
        let transcript = brain.join("conv-bg-restart/.system_generated/logs/transcript_full.jsonl");
        std::fs::create_dir_all(transcript.parent().unwrap()).unwrap();

        let p_line = serde_json::json!({
            "step_index": 5,
            "type": "PLANNER_RESPONSE",
            "created_at": "2026-12-09T09:00:00Z",
            "tool_calls": [
                { "name": "run_command", "args": { "CommandLine": "cargo build --release" } }
            ]
        });
        let g_line = serde_json::json!({
            "step_index": 6,
            "type": "GENERIC",
            "status": "RUNNING",
            "created_at": "2026-12-09T09:00:01Z",
            "content": "Created At: 2026-12-09T09:00:00Z\nTool is running as a background task with task id: conv-bg-restart/task-6"
        });
        std::fs::write(&transcript, format!("{p_line}\n{g_line}\n")).unwrap();

        let store = Store::ephemeral().unwrap();
        {
            let mut parser =
                AntigravityParser::with_roots(vec![(AntigravitySurface::Desktop, brain.clone())]);
            let mut tracked = HashMap::new();
            drain_one_file(&transcript, &mut parser, &mut tracked, &store);
        }
        assert_eq!(
            store
                .find_by_call_id("ag:5:0")
                .unwrap()
                .unwrap()
                .event
                .verdict,
            Verdict::Running
        );

        // Append SYSTEM_MESSAGE while daemon is restarted.
        {
            let mut f = std::fs::OpenOptions::new()
                .append(true)
                .open(&transcript)
                .unwrap();
            let s_line = serde_json::json!({
                "step_index": 7,
                "type": "SYSTEM_MESSAGE",
                "status": "DONE",
                "created_at": "2026-12-09T09:00:41Z",
                "content": "<SYSTEM_MESSAGE>\n[Message] timestamp=2026-12-09T09:00:41Z sender=conv-bg-restart/task-6 priority=MESSAGE_PRIORITY_HIGH content=Task id \"conv-bg-restart/task-6\" finished with result:\nDuration: 40s\nCommand exited with code 101.\n\nerror[E0425]: cannot find value\n</SYSTEM_MESSAGE>"
            });
            writeln!(f, "{s_line}").unwrap();
        }

        // Fresh parser + tracked map after restart must rebuild bg_tasks and complete ag:5:0!
        {
            let mut parser =
                AntigravityParser::with_roots(vec![(AntigravitySurface::Desktop, brain)]);
            let mut tracked = HashMap::new();
            drain_one_file(&transcript, &mut parser, &mut tracked, &store);
        }

        let done = store.find_by_call_id("ag:5:0").unwrap().unwrap();
        assert_eq!(done.event.verdict, Verdict::Failed);
        assert_eq!(done.event.exit_code, Some(101));
        assert_eq!(done.event.duration_ms, Some(40_000));
        assert!(done.output.unwrap().content.contains("error[E0425]"));
    }

    #[test]
    fn pi_mid_turn_cold_restart_recovers_pending_call_metadata_and_fork_header() {
        use crate::event::{BlobKind, HostStatus, Verdict};
        use crate::ingest::sessions::pi::PiParser;
        use crate::store::QueryFilter;
        use std::io::Write;

        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("tell-tail");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        let session = tmp.path().join("2026-12-13T10-05-00-000Z_pi-fork.jsonl");

        let header = serde_json::json!({
            "type": "session",
            "version": 3,
            "id": "pi-fork",
            "timestamp": "2026-12-13T10:05:00.000Z",
            "cwd": repo.display().to_string(),
            "parentSession": "/old/source.jsonl"
        });
        let model = serde_json::json!({
            "type": "model_change",
            "id": "m1",
            "timestamp": "2026-12-13T10:05:00.010Z",
            "provider": "anthropic",
            "modelId": "claude-sonnet-4-6"
        });
        let assistant = serde_json::json!({
            "type": "message",
            "id": "a1",
            "timestamp": "2026-12-13T10:05:01.000Z",
            "message": {
                "role": "assistant",
                "timestamp": 1765620301000i64,
                "content": [
                    { "type": "toolCall", "id": "tc_e1", "name": "edit", "arguments": { "path": "src/main.rs", "edits": [{ "oldText": "a", "newText": "b" }] } }
                ]
            }
        });
        std::fs::write(&session, format!("{header}\n{model}\n{assistant}\n")).unwrap();

        let store = Store::ephemeral().unwrap();

        // Run 1: ingest Running edit call & persist SQLite checkpoint.
        {
            let mut parser = PiParser::new();
            let mut tracked = HashMap::new();
            drain_one_file(&session, &mut parser, &mut tracked, &store);
        }
        let running = store.find_by_call_id("tc_e1").unwrap().unwrap();
        assert_eq!(running.event.verdict, Verdict::Running);
        assert_eq!(running.input.as_ref().unwrap().kind, BlobKind::Diff);

        // Append toolResult while daemon is stopped (cold restart mid-turn!).
        {
            let mut f = std::fs::OpenOptions::new()
                .append(true)
                .open(&session)
                .unwrap();
            let res = serde_json::json!({
                "type": "message",
                "id": "r1",
                "timestamp": "2026-12-13T10:05:01.080Z",
                "message": {
                    "role": "toolResult",
                    "toolCallId": "tc_e1",
                    "toolName": "edit",
                    "content": [{ "type": "text", "text": "Successfully replaced 1 block(s) in src/main.rs." }],
                    "details": { "patch": "--- src/main.rs\n+++ src/main.rs\n@@ -10,1 +10,1 @@\n-a\n+b\n", "firstChangedLine": 10 },
                    "isError": false,
                    "durationMs": 22,
                    "timestamp": 1765620301080i64
                }
            });
            writeln!(f, "{res}").unwrap();
        }

        // Run 2: completely fresh PiParser + tracked map resuming from SQLite checkpoint.
        {
            let mut parser = PiParser::new();
            let mut tracked = HashMap::new();
            drain_one_file(&session, &mut parser, &mut tracked, &store);
        }

        let all = store.query(&QueryFilter::default()).unwrap();
        assert_eq!(
            all.len(),
            1,
            "must upsert existing edit row without duplicates"
        );
        let done = store.find_by_call_id("tc_e1").unwrap().unwrap();
        assert_eq!(done.event.verdict, Verdict::Ok);
        assert_eq!(done.event.host_status, Some(HostStatus::Completed));
        assert_eq!(done.event.duration_ms, Some(22));
        assert!(done.event.summary.contains("src/main.rs"));
        assert!(
            done.input
                .as_ref()
                .unwrap()
                .content
                .contains("@@ -10,1 +10,1 @@")
        );
        assert_eq!(
            done.event.metadata.as_ref().unwrap()["parent_session"],
            "/old/source.jsonl"
        );
        assert_eq!(
            done.event.metadata.as_ref().unwrap()["model"],
            "claude-sonnet-4-6"
        );
    }

    #[test]
    fn multiplexed_fair_selection_prevents_starvation_and_holds_zero_dormant_watchers() {
        let now = SystemTime::now();
        let src_flooded: Vec<(SystemTime, PathBuf)> = (0..12)
            .map(|i| {
                (
                    now - Duration::from_secs(i),
                    PathBuf::from(format!("/codex/f{i}.jsonl")),
                )
            })
            .collect();
        let src_small: Vec<(SystemTime, PathBuf)> = (0..2)
            .map(|i| {
                (
                    now - Duration::from_secs(100 + i),
                    PathBuf::from(format!("/pi/p{i}.jsonl")),
                )
            })
            .collect();

        // Even with a tight global cap of 6, the smaller source gets BOTH of its files!
        let picked = select_fair_files(vec![src_flooded, src_small], 6);
        assert_eq!(picked[0].len(), 4);
        assert_eq!(picked[1].len(), 2);

        // Dormant scan_and_drain_sources holds ZERO RecommendedWatcher when roots do not exist.
        let tmp = tempfile::tempdir().unwrap();
        let missing = tmp.path().join("does-not-exist");
        let store = Store::ephemeral().unwrap();
        let signal = Arc::new((Mutex::new(WakeState::default()), Condvar::new()));
        let mut runtimes = vec![SourceRuntime {
            roots: vec![missing.clone()],
            parser: Box::new(PruningTestParser),
            limits: SessionWatchLimits::default(),
            tracked: HashMap::new(),
        }];
        let mut watcher: Option<NonRecursiveWatcher> = None;
        let mut wf = HashMap::new();
        let mut wd = HashMap::new();

        scan_and_drain_sources(
            &mut runtimes,
            SessionWatchLimits::multiplexed_default(),
            &signal,
            &mut watcher,
            &mut wf,
            &mut wd,
            &store,
        );
        assert!(
            watcher.is_none(),
            "dormant multiplexed watcher must allocate zero OS kqueue/inotify FDs"
        );
        assert!(wf.is_empty());
        assert!(wd.is_empty());

        // Once the root appears, watcher activates lazily.
        std::fs::create_dir_all(&missing).unwrap();
        scan_and_drain_sources(
            &mut runtimes,
            SessionWatchLimits::multiplexed_default(),
            &signal,
            &mut watcher,
            &mut wf,
            &mut wd,
            &store,
        );
        assert!(watcher.is_some());
        assert!(wd.contains_key(&missing));
    }

    #[test]
    fn pi_deep_over_2mb_cold_restart_preserves_running_summary_and_inferred_cwd() {
        use crate::event::Verdict;
        use crate::ingest::sessions::pi::PiParser;
        use std::io::Write;

        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("deep-repo");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        let target_file = repo.join("src/main.rs");
        std::fs::create_dir_all(target_file.parent().unwrap()).unwrap();
        std::fs::write(&target_file, "fn main() {}\n").unwrap();

        let session = tmp.path().join("2026-12-13T10-00-00-000Z_deep.jsonl");
        let home_str = platform::home_dir().unwrap().display().to_string();

        {
            let mut f = std::fs::File::create(&session).unwrap();
            // Header cwd is `$HOME` (generic), so call scope/cwd is inferred from tool `path`.
            writeln!(
                f,
                "{}",
                serde_json::json!({
                    "type": "session",
                    "version": 3,
                    "id": "deep-s1",
                    "timestamp": "2026-12-13T10:00:00Z",
                    "cwd": home_str
                })
            )
            .unwrap();
            // 20 lines BEFORE the tool calls so they fall outside `prime_line`'s 16-line window!
            for i in 0..20 {
                writeln!(
                    f,
                    "{{\"type\":\"custom\",\"id\":\"pre{i}\",\"timestamp\":\"2026-12-13T10:00:00Z\",\"customType\":\"pad\",\"data\":\"ok\"}}"
                )
                .unwrap();
            }
            writeln!(
                f,
                "{}",
                serde_json::json!({
                    "type": "message",
                    "id": "a25",
                    "timestamp": "2026-12-13T10:00:01Z",
                    "message": {
                        "role": "assistant",
                        "timestamp": 1765620001000i64,
                        "content": [
                            { "type": "toolCall", "id": "tc_deep_bash", "name": "bash", "arguments": { "command": "cargo build --release --locked" } },
                            { "type": "toolCall", "id": "tc_deep_read", "name": "read", "arguments": { "path": target_file.display().to_string() } }
                        ]
                    }
                })
            )
            .unwrap();
            // > 2.2 MiB of intervening entries so both tool calls fall outside `PRIME_TAIL_BYTES`!
            let pad = "x".repeat(100_000);
            for i in 0..24 {
                writeln!(
                    f,
                    "{{\"type\":\"custom\",\"id\":\"pad{i}\",\"timestamp\":\"2026-12-13T10:00:02Z\",\"customType\":\"pad\",\"data\":\"{pad}\"}}"
                )
                .unwrap();
            }
        }

        let store = Store::ephemeral().unwrap();

        // Run 1: ingest Running calls & save checkpoint past 2.2 MiB.
        {
            let mut parser = PiParser::new();
            let mut tracked = HashMap::new();
            drain_one_file(&session, &mut parser, &mut tracked, &store);
        }
        let bash_before = store.find_by_call_id("tc_deep_bash").unwrap().unwrap();
        assert_eq!(
            bash_before.event.summary,
            "bash: cargo build --release --locked"
        );

        // Append terminal results while daemon is stopped.
        {
            let mut f = std::fs::OpenOptions::new()
                .append(true)
                .open(&session)
                .unwrap();
            writeln!(
                f,
                "{}",
                serde_json::json!({
                    "type": "message",
                    "id": "r_bash",
                    "timestamp": "2026-12-13T10:00:05Z",
                    "message": {
                        "role": "toolResult",
                        "toolCallId": "tc_deep_bash",
                        "toolName": "bash",
                        "content": [{ "type": "text", "text": "link failed\n\nCommand exited with code 101" }],
                        "isError": true,
                        "durationMs": 4000,
                        "timestamp": 1765620005000i64
                    }
                })
            )
            .unwrap();
            writeln!(
                f,
                "{}",
                serde_json::json!({
                    "type": "message",
                    "id": "r_read",
                    "timestamp": "2026-12-13T10:00:06Z",
                    "message": {
                        "role": "toolResult",
                        "toolCallId": "tc_deep_read",
                        "toolName": "read",
                        "content": [{ "type": "text", "text": "fn main() {}" }],
                        "isError": false,
                        "durationMs": 3,
                        "timestamp": 1765620006000i64
                    }
                })
            )
            .unwrap();
        }

        // Run 2: completely fresh PiParser after deep cold restart!
        {
            let mut parser = PiParser::new();
            let mut tracked = HashMap::new();
            drain_one_file(&session, &mut parser, &mut tracked, &store);
        }

        // Rich command summary preserved + `(exit 101)` appended cleanly!
        let bash_after = store.find_by_call_id("tc_deep_bash").unwrap().unwrap();
        assert_eq!(bash_after.event.verdict, Verdict::Failed);
        assert_eq!(bash_after.event.exit_code, Some(101));
        assert_eq!(
            bash_after.event.summary,
            "bash: cargo build --release --locked (exit 101)"
        );

        // Rich read summary + inferred project_id preserved (NOT clobbered by `$HOME`)!
        let read_after = store.find_by_call_id("tc_deep_read").unwrap().unwrap();
        assert_eq!(read_after.event.verdict, Verdict::Ok);
        assert!(read_after.event.summary.contains("src/main.rs"));
        assert_eq!(
            read_after.event.project_id,
            crate::scope::ProjectScope::from_cwd(&repo).primary_id()
        );
    }
}
