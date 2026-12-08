//! Project discovery inspects names and file identities, never file contents.
use crate::file_policy::valid_path;
use std::{
    collections::{HashSet, VecDeque},
    fs, io,
    os::unix::fs::MetadataExt,
    path::{Component, Path, PathBuf},
};

const VISITS: usize = 8192;
const DEPTH: usize = 5;
const CANDIDATES: usize = 256;

#[derive(Default)]
pub struct Discovery {
    pub files: Vec<PathBuf>,
    pub partial: bool,
}

fn log_name(path: &Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(|ext| {
            ["log", "jsonl", "ndjson"]
                .iter()
                .any(|e| ext.eq_ignore_ascii_case(e))
        })
}

// Check each component, including parents of waiting files, on every launch.
pub fn resolve(root: &Path, relative: &Path) -> io::Result<PathBuf> {
    let invalid = || io::Error::other("Use a relative project file without links or '..'");
    if !valid_path(relative) || relative.to_str().is_none() || !valid_path(&root.join(relative)) {
        return Err(invalid());
    }
    let mut path = root.to_owned();
    for part in relative.components() {
        let Component::Normal(name) = part else {
            return Err(invalid());
        };
        path.push(name);
        match fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_file() && path == root.join(relative) => (),
            Ok(meta) if meta.is_dir() && path != root.join(relative) => (),
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            _ => return Err(invalid()),
        }
    }
    Ok(path)
}

pub fn discover(root: &Path) -> io::Result<Discovery> {
    let mut result = Discovery::default();
    let mut pending = VecDeque::from([(PathBuf::new(), 0)]);
    let mut remaining = VISITS;
    let mut identities = HashSet::new();
    while let Some((dir, depth)) = pending.pop_front() {
        let entries = match fs::read_dir(root.join(&dir)) {
            Ok(entries) => entries,
            Err(e) if depth == 0 => return Err(e),
            Err(_) => {
                result.partial = true;
                continue;
            }
        };
        let mut children = vec![];
        for entry in entries {
            if remaining == 0 {
                result.partial = true;
                break;
            }
            remaining -= 1;
            let Ok(entry) = entry else {
                result.partial = true;
                continue;
            };
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            if name.starts_with('.') {
                continue;
            }
            let Ok(kind) = entry.file_type() else {
                result.partial = true;
                continue;
            };
            let path = dir.join(name);
            if kind.is_dir()
                && !matches!(
                    name,
                    "node_modules"
                        | "target"
                        | "vendor"
                        | "dist"
                        | "build"
                        | "__pycache__"
                        | "venv"
                )
            {
                if depth < DEPTH {
                    children.push(path);
                } else {
                    result.partial = true;
                }
            } else if kind.is_file() && log_name(&path) && valid_path(&root.join(&path)) {
                let Ok(meta) = entry.metadata() else {
                    result.partial = true;
                    continue;
                };
                if identities.insert((meta.dev(), meta.ino())) {
                    result.files.push(path);
                    if result.files.len() == CANDIDATES {
                        result.partial = true;
                        break;
                    }
                }
            }
        }
        if result.files.len() == CANDIDATES || remaining == 0 {
            result.partial = true;
            break;
        }
        children.sort_by(|a, b| {
            let priority =
                |p: &Path| !matches!(p.file_name().and_then(|n| n.to_str()), Some("log" | "logs"));
            priority(a).cmp(&priority(b)).then(a.cmp(b))
        });
        pending.extend(children.into_iter().map(|d| (d, depth + 1)));
    }
    result.files.sort();
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn nested_logs_exclude_dependencies_links_and_duplicate_inodes() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        for path in [
            "a.log",
            "logs/dev errors.JSONL",
            "app/data.ndjson",
            "app/data.json",
            ".env.log",
            ".git/head.log",
            "target/test.log",
            "app/node_modules/pkg/b.log",
            "app/control\n.log",
        ] {
            let file = root.join(path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, []).unwrap();
        }
        symlink(root, root.join("cycle")).unwrap();
        symlink(root.join("a.log"), root.join("linked.log")).unwrap();
        fs::hard_link(root.join("a.log"), root.join("app/duplicate.log")).unwrap();
        let found = discover(root).unwrap();
        assert!(!found.partial);
        assert_eq!(
            found.files,
            ["a.log", "app/data.ndjson", "logs/dev errors.JSONL"].map(PathBuf::from)
        );
        for path in [
            "",
            "/tmp/a.log",
            "../other",
            "cycle/missing.log",
            "linked.log",
            "a.log/child",
            "app",
        ] {
            assert!(resolve(root, Path::new(path)).is_err(), "{path}");
        }
        assert_eq!(
            resolve(root, Path::new("new/log")).unwrap(),
            root.join("new/log")
        );
    }

    #[test]
    fn depth_and_result_limits_are_reported() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let deep = root.join("a/b/c/d/e/f");
        fs::create_dir_all(&deep).unwrap();
        fs::write(deep.join("deep.log"), []).unwrap();
        let found = discover(root).unwrap();
        assert!(found.files.is_empty() && found.partial);
        for i in 0..=CANDIDATES {
            fs::write(root.join(format!("{i}.log")), []).unwrap();
        }
        let found = discover(root).unwrap();
        assert!(found.partial);
        assert_eq!(found.files.len(), CANDIDATES);
    }
}

pub mod agents;
pub(crate) mod opencode;
pub(crate) mod pi;
pub mod scope;
pub mod settings;
