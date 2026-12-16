//! Strictly non-recursive filesystem watcher with hard FD safety on macOS.
//!
//! Why this wrapper exists:
//! `notify 7`'s `macos_kqueue` backend responds to `Vnode::Link` (triggered whenever
//! a subdirectory is created or deleted inside a watched directory) by unconditionally
//! calling `self.add_watch(path, true)` (`WalkDir::new(path).follow_links(true)`),
//! silently upgrading `RecursiveMode::NonRecursive` directory watches into full
//! recursive watches that can exhaust macOS's stock `ulimit -n 256` (`EMFILE`).
//!
//! On macOS, this module uses `rustix::event::kqueue` directly with `O_EVTONLY` +
//! `EVFILT_VNODE` and `EVFILT_USER` wakeups:
//! - Strictly 1 kqueue FD + 1 `O_EVTONLY` FD per explicitly watched path.
//! - Zero `WalkDir`, zero child-file opens, zero recursive escalation on `NOTE_LINK`.
//! - Zero polling wakeups when idle and deterministic synchronous FD release on `unwatch`/`Drop`.
//!
//! On Linux (`inotify`) and Windows (`ReadDirectoryChangesW`), it delegates cleanly to
//! `notify::RecommendedWatcher` in `RecursiveMode::NonRecursive`.

#[cfg(target_os = "macos")]
mod imp {
    use rustix::{
        event::kqueue::{Event, EventFilter, EventFlags, UserDefinedFlags, UserFlags, VnodeEvents},
        fd::{AsRawFd, OwnedFd, RawFd},
        fs::{Mode, OFlags},
    };
    use std::{
        collections::{HashMap, VecDeque},
        io,
        mem::MaybeUninit,
        path::{Path, PathBuf},
        sync::{Arc, Mutex, mpsc},
        thread::JoinHandle,
        time::Duration,
    };

    /// macOS `<sys/fcntl.h>`: `O_EVTONLY = 0x00008000` (event notifications only;
    /// does not block volume unmounts or require read/write access on files).
    const O_EVTONLY: u32 = 0x0000_8000;
    const WAKE_IDENT: isize = 1;

    enum Cmd {
        Watch(PathBuf, mpsc::SyncSender<io::Result<()>>),
        Unwatch(PathBuf, mpsc::SyncSender<io::Result<()>>),
        #[cfg(test)]
        Count(mpsc::SyncSender<usize>),
        Stop,
    }

    pub struct NonRecursiveWatcher {
        kq: Arc<OwnedFd>,
        cmds: Arc<Mutex<VecDeque<Cmd>>>,
        thread: Option<JoinHandle<()>>,
    }

    impl NonRecursiveWatcher {
        pub fn new(on_change: impl Fn() + Send + 'static) -> io::Result<Self> {
            let kq = Arc::new(rustix::event::kqueue::kqueue().map_err(io::Error::from)?);

            // Register persistent EVFILT_USER wake event so control commands and Drop
            // wake the blocking `kevent` call with zero extra pipe FDs.
            let add_user = Event::new(
                EventFilter::User {
                    ident: WAKE_IDENT,
                    flags: UserFlags::empty(),
                    user_flags: UserDefinedFlags::new(0),
                },
                EventFlags::ADD | EventFlags::CLEAR,
                std::ptr::null_mut(),
            );
            let mut empty: [MaybeUninit<Event>; 0] = [];
            // SAFETY: `EVFILT_USER` does not reference any external file descriptor.
            unsafe {
                rustix::event::kqueue::kevent(&kq, &[add_user], &mut empty, Some(Duration::ZERO))
                    .map_err(io::Error::from)?;
            }

            let cmds: Arc<Mutex<VecDeque<Cmd>>> = Arc::new(Mutex::new(VecDeque::new()));
            let kq_bg = kq.clone();
            let cmds_bg = cmds.clone();
            let thread = std::thread::Builder::new()
                .name("tt-kqueue".into())
                .spawn(move || run_kqueue_loop(kq_bg, cmds_bg, on_change))?;

            Ok(Self {
                kq,
                cmds,
                thread: Some(thread),
            })
        }

