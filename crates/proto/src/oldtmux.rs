//! Ending the agents that an earlier version of Switchyard ran in tmux.
//!
//! Such an agent and its resumed copy must never use one conversation at the same time, so the old
//! ones are ended first. What belongs to the old tmux server is not guessed from names: the
//! process that listens on the server's own socket is asked for through the kernel, and only it
//! and what runs below it is ended. No tmux program is needed.

use crate::sweep::{self, Handle};
use std::collections::{HashMap, HashSet};
use std::io::ErrorKind;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::{Duration, Instant};

/// What became of the old server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OldServer {
    /// Nothing listens at the socket.
    None,
    /// The agents in it are gone.
    Ended,
    /// They may still run: why nobody can tell, or what did not end.
    Unknown(&'static str),
}

/// How long the rest gets between SIGTERM and SIGKILL, once the agents themselves have ended.
const REST_GRACE: Duration = Duration::from_secs(2);

/// Ends what runs in the tmux server that listens on `socket`, then the server. Each agent gets
/// SIGTERM and `patience` to save its conversation. With `only`, just the windows in which a
/// process uses an agent socket at or below that path are ended, and the server only when no
/// other window is left: a server that is not one Switchyard's alone. Blocks.
pub fn end_old_server(socket: &Path, only: Option<&Path>, patience: Duration) -> OldServer {
    let stream = match UnixStream::connect(socket) {
        Ok(stream) => stream,
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::ConnectionRefused) => {
            return OldServer::None
        }
        Err(_) => return OldServer::Unknown("the old tmux server could not be reached"),
    };
    let Some(server) = peer_pid(&stream).and_then(Handle::open) else {
        return OldServer::Unknown("the system did not say which process is the old tmux server");
    };
    if sweep::own_ancestry().contains(&server.pid) {
        return OldServer::Unknown("Switchyard itself runs in the old tmux server");
    }
    let only = match only.map(sweep::resolve) {
        Some(None) => return OldServer::Unknown("the folder of the agent sockets is missing"),
        Some(Some(root)) => Some(root),
        None => None,
    };
    let children = Tree::now();
    let (mine, others): (Vec<u32>, Vec<u32>) = children.of(server.pid).into_iter().partition(|w| {
        only.as_ref().is_none_or(|root| {
            let below = children.below(*w);
            below.iter().any(|pid| sweep::uses_socket(*pid, root))
        })
    });
    // Whoever leaves the tree meanwhile is still known from an earlier look.
    let mut found = Found::default();
    found.look(&mine);
    for window in &mine {
        found.signal(|pid| pid == *window, libc::SIGTERM);
    }
    found.wait(&mine, |pid| mine.contains(&pid), patience);
    found.signal(|_| true, libc::SIGTERM);
    found.wait(&mine, |_| true, REST_GRACE);
    found.signal(|_| true, libc::SIGKILL);
    found.wait(&mine, |_| true, REST_GRACE);
    if found.any_left(|_| true) {
        return OldServer::Unknown("an agent of the old tmux server did not end");
    }
    if others.is_empty() {
        for signal in [libc::SIGTERM, libc::SIGKILL] {
            server.signal(signal);
            let until = Instant::now() + REST_GRACE;
            while server.is_there() && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        if server.is_there() {
            return OldServer::Unknown("the old tmux server did not end");
        }
    }
    OldServer::Ended
}

/// Does a process of this session still run that was started with `socket` as its agent socket?
/// For agents that are no longer below a server that can be asked. Only a hint: two data folders
/// can hold the same session, so nothing may be ended because of it.
pub fn agent_may_remain(session_id: &str, socket: &Path) -> bool {
    sweep::resolve(socket).is_some_and(|socket| sweep::marked(session_id, &socket))
}

/// Who is whose parent, at one moment.
struct Tree(HashMap<u32, Vec<u32>>);

impl Tree {
    fn now() -> Self {
        let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
        for (pid, parent) in sweep::parents() {
            children.entry(parent).or_default().push(pid);
        }
        Self(children)
    }

    fn of(&self, pid: u32) -> Vec<u32> {
        self.0.get(&pid).cloned().unwrap_or_default()
    }

    /// `pid` and everything below it.
    fn below(&self, pid: u32) -> Vec<u32> {
        let mut all = vec![pid];
        let mut seen = HashSet::from([pid]);
        let mut at = 0;
        while at < all.len() {
            for child in self.of(all[at]) {
                if seen.insert(child) {
                    all.push(child);
                }
            }
            at += 1;
        }
        all
    }
}

#[derive(Default)]
struct Found(HashMap<u32, Handle>);

impl Found {
    /// Adds what is below the windows now, and below everything found before.
    fn look(&mut self, windows: &[u32]) {
        let tree = Tree::now();
        let known: Vec<u32> = self
            .0
            .values()
            .filter(|h| h.is_there())
            .map(|h| h.pid)
            .collect();
        let first = self.0.is_empty();
        let from = known.iter().chain(windows.iter().filter(|_| first));
        let below: Vec<u32> = from.flat_map(|pid| tree.below(*pid)).collect();
        for pid in below {
            if !self.0.get(&pid).is_some_and(Handle::is_there) {
                if let Some(handle) = Handle::open(pid) {
                    self.0.insert(pid, handle);
                }
            }
        }
    }

