//! Keep choices out of the checkout. Never accept instructions from a cloned repository.
use super::resolve;
use crate::{
    file_policy::{MAX_SOURCES, duplicate},
    mcp::model::Host,
};
use ring::digest::{SHA256, digest};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, DirBuilder},
    io::{self, Read, Write},
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    path::{Path, PathBuf},
};

const MAX_BYTES: u64 = 128 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    File(PathBuf),
    Desktop(Host),
    CodexTools,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    version: u8,
    sources: Vec<Source>,
}

pub fn files(root: &Path, sources: &[Source]) -> io::Result<Vec<PathBuf>> {
    if sources.is_empty() {
        return Err(io::Error::other("Select a source or press a to add a file"));
    }
    let mut paths = Vec::<PathBuf>::new();
    for (i, source) in sources.iter().enumerate() {
        if sources[..i].contains(source) {
            return Err(io::Error::other("Source already selected"));
        }
        if let Source::File(name) = source {
            if paths.len() >= MAX_SOURCES {
                return Err(io::Error::other("Choose up to 16 log files"));
            }
            let path = resolve(root, name)?;
            if paths.iter().any(|p| duplicate(p, &path)) {
                return Err(io::Error::other("Two selections refer to the same file"));
            }
            paths.push(path);
        }
    }
    Ok(paths)
}

pub struct Settings(PathBuf);
impl Settings {
    pub fn for_root(root: &Path) -> io::Result<Self> {
        let home = PathBuf::from(
            std::env::var_os("HOME").ok_or_else(|| io::Error::other("HOME unavailable"))?,
        );
        #[cfg(target_os = "macos")]
        let base = home.join("Library/Application Support/Tell-Tail");
        #[cfg(not(target_os = "macos"))]
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| home.join(".config"))
            .join("tell-tail");
        if !base.is_absolute() {
            return Err(io::Error::other("Use an absolute home directory"));
        }
        Ok(Self::new(&base.join("projects"), root))
    }

    fn new(dir: &Path, root: &Path) -> Self {
        let hash = digest(&SHA256, root.as_os_str().as_encoded_bytes());
        let name: String = hash.as_ref().iter().map(|b| format!("{b:02x}")).collect();
        Self(dir.join(format!("{name}.json")))
    }

    fn check_dir(&self) -> io::Result<()> {
        let meta = fs::symlink_metadata(self.0.parent().unwrap())?;
        if !meta.is_dir() || meta.permissions().mode() & 0o077 != 0 {
            return Err(io::Error::other(
                "Project settings directory must be private",
            ));
        }
        Ok(())
    }

    pub fn load(&self) -> io::Result<Option<Vec<Source>>> {
        let read = || -> io::Result<Vec<Source>> {
            self.check_dir()?;
            let meta = fs::symlink_metadata(&self.0)?;
            if !meta.is_file() || meta.permissions().mode() & 0o077 != 0 {
                return Err(io::Error::other("Expected a private project settings file"));
            }
            let mut bytes = vec![];
            crate::platform::open_regular(&self.0)?
                .take(MAX_BYTES + 1)
                .read_to_end(&mut bytes)?;
            if bytes.len() as u64 > MAX_BYTES {
                return Err(io::Error::other("Project settings too large"));
            }
            let saved: Saved = serde_json::from_slice(&bytes)?;
            if saved.version != 1
                || saved.sources.len() > MAX_SOURCES + 3
                || saved.sources.is_empty()
            {
                return Err(io::Error::other("Invalid saved project selection"));
            }
            Ok(saved.sources)
        };
        match read() {
            Ok(sources) => Ok(Some(sources)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub fn save(&self, sources: &[Source]) -> io::Result<()> {
        let dir = self.0.parent().unwrap();
        DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
        self.check_dir()?;
        let bytes = serde_json::to_vec(&Saved {
            version: 1,
            sources: sources.to_vec(),
        })?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err(io::Error::other("Project settings too large"));
        }
        let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
        tmp.write_all(&bytes)?;
        tmp.as_file().sync_all()?;
        tmp.persist(&self.0)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_atomic_choices_are_per_root_and_contain_no_log_bodies() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let dir = root.join("settings");
        let a = Settings::new(&dir, &root.join("a/api"));
        let b = Settings::new(&dir, &root.join("b/api"));
        assert!(a.load().unwrap().is_none() && !dir.exists());
        let choices = vec![
            Source::File("log/dev.log".into()),
            Source::Desktop(Host::CodexDesktop),
            Source::CodexTools,
        ];
        a.save(&choices).unwrap();
        assert_eq!(a.load().unwrap().unwrap(), choices);
        assert!(b.load().unwrap().is_none());
        assert_eq!(
            fs::metadata(&a.0).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert!(
            !fs::read_to_string(&a.0)
                .unwrap()
                .contains(root.to_str().unwrap())
        );
        a.save(&choices[..1]).unwrap();
        assert_eq!(a.load().unwrap().unwrap(), choices[..1]);
        fs::write(&a.0, b"broken").unwrap();
        assert!(a.load().is_err());
        assert_eq!(fs::read(&a.0).unwrap(), b"broken");
    }

    #[test]
    fn saved_and_manually_entered_files_cannot_escape_or_duplicate() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let file = |name: &str| Source::File(name.into());
        assert!(files(root, &[]).is_err());
        assert!(files(root, &[file("../outside")]).is_err());
        assert!(files(root, &[file("waiting.log")]).is_ok());
        fs::write(root.join("one"), []).unwrap();
        fs::hard_link(root.join("one"), root.join("two")).unwrap();
        assert!(files(root, &[file("one"), file("two")]).is_err());
        let many = (0..=MAX_SOURCES)
            .map(|i| file(&format!("{i}.log")))
            .collect::<Vec<_>>();
        assert!(files(root, &many).is_err());
    }
}
