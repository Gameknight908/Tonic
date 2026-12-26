//! The file operations Unix and Windows spell differently: permission bits,
//! symlinks and whole-file locks.

use std::fs::File;
use std::io;
use std::path::Path;

/// Set Unix permission bits. Windows has none, so this does nothing there.
pub fn set_mode(path: &Path, mode: u32) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
    }
    #[cfg(not(unix))]
    {
        let _ = (path, mode);
        Ok(())
    }
}

/// Make `link` point at the directory `target`: a symlink on Unix, a junction on
/// Windows, which needs no privilege. `target` must be absolute there.
pub fn link_dir(target: &Path, link: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link)
    }
    #[cfg(windows)]
    {
        junction::create(target, link)
    }
}

/// Remove a link [`link_dir`] made, leaving what it points at alone.
pub fn remove_link(link: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        std::fs::remove_file(link)
    }
    // A junction is a directory to Windows, and `remove_file` refuses it.
    #[cfg(windows)]
    {
        std::fs::remove_dir(link)
    }
}

/// Make `link` point at `target`, a file or a relative path. Not done on
/// Windows: a symlink needs a privilege there, and a junction cannot be either.
pub fn symlink(target: impl AsRef<Path>, link: impl AsRef<Path>) -> io::Result<()> {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link)
    }
    #[cfg(not(unix))]
    {
        let _ = (target.as_ref(), link.as_ref());
        Err(io::Error::new(io::ErrorKind::Unsupported, "symlinks are not made on Windows"))
    }
}

#[cfg(unix)]
mod locks {
    use super::{io, File};
    use rustix::fs::{flock, FlockOperation};

    pub fn lock(f: &File) -> io::Result<()> {
        flock(f, FlockOperation::LockExclusive).map_err(io::Error::from)
    }
    pub fn try_lock(f: &File) -> io::Result<()> {
        flock(f, FlockOperation::NonBlockingLockExclusive).map_err(io::Error::from)
    }
    pub fn try_lock_shared(f: &File) -> io::Result<()> {
        flock(f, FlockOperation::NonBlockingLockShared).map_err(io::Error::from)
    }
    pub fn unlock(f: &File) -> io::Result<()> {
        flock(f, FlockOperation::Unlock).map_err(io::Error::from)
    }
}

/// `LockFileEx`, through the standard library (Rust 1.89).
#[cfg(not(unix))]
#[allow(clippy::incompatible_msrv)]
mod locks {
    use super::{io, File};

    pub fn lock(f: &File) -> io::Result<()> {
        f.lock()
    }
    pub fn try_lock(f: &File) -> io::Result<()> {
        f.try_lock().map_err(io::Error::from)
    }
    pub fn try_lock_shared(f: &File) -> io::Result<()> {
        f.try_lock_shared().map_err(io::Error::from)
    }
    pub fn unlock(f: &File) -> io::Result<()> {
        f.unlock()
    }
}

pub use locks::{lock, try_lock, try_lock_shared, unlock};
