//! Creating a private Unix socket: 0600 file, private parent directory, a lock that keeps
//! two daemons apart, and stale-socket cleanup that never replaces a live listener.

use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use tokio::net::{UnixListener, UnixStream};

/// `sun_path` is 104 bytes on macOS and 108 on Linux, including the NUL.
pub const MAX_SOCKET_PATH_BYTES: usize = 103;

#[derive(Debug, thiserror::Error)]
pub enum BindError {
    #[error("socket path is {0} bytes, the limit is {MAX_SOCKET_PATH_BYTES}")]
    PathTooLong(usize),
    #[error("another daemon is already listening on {0}")]
    AlreadyRunning(PathBuf),
    #[error("parent directory {0} must be owned by the current user and closed to others")]
    InsecureParent(PathBuf),
    #[error("{0} exists and is not a socket")]
    NotASocket(PathBuf),
    #[error("could not tell whether {0} is stale: {1}")]
    Undetermined(PathBuf, io::Error),
    #[error("io error: {0}")]
    Io(#[from] io::Error),
}

pub fn current_uid() -> u32 {
    // SAFETY: geteuid has no preconditions and cannot fail.
    unsafe { libc::geteuid() }
}

/// True when the peer of `stream` runs as `expected_uid`.
pub fn peer_uid_matches(stream: &UnixStream, expected_uid: u32) -> bool {
    matches!(stream.peer_cred(), Ok(cred) if cred.uid() == expected_uid)
}

/// Removes the socket file on drop, only if this process created it. Holds the lock.
#[derive(Debug)]
pub struct SocketGuard {
    path: PathBuf,
    _lock: File,
}

impl Drop for SocketGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

fn lock_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".lock");
    path.with_file_name(name)
}

fn check_parent(parent: &Path) -> Result<(), BindError> {
    match fs::metadata(parent) {
        Ok(meta) => {
            if !meta.is_dir() || meta.uid() != current_uid() || meta.mode() & 0o077 != 0 {
                return Err(BindError::InsecureParent(parent.to_path_buf()));
            }
            Ok(())
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(parent)?;
            check_parent(parent)
        }
        Err(e) => Err(e.into()),
    }
}

/// Binds `path` as a private socket. Never replaces a socket that still has a live listener.
pub fn bind_secure(path: &Path) -> Result<(UnixListener, SocketGuard), BindError> {
    let len = path.as_os_str().len();
    if len > MAX_SOCKET_PATH_BYTES {
        return Err(BindError::PathTooLong(len));
    }
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    check_parent(parent)?;

    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .open(lock_path(path))?;
    // SAFETY: valid fd owned by `lock`.
    if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return Err(BindError::AlreadyRunning(path.to_path_buf()));
    }

    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if !meta.file_type().is_socket() {
                return Err(BindError::NotASocket(path.to_path_buf()));
            }
            match std::os::unix::net::UnixStream::connect(path) {
                Ok(_) => return Err(BindError::AlreadyRunning(path.to_path_buf())),
                Err(e) if e.kind() == io::ErrorKind::ConnectionRefused => fs::remove_file(path)?,
                Err(e) => return Err(BindError::Undetermined(path.to_path_buf(), e)),
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }

    let listener = UnixListener::bind(path)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    Ok((
        listener,
        SocketGuard {
            path: path.to_path_buf(),
            _lock: lock,
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener as StdListener;

    fn private_dir() -> tempfile::TempDir {
        let dir = tempfile::Builder::new()
            .prefix("sy")
            .tempdir_in("/tmp")
            .unwrap();
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
        dir
    }

    #[tokio::test]
    async fn socket_is_0600() {
        let dir = private_dir();
        let path = dir.path().join("a.sock");
        let (_l, _g) = bind_secure(&path).unwrap();
        assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o600);
    }

    #[tokio::test]
    async fn creates_a_private_parent() {
        let dir = private_dir();
        let path = dir.path().join("sub/a.sock");
        let (_l, _g) = bind_secure(&path).unwrap();
        assert_eq!(
            fs::metadata(dir.path().join("sub")).unwrap().mode() & 0o777,
            0o700
        );
    }

    #[tokio::test]
    async fn refuses_a_group_accessible_parent() {
        let dir = private_dir();
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o755)).unwrap();
        let err = bind_secure(&dir.path().join("a.sock")).unwrap_err();
        assert!(matches!(err, BindError::InsecureParent(_)));
    }

    #[tokio::test]
    async fn refuses_overlong_paths() {
        let long = PathBuf::from(format!("/tmp/{}", "x".repeat(120)));
        assert!(matches!(
            bind_secure(&long).unwrap_err(),
            BindError::PathTooLong(_)
        ));
    }

    #[tokio::test]
    async fn never_replaces_a_live_socket() {
        let dir = private_dir();
        let path = dir.path().join("a.sock");
        let _live = StdListener::bind(&path).unwrap();
        let err = bind_secure(&path).unwrap_err();
        assert!(matches!(err, BindError::AlreadyRunning(_)));
        assert!(std::os::unix::net::UnixStream::connect(&path).is_ok());
    }

    #[tokio::test]
    async fn second_daemon_is_refused_while_the_first_holds_the_lock() {
        let dir = private_dir();
        let path = dir.path().join("a.sock");
        let first = bind_secure(&path).unwrap();
        assert!(matches!(
            bind_secure(&path).unwrap_err(),
            BindError::AlreadyRunning(_)
        ));
        drop(first);
        assert!(bind_secure(&path).is_ok());
    }

    #[tokio::test]
    async fn replaces_a_stale_socket() {
        let dir = private_dir();
        let path = dir.path().join("a.sock");
        drop(StdListener::bind(&path).unwrap()); // leaves the file, nobody listening
        assert!(path.exists());
        assert!(bind_secure(&path).is_ok());
    }

    #[tokio::test]
    async fn refuses_to_remove_a_regular_file() {
        let dir = private_dir();
        let path = dir.path().join("a.sock");
        fs::write(&path, "precious").unwrap();
        assert!(matches!(
            bind_secure(&path).unwrap_err(),
            BindError::NotASocket(_)
        ));
        assert_eq!(fs::read_to_string(&path).unwrap(), "precious");
    }

    #[tokio::test]
    async fn guard_removes_the_socket_on_drop() {
        let dir = private_dir();
        let path = dir.path().join("a.sock");
        let (l, g) = bind_secure(&path).unwrap();
        drop(l);
        drop(g);
        assert!(!path.exists());
    }
}
