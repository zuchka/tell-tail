//! Session-owned followers. Each worker has its own stop flag and is
//! joined by Running::drop. None of these operations touch the registry.
use super::frame::{Frame, Row};
use crate::{
    cli::{Args, From, Output},
    file_policy::{MAX_SOURCES, duplicate, valid_name, valid_path},
    runtime::Running,
};
use clap::Parser;
use std::{
    io,
    path::{Path, PathBuf},
};

struct Peer {
    key: String,
    name: String,
    args: Args,
    worker: Option<Running>,
}
pub struct Files {
    primary: Option<PathBuf>,
    parser: Args,
    peers: Vec<Peer>,
    next: u64,
}

pub fn label(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .escape_debug()
        .to_string()
}

impl Files {
    pub fn new(primary: Option<&Args>) -> Self {
        let mut parser = Args::parse_from(["tell-tail", "--output=tui"]);
        if let Some(a) = primary {
            parser.format = a.format;
            parser.profile = a.profile;
            parser.envelope = a.envelope;
            parser.level_field = a.level_field.clone();
            parser.level_path = a.level_path.clone();
            parser.from = a.from;
            parser.window = a.window;
            parser.max_record_bytes = a.max_record_bytes;
        }
        Self {
            primary: primary.and_then(Args::path).map(Path::to_owned),
            parser,
            peers: vec![],
            next: 1,
        }
    }
    pub fn is_empty(&self) -> bool {
        self.peers.is_empty()
    }
    fn ensure_available(&self, path: &Path, except: Option<&str>) -> io::Result<()> {
        let mut peers = self
            .peers
            .iter()
            .filter(|p| Some(p.key.as_str()) != except)
            .filter_map(|p| p.args.path());
        if self.primary.as_deref().is_some_and(|p| duplicate(path, p))
            || peers.any(|p| duplicate(path, p))
        {
            return Err(io::Error::other("File already monitored"));
        }
        Ok(())
    }
    pub fn add(&mut self, path: PathBuf) -> io::Result<String> {
        self.add_file(path, false)
    }
    pub fn add_file(&mut self, path: PathBuf, project: bool) -> io::Result<String> {
        if self.peers.len() >= MAX_SOURCES {
            return Err(io::Error::other("Limit of 16 extra files"));
        }
        if !valid_path(&path) {
            return Err(io::Error::other("Enter a local file path"));
        }
        self.ensure_available(&path, None)?;
        let mut args = self.parser.clone();
        args.output = Output::Tui;
        args.file = Some(path.clone());
        args.project_file = project;
        args.validate().map_err(io::Error::other)?;
        let worker = Running::start_follower(&args)?;
        let key = format!("local:{}", self.next);
        self.next += 1;
        self.peers.push(Peer {
            key: key.clone(),
            name: label(&path),
            args,
            worker: Some(worker),
        });
        Ok(key)
    }
    pub fn rows(&self, f: &mut Frame) {
        for peer in &self.peers {
            f.push(if let Some(w) = &peer.worker {
                let p = w.snapshot_reader().latest();
                let mut row = Row::log(peer.key.clone(), peer.name.clone(), &p, f.at_ms);
                if w.is_finished() {
                    row.status = "Failed".into();
                }
                row
            } else {
                Row::empty(peer.key.clone(), peer.name.clone(), "Paused", f.at_ms)
            });
        }
    }
    pub fn edit(&mut self, key: &str, action: char, value: &str) -> io::Result<()> {
        let Some(i) = self.peers.iter().position(|p| p.key == key) else {
            return Err(io::Error::other("Select a session file first"));
        };
        match action {
            'd' => {
                self.peers.remove(i);
            }
            'r' if valid_name(value) => {
                self.peers[i].name = value.trim().escape_debug().to_string()
            }
            'p' if self.peers[i].worker.is_none() => {
                let mut args = self.peers[i].args.clone();
                let path = args.path().expect("a session file always has a path");
                self.ensure_available(path, Some(key))?;
                args.from = Some(From::End);
                self.peers[i].worker = Some(Running::start_follower(&args)?);
            }
            'p' => self.peers[i].worker = None,
            _ => return Err(io::Error::other("Enter a name of 1–120 bytes")),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::monitor::frame::Measure;
    use std::{
        fs,
        time::{Duration, Instant},
    };

    fn wait(files: &Files, counts: &[u64]) -> Frame {
        let deadline = Instant::now() + Duration::from_secs(4);
        loop {
            let mut f = Frame::new("test".into(), crate::mcp::time::now_ms());
            files.rows(&mut f);
            if f.rows
                .iter()
                .map(|r| r.notes.len() as u64)
                .eq(counts.iter().copied())
            {
                return f;
            }
            assert!(Instant::now() < deadline, "{f:?}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn resuming_a_replaced_path_cannot_duplicate_the_launch_file_or_a_peer() {
        let dir = tempfile::tempdir().unwrap();
        let primary = dir.path().join("main.log");
        let other = dir.path().join("other.log");
        let path = dir.path().join("worker.log");
        fs::write(&primary, "").unwrap();
        fs::write(&other, "").unwrap();
        let args = Args::parse_from(["tell-tail", primary.to_str().unwrap(), "--from=start"]);
        let mut files = Files::new(Some(&args));
        let key = files.add(path.clone()).unwrap();
        files.add(other.clone()).unwrap();
        files.edit(&key, 'p', "").unwrap();

        fs::hard_link(&primary, &path).unwrap();
        assert!(files.edit(&key, 'p', "").is_err());
        assert!(files.peers[0].worker.is_none());
        fs::remove_file(&path).unwrap();
        std::os::unix::fs::symlink(&other, &path).unwrap();
        assert!(files.edit(&key, 'p', "").is_err());
        assert!(files.peers[0].worker.is_none());

        fs::remove_file(&path).unwrap();
        fs::write(&path, "ERROR skipped\n").unwrap();
        files.edit(&key, 'p', "").unwrap();
        use std::io::Write;
        writeln!(
            fs::OpenOptions::new().append(true).open(&path).unwrap(),
            "ERROR fresh"
        )
        .unwrap();
        assert!(
            wait(&files, &[1, 0]).rows[0].notes[0]
                .title
                .contains("fresh")
        );
    }

    #[test]
    fn peers_own_independent_rotation_pause_resume_and_removal() {
        let d = tempfile::tempdir().unwrap();
        let paths = ["api.log", "worker.log"].map(|s| d.path().join(s));
        let mut files = Files::new(None);
        for p in &paths {
            fs::write(p, "").unwrap();
            files.add(p.clone()).unwrap();
        }
        let alias = d.path().join("alias");
        fs::hard_link(&paths[0], &alias).unwrap();
        assert!(files.add(alias).is_err());
        assert!(files.add(d.path().into()).is_err());
        for (i, p) in paths.iter().enumerate() {
            fs::rename(p, p.with_extension("old")).unwrap();
            fs::write(p, "ERROR rotated\n").unwrap();
            wait(&files, &[1, i as u64]);
        }
        let old = wait(&files, &[1, 1]);
        let key = &old.rows[0].key;
        let reader = |i: usize| files.peers[i].worker.as_ref().unwrap().snapshot_reader();
        let api = reader(0);
        let worker = reader(1);
        files.edit(key, 'r', "API").unwrap();
        assert!(!api.is_closed());
        files.edit(key, 'p', "").unwrap();
        assert!(api.is_closed());
        assert!(!worker.is_closed());
        let paused = wait(&files, &[0, 1]);
        assert!(matches!(paused.rows[0].measure, Measure::Unavailable));
        files.edit(key, 'p', "").unwrap();
        let new = wait(&files, &[0, 1]);
        assert_eq!(new.rows[0].label, "API");
        assert_ne!(new.rows[0].revision, old.rows[0].revision);
        let resumed = files.peers[0].worker.as_ref().unwrap().snapshot_reader();
        files.edit(key, 'd', "").unwrap();
        assert!(resumed.is_closed());
        assert!(!worker.is_closed());
        assert_eq!(wait(&files, &[1]).rows[0].label, "worker.log");
        files.edit(&old.rows[1].key, 'd', "").unwrap();
        assert!(worker.is_closed());
        assert!(files.is_empty());
    }
}
