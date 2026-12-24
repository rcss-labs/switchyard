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
    #[error("another process holds the lock of {0}")]
    LockHeld(PathBuf),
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

/// The process that opened the connection, as the kernel reports it.
pub fn peer_pid(stream: &UnixStream) -> Option<u32> {
    let pid = stream.peer_cred().ok()?.pid()?;
    u32::try_from(pid).ok()
}

/// Sockets this process holds. A POSIX lock only separates processes, so this separates two
/// daemons started inside one process (tests, embedding).
fn held_here() -> &'static std::sync::Mutex<std::collections::HashSet<PathBuf>> {
    static HELD: std::sync::OnceLock<std::sync::Mutex<std::collections::HashSet<PathBuf>>> =
        std::sync::OnceLock::new();
    HELD.get_or_init(Default::default)
}

/// Removes the socket file on drop, only if this process created it. Holds the lock.
#[derive(Debug)]
pub struct SocketGuard {
    path: PathBuf,
    _lock: File,
    _registration: Registration,
}

impl Drop for SocketGuard {
    fn drop(&mut self) {
        // Fields drop after this, so the lock outlives the file's removal.
        let _ = fs::remove_file(&self.path);
    }
}

/// An entry in `held_here`, removed when dropped.
#[derive(Debug)]
struct Registration(PathBuf);

impl Drop for Registration {
    fn drop(&mut self) {
        held_here().lock().unwrap().remove(&self.0);
    }
}

/// Takes the daemon lock. A `fcntl` lock rather than `flock`: a `flock` belongs to the open
/// file, and every process forked while it is open holds it too until it runs exec. A child that
/// another thread starts at the wrong moment would then keep the lock of a daemon that already
/// stopped, and refuse its replacement. `fcntl` locks are not inherited.
fn lock_exclusive(file: &File) -> bool {
    // SAFETY: a zeroed flock is valid; the fields below fully describe a whole-file write lock.
    let mut lock: libc::flock = unsafe { std::mem::zeroed() };
    lock.l_type = libc::F_WRLCK as _;
    lock.l_whence = libc::SEEK_SET as _;
    // SAFETY: valid fd owned by `file`; `lock` is a valid flock.
    unsafe { libc::fcntl(file.as_raw_fd(), libc::F_SETLK, &lock) == 0 }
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

/// Makes `dir` for this user alone, or says why what is there is not. A link is refused: whoever
/// made it chose where it points.
pub fn private_dir(dir: &Path) -> Result<(), BindError> {
    if fs::symlink_metadata(dir).is_ok_and(|meta| meta.file_type().is_symlink()) {
        return Err(BindError::InsecureParent(dir.to_path_buf()));
    }
    check_parent(dir)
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

    // Before the lock file is opened: closing any descriptor of a file drops all `fcntl` locks this
    // process has on it, so a refused second bind would release the first one's lock.
    if !held_here().lock().unwrap().insert(path.to_path_buf()) {
        return Err(BindError::LockHeld(path.to_path_buf()));
    }
    let registration = Registration(path.to_path_buf());
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .open(lock_path(path))?;
    if !lock_exclusive(&lock) {
        return Err(BindError::LockHeld(path.to_path_buf()));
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
            _registration: registration,
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener as StdListener;

    #[test]
    fn a_link_in_place_of_the_folder_is_refused() {
        let dir = private_dir();
        let real = dir.path().join("real");
        fs::DirBuilder::new().mode(0o700).create(&real).unwrap();
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert!(matches!(
            super::private_dir(&link),
            Err(BindError::InsecureParent(_))
        ));
        super::private_dir(&real).unwrap();
    }

    /// The control socket's folder may be linked to another disk, as before 0.1.19: an update
    /// must not stop Core's or the Runner's start.
    #[tokio::test]
    async fn a_control_socket_folder_may_be_a_link() {
        let dir = private_dir();
        let real = dir.path().join("real");
        fs::DirBuilder::new().mode(0o700).create(&real).unwrap();
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let (_listener, _guard) = bind_secure(&link.join("s.sock")).unwrap();
        assert!(real.join("s.sock").exists());
    }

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

    /// A process forked while the daemon runs (before it execs something) must not keep the lock
    /// of a daemon that has stopped.
    #[tokio::test]
    async fn a_forked_child_does_not_keep_the_lock_of_a_stopped_daemon() {
        let dir = private_dir();
        let path = dir.path().join("a.sock");
        let first = bind_secure(&path).unwrap();
        // SAFETY: the child only calls async-signal-safe functions and never returns.
        let child = unsafe {
            let pid = libc::fork();
            if pid == 0 {
                libc::usleep(1_500_000);
                libc::_exit(0);
            }
            pid
        };
        assert!(child > 0);
        drop(first);
        let again = bind_secure(&path);
        // SAFETY: reaping the child made above.
        unsafe { libc::waitpid(child, std::ptr::null_mut(), 0) };
        assert!(again.is_ok(), "{:?}", again.err());
    }

    #[tokio::test]
    async fn second_daemon_is_refused_while_the_first_holds_the_lock() {
        let dir = private_dir();
        let path = dir.path().join("a.sock");
        let first = bind_secure(&path).unwrap();
        assert!(matches!(
            bind_secure(&path).unwrap_err(),
            BindError::LockHeld(_)
        ));
        drop(first);
        assert!(bind_secure(&path).is_ok());
    }

    /// Another process must still find the lock taken after a second bind was refused here.
    #[tokio::test]
    async fn a_refused_second_bind_keeps_the_first_lock() {
        let dir = private_dir();
        let path = dir.path().join("a.sock");
        let _first = bind_secure(&path).unwrap();
        assert!(bind_secure(&path).is_err());
        let script = "import fcntl,sys\nf=open(sys.argv[1],'r+')\n\
                      try: fcntl.lockf(f,fcntl.LOCK_EX|fcntl.LOCK_NB)\n\
                      except OSError: sys.exit(7)\n";
        let status = std::process::Command::new("python3")
            .args(["-c", script])
            .arg(lock_path(&path))
            .status()
            .unwrap();
        assert_eq!(status.code(), Some(7), "the lock was released");
    }

    #[tokio::test]
    async fn replaces_a_stale_socket() {
        let dir = private_dir();
        let path = dir.path().join("a.sock");
        drop(StdListener::bind(&path).unwrap()); // leaves the file, nobody listening
        assert!(path.exists());
        // A process another test is starting may hold the listener until it runs exec.
        while std::os::unix::net::UnixStream::connect(&path).is_ok() {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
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
