//! Reading and replacing the owner's own settings files (`tool_files.*`), and reading rule files.
//!
//! A [`Dir`] is an open directory, so a file is read, compared and replaced in the same place even
//! when the path changes meanwhile. A read ends at a size, and a pipe or a device is an error
//! instead of a wait without end. A save writes a new file and renames it over the old one.

use crate::{Result, WorkspaceError};
use std::ffi::{CStr, CString, OsString};
use std::fs::File;
use std::io::Read;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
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

fn taken(name: &str, e: std::io::Error) -> WorkspaceError {
    match e.kind() {
        std::io::ErrorKind::AlreadyExists => WorkspaceError::DestinationExists(name.into()),
        _ => e.into(),
    }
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

    /// Another handle on the same folder.
    pub fn try_clone(&self) -> Result<Dir> {
        Ok(Dir {
            fd: self.fd.try_clone()?,
        })
    }

    /// The folder `name` inside this one, opened without following a link.
    pub fn subdir(&self, name: &str) -> Result<Dir> {
        let name = c_name(name)?;
        let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW;
        let fd = open_at(self.fd.as_raw_fd(), &name, flags, 0)?;
        Ok(Dir { fd })
    }

    /// Makes a folder that only the owner reads; `DestinationExists` when the name is taken.
    pub fn mkdir(&self, name: &str) -> Result<()> {
        let cname = c_name(name)?;
        cvt(unsafe { libc::mkdirat(self.fd.as_raw_fd(), cname.as_ptr(), 0o700) })
            .map(|_| ())
            .map_err(|e| taken(name, e))
    }

    /// Creates a new file that only the owner reads and writes, and nobody runs.
    pub fn create_private(&self, name: &str) -> Result<File> {
        let cname = c_name(name)?;
        let flags =
            libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_NOCTTY;
        let fd = open_at(self.fd.as_raw_fd(), &cname, flags, 0o600).map_err(|e| taken(name, e))?;
        Ok(File::from(fd))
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

    /// Gives the file `from` the name `to`, both in this directory. Never replaces anything:
    /// fails with `DestinationExists` when `to` is taken. Also on a disk without hard links.
    pub fn move_new(&self, from: &str, to: &str) -> Result<()> {
        self.move_new_with(from, to, |from, to| self.link(from, to))
    }

    fn move_new_with(
        &self,
        from: &str,
        to: &str,
        link: impl FnOnce(&str, &str) -> Result<()>,
    ) -> Result<()> {
        match link(from, to) {
            Ok(()) => self.unlink(from),
            Err(e @ WorkspaceError::DestinationExists(_)) => Err(e),
            // The name is taken first, so that what the rename goes over is ours and empty.
            Err(_) => {
                drop(self.create_private(to)?);
                self.rename(from, to).inspect_err(|_| {
                    let _ = self.unlink(to);
                })
            }
        }
    }

    /// Flushes the directory's entries (a rename or a new name) to disk.
    pub fn sync(&self) -> Result<()> {
        cvt(unsafe { libc::fsync(self.fd.as_raw_fd()) })?;
        Ok(())
    }

    /// The names in this folder.
    pub fn names(&self) -> Result<Vec<OsString>> {
        // Its own handle: the place in a listing is shared by copies of one.
        let dot = CString::new(".").expect("no NUL");
        let flags = libc::O_RDONLY | libc::O_DIRECTORY;
        let fd = open_at(self.fd.as_raw_fd(), &dot, flags, 0)?;
        let stream = unsafe { libc::fdopendir(fd.as_raw_fd()) };
        if stream.is_null() {
            return Err(std::io::Error::last_os_error().into());
        }
        // The stream owns it now, and closes it.
        std::mem::forget(fd);
        let mut names = Vec::new();
        loop {
            let entry = unsafe { libc::readdir(stream) };
            if entry.is_null() {
                break;
            }
            let name = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) }.to_bytes();
            if name != b"." && name != b".." {
                names.push(OsString::from_vec(name.to_vec()));
            }
        }
        unsafe { libc::closedir(stream) };
        Ok(names)
    }

    fn unlink_raw(&self, name: &CStr, flags: libc::c_int) -> std::io::Result<()> {
        cvt(unsafe { libc::unlinkat(self.fd.as_raw_fd(), name.as_ptr(), flags) }).map(|_| ())
    }

    /// Removes an empty folder; a link of that name is not one.
    pub fn rmdir(&self, name: &str) -> Result<()> {
        Ok(self.unlink_raw(&c_name(name)?, libc::AT_REMOVEDIR)?)
    }

    fn folder_below(&self, path: &[CString]) -> std::io::Result<Dir> {
        let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW;
        let mut dir = Dir {
            fd: self.fd.try_clone()?,
        };
        for name in path {
            dir.fd = open_at(dir.fd.as_raw_fd(), name, flags, 0)?;
        }
        Ok(dir)
    }

    /// Removes all that is in this folder. A link is removed and never followed, and only two
    /// folders are open at a time, however deep it is.
    pub fn remove_contents(&self) -> Result<()> {
        // A folder is looked at once, and removed when what was below it is gone.
        let mut open: Vec<(Vec<CString>, bool)> = vec![(Vec::new(), false)];
        while let Some((path, emptied)) = open.pop() {
            if emptied {
                if let Some((name, above)) = path.split_last() {
                    self.folder_below(above)?
                        .unlink_raw(name, libc::AT_REMOVEDIR)?;
                }
                continue;
            }
            let dir = self.folder_below(&path)?;
            open.push((path.clone(), true));
            for name in dir.names()? {
                let name = CString::new(name.into_vec()).expect("no NUL in a name");
                if dir.unlink_raw(&name, 0).is_err() {
                    let mut below = path.clone();
                    below.push(name);
                    open.push((below, false));
                }
            }
        }
        Ok(())
    }

    /// Removes a non-directory entry (a symlink is removed, not followed).
    pub fn unlink(&self, name: &str) -> Result<()> {
        let name = c_name(name)?;
        cvt(unsafe { libc::unlinkat(self.fd.as_raw_fd(), name.as_ptr(), 0) })?;
        Ok(())
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_name_is_given_without_hard_links_and_over_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let open = Dir::open(&dir.path().canonicalize().unwrap()).unwrap();
        std::fs::write(dir.path().join("HEAD"), "ref").unwrap();
        std::fs::write(dir.path().join("taken"), "mine").unwrap();
        let no_links =
            |_: &str, _: &str| Err(std::io::Error::from_raw_os_error(libc::ENOTSUP).into());
        let over = open.move_new_with("HEAD", "taken", no_links);
        assert!(matches!(over, Err(WorkspaceError::DestinationExists(_))));
        assert_eq!(std::fs::read(dir.path().join("taken")).unwrap(), b"mine");
        open.move_new_with("HEAD", "HEAD_", no_links).unwrap();
        assert_eq!(std::fs::read(dir.path().join("HEAD_")).unwrap(), b"ref");
        assert!(!dir.path().join("HEAD").exists());
    }
}