        pub fn watch(&mut self, path: &Path) -> io::Result<()> {
            let (tx, rx) = mpsc::sync_channel(1);
            {
                let mut q = self.cmds.lock().unwrap();
                q.push_back(Cmd::Watch(path.to_path_buf(), tx));
            }
            trigger_user(&self.kq);
            rx.recv()
                .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "kqueue watcher stopped"))?
        }

        pub fn unwatch(&mut self, path: &Path) -> io::Result<()> {
            let (tx, rx) = mpsc::sync_channel(1);
            {
                let mut q = self.cmds.lock().unwrap();
                q.push_back(Cmd::Unwatch(path.to_path_buf(), tx));
            }
            trigger_user(&self.kq);
            rx.recv()
                .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "kqueue watcher stopped"))?
        }

        #[cfg(test)]
        pub fn watched_len(&self) -> usize {
            let (tx, rx) = mpsc::sync_channel(1);
            {
                let mut q = self.cmds.lock().unwrap();
                q.push_back(Cmd::Count(tx));
            }
            trigger_user(&self.kq);
            rx.recv().unwrap_or(0)
        }
    }

    impl Drop for NonRecursiveWatcher {
        fn drop(&mut self) {
            if let Ok(mut q) = self.cmds.lock() {
                q.push_back(Cmd::Stop);
            }
            trigger_user(&self.kq);
            if let Some(h) = self.thread.take() {
                let _ = h.join();
            }
        }
    }

    fn trigger_user(kq: &OwnedFd) {
        let ev = Event::new(
            EventFilter::User {
                ident: WAKE_IDENT,
                flags: UserFlags::TRIGGER,
                user_flags: UserDefinedFlags::new(0),
            },
            EventFlags::empty(),
            std::ptr::null_mut(),
        );
        let mut empty: [MaybeUninit<Event>; 0] = [];
        // SAFETY: `EVFILT_USER` does not reference any external file descriptor.
        let _ =
            unsafe { rustix::event::kqueue::kevent(kq, &[ev], &mut empty, Some(Duration::ZERO)) };
    }

    fn vnode_events() -> VnodeEvents {
        VnodeEvents::DELETE
            | VnodeEvents::WRITE
            | VnodeEvents::EXTEND
            | VnodeEvents::ATTRIBUTES
            | VnodeEvents::LINK
            | VnodeEvents::RENAME
            | VnodeEvents::REVOKE
    }

    fn register_vnode(kq: &OwnedFd, path: &Path) -> io::Result<OwnedFd> {
        let flags = OFlags::from_bits_retain(O_EVTONLY) | OFlags::CLOEXEC;
        let fd = rustix::fs::open(path, flags, Mode::empty()).map_err(io::Error::from)?;
        let ev = Event::new(
            EventFilter::Vnode {
                vnode: fd.as_raw_fd(),
                flags: vnode_events(),
            },
            EventFlags::ADD | EventFlags::ENABLE | EventFlags::CLEAR,
            std::ptr::null_mut(),
        );
        let mut empty: [MaybeUninit<Event>; 0] = [];
        // SAFETY: `fd` is an open `OwnedFd` kept alive in `watched` until deregistered/dropped.
        unsafe {
            rustix::event::kqueue::kevent(kq, &[ev], &mut empty, Some(Duration::ZERO))
                .map_err(io::Error::from)?;
        }
        Ok(fd)
    }

    fn deregister_vnode(kq: &OwnedFd, fd: &OwnedFd) {
        let ev = Event::new(
            EventFilter::Vnode {
                vnode: fd.as_raw_fd(),
                flags: VnodeEvents::empty(),
            },
            EventFlags::DELETE,
            std::ptr::null_mut(),
        );
        let mut empty: [MaybeUninit<Event>; 0] = [];
        // SAFETY: `fd` is still open until dropped immediately after this call.
        let _ =
            unsafe { rustix::event::kqueue::kevent(kq, &[ev], &mut empty, Some(Duration::ZERO)) };
    }

    fn run_kqueue_loop(
        kq: Arc<OwnedFd>,
        cmds: Arc<Mutex<VecDeque<Cmd>>>,
        on_change: impl Fn() + Send + 'static,
    ) {
        let mut watched: HashMap<PathBuf, OwnedFd> = HashMap::new();
        let mut fd_to_path: HashMap<RawFd, PathBuf> = HashMap::new();
        let mut events_buf = [MaybeUninit::<Event>::uninit(); 64];

        let remove_path = |kq: &OwnedFd,
                           path: &Path,
                           watched: &mut HashMap<PathBuf, OwnedFd>,
                           fd_to_path: &mut HashMap<RawFd, PathBuf>| {
            if let Some(old_fd) = watched.remove(path) {
                fd_to_path.remove(&old_fd.as_raw_fd());
                deregister_vnode(kq, &old_fd);
                drop(old_fd);
            }
        };

        loop {
            let mut stopped = false;
            loop {
                let next = cmds.lock().ok().and_then(|mut q| q.pop_front());
                let Some(cmd) = next else {
                    break;
                };
                match cmd {
                    Cmd::Watch(path, reply) => {
                        remove_path(&kq, &path, &mut watched, &mut fd_to_path);
                        match register_vnode(&kq, &path) {
                            Ok(fd) => {
                                fd_to_path.insert(fd.as_raw_fd(), path.clone());
                                watched.insert(path, fd);
                                let _ = reply.send(Ok(()));
                            }
                            Err(err) => {
                                let _ = reply.send(Err(err));
                            }
                        }
                    }
                    Cmd::Unwatch(path, reply) => {
                        remove_path(&kq, &path, &mut watched, &mut fd_to_path);
                        let _ = reply.send(Ok(()));
                    }
                    #[cfg(test)]
                    Cmd::Count(reply) => {
                        let _ = reply.send(watched.len());
                    }
                    Cmd::Stop => {
                        stopped = true;
                        break;
                    }
                }
            }
            if stopped {
                break;
            }

            // SAFETY: Every registered `EVFILT_VNODE` fd lives in `watched` on this thread
            // and is deregistered before being dropped.
            let res = unsafe { rustix::event::kqueue::kevent(&kq, &[], &mut events_buf, None) };
            match res {
                Ok((ready, _)) => {
                    let mut any_vnode = false;
                    let mut stale_fds: Vec<RawFd> = Vec::new();
                    for ev in ready.iter() {
                        if let EventFilter::Vnode { vnode, flags } = ev.filter() {
                            any_vnode = true;
                            if flags.intersects(
                                VnodeEvents::DELETE | VnodeEvents::RENAME | VnodeEvents::REVOKE,
                            ) {
                                stale_fds.push(vnode);
                            }
                        }
                    }
                    // Immediately release deleted/renamed/revoked inodes so we never pin
                    // unlinked files on disk, and atomically rebind if a replacement inode
                    // already exists at the same path (e.g. `rename(tmp, target)`).
                    for raw_fd in stale_fds {
                        if let Some(path) = fd_to_path.remove(&raw_fd) {
                            if let Some(old_fd) = watched.remove(&path) {
                                deregister_vnode(&kq, &old_fd);
                                drop(old_fd);
                            }
                            if let Ok(new_fd) = register_vnode(&kq, &path) {
                                fd_to_path.insert(new_fd.as_raw_fd(), path.clone());
                                watched.insert(path, new_fd);
                            }
                        }
                    }
                    if any_vnode {
                        on_change();
                    }
                }
                Err(rustix::io::Errno::INTR) => continue,
                Err(_) => break,
            }
        }

        // Explicitly release every watched O_EVTONLY fd before exiting.
        fd_to_path.clear();
        for (_, fd) in watched.drain() {
            deregister_vnode(&kq, &fd);
            drop(fd);
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod imp {
    use notify::{EventKind as NotifyEventKind, RecommendedWatcher, RecursiveMode, Watcher};
    use std::{io, path::Path};

    pub struct NonRecursiveWatcher {
        inner: RecommendedWatcher,
        #[cfg(test)]
        watched: std::collections::HashSet<std::path::PathBuf>,
    }

    impl NonRecursiveWatcher {
        pub fn new(on_change: impl Fn() + Send + 'static) -> io::Result<Self> {
            let inner = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
                if let Ok(ev) = res
                    && matches!(
                        ev.kind,
                        NotifyEventKind::Create(_)
                            | NotifyEventKind::Modify(_)
                            | NotifyEventKind::Remove(_)
                            | NotifyEventKind::Any
                    )
                {
                    on_change();
                }
            })
            .map_err(|e| io::Error::other(format!("filesystem watcher init failed: {e}")))?;
            Ok(Self {
                inner,
                #[cfg(test)]
                watched: std::collections::HashSet::new(),
            })
        }

        pub fn watch(&mut self, path: &Path) -> io::Result<()> {
            self.inner
                .watch(path, RecursiveMode::NonRecursive)
                .map_err(|e| {
                    io::Error::other(format!("watch failed for {}: {e}", path.display()))
                })?;
            #[cfg(test)]
            self.watched.insert(path.to_path_buf());
            Ok(())
        }

        pub fn unwatch(&mut self, path: &Path) -> io::Result<()> {
            let _ = self.inner.unwatch(path);
            #[cfg(test)]
            self.watched.remove(path);
            Ok(())
        }

        #[cfg(test)]
        pub fn watched_len(&self) -> usize {
            self.watched.len()
        }
    }
}

