//! The only way this crate reads or writes files in directories an agent can write.
//!
//! Plain `fs::read` / `fs::write` / `fs::copy` follow symlinks and block on
//! FIFOs. In an agent-writable directory that lets the agent redirect a Core
//! write onto any file the owner can write, or hang Core. Everything here goes
//! through a [`Dir`], a directory file descriptor opened without following
//! symlinks, and then:
//!
//! - **reads** `openat` the entry with `O_NOFOLLOW | O_NONBLOCK | O_NOCTTY`,
//!   `fstat` the *descriptor* (regular file, size cap) and read from that same
//!   descriptor, so there is no check-then-open window and a FIFO fails the
//!   `fstat` instead of blocking;
//! - **writes** create a new file with an unpredictable name using
//!   `O_CREAT | O_EXCL | O_NOFOLLOW`, then `renameat` it over the target (rename
//!   replaces the directory entry, it never writes through a symlink);
//! - lock files that git must also see (`<ref>.lock`) keep git's predictable
//!   name but are opened `O_CREAT | O_EXCL | O_NOFOLLOW`, which fails on any
//!   existing entry, including a symlink.
//!
//! Paths must be absolute and are walked one component at a time, each opened
//! with `O_NOFOLLOW | O_DIRECTORY`, so a symlink anywhere on the path is an error
//! (callers pass canonical paths).

use crate::{Result, WorkspaceError};
use std::ffi::CString;
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path};

fn refused(what: &str, why: &str) -> WorkspaceError {
    WorkspaceError::Refused(what.into(), why.to_string())
}

fn c_name(name: &str) -> Result<CString> {
    if name.is_empty() || name == "." || name == ".." || name.contains('/') || name.contains('\0') {
        return Err(refused(name, "not a single path component"));
    }
    Ok(CString::new(name).expect("no NUL"))
}

fn cvt(ret: libc::c_int) -> std::io::Result<libc::c_int> {
    if ret < 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(ret)
    }
}