    fn signal(&self, which: impl Fn(u32) -> bool, signal: i32) {
        for handle in self.0.values().filter(|h| which(h.pid)) {
            handle.signal(signal);
        }
    }

    fn any_left(&self, which: impl Fn(u32) -> bool) -> bool {
        self.0.values().any(|h| which(h.pid) && h.is_there())
    }

    fn wait(&mut self, windows: &[u32], which: impl Fn(u32) -> bool, limit: Duration) {
        let until = Instant::now() + limit;
        while self.any_left(&which) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(100));
            self.look(windows);
        }
    }
}

/// The process at the other end, as the kernel knows it.
#[cfg(target_os = "linux")]
fn peer_pid(stream: &UnixStream) -> Option<u32> {
    // SAFETY: an all-zero ucred is valid.
    let mut cred: libc::ucred = unsafe { std::mem::zeroed() };
    option(stream, libc::SOL_SOCKET, libc::SO_PEERCRED, &mut cred)?;
    u32::try_from(cred.pid).ok().filter(|pid| *pid > 1)
}

#[cfg(target_os = "macos")]
fn peer_pid(stream: &UnixStream) -> Option<u32> {
    let mut pid: libc::pid_t = 0;
    option(stream, libc::SOL_LOCAL, libc::LOCAL_PEERPID, &mut pid)?;
    u32::try_from(pid).ok().filter(|pid| *pid > 1)
}

fn option<T>(stream: &UnixStream, level: i32, name: i32, value: &mut T) -> Option<()> {
    use std::os::fd::AsRawFd;
    let size = std::mem::size_of::<T>() as libc::socklen_t;
    let mut got = size;
    // SAFETY: `value` is `size` bytes, and the descriptor is open.
    let rc = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            level,
            name,
            (value as *mut T).cast(),
            &mut got,
        )
    };
    (rc == 0 && got == size).then_some(())
}

