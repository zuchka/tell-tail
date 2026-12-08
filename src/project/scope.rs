//! Evidence computed at the local reader boundary, before admitting a call.
//! A checkout path, its inode and its filesystem must all still agree.
use ring::digest::{Context, SHA256};
use std::{os::unix::fs::MetadataExt, path::Path, sync::Arc};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct Project(pub(crate) [u8; 16]);

fn canonical(path: &Path) -> Option<std::path::PathBuf> {
    if !path.is_absolute()
        || path.as_os_str().as_encoded_bytes().starts_with(b"//")
        || path.as_os_str().len() > 4096
    {
        return None;
    }
    path.canonicalize().ok().filter(|p| p.is_dir())
}

impl Project {
    pub fn at(root: &Path) -> Option<Self> {
        Self::directory(&canonical(root)?)
    }

    fn directory(path: &Path) -> Option<Self> {
        let meta = path.metadata().ok()?;
        let mut hash = Context::new(&SHA256);
        hash.update(b"tell-tail-local-root-v1");
        hash.update(&meta.dev().to_be_bytes());
        hash.update(&meta.ino().to_be_bytes());
        hash.update(path.as_os_str().as_encoded_bytes());
        Some(Self(hash.finish().as_ref()[..16].try_into().ok()?))
    }

    // An opaque native project ID is useful only after the service has
    // independently associated it with the selected local root.
    pub fn verified_service(
        root: &Path,
        reported: &Path,
        expected: &str,
        actual: &str,
    ) -> Option<Self> {
        let project = Self::at(root)?;
        (!expected.is_empty() && expected == actual && Self::at(reported)? == project)
            .then_some(project)
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Evidence(Arc<[Project]>);

impl Evidence {
    pub fn local(cwd: &Path) -> Self {
        let Some(path) = canonical(cwd) else {
            return Self::default();
        };
        let mut projects = vec![];
        for dir in path.ancestors().take(32) {
            let Some(id) = Project::directory(dir) else {
                break;
            };
            projects.push(id);
            // Do not cross into the enclosing checkout from a nested worktree.
            if dir.join(".git").try_exists().unwrap_or(true) {
                break;
            }
        }
        Self(projects.into())
    }

    pub fn matches(&self, root: Project) -> bool {
        self.0.contains(&root)
    }

    pub fn workspace(roots: &[std::path::PathBuf]) -> Self {
        match roots {
            [only] => Self::local(only),
            _ => Self::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink};
    #[test]
    fn only_verified_local_evidence_crosses_the_reader_boundary() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        let other = dir.path().join("repo-other");
        let nested = root.join("src");
        fs::create_dir_all(&nested).unwrap();
        fs::create_dir(&other).unwrap();
        symlink(&nested, dir.path().join("link")).unwrap();
        let id = Project::at(&root).unwrap();
        let before = Evidence::local(&dir.path().join("link"));
        assert!(before.matches(id));
        assert!(!Evidence::local(&other).matches(id));
        assert!(!Evidence::workspace(&[root.clone(), other.clone()]).matches(id));
        for invalid in ["", "ssh://remote/repo", "//remote/repo", "relative"] {
            assert!(!Evidence::local(Path::new(invalid)).matches(id));
        }
        assert_eq!(Project::verified_service(&root, &root, "a", "a"), Some(id));
        assert_eq!(Project::verified_service(&root, &other, "a", "a"), None);
        assert_eq!(Project::verified_service(&root, &root, "a", "b"), None);
        fs::write(nested.join(".git"), []).unwrap();
        assert!(!Evidence::local(&nested).matches(id));
        let moved = dir.path().join("moved");
        fs::rename(&root, &moved).unwrap();
        fs::create_dir(&root).unwrap();
        assert!(!before.matches(Project::at(&moved).unwrap()));
        assert!(!before.matches(Project::at(&root).unwrap()));
    }
}
