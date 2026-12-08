//! User-selected file monitors. Reuses the original engine, never interprets files as AI events.
use crate::{
    cli::Args,
    file_policy::{duplicate, valid_name, valid_path},
    runtime::Running,
    snapshots::PublishedSnapshot,
};
use clap::Parser;
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::PathBuf,
};

pub use crate::file_policy::MAX_SOURCES;
const MAX_REGISTRY: u64 = 128 * 1024;
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub name: String,
    pub path: PathBuf,
    #[serde(default = "auto")]
    pub format: String,
    #[serde(default)]
    pub profile: Option<String>,
    #[serde(default)]
    pub envelope: Option<String>,
    #[serde(default)]
    pub level_field: Option<String>,
    #[serde(default)]
    pub level_path: Option<String>,
    #[serde(default = "end")]
    pub from: String,
    #[serde(default = "window")]
    pub window: u32,
    #[serde(default = "record_limit")]
    pub max_record_bytes: u32,
}
fn auto() -> String {
    "auto".into()
}
fn end() -> String {
    "end".into()
}
fn window() -> u32 {
    60
}
fn record_limit() -> u32 {
    1_048_576
}
fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.into())
}
impl Config {
    fn args(&self) -> io::Result<Args> {
        if !valid_name(&self.name) {
            return Err(invalid(
                "Use a name of 1–120 bytes without control characters",
            ));
        }
        if !self.path.is_absolute() || !valid_path(&self.path) {
            return Err(invalid(
                "Use an absolute local file path of at most 4096 bytes",
            ));
        }
        for value in [&self.level_field, &self.level_path].into_iter().flatten() {
            if value.len() > 1024 {
                return Err(invalid("Severity selectors must be at most 1024 bytes"));
            }
        }
        let mut words = vec![
            "tell-tail".to_owned(),
            "--output=web".into(),
            format!("--format={}", self.format),
            format!("--from={}", self.from),
            format!("--window={}", self.window),
            format!("--max-record-bytes={}", self.max_record_bytes),
        ];
        for (key, value) in [
            ("profile", &self.profile),
            ("envelope", &self.envelope),
            ("level-field", &self.level_field),
            ("level-path", &self.level_path),
        ] {
            if let Some(value) = value {
                words.push(format!("--{key}={value}"));
            }
        }
        words.push("--".into());
        words.push(self.path.to_string_lossy().into_owned());
        let args = Args::try_parse_from(words).map_err(|_| {
            invalid("Invalid parsing options, window, start position or record limit")
        })?;
        args.validate().map_err(invalid)?;
        Ok(args)
    }
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    id: u64,
    enabled: bool,
    config: Config,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Registry {
    version: u32,
    next_id: u64,
    sources: Vec<Saved>,
}
struct Source {
    saved: Saved,
    running: Option<Running>,
    error: Option<String>,
}
pub(crate) struct MonitorInput {
    pub id: u64,
    pub label: String,
    pub paused: bool,
    pub publication: Option<PublishedSnapshot>,
}

struct RegistryLock(File);

impl Drop for RegistryLock {
    fn drop(&mut self) {
        // A concurrent fork can keep the file description open until exec.
        // Release our lock explicitly so that a new collector can start now.
        let _ = rustix::io::retry_on_intr(|| {
            rustix::fs::flock(&self.0, rustix::fs::FlockOperation::Unlock)
        });
    }
}

pub struct Manager {
    primary: Option<PathBuf>,
    path: Option<PathBuf>,
    next_id: u64,
    sources: Vec<Source>,
    // Fields drop in declaration order. Keep the lock until every reader has joined.
    _lock: Option<RegistryLock>,
}
impl Manager {
    /// The launch reader is owned by the CLI, outside the editable registry.
    pub(crate) fn session(primary: Option<PathBuf>) -> io::Result<Self> {
        let mut manager = Self::open(None)?;
        manager.primary = primary;
        Ok(manager)
    }