/// With real tmux servers in temporary folders; skipped where tmux is not installed. Every
/// process they end was started by the test itself.
#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::process::{Command, Stdio};

    const PATIENCE: Duration = Duration::from_millis(1500);

    struct Server {
        dir: tempfile::TempDir,
        socket: PathBuf,
    }

    impl Server {
        fn new() -> Option<Server> {
            let there = Command::new("tmux")
                .arg("-V")
                .stdout(Stdio::null())
                .status()
                .is_ok_and(|s| s.success());
            if !there {
                eprintln!("skipped: tmux is not installed");
                return None;
            }
            let dir = tempfile::Builder::new()
                .prefix("ot")
                .tempdir_in("/tmp")
                .unwrap();
            let socket = dir.path().join("server.sock");
            Some(Server { dir, socket })
        }

        fn tmux(&self) -> Command {
            let mut c = Command::new("tmux");
            c.env_remove("TMUX").args(["-f", "/dev/null", "-S"]);
            c.arg(&self.socket);
            c
        }

        /// Starts an agent as the earlier version did. Returns the pid of its program.
        fn agent(&self, id: &str, agent_socket: &Path, mode: &str) -> u32 {
            let pid_file = self.dir.path().join(format!("{id}-{mode}"));
            let exe = std::env::current_exe().unwrap();
            let done = self
                .tmux()
                .args(["set-option", "-g", "remain-on-exit", "on", ";"])
                .args(["new-session", "-d", "-e"])
                .arg(format!("{}={id}", sweep::MARKER))
                .arg("-e")
                .arg(format!("SWITCHYARD_SOCKET={}", agent_socket.display()))
                .args(["-e", &format!("OLD_AGENT={mode}"), "-e"])
                .arg(format!("OLD_AGENT_PID={}", pid_file.display()))
                .arg(&exe)
                .args(["--exact", "oldtmux::tests::old_agent", "--nocapture"])
                .output()
                .unwrap();
            // The first command fails without a server; start one then.
            if !done.status.success() {
                let ok = self
                    .tmux()
                    .args(["new-session", "-d", "-s", "keep", "sleep 300"])
                    .status()
                    .unwrap();
                assert!(ok.success());
                let pid = self.agent(id, agent_socket, mode);
                let _ = self.tmux().args(["kill-session", "-t", "keep"]).status();
                return pid;
            }
            read_pid(&pid_file)
        }
    }

    impl Drop for Server {
        fn drop(&mut self) {
            let _ = self
                .tmux()
                .arg("kill-server")
                .stderr(Stdio::null())
                .status();
        }
    }

    fn read_pid(file: &Path) -> u32 {
        for _ in 0..200 {
            if let Some(pid) = std::fs::read_to_string(file)
                .ok()
                .and_then(|t| t.strip_suffix('\n')?.parse().ok())
            {
                return pid;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("{} was not written", file.display());
    }

    fn runs(pid: u32) -> bool {
        Handle::open(pid).is_some()
    }

    fn new_id() -> String {
        uuid::Uuid::new_v4().to_string()
    }

    /// Not a test: the agent the others start.
    #[test]
    #[allow(clippy::zombie_processes)]
    fn old_agent() {
        let (Ok(mode), Ok(file)) = (std::env::var("OLD_AGENT"), std::env::var("OLD_AGENT_PID"))
        else {
            return;
        };
        if mode == "stubborn" {
            // SAFETY: ignoring signals is always allowed.
            unsafe {
                libc::signal(libc::SIGTERM, libc::SIG_IGN);
                libc::signal(libc::SIGHUP, libc::SIG_IGN);
            }
        }
        if mode == "detached" {
            // SAFETY: plain system calls.
            unsafe {
                libc::setsid();
                libc::signal(libc::SIGHUP, libc::SIG_IGN);
            }
        }
        if mode == "parent" {
            // It outlives this process on purpose.
            let mut child = Command::new(std::env::current_exe().unwrap());
            child
                .args(["--exact", "oldtmux::tests::old_agent", "--nocapture"])
                .env("OLD_AGENT", "detached")
                .env("OLD_AGENT_PID", format!("{file}-child"));
            child.spawn().unwrap();
            read_pid(Path::new(&format!("{file}-child")));
        }
        std::fs::write(&file, format!("{}\n", std::process::id())).unwrap();
        std::thread::sleep(Duration::from_secs(120));
    }

    #[test]
    fn running_agents_end_with_what_they_started_and_then_the_server() {
        let Some(server) = Server::new() else { return };
        let at = server.dir.path().join("agents/x.sock");
        let mut pids: Vec<u32> = ["plain", "stubborn", "parent"]
            .iter()
            .map(|mode| server.agent(&new_id(), &at, mode))
            .collect();
        let left_the_group = std::fs::read_dir(server.dir.path())
            .unwrap()
            .flatten()
            .find(|f| f.file_name().to_string_lossy().ends_with("-child"))
            .map(|f| read_pid(&f.path()));
        pids.push(left_the_group.unwrap());
        assert!(pids.iter().all(|p| runs(*p)));
        assert_eq!(
            end_old_server(&server.socket, None, PATIENCE),
            OldServer::Ended
        );
        assert!(!pids.iter().any(|p| runs(*p)), "{pids:?}");
        assert!(UnixStream::connect(&server.socket).is_err());
    }

    #[test]
    fn without_a_server_nothing_happens() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("server.sock");
        assert_eq!(end_old_server(&socket, None, PATIENCE), OldServer::None);
        // A crash left the file behind.
        drop(std::os::unix::net::UnixListener::bind(&socket).unwrap());
        assert!(socket.exists());
        // A program that another test starts right now may hold a copy of it for a moment.
        while UnixStream::connect(&socket).is_ok() {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(end_old_server(&socket, None, PATIENCE), OldServer::None);
    }

    #[test]
    fn a_socket_of_our_own_is_not_the_old_server() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("server.sock");
        let _listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
        assert!(matches!(
            end_old_server(&socket, None, PATIENCE),
            OldServer::Unknown(_)
        ));
    }

    #[test]
    fn a_copied_data_folder_ends_nothing_of_the_other_one() {
        let (Some(one), Some(two)) = (Server::new(), Server::new()) else {
            return;
        };
        // The same session, and the same socket name, as the earlier version made it.
        let (id, at) = (new_id(), one.dir.path().join("x.sock"));
        let first = one.agent(&id, &at, "plain");
        let second = two.agent(&id, &at, "plain");
        assert_eq!(
            end_old_server(&two.socket, None, PATIENCE),
            OldServer::Ended
        );
        assert!(runs(first) && !runs(second));
        assert!(agent_may_remain(&id, &at), "the owner is told");
        assert!(!agent_may_remain(&new_id(), &at));
        assert_eq!(
            end_old_server(&one.socket, None, PATIENCE),
            OldServer::Ended
        );
        assert!(!agent_may_remain(&id, &at));
    }

    #[test]
    fn in_a_shared_server_only_the_own_windows_end() {
        let Some(server) = Server::new() else { return };
        let (ours, theirs) = (server.dir.path().join("a"), server.dir.path().join("b"));
        for dir in [&ours, &theirs] {
            std::fs::create_dir(dir).unwrap();
        }
        let mine = server.agent(&new_id(), &ours.join("x.sock"), "plain");
        let other = server.agent(&new_id(), &theirs.join("x.sock"), "plain");
        assert_eq!(
            end_old_server(&server.socket, Some(&ours), PATIENCE),
            OldServer::Ended
        );
        assert!(!runs(mine) && runs(other));
        assert!(UnixStream::connect(&server.socket).is_ok());
    }
}
