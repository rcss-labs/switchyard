//! What the root helper does: check everything again on a private copy, then run the system's own
//! installer.

use crate::manifest::{PackageCheck, MAX_MANIFEST_BYTES};
use crate::{io, Manifest, Package, PublicKey, UpdateError};
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;

/// The files Core prepared. All of them belong to the owner's account, so none is trusted.
pub struct Request<'a> {
    pub manifest: &'a Path,
    pub signature: &'a Path,
    pub package: &'a Path,
}

pub struct Policy<'a> {
    pub key: &'a PublicKey,
    /// Version of the installed helper.
    pub installed: &'a str,
    pub target: &'a str,
    /// Root-owned directory in which the private copy is made.
    pub work_dir: &'a Path,
}

fn open_plain(path: &Path) -> Result<File, UpdateError> {
    let what = || format!("cannot open {}", path.display());
    // no links and no pipes: a file to read, nothing that could make root wait or look elsewhere
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(path)
        .map_err(io(what()))?;
    if !file.metadata().map_err(io(what()))?.is_file() {
        return Err(UpdateError::Unsupported(format!(
            "{} is not a file",
            path.display()
        )));
    }
    Ok(file)
}

fn read_small(path: &Path) -> Result<Vec<u8>, UpdateError> {
    let mut out = Vec::new();
    open_plain(path)?
        .take(MAX_MANIFEST_BYTES + 1)
        .read_to_end(&mut out)
        .map_err(io(format!("cannot read {}", path.display())))?;
    if out.len() as u64 > MAX_MANIFEST_BYTES {
        return Err(UpdateError::BadManifest("it is too large".into()));
    }
    Ok(out)
}

/// A checked package in a directory only root can change. Removed when dropped.
#[derive(Debug)]
pub struct Checked {
    pub version: String,
    pub path: PathBuf,
    dir: PathBuf,
}

impl Drop for Checked {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn private_dir(parent: &Path) -> Result<PathBuf, UpdateError> {
    let template = parent.join("switchyard-update.XXXXXX");
    let mut raw = std::ffi::CString::new(template.as_os_str().as_encoded_bytes())
        .map_err(|_| UpdateError::Unsupported("bad work directory".into()))?
        .into_bytes_with_nul();
    // SAFETY: `raw` is a writable, NUL-terminated buffer, which is what mkdtemp(3) asks for.
    if unsafe { libc::mkdtemp(raw.as_mut_ptr().cast()) }.is_null() {
        return Err(io("cannot make a private directory")(
            std::io::Error::last_os_error(),
        ));
    }
    raw.pop();
    use std::os::unix::ffi::OsStringExt;
    let dir = PathBuf::from(std::ffi::OsString::from_vec(raw));
    // mkdtemp makes it 0700; it stays closed until the package has passed its check
    Ok(dir)
}

/// apt reads packages as its own unprivileged user, so a checked package is opened up.
fn open_up(dir: &Path, file: &Path) -> Result<(), UpdateError> {
    std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o644))
        .map_err(io("cannot open up the checked package"))?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o755))
        .map_err(io("cannot open up the private directory"))
}

fn copy_checked(from: &Path, to: &Path, package: &Package) -> Result<(), UpdateError> {
    let mut source = open_plain(from)?;
    let mut target = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(to)
        .map_err(io("cannot copy the package"))?;
    let mut check = PackageCheck::new(package);
    let mut buffer = vec![0u8; 1 << 16];
    loop {
        let n = source
            .read(&mut buffer)
            .map_err(io("cannot read the package"))?;
        if n == 0 {
            break;
        }
        check.update(&buffer[..n])?;
        target
            .write_all(&buffer[..n])
            .map_err(io("cannot copy the package"))?;
    }
    target.sync_all().map_err(io("cannot copy the package"))?;
    check.finish()
}

/// Verifies the request and returns a private, checked copy of the package.
pub fn check(request: &Request, policy: &Policy) -> Result<Checked, UpdateError> {
    let manifest = Manifest::verify(
        &read_small(request.manifest)?,
        &read_small(request.signature)?,
        policy.key,
    )?;
    let version = manifest.require_newer_than(policy.installed)?;
    let package = manifest.package(policy.target)?;
    let dir = private_dir(policy.work_dir)?;
    let checked = Checked {
        version: version.to_string(),
        path: dir.join(&package.file),
        dir,
    };
    copy_checked(request.package, &checked.path, package)?;
    open_up(&checked.dir, &checked.path)?;
    Ok(checked)
}

/// The system's own installer, with nothing from the caller's environment.
pub fn installer(package: &Path, mac: bool) -> Command {
    let mut cmd = if mac {
        let mut c = Command::new("/usr/sbin/installer");
        c.arg("-pkg").arg(package).args(["-target", "/"]);
        c
    } else {
        let mut c = Command::new("/usr/bin/apt-get");
        c.args([
            "install",
            "--yes",
            "--no-remove",
            "-o",
            "DPkg::Lock::Timeout=120",
        ])
        .arg(package);
        c
    };
    cmd.env_clear()
        .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
        .env("LANG", "C.UTF-8")
        .env("DEBIAN_FRONTEND", "noninteractive")
        .env("NEEDRESTART_SUSPEND", "1")
        .current_dir("/");
    cmd
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mode(path: &Path) -> u32 {
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    fn package(content: &[u8], sha256: &str) -> Package {
        Package {
            target: "t".into(),
            file: "p".into(),
            size: content.len() as u64,
            sha256: sha256.into(),
        }
    }

    #[test]
    fn the_copy_is_closed_to_other_accounts_until_it_is_checked() {
        let work = tempfile::tempdir().unwrap();
        let dir = private_dir(work.path()).unwrap();
        assert_eq!(mode(&dir), 0o700, "folder before the check");

        let source = work.path().join("source");
        std::fs::write(&source, b"content").unwrap();
        let copy = dir.join("p");
        let wrong = package(b"content", &"0".repeat(64));
        assert!(copy_checked(&source, &copy, &wrong).is_err());
        assert_eq!(mode(&copy), 0o600, "file that failed its check");
    }

    #[test]
    fn a_checked_copy_is_readable_by_the_installer() {
        let work = tempfile::tempdir().unwrap();
        let dir = private_dir(work.path()).unwrap();
        let source = work.path().join("source");
        std::fs::write(&source, b"content").unwrap();
        let copy = dir.join("p");
        let sha: String = ring::digest::digest(&ring::digest::SHA256, b"content")
            .as_ref()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        copy_checked(&source, &copy, &package(b"content", &sha)).unwrap();
        open_up(&dir, &copy).unwrap();
        assert_eq!(mode(&copy), 0o644);
        assert_eq!(mode(&dir), 0o755);
    }
}
