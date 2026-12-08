//! OS-specific operations live here so the parser and statistics remain portable.
#[cfg(unix)]
mod unix {
    use rustix::{
        event::{PollFd, PollFlags, Timespec, poll},
        fs::{Mode, OFlags},
    };
    use std::{
        fs::{File, Metadata},
        io::{self, Read},
        os::unix::fs::{FileTypeExt, MetadataExt},
        path::Path,
    };
    pub fn same_file(a: &Metadata, b: &Metadata) -> bool {
        a.dev() == b.dev() && a.ino() == b.ino()
    }
    // A project may be untrusted and the log may rotate. Walk from the root
    // with directory handles so no path component can switch to a symlink
    // between validation and opening the file.
    pub(crate) fn open_project_file(path: &Path) -> io::Result<File> {
        use std::path::Component;
        let mut parts = path.components().peekable();
        if parts.next() != Some(Component::RootDir) {
            return Err(io::Error::other("Expected an absolute project path"));
        }
        let mut parent = File::open("/")?;
        while let Some(part) = parts.next() {
            let Component::Normal(name) = part else {
                return Err(io::Error::other("Invalid project path"));
            };
            let mut flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK;
            if parts.peek().is_some() {
                flags |= OFlags::DIRECTORY;
            }
            parent = File::from(rustix::fs::openat(&parent, name, flags, Mode::empty())?);
        }
        regular(parent)
    }

    pub fn open_regular(path: &Path) -> io::Result<File> {
        let fd = rustix::fs::open(
            path,
            OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NONBLOCK,
            Mode::empty(),
        )?;
        regular(File::from(fd))
    }
    fn regular(file: File) -> io::Result<File> {
        if !file.metadata()?.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "file input must be a regular file; pipe streams through stdin",
            ));
        }
        Ok(file)
    }
    pub struct Stdin {
        file: File,
        polled: bool,
    }
    impl Stdin {
        pub fn open() -> io::Result<Self> {
            Self::from_file(File::from(rustix::io::fcntl_dupfd_cloexec(
                std::io::stdin(),
                3,
            )?))
        }
        fn from_file(file: File) -> io::Result<Self> {
            let meta = file.metadata()?;
            let ty = meta.file_type();
            let polled = if ty.is_file()
                || (ty.is_char_device() && meta.rdev() == std::fs::metadata("/dev/null")?.rdev())
            {
                false
            } else if ty.is_fifo()
                || (ty.is_socket()
                    && rustix::net::sockopt::socket_type(&file)? == rustix::net::SocketType::STREAM)
            {
                true
            } else {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "stdin must be a regular file, pipe, stream socket, or /dev/null",
                ));
            };
            Ok(Self { file, polled })
        }
        pub fn readable(&self) -> io::Result<bool> {
            if !self.polled {
                return Ok(true);
            }
            let ready = readable(&self.file)?;
            // On macOS poll can miss EOF on a drained named FIFO. Recheck
            // only after an idle poll, without blocking or changing the
            // file status flags shared with the process that supplied stdin.
            #[cfg(target_os = "macos")]
            if !ready {
                use rustix::event::{FdSetElement, fd_set_insert, fd_set_num_elements, select};
                use std::os::fd::AsRawFd;
                let fd = self.file.as_raw_fd();
                let mut set = vec![FdSetElement::default(); fd_set_num_elements(1, fd + 1)];
                fd_set_insert(&mut set, fd);
                // SAFETY: the only descriptor in the set is owned by the
                // borrowed File, which stays open throughout the call.
                let result = unsafe {
                    select(
                        fd + 1,
                        Some(&mut set),
                        None,
                        None,
                        Some(&Timespec::default()),
                    )
                };
                return match result {
                    Ok(n) => Ok(n > 0),
                    Err(rustix::io::Errno::INTR) => Ok(false),
                    Err(e) => Err(e.into()),
                };
            }
            Ok(ready)
        }
    }
    impl Read for Stdin {
        fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
            self.file.read(bytes)
        }
    }
    pub(crate) fn readable(file: &impl std::os::fd::AsFd) -> io::Result<bool> {
        let mut fds = [PollFd::new(file, PollFlags::IN)];
        match poll(
            &mut fds,
            Some(&Timespec {
                tv_sec: 0,
                tv_nsec: 100_000_000,
            }),
        ) {
            Ok(n) => Ok(n > 0),
            Err(rustix::io::Errno::INTR) => Ok(false),
            Err(e) => Err(e.into()),
        }
    }
    #[cfg(test)]
    mod tests {
        use super::*;
        use std::{
            io::Write,
            os::{
                fd::OwnedFd,
                unix::net::{UnixDatagram, UnixStream},
            },
        };
        #[test]
        fn redirected_fifo_is_readable_at_eof_after_the_last_record_was_drained() {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("stdin");
            assert!(
                std::process::Command::new("mkfifo")
                    .arg(&path)
                    .status()
                    .unwrap()
                    .success()
            );
            let fd =
                rustix::fs::open(&path, OFlags::RDONLY | OFlags::NONBLOCK, Mode::empty()).unwrap();
            let mut input = Stdin::from_file(File::from(fd)).unwrap();
            let mut writer = File::options().write(true).open(path).unwrap();
            writer.write_all(b"one\n").unwrap();
            let mut bytes = [0; 4];
            assert!(input.readable().unwrap());
            input.read_exact(&mut bytes).unwrap();
            assert_eq!(&bytes, b"one\n");
            assert!(!input.readable().unwrap());
            drop(writer);
            assert!(input.readable().unwrap());
            assert_eq!(input.read(&mut bytes).unwrap(), 0);
        }

        #[test]
        fn stdin_types_and_readiness_are_explicit() {
            let mut null = Stdin::from_file(File::open("/dev/null").unwrap()).unwrap();
            assert!(null.readable().unwrap());
            assert_eq!(null.read(&mut [0; 1]).unwrap(), 0);
            assert!(Stdin::from_file(File::open("/dev/zero").unwrap()).is_err());
            let (socket, mut peer) = UnixStream::pair().unwrap();
            let mut input = Stdin::from_file(File::from(OwnedFd::from(socket))).unwrap();
            assert!(!input.readable().unwrap());
            peer.write_all(b"INFO\n").unwrap();
            assert!(input.readable().unwrap());
            let mut bytes = [0; 5];
            assert_eq!(input.read(&mut bytes).unwrap(), 5);
            assert_eq!(&bytes, b"INFO\n");
            drop(peer);
            assert!(input.readable().unwrap());
            assert_eq!(input.read(&mut bytes).unwrap(), 0);
            let (datagram, _peer) = UnixDatagram::pair().unwrap();
            assert!(Stdin::from_file(File::from(OwnedFd::from(datagram))).is_err());
            let file = tempfile::tempfile().unwrap();
            let regular = Stdin::from_file(file).unwrap();
            assert!(!regular.polled);
        }
    }
}
#[cfg(unix)]
pub use unix::*;
#[cfg(not(unix))]
compile_error!("Tell-Tail currently supports macOS and Linux; a Windows input adapter is planned.");

pub use crate::writer::StdoutWriter;