pub use imp::NonRecursiveWatcher;

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        },
        time::{Duration, Instant},
    };

    #[test]
    fn non_recursive_dir_watch_fires_on_subdir_create_without_escalating_fds() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("projects");
        let existing_sub = root.join("old-proj/memory");
        std::fs::create_dir_all(&existing_sub).unwrap();
        // Pre-populate 120 nested files (like ~/.claude/projects/*/memory/*.md)
        for i in 0..120 {
            std::fs::write(existing_sub.join(format!("note_{i}.md")), "hello").unwrap();
        }

        let wakes = Arc::new(AtomicUsize::new(0));
        let wakes_cb = wakes.clone();
        let mut watcher = NonRecursiveWatcher::new(move || {
            wakes_cb.fetch_add(1, Ordering::SeqCst);
        })
        .unwrap();
        watcher.watch(&root).unwrap();
        assert_eq!(watcher.watched_len(), 1);

        // Creating a new child directory inside `root` triggers `NOTE_LINK` on macOS kqueue.
        // `notify 7` silently ran `WalkDir` here and opened all 120+ nested files; we MUST NOT!
        std::fs::create_dir(root.join("new-proj")).unwrap();

        let deadline = Instant::now() + Duration::from_secs(2);
        while wakes.load(Ordering::SeqCst) == 0 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            wakes.load(Ordering::SeqCst) > 0,
            "expected wakeup when child directory is created under watched root"
        );
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(
            watcher.watched_len(),
            1,
            "NOTE_LINK must never escalate to watching nested files/subdirs"
        );

        watcher.unwatch(&root).unwrap();
        assert_eq!(watcher.watched_len(), 0);
    }

    #[test]
    fn file_watch_fires_on_append_and_releases_fd_on_unwatch() {
        let tmp = tempfile::tempdir().unwrap();
        let f = tmp.path().join("app.log");
        std::fs::write(&f, "line1\n").unwrap();

        let wakes = Arc::new(AtomicUsize::new(0));
        let wakes_cb = wakes.clone();
        let mut watcher = NonRecursiveWatcher::new(move || {
            wakes_cb.fetch_add(1, Ordering::SeqCst);
        })
        .unwrap();
        watcher.watch(&f).unwrap();
        assert_eq!(watcher.watched_len(), 1);

        std::fs::OpenOptions::new()
            .append(true)
            .open(&f)
            .and_then(|mut file| std::io::Write::write_all(&mut file, b"line2\n"))
            .unwrap();

        let deadline = Instant::now() + Duration::from_secs(2);
        while wakes.load(Ordering::SeqCst) == 0 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            wakes.load(Ordering::SeqCst) > 0,
            "expected wakeup on append"
        );
        watcher.unwatch(&f).unwrap();
        assert_eq!(watcher.watched_len(), 0);
    }

    // On macOS, `kqueue` holds an explicit `O_EVTONLY` FD per watched file that would stay pinned
    // to an unlinked inode unless evicted and rebound on `DELETE | RENAME | REVOKE`. On Linux,
    // `inotify` automatically drops the watch descriptor on unlink and callers re-watch via the
    // parent directory (covered cross-platform by `e2e_fs_watch_survives_parent_dir_recreate_*`).
    #[cfg(target_os = "macos")]
    #[test]
    fn atomic_file_replace_evicts_deleted_fd_and_rebinds_new_inode() {
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("rollout.jsonl");
        let staged = tmp.path().join("rollout.jsonl.tmp");
        std::fs::write(&target, "line1\n").unwrap();

        let wakes = Arc::new(AtomicUsize::new(0));
        let wakes_cb = wakes.clone();
        let mut watcher = NonRecursiveWatcher::new(move || {
            wakes_cb.fetch_add(1, Ordering::SeqCst);
        })
        .unwrap();
        watcher.watch(&target).unwrap();

        // Atomically replace `target` with a brand-new inode (same path).
        std::fs::write(&staged, "replaced\n").unwrap();
        std::fs::rename(&staged, &target).unwrap();

        let deadline = Instant::now() + Duration::from_secs(2);
        while wakes.load(Ordering::SeqCst) == 0 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(wakes.load(Ordering::SeqCst) > 0, "expected wake on rename");
        std::thread::sleep(Duration::from_millis(30));

        // Now append to the NEW inode — the rebound watch MUST wake immediately!
        let before_append = wakes.load(Ordering::SeqCst);
        std::fs::OpenOptions::new()
            .append(true)
            .open(&target)
            .and_then(|mut file| std::io::Write::write_all(&mut file, b"after_replace\n"))
            .unwrap();

        let deadline2 = Instant::now() + Duration::from_secs(2);
        while wakes.load(Ordering::SeqCst) == before_append && Instant::now() < deadline2 {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            wakes.load(Ordering::SeqCst) > before_append,
            "rebound kqueue watch must fire on appends to the replacement inode"
        );
        assert_eq!(watcher.watched_len(), 1);
    }
}
