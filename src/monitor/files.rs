//! Session-owned followers. Each worker has its own stop flag and is
//! joined by Running::drop. None of these operations touch the registry.
use super::frame::{Frame, Row};
use crate::{
    cli::{Args, From, Output},
    platform,
    runtime::Running,
};
use clap::Parser;
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, atomic::AtomicUsize},
};

const LIMIT: usize = 16;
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

pub(crate) fn duplicate(a: &Path, b: &Path) -> bool {
    let resolve = |p: &Path| {
        fs::canonicalize(p)
            .or_else(|_| std::path::absolute(p))
            .unwrap_or_else(|_| p.to_owned())
    };
    resolve(a) == resolve(b)
        || matches!((fs::metadata(a),fs::metadata(b)),(Ok(x),Ok(y)) if platform::same_file(&x,&y))
}

fn start(args: &Args) -> io::Result<Running> {
    Running::start(args, Arc::new(AtomicUsize::new(0)))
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
    pub fn add(&mut self, path: PathBuf) -> io::Result<String> {
        if self.peers.len() >= LIMIT {
            return Err(io::Error::other("Limit of 16 extra files"));
        }
        if path.as_os_str().is_empty()
            || path == Path::new("-")
            || path.as_os_str().len() > 4096
            || path.to_string_lossy().chars().any(char::is_control)
        {
            return Err(io::Error::other("Enter a local file path"));
        }
        if self
            .primary
            .iter()
            .map(PathBuf::as_path)
            .chain(self.peers.iter().filter_map(|p| p.args.path()))
            .any(|p| duplicate(&path, p))
        {
            return Err(io::Error::other("File already monitored"));
        }
        let mut args = self.parser.clone();
        args.output = Output::Tui;
        args.file = Some(path.clone());
        args.validate().map_err(io::Error::other)?;
        let worker = start(&args)?;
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
        let peer = &mut self.peers[i];
        match action {
            'd' => {
                self.peers.remove(i);
            }
            'r' if !value.trim().is_empty()
                && value.len() <= 120
                && !value.chars().any(char::is_control) =>
            {
                peer.name = value.trim().escape_debug().to_string()
            }
            'p' => {
                if peer.worker.take().is_none() {
                    peer.args.from = Some(From::End);
                    peer.worker = Some(start(&peer.args)?);
                }
            }
            _ => return Err(io::Error::other("Enter a name of 1–120 bytes")),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::monitor::frame::Measure;
    use std::time::{Duration, Instant};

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
        files.edit(key, 'r', "API").unwrap();
        files.edit(key, 'p', "").unwrap();
        let paused = wait(&files, &[0, 1]);
        assert!(matches!(paused.rows[0].measure, Measure::Unavailable));
        files.edit(key, 'p', "").unwrap();
        let new = wait(&files, &[0, 1]);
        assert_eq!(new.rows[0].label, "API");
        assert_ne!(new.rows[0].revision, old.rows[0].revision);
        files.edit(key, 'd', "").unwrap();
        assert_eq!(wait(&files, &[1]).rows[0].label, "worker.log");
        files.edit(&old.rows[1].key, 'd', "").unwrap();
        assert!(files.is_empty());
    }
}
