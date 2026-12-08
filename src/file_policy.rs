//! Bounds and identity for added log files. The owner chooses relative vs
//! absolute paths, parser settings, start position and persistence.
use crate::platform;
use std::{fs, path::Path};

pub const MAX_SOURCES: usize = 16;
pub(crate) const MAX_PATH_BYTES: usize = 4096;

pub(crate) fn valid_name(name: &str) -> bool {
    !name.trim().is_empty() && name.len() <= 120 && !name.chars().any(char::is_control)
}

pub(crate) fn valid_path(path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && path != Path::new("-")
        && path.as_os_str().len() <= MAX_PATH_BYTES
        && !path.to_string_lossy().chars().any(char::is_control)
}

pub(crate) fn duplicate(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    if let (Ok(x), Ok(y)) = (fs::metadata(a), fs::metadata(b)) {
        return platform::same_file(&x, &y);
    }
    // A waiting log has no inode yet. Resolve its directory so that two
    // paths through a symlink cannot start followers for the same future file.
    let resolve = |p: &Path| {
        let path = std::path::absolute(p).unwrap_or_else(|_| p.to_owned());
        if let (Some(parent), Some(name)) = (path.parent(), path.file_name())
            && let Ok(dir) = fs::canonicalize(parent)
        {
            return dir.join(name);
        }
        path
    };
    resolve(a) == resolve(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_path_bytes_before_touching_the_filesystem() {
        let boundary = "é".repeat(2048);
        assert!(valid_path(Path::new(&boundary)));
        assert!(!valid_path(Path::new(&format!("{boundary}a"))));
        for invalid in ["", "-", "a\0b", "a\nb"] {
            assert!(!valid_path(Path::new(invalid)));
        }
        assert!(valid_path(Path::new("relative/worker.log")));
    }
}