fn open_at(
    dir: RawFd,
    name: &CString,
    flags: libc::c_int,
    mode: libc::mode_t,
) -> std::io::Result<OwnedFd> {
    let fd = cvt(unsafe {
        libc::openat(
            dir,
            name.as_ptr(),
            flags | libc::O_CLOEXEC,
            mode as libc::c_uint,
        )
    })?;
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

/// A directory opened without following symlinks.
pub struct Dir {
    fd: OwnedFd,
}

impl Dir {
    /// Opens an absolute path, refusing any symlink on the way.
    pub fn open(path: &Path) -> Result<Dir> {
        if !path.is_absolute() {
            return Err(refused(&path.display().to_string(), "path is not absolute"));
        }
        let root = CString::new("/").expect("no NUL");
        let mut fd = open_at(libc::AT_FDCWD, &root, libc::O_RDONLY | libc::O_DIRECTORY, 0)?;
        for component in path.components() {
            match component {
                Component::RootDir => {}
                Component::Normal(name) => {
                    let name = CString::new(name.as_bytes())
                        .map_err(|_| refused(&path.display().to_string(), "NUL in path"))?;
                    fd = open_at(
                        fd.as_raw_fd(),
                        &name,
                        libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW,
                        0,
                    )?;
                }
                _ => {
                    return Err(refused(
                        &path.display().to_string(),
                        "path is not canonical",
                    ))
                }
            }
        }
        Ok(Dir { fd })
    }

    /// A child directory (never through a symlink).
    pub fn sub(&self, name: &str) -> Result<Dir> {
        let name = c_name(name)?;
        let fd = open_at(
            self.fd.as_raw_fd(),
            &name,
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW,
            0,
        )?;
        Ok(Dir { fd })
    }

    /// A child directory, created if absent.
    pub fn sub_or_create(&self, name: &str) -> Result<Dir> {
        match self.sub(name) {
            Ok(dir) => Ok(dir),
            Err(WorkspaceError::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => {
                self.mkdir(name)?;
                self.sub(name)
            }
            Err(e) => Err(e),
        }
    }

    /// Creates a child directory; fails if the name exists (even as a symlink).
    pub fn mkdir(&self, name: &str) -> Result<()> {
        let name = c_name(name)?;
        cvt(unsafe { libc::mkdirat(self.fd.as_raw_fd(), name.as_ptr(), 0o755) })?;
        Ok(())
    }

    /// Opens a regular file for reading without following a symlink and without
    /// blocking; the caller reads from (and `fstat`s) the returned descriptor.
    pub fn open_regular_for_read(&self, name: &str, max: u64) -> Result<Option<File>> {
        let cname = c_name(name)?;
        let fd = match open_at(
            self.fd.as_raw_fd(),
            &cname,
            libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY,
            0,
        ) {
            Ok(fd) => fd,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        let mut stat: libc::stat = unsafe { std::mem::zeroed() };
        cvt(unsafe { libc::fstat(fd.as_raw_fd(), &mut stat) })?;
        if stat.st_mode & libc::S_IFMT != libc::S_IFREG {
            return Err(refused(name, "not a regular file"));
        }
        if stat.st_size as u64 > max {
            return Err(refused(name, "file too large"));
        }
        Ok(Some(File::from(fd)))
    }

    /// Reads a regular file of at most `max` bytes. `None` if it does not exist.
    pub fn read(&self, name: &str, max: u64) -> Result<Option<Vec<u8>>> {
        let Some(file) = self.open_regular_for_read(name, max)? else {
            return Ok(None);
        };
        let mut bytes = Vec::new();
        file.take(max + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > max {
            return Err(refused(name, "file grew past the size cap"));
        }
        Ok(Some(bytes))
    }

    /// Copies a regular file (read from one descriptor) into `destination`, a
    /// file in a directory Core owns. Returns false if the source is absent.
    pub fn copy_to(&self, name: &str, destination: &Path, max: u64) -> Result<bool> {
        let Some(file) = self.open_regular_for_read(name, max)? else {
            return Ok(false);
        };
        let mut out = File::create(destination)?;
        let copied = std::io::copy(&mut file.take(max + 1), &mut out)?;
        if copied > max {
            return Err(refused(name, "file grew past the size cap"));
        }
        Ok(true)
    }

    /// Creates a new file that must not exist (`O_EXCL | O_NOFOLLOW`).
    pub fn create_new(&self, name: &str) -> Result<File> {
        let cname = c_name(name)?;
        let fd = open_at(
            self.fd.as_raw_fd(),
            &cname,
            libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_NOCTTY,
            0o644,
        )
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::AlreadyExists {
                WorkspaceError::DestinationExists(name.into())
            } else {
                e.into()
            }
        })?;
        Ok(File::from(fd))
    }

    /// Creates a new file with the given content; fails if the name exists.
    pub fn write_new(&self, name: &str, bytes: &[u8]) -> Result<()> {
        let mut file = self.create_new(name)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        Ok(())
    }

    /// Replaces `name` with `bytes`: unpredictable temporary name, then rename.
    pub fn atomic_write(&self, name: &str, bytes: &[u8]) -> Result<()> {
        c_name(name)?;
        let temporary = format!(".switchyard-{}.tmp", uuid::Uuid::new_v4().simple());
        let result = (|| -> Result<()> {
            self.write_new(&temporary, bytes)?;
            self.rename(&temporary, name)
        })();
        if result.is_err() {
            let _ = self.unlink(&temporary);
        }
        result
    }

    /// `renameat` within this directory. Replaces the target entry itself; it
    /// never follows a symlink at the target.
    pub fn rename(&self, from: &str, to: &str) -> Result<()> {
        let (from, to) = (c_name(from)?, c_name(to)?);
        cvt(unsafe {
            libc::renameat(
                self.fd.as_raw_fd(),
                from.as_ptr(),
                self.fd.as_raw_fd(),
                to.as_ptr(),
            )
        })?;
        Ok(())
    }

    /// A new name `to` for the file `from`, both in this directory (`linkat`). Fails with
    /// `DestinationExists` when `to` is taken, so it never replaces anything.
    pub fn link(&self, from: &str, to: &str) -> Result<()> {
        let (cfrom, cto) = (c_name(from)?, c_name(to)?);
        let rc = unsafe {
            libc::linkat(
                self.fd.as_raw_fd(),
                cfrom.as_ptr(),
                self.fd.as_raw_fd(),
                cto.as_ptr(),
                0,
            )
        };
        cvt(rc).map(|_| ()).map_err(|e| {
            if e.kind() == std::io::ErrorKind::AlreadyExists {
                WorkspaceError::DestinationExists(to.into())
            } else {
                e.into()
            }
        })
    }

    /// Flushes the directory's entries (a rename or a new name) to disk.
    pub fn sync(&self) -> Result<()> {
        cvt(unsafe { libc::fsync(self.fd.as_raw_fd()) })?;
        Ok(())
    }

    /// Removes a non-directory entry (a symlink is removed, not followed).
    pub fn unlink(&self, name: &str) -> Result<()> {
        let name = c_name(name)?;
        cvt(unsafe { libc::unlinkat(self.fd.as_raw_fd(), name.as_ptr(), 0) })?;
        Ok(())
    }
}

/// Reads a small file by absolute path through [`Dir`] (no symlinks, no FIFOs).
pub fn read_file(path: &Path, max: u64) -> Result<Option<Vec<u8>>> {
    let (parent, name) = split(path)?;
    match Dir::open(parent) {
        Ok(dir) => dir.read(&name, max),
        // A missing parent (or a file where a directory should be) means the
        // file does not exist; a symlink or FIFO on the way stays an error.
        Err(WorkspaceError::Io(e))
            if e.kind() == std::io::ErrorKind::NotFound
                || e.raw_os_error() == Some(libc::ENOTDIR) =>
        {
            Ok(None)
        }
        Err(e) => Err(e),
    }
}

/// First line of a small file (trimmed), through [`Dir`].
pub fn read_first_line(path: &Path) -> Result<String> {
    let bytes =
        read_file(path, 4096)?.ok_or_else(|| refused(&path.display().to_string(), "missing"))?;
    let text = String::from_utf8_lossy(&bytes);
    Ok(text.lines().next().unwrap_or("").trim().to_string())
}

fn split(path: &Path) -> Result<(&Path, String)> {
    let parent = path
        .parent()
        .ok_or_else(|| refused(&path.display().to_string(), "no parent"))?;
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| refused(&path.display().to_string(), "unusable file name"))?;
    Ok((parent, name.to_string()))
}

/// Reads a regular file that may be reached through symlinks (rule files are
/// often `CLAUDE.md -> AGENTS.md`). Read-only: it never blocks on a FIFO and
/// checks the opened descriptor, not the path. `None` if it is absent or not a
/// small regular file.
pub fn read_file_following_symlinks(path: &Path, max: u64) -> Option<Vec<u8>> {
    let c_path = CString::new(path.as_os_str().as_bytes()).ok()?;
    let fd = open_at(
        libc::AT_FDCWD,
        &c_path,
        libc::O_RDONLY | libc::O_NONBLOCK | libc::O_NOCTTY,
        0,
    )
    .ok()?;
    let mut stat: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::fstat(fd.as_raw_fd(), &mut stat) } < 0
        || stat.st_mode & libc::S_IFMT != libc::S_IFREG
        || stat.st_size as u64 > max
    {
        return None;
    }
    let mut bytes = Vec::new();
    File::from(fd).take(max + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= max).then_some(bytes)
}