    pub fn open(path: Option<PathBuf>) -> io::Result<Self> {
        let mut registry = Registry {
            version: 1,
            next_id: 1,
            sources: vec![],
        };
        let mut lock = None;
        if let Some(path) = &path {
            let parent = path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .ok_or_else(|| invalid("Source registry needs an absolute path"))?;
            if !path.is_absolute() {
                return Err(invalid("Source registry needs an absolute path"));
            }
            fs::create_dir_all(parent)?;
            use std::os::unix::fs::OpenOptionsExt;
            let file = fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .mode(0o600)
                .open(path.with_extension("lock"))?;
            rustix::fs::flock(&file, rustix::fs::FlockOperation::NonBlockingLockExclusive)
                .map_err(|_| {
                    io::Error::other("Source registry is already in use by another collector")
                })?;
            lock = Some(RegistryLock(file));
            match crate::platform::open_regular(path) {
                Ok(file) => {
                    let mut bytes = vec![];
                    file.take(MAX_REGISTRY + 1).read_to_end(&mut bytes)?;
                    if bytes.len() as u64 > MAX_REGISTRY {
                        return Err(invalid("Source registry exceeds its size limit"));
                    }
                    registry = serde_json::from_slice(&bytes)
                        .map_err(|_| invalid("Invalid source registry; original file preserved"))?;
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                Err(e) => return Err(e),
            }
        }
        if registry.version != 1 || registry.sources.len() > MAX_SOURCES || registry.next_id == 0 {
            return Err(invalid("Unsupported or oversized source registry"));
        }
        let mut ids = std::collections::BTreeSet::new();
        // Validate the entire registry before starting any readers.
        let mut checked = Vec::with_capacity(registry.sources.len());
        for saved in registry.sources {
            if saved.id == 0 || saved.id >= registry.next_id || !ids.insert(saved.id) {
                return Err(invalid("Invalid source identifiers"));
            }
            checked.push((saved.config.args()?, saved));
        }
        let mut manager = Self {
            primary: None,
            path,
            next_id: registry.next_id,
            sources: Vec::with_capacity(checked.len()),
            _lock: lock,
        };
        for (args, saved) in checked {
            // Paths can change while the collector is stopped. Keep a
            // conflicting registration visible so it can be repaired in place.
            let mut source = Source {
                saved,
                running: None,
                error: None,
            };
            if source.saved.enabled {
                match manager.start_file(&source.saved, &args) {
                    Ok(running) => source.running = Some(running),
                    Err(e) => source.error = Some(e.to_string()),
                }
            }
            manager.sources.push(source);
        }
        Ok(manager)
    }
    fn persist(&self, sources: Vec<Saved>, next_id: u64) -> io::Result<()> {
        if let Some(path) = &self.path {
            let bytes = serde_json::to_vec_pretty(&Registry {
                version: 1,
                next_id,
                sources,
            })?;
            if bytes.len() as u64 > MAX_REGISTRY {
                return Err(invalid("Source registry exceeds its size limit"));
            }
            let mut temp = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
            temp.write_all(&bytes)?;
            temp.as_file().sync_all()?;
            temp.persist(path).map_err(|e| e.error)?;
        }
        Ok(())
    }
    fn saved(&self) -> Vec<Saved> {
        self.sources.iter().map(|s| s.saved.clone()).collect()
    }
    fn check_identity(&self, saved: &Saved) -> io::Result<()> {
        let config = &saved.config;
        let matches = |path: &PathBuf| duplicate(path, &config.path);
        if self.path.as_ref().is_some_and(matches) {
            return Err(invalid("The source registry cannot monitor itself"));
        }
        if self.primary.as_ref().is_some_and(matches) {
            return Err(invalid(
                "This file is already monitored by the launch command",
            ));
        }
        if self
            .sources
            .iter()
            .any(|s| s.saved.id != saved.id && matches(&s.saved.config.path))
        {
            return Err(invalid("This file is already an application log source"));
        }
        Ok(())
    }
    fn start_file(&self, saved: &Saved, args: &Args) -> io::Result<Running> {
        self.check_identity(saved)?;
        Running::start_follower(args)
    }
    fn prepare(&self, saved: Saved) -> io::Result<Source> {
        let args = saved.config.args()?;
        let running = if saved.enabled {
            Some(self.start_file(&saved, &args)?)
        } else {
            // A paused edit needs the same regular-file check as a running
            // follower. Allow a missing file that can appear later.
            self.check_identity(&saved)?;
            match crate::platform::open_regular(&saved.config.path) {
                Ok(_) => (),
                Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                Err(e) => return Err(e),
            }
            None
        };
        Ok(Source {
            saved,
            running,
            error: None,
        })
    }
    pub fn add(&mut self, config: Config) -> io::Result<u64> {
        if self.sources.len() >= MAX_SOURCES {
            return Err(invalid(
                "At most 16 application log sources can be configured",
            ));
        }
        let id = self.next_id;
        let next = id
            .checked_add(1)
            .ok_or_else(|| invalid("Source identifiers exhausted"))?;
        let source = self.prepare(Saved {
            id,
            enabled: true,
            config,
        })?;
        let mut saved = self.saved();
        saved.push(source.saved.clone());
        self.persist(saved, next)?;
        self.sources.push(source);
        self.next_id = next;
        Ok(id)
    }
    pub fn edit(&mut self, id: u64, config: Config) -> io::Result<()> {
        let index = self.index(id)?;
        let source = self.prepare(Saved {
            id,
            enabled: self.sources[index].saved.enabled,
            config,
        })?;
        self.replace(index, source)
    }
    fn replace(&mut self, index: usize, source: Source) -> io::Result<()> {
        // On a failed write the candidate drops and joins here. The previous
        // follower and its publication stay in the registry until commit.
        let mut saved = self.saved();
        saved[index] = source.saved.clone();
        self.persist(saved, self.next_id)?;
        self.sources[index] = source;
        Ok(())
    }
    fn index(&self, id: u64) -> io::Result<usize> {
        self.sources
            .iter()
            .position(|s| s.saved.id == id)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "Source no longer exists"))
    }
    pub fn action(&mut self, id: u64, action: &str) -> io::Result<()> {
        let index = self.index(id)?;
        match action {
            "remove" => {
                let mut saved = self.saved();
                saved.remove(index);
                self.persist(saved, self.next_id)?;
                self.sources.remove(index);
            }
            "pause" => {
                let mut saved = self.saved();
                saved[index].enabled = false;
                self.persist(saved, self.next_id)?;
                let s = &mut self.sources[index];
                s.saved.enabled = false;
                if let Some(r) = &mut s.running {
                    let _ = r.stop_and_join();
                }
            }
            "resume" => {
                if self.sources[index].saved.enabled
                    && self.sources[index]
                        .running
                        .as_ref()
                        .is_some_and(|r| !r.is_finished())
                {
                    return Ok(());
                }
                let mut saved = self.sources[index].saved.clone();
                saved.enabled = true;
                let source = self.prepare(saved)?;
                self.replace(index, source)?;
            }
            _ => return Err(invalid("Unknown source action")),
        }
        Ok(())
    }
    pub fn publication(&self, id: u64) -> io::Result<PublishedSnapshot> {
        self.sources[self.index(id)?]
            .running
            .as_ref()
            .map(|r| r.snapshot_reader().latest())
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::NotConnected,
                    "Source has no metrics; resume it to begin monitoring",
                )
            })
    }
    pub(crate) fn monitor_inputs(&self) -> Vec<MonitorInput> {
        self.sources
            .iter()
            .map(|s| MonitorInput {
                id: s.saved.id,
                label: s.saved.config.name.escape_debug().to_string(),
                paused: !s.saved.enabled,
                publication: if s.saved.enabled {
                    s.running.as_ref().map(|r| r.snapshot_reader().latest())
                } else {
                    None
                },
            })
            .collect()
    }

    pub fn list(&self) -> serde_json::Value {
        let sources:Vec<_>=self.sources.iter().map(|s|{
            let snapshot=s.running.as_ref().map(Running::snapshot);
            let state=if !s.saved.enabled {"paused".to_owned()} else if let Some(snapshot)=&snapshot {serde_json::to_value(snapshot.state).unwrap().as_str().unwrap().to_owned()} else {"failed".to_owned()};
            serde_json::json!({"id":s.saved.id,"enabled":s.saved.enabled,"config":s.saved.config,"state":state,"error":s.error,"session_id":snapshot.as_ref().map(|s|&s.session_id)})
        }).collect();
        serde_json::json!({"persistent":self.path.is_some(),"limit":MAX_SOURCES,"sources":sources})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn config(path: PathBuf) -> Config {
        serde_json::from_value(serde_json::json!({"name":"App","path":path,"from":"start"}))
            .unwrap()
    }
    #[test]
    fn session_never_owns_or_reopens_the_launch_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.log");
        let alias = dir.path().join("alias.log");
        fs::write(&path, "").unwrap();
        fs::hard_link(&path, &alias).unwrap();
        let mut m = Manager::session(Some(path.clone())).unwrap();
        assert_eq!(m.list()["persistent"], false);
        assert!(m.add(config(alias.clone())).is_err());
        let peer = dir.path().join("other.log");
        let id = m.add(config(peer.clone())).unwrap();
        assert!(m.edit(id, config(path.clone())).is_err());
        m.action(id, "pause").unwrap();
        fs::hard_link(&path, &peer).unwrap();
        assert!(m.action(id, "resume").is_err());
        assert_eq!(m.list()["sources"][0]["state"], "paused");
        m.action(id, "remove").unwrap();
        assert!(m.monitor_inputs().is_empty());
    }
    #[test]
    fn restart_preserves_settings_but_does_not_follow_new_aliases() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sources.json");
        let first = dir.path().join("first.log");
        let second = dir.path().join("second.log");
        let third = dir.path().join("third.log");
        fs::write(&first, "ERROR once\n").unwrap();
        let mut m = Manager::open(Some(path.clone())).unwrap();
        let id = m.add(config(first.clone())).unwrap();
        let peer = m.add(config(second.clone())).unwrap();
        let registry_alias = m.add(config(third.clone())).unwrap();
        drop(m);
        let saved = fs::read(&path).unwrap();
        fs::hard_link(&first, &second).unwrap();
        std::os::unix::fs::symlink(&path, &third).unwrap();
        let mut m = Manager::open(Some(path.clone())).unwrap();
        assert!(m.publication(id).is_ok());
        assert!(m.publication(peer).is_err());
        assert!(m.publication(registry_alias).is_err());
        assert_eq!(m.list()["sources"][1]["state"], "failed");
        assert_eq!(fs::read(&path).unwrap(), saved);
        fs::remove_file(&second).unwrap();
        m.action(peer, "resume").unwrap();
        assert!(m.publication(peer).is_ok());
    }

    #[test]
    fn registry_reopens_while_an_unrelated_child_still_has_the_descriptor() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sources.json");
        let open = || Manager::open(Some(path.clone()));
        let owner = open().unwrap();
        // A dup shares the open file description, just like a child between
        // fork and exec. Keep it alive without relying on scheduler timing.
        let inherited = owner._lock.as_ref().unwrap().0.try_clone().unwrap();
        assert!(open().is_err());
        drop(owner);
        let next = open().unwrap();
        drop(inherited);
        assert!(open().is_err());
        drop(next);
        assert!(open().is_ok());
    }

    #[test]
    fn registry_preserves_settings_pause_and_source_identity_without_file_mutation() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("app.log");
        fs::write(&log, "ERROR private example\n").unwrap();
        let path = dir.path().join("sources.json");
        let mut m = Manager::open(Some(path.clone())).unwrap();
        let id = m.add(config(log.clone())).unwrap();
        assert!(Manager::open(Some(path.clone())).is_err());
        assert!(m.add(config(log.clone())).is_err());
        m.action(id, "pause").unwrap();
        assert_eq!(m.list()["sources"][0]["state"], "paused");
        drop(m);
        let mut m = Manager::open(Some(path.clone())).unwrap();
        assert_eq!(m.list()["sources"][0]["id"], id);
        assert!(!m.list()["sources"][0]["enabled"].as_bool().unwrap());
        m.action(id, "resume").unwrap();
        m.action(id, "remove").unwrap();
        drop(m);
        assert_eq!(fs::read_to_string(log).unwrap(), "ERROR private example\n");
        assert!(
            Manager::open(Some(path)).unwrap().list()["sources"]
                .as_array()
                .unwrap()
                .is_empty()
        );
    }
    #[test]
    fn rejects_special_files_invalid_profiles_and_corrupt_registry() {
        let mut m = Manager::open(None).unwrap();
        assert!(m.add(config("/dev/null".into())).is_err());
        let dir = tempfile::tempdir().unwrap();
        let mut c = config(dir.path().join("missing.log"));
        c.profile = Some("pino".into());
        c.format = "text".into();
        assert!(m.add(c).is_err());
        let path = dir.path().join("sources.json");
        fs::write(&path, "broken").unwrap();
        assert!(Manager::open(Some(path.clone())).is_err());
        assert_eq!(fs::read_to_string(path).unwrap(), "broken");
    }
    #[test]
    fn browser_pause_retains_the_closed_publication_until_edit_or_resume() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("app.log");
        fs::write(&file, "ERROR first\n").unwrap();
        let mut m = Manager::session(None).unwrap();
        let id = m.add(config(file.clone())).unwrap();
        let reader = |m: &Manager| m.sources[0].running.as_ref().unwrap().snapshot_reader();
        let first = reader(&m);
        let original = first.latest().snapshot.session_id;
        m.action(id, "pause").unwrap();
        assert!(first.is_closed());
        assert_eq!(m.publication(id).unwrap().snapshot.session_id, original);
        assert!(m.monitor_inputs()[0].publication.is_none());
        m.action(id, "resume").unwrap();
        let resumed = reader(&m);
        assert_ne!(resumed.latest().snapshot.session_id, original);
        m.edit(id, config(file.clone())).unwrap();
        assert!(resumed.is_closed());
        let edited = reader(&m);
        m.action(id, "pause").unwrap();
        m.edit(id, config(file.clone())).unwrap();
        assert!(edited.is_closed());
        assert!(m.publication(id).is_err());
        assert_eq!(m.list()["sources"][0]["state"], "paused");
        m.action(id, "resume").unwrap();
        let last = reader(&m);
        drop(m);
        assert!(last.is_closed());
        assert_eq!(fs::read_to_string(file).unwrap(), "ERROR first\n");
    }

    #[test]
    fn failed_changes_leave_only_the_original_follower_running() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sources.json");
        let mut m = Manager::open(Some(path.clone())).unwrap();
        let original = dir.path().join("original.log");
        let other = dir.path().join("candidate.log");
        let id = m.add(config(original.clone())).unwrap();
        let reader = m.sources[0].running.as_ref().unwrap().snapshot_reader();
        let session = reader.latest().snapshot.session_id;
        let before = fs::read(&path).unwrap();
        assert!(m.edit(id, config(dir.path().into())).is_err());
        assert_eq!(fs::read(&path).unwrap(), before);

        // A directory at the registry path makes atomic replacement fail.
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        let candidate = m
            .prepare(Saved {
                id,
                enabled: true,
                config: config(other.clone()),
            })
            .unwrap();
        let rejected = candidate.running.as_ref().unwrap().snapshot_reader();
        assert!(!rejected.is_closed());
        assert!(m.replace(0, candidate).is_err());
        assert!(rejected.is_closed());
        assert!(m.add(config(other.clone())).is_err());
        assert!(m.action(id, "pause").is_err());
        assert!(m.action(id, "remove").is_err());
        assert!(!reader.is_closed());
        assert_eq!(m.sources.len(), 1);
        assert_eq!(m.sources[0].saved.config.path, original);
        assert_eq!(m.publication(id).unwrap().snapshot.session_id, session);

        fs::remove_dir(&path).unwrap();
        m.action(id, "pause").unwrap();
        assert!(reader.is_closed());
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        assert!(m.action(id, "resume").is_err());
        assert!(!m.sources[0].saved.enabled);
        assert_eq!(m.publication(id).unwrap().snapshot.session_id, session);
        fs::remove_dir(&path).unwrap();
        assert_eq!(m.add(config(other)).unwrap(), id + 1);
    }
}
