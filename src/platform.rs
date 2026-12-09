//! Cross-platform file opening and security primitives.
//! Salvaged from Tell-Tail v0.7 (MIT) and extended with Windows support.

use std::{
    fs::{File, Metadata},
    io,
    path::{Path, PathBuf},
};

#[cfg(unix)]
mod imp {
    use super::*;
    use rustix::fs::{Mode, OFlags};
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    pub fn file_identity(meta: &Metadata) -> (u64, u64) {
        (meta.dev(), meta.ino())
    }

    /// Walk relative components strictly inside `root` with `openat(..., O_NOFOLLOW | O_DIRECTORY)`
    /// so an untrusted repo cannot swap a symlink between discovery and open, while still working
    /// when ancestor directories above `root` (like `/private` or `0711` `/home`) are execute-only.
    pub fn open_under_root(root: &Path, path: &Path) -> io::Result<File> {
        use std::path::Component;
        let rel = path.strip_prefix(root).map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "target path escapes project root",
            )
        })?;
        let mut parts = rel.components().peekable();
        if parts.peek().is_none() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "expected a file inside project root",
            ));
        }
        let root_fd = rustix::fs::open(
            root,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        )?;
        let mut parent = File::from(root_fd);
        while let Some(part) = parts.next() {
            let Component::Normal(name) = part else {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "invalid project path component",
                ));
            };
            let mut flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK;
            if parts.peek().is_some() {
                flags |= OFlags::DIRECTORY;
            }
            parent = File::from(rustix::fs::openat(&parent, name, flags, Mode::empty())?);
        }
        ensure_regular(parent)
    }

    pub fn open_regular(path: &Path) -> io::Result<File> {
        let fd = rustix::fs::open(
            path,
            OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NONBLOCK,
            Mode::empty(),
        )?;
        ensure_regular(File::from(fd))
    }

    pub fn ensure_private_dir(path: &Path) -> io::Result<()> {
        std::fs::create_dir_all(path)?;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))?;
        Ok(())
    }

    pub fn set_private_file_mode(path: &Path) -> io::Result<()> {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
    }
}

#[cfg(windows)]
mod imp {
    use super::*;

    pub fn file_identity(meta: &Metadata) -> (u64, u64) {
        (meta.len(), 0)
    }

    pub fn open_under_root(root: &Path, path: &Path) -> io::Result<File> {
        if !path.starts_with(root) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "target path escapes project root",
            ));
        }
        let meta = std::fs::symlink_metadata(path)?;
        if meta.file_type().is_symlink() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "symlinks are not allowed for project files",
            ));
        }
        ensure_regular(File::open(path)?)
    }

    pub fn open_regular(path: &Path) -> io::Result<File> {
        ensure_regular(File::open(path)?)
    }

    pub fn ensure_private_dir(path: &Path) -> io::Result<()> {
        std::fs::create_dir_all(path)
    }

    pub fn set_private_file_mode(_path: &Path) -> io::Result<()> {
        Ok(())
    }
}

fn ensure_regular(file: File) -> io::Result<File> {
    if !file.metadata()?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "file input must be a regular file; pipe streams through stdin",
        ));
    }
    Ok(file)
}

pub use imp::{
    ensure_private_dir, file_identity, open_regular, open_under_root, set_private_file_mode,
};

/// Strictly open a regular file strictly inside `root` with `O_NOFOLLOW` on every
/// relative component and read at most `max_bytes` bytes (rejecting symlinks,
/// FIFOs, directories, or oversized files).
pub fn read_regular_under_root(root: &Path, path: &Path, max_bytes: usize) -> io::Result<Vec<u8>> {
    use io::Read;
    let file = open_under_root(root, path)?;
    let mut buf = Vec::new();
    file.take((max_bytes + 1) as u64).read_to_end(&mut buf)?;
    if buf.len() > max_bytes {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "file exceeds bounded metadata read limit",
        ));
    }
    Ok(buf)
}

/// Resolve the private per-user data directory for Tell-Tail v2 (`tt`).
/// Respects `TT_DATA_DIR` for isolated testing, then OS-standard private paths.
pub fn data_dir() -> io::Result<PathBuf> {
    if let Some(dir) = std::env::var_os("TT_DATA_DIR").filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(dir));
    }
    #[cfg(target_os = "macos")]
    {
        let home = home_dir()?;
        Ok(home.join("Library/Application Support/tell-tail-v2"))
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Some(xdg) = std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
            return Ok(PathBuf::from(xdg).join("tell-tail-v2"));
        }
        Ok(home_dir()?.join(".local/share/tell-tail-v2"))
    }
    #[cfg(windows)]
    {
        if let Some(local) = std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()) {
            return Ok(PathBuf::from(local).join("tell-tail-v2"));
        }
        Ok(home_dir()?.join(".tell-tail-v2"))
    }
}

pub fn home_dir() -> io::Result<PathBuf> {
    #[cfg(unix)]
    let key = "HOME";
    #[cfg(windows)]
    let key = "USERPROFILE";
    std::env::var_os(key)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "home directory not set"))
}

pub fn socket_path() -> io::Result<PathBuf> {
    if let Some(path) = std::env::var_os("TT_SOCKET").filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(path));
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    if let Some(xdg) = std::env::var_os("XDG_RUNTIME_DIR").filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(xdg).join("tell-tail-v2/run.sock"));
    }
    Ok(data_dir()?.join("run.sock"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_regular_under_root_bounds_size_and_rejects_symlinks() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("meta");
        let sub = root.join("sub");
        std::fs::create_dir_all(&sub).unwrap();

        let ok_file = sub.join("ok.json");
        std::fs::write(&ok_file, b"{\"ok\":true}").unwrap();
        let bytes = read_regular_under_root(&root, &ok_file, 64).unwrap();
        assert_eq!(bytes, b"{\"ok\":true}");

        let big_file = sub.join("big.json");
        std::fs::write(&big_file, vec![b'x'; 128]).unwrap();
        assert!(read_regular_under_root(&root, &big_file, 64).is_err());

        #[cfg(unix)]
        {
            let outside = tmp.path().join("secret.txt");
            std::fs::write(&outside, b"top-secret").unwrap();
            let link = sub.join("link.json");
            std::os::unix::fs::symlink(&outside, &link).unwrap();
            assert!(
                read_regular_under_root(&root, &link, 64).is_err(),
                "must reject symlinked metadata files under root"
            );
        }
    }
}
