//! Finding and ending what an agent left behind.
//!
//! Every process Switchyard starts for an agent carries `SWITCHYARD_SESSION_ID=<session id>` in its
//! environment, and the variable is inherited by everything the agent starts. When a run ends,
//! when Core or the Runner starts, and when a host reconnects, [`sweep_all`] and [`sweep_session`] end the processes that
//! carry the variable but belong to no live run. It is a library so that Core, `yard run` and the
//! Runner can all use it.
//!
//! # What may be signalled
//!
//! This code kills processes on the owner's computer. A process is signalled only when all of
//! these hold, and anything unknown counts as "no":
//!
//! - its environment could be read and holds `SWITCHYARD_SESSION_ID` exactly once (or repeated
//!   with the same value), with a value that is a well-formed session id, compared whole and
//!   never as a prefix or substring;
//! - its environment also holds `SWITCHYARD_SOCKET` naming a socket that is the caller's
//!   `socket_scope` or lies below it (a Runner passes its `agents` directory, Core the exact
//!   socket of one session), compared by whole path parts after resolving links on both sides: the marker alone proves a process was started for *a*
//!   session, not by *this* Core or Runner, and another Switchyard of the same user (the app
//!   and a Runner on one computer, two Cores) has processes with the same marker. A process
//!   without that variable, with a value that has `..`, is relative, appears twice with different
//!   values, or does not resolve into the scope, is left alone, and the socket is checked again
//!   right before every signal;
//! - it belongs to the caller's user (real and effective uid);
//! - no live run in the `live` set has that session id;
//! - it is not the caller or one of the caller's ancestors;
//! - it is still the process that was found: its start time is read again immediately before
//!   every signal (SIGTERM and SIGKILL) and must be present and equal to the one seen when it
//!   was found, so a recycled pid is never hit. On Linux the signal goes through a pidfd opened
//!   before that check (kernel 5.3 or later), which closes the remaining window; without pidfd,
//!   or on macOS, a window of microseconds between the check and `kill(2)` remains.
//!
//! SIGTERM goes first; processes still there after [`TERM_GRACE`] get SIGKILL.
//!
//! # What can escape
//!
//! - A process that cleared or replaced its environment (`env -i`, an `execve` with its own
//!   environment).
//! - A process whose environment cannot be read: another user's, or when the system refuses. On
//!   macOS this includes Apple's own programs (`/bin/sh`, `/bin/zsh`, `sleep`, ...), whose
//!   environment the system hides even from their owner (measured): a leftover of such a program
//!   is not found, while the agent CLIs and the tools installed by the user are.
//! - The environment is the one the process started with (Linux and macOS both report that), so a
//!   variable set or removed later is not seen.
//! - Processes of a session that has a live run, including leftovers of an earlier run of the
//!   same session: the run key is the session id, so they wait until that run ends.
//! - A process that survives SIGKILL for half a second (uninterruptible sleep): it is reported
//!   with [`Outcome::Survived`] and left for the next sweep.
//!
//! The environment is never logged, returned or kept: only the pid, the start time and the
//! session id (the value that was asked for) leave this module.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// The variable every agent process carries.
pub const MARKER: &str = "SWITCHYARD_SESSION_ID";
/// How long SIGTERM gets before SIGKILL.
pub const TERM_GRACE: Duration = Duration::from_secs(2);

/// A live run. Processes of its session are never touched.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RunKey {
    pub session_id: String,
}

/// A process found by the marker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcInfo {
    pub pid: u32,
    pub ppid: u32,
    /// Opaque start time: equal values mean the same process. Not comparable across machines.
    pub start: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Gone after SIGTERM.
    Terminated,
    /// Needed SIGKILL, and is gone.
    Killed,
    /// Still there after SIGKILL.
    Survived,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Killed {
    pub pid: u32,
    pub session_id: String,
    pub outcome: Outcome,
}

#[derive(Debug, PartialEq, Eq)]
pub enum SweepError {
    /// Empty or not shaped like a session id: refused so that nothing is ever matched loosely.
    InvalidSessionId,
    /// The socket scope is empty, relative, the root, or has `..`: nothing is ended.
    BadScope,
}

impl std::fmt::Display for SweepError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SweepError::InvalidSessionId => f.write_str("not a valid session id"),
            SweepError::BadScope => f.write_str("not a usable socket scope"),
        }
    }
}
impl std::error::Error for SweepError {}

/// A session id is a UUID in text form: 8-4-4-4-12 hexadecimal digits.
pub fn is_valid_session_id(id: &str) -> bool {
    let b = id.as_bytes();
    b.len() == 36
        && b.iter().enumerate().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => *c == b'-',
            _ => c.is_ascii_hexdigit(),
        })
}

/// The processes of this user that carry the marker of `id`, whether or not a run is live and
/// whoever started them. Lists only; kept for the tests, so nothing outside them can ask it.
#[cfg(test)]
pub(crate) fn processes_of_session(id: &str) -> Result<Vec<ProcInfo>, SweepError> {
    if !is_valid_session_id(id) {
        return Err(SweepError::InvalidSessionId);
    }
    Ok(scan(&|s| s == id, None)
        .into_iter()
        .map(|c| ProcInfo {
            pid: c.pid,
            ppid: c.ppid,
            start: c.start,
        })
        .collect())
}

/// Ends the processes of one session unless a run for it is live.
pub fn sweep_session(
    id: &str,
    live: &HashSet<RunKey>,
    socket_scope: &Path,
) -> Result<Vec<Killed>, SweepError> {
    if !is_valid_session_id(id) {
        return Err(SweepError::InvalidSessionId);
    }
    let scope = check_scope(socket_scope)?;
    Ok(sweep_filtered(live, TERM_GRACE, &|s| s == id, &scope))
}

/// Is there still a process of this session that a sweep would end? One that does not end at once
/// after SIGKILL is stuck in the system: it runs none of its own code any more, but what it had
/// begun (a write, say) may still happen.
pub fn session_remains(id: &str, socket_scope: &Path) -> bool {
    is_valid_session_id(id)
        && resolve(socket_scope).is_some_and(|root| !scan(&|s| s == id, Some(&root)).is_empty())
}

/// Ends every marked process of this user that belongs to no live run.
pub fn sweep_all(live: &HashSet<RunKey>, socket_scope: &Path) -> Result<Vec<Killed>, SweepError> {
    let scope = check_scope(socket_scope)?;
    Ok(sweep_filtered(live, TERM_GRACE, &|_| true, &scope))
}

fn sweep_filtered(
    live: &HashSet<RunKey>,
    grace: Duration,
    accept: &dyn Fn(&str) -> bool,
    scope: &Path,
) -> Vec<Killed> {
    let Some(root) = resolve(scope) else {
        return Vec::new();
    };
    let live_ids: HashSet<&str> = live.iter().map(|k| k.session_id.as_str()).collect();
    let targets: Vec<Target> = scan(&|s| accept(s) && !live_ids.contains(s), Some(&root))
        .into_iter()
        .map(|c| Target::open(c, &root))
        .collect();
    for t in &targets {
        t.signal(libc::SIGTERM);
    }
    let deadline = Instant::now() + grace;
    while targets.iter().any(Target::is_there) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    let mut out = Vec::new();
    for t in &targets {
        let outcome = if !t.is_there() {
            Outcome::Terminated
        } else {
            t.signal(libc::SIGKILL);
            let end = Instant::now() + Duration::from_millis(500);
            while t.is_there() && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(20));
            }
            if t.is_there() {
                Outcome::Survived
            } else {
                Outcome::Killed
            }
        };
        out.push(Killed {
            pid: t.cand.pid,
            session_id: t.cand.session_id.clone(),
            outcome,
        });
    }
    out
}

/// What a process looks like right now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Identity {
    pub ppid: u32,
    pub start: u64,
    /// Real and effective uid both equal ours.
    pub ours: bool,
}

#[derive(Debug, Clone)]
struct Candidate {
    pid: u32,
    #[cfg_attr(not(test), allow(dead_code))] // only the test listing reads it
    ppid: u32,
    start: u64,
    session_id: String,
}

/// All marked processes of this user whose session passes `accept` and whose socket is below
/// `root`; never the caller or its ancestors. `root` is `None` only in tests that list.
fn scan(accept: &dyn Fn(&str) -> bool, root: Option<&Path>) -> Vec<Candidate> {
    let me = std::process::id();
    let ids: HashMap<u32, Identity> = sys::list_pids()
        .into_iter()
        .filter_map(|p| sys::identity(p).map(|i| (p, i)))
        .collect();
    let mut skip: HashSet<u32> = HashSet::from([0, 1, me]);
    let mut at = me;
    while let Some(i) = ids.get(&at) {
        if !skip.insert(i.ppid) {
            break;
        }
        at = i.ppid;
    }
    let mut out = Vec::new();
    for (pid, id) in ids {
        if skip.contains(&pid) || !id.ours {
            continue;
        }
        let Some(env) = sys::environment(pid) else {
            continue;
        };
        let Some(session) = marker_value(&env) else {
            continue;
        };
        if !is_valid_session_id(&session) || !accept(&session) {
            continue;
        }
        if root.is_some_and(|root| !socket_is_below(&env, root)) {
            continue;
        }
        out.push(Candidate {
            pid,
            ppid: id.ppid,
            start: id.start,
            session_id: session,
        });
    }
    out
}

/// A scope that can be used: absolute, not the root, no `..`.
fn check_scope(scope: &Path) -> Result<PathBuf, SweepError> {
    use std::path::Component;
    let ok = scope.is_absolute()
        && scope.components().count() > 1
        && scope
            .components()
            .all(|c| !matches!(c, Component::ParentDir | Component::CurDir));
    if ok {
        Ok(scope.to_path_buf())
    } else {
        Err(SweepError::BadScope)
    }
}

/// The caller and everything above it, with the processes that are nobody's to end.
pub(crate) fn own_ancestry() -> HashSet<u32> {
    let mut at = std::process::id();
    let mut line = HashSet::from([0, 1, at]);
    while let Some(i) = sys::identity(at) {
        if !line.insert(i.ppid) {
            break;
        }
        at = i.ppid;
    }
    line
}

/// `(pid, parent)` of every process that can be looked up.
pub(crate) fn parents() -> Vec<(u32, u32)> {
    sys::list_pids()
        .into_iter()
        .filter_map(|p| sys::identity(p).map(|i| (p, i.ppid)))
        .collect()
}

/// Was the process started with an agent socket at or below `root` (resolved)?
pub(crate) fn uses_socket(pid: u32, root: &Path) -> bool {
    sys::environment(pid).is_some_and(|env| socket_is_below(&env, root))
}

/// Is there a process of this session with that very agent socket (resolved)?
pub(crate) fn marked(session_id: &str, socket: &Path) -> bool {
    is_valid_session_id(session_id) && !scan(&|s| s == session_id, Some(socket)).is_empty()
}

/// The session whose agent the process was started for by the Switchyard of `socket`, by the
/// rules of the sweep: the marker whole and well formed, and `SWITCHYARD_SOCKET` resolving to that
/// very socket. `None` for anything else, also when the environment cannot be read.
pub fn marker_of(pid: u32, socket: &Path) -> Option<String> {
    let env = sys::environment(pid)?;
    let session = marker_value(&env).filter(|id| is_valid_session_id(id))?;
    let theirs = env_value(&env, "SWITCHYARD_SOCKET").map(PathBuf::from)?;
    let plain = theirs.is_absolute()
        && !theirs
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir));
    (plain && resolve(&theirs)? == resolve(socket)?).then_some(session)
}

/// One process of this user, signalled only while it is the one that was opened. Whose it is, the
/// caller has to know.
pub(crate) struct Handle {
    pub pid: u32,
    start: u64,
    #[cfg(target_os = "linux")]
    pidfd: Option<std::os::fd::OwnedFd>,
}

impl Handle {
    pub fn open(pid: u32) -> Option<Self> {
        #[cfg(target_os = "linux")]
        let pidfd = sys::pidfd_open(pid);
        let now = sys::identity(pid).filter(|i| i.ours && pid > 1)?;
        Some(Self {
            pid,
            start: now.start,
            #[cfg(target_os = "linux")]
            pidfd,
        })
    }

    pub fn is_there(&self) -> bool {
        same_process(sys::identity(self.pid).as_ref(), self.start)
    }

    pub fn signal(&self, sig: i32) -> bool {
        if !self.is_there() {
            return false;
        }
        #[cfg(target_os = "linux")]
        if let Some(fd) = &self.pidfd {
            return sys::pidfd_signal(fd, sig);
        }
        // SAFETY: plain kill(2) on a pid whose identity was checked just above.
        unsafe { libc::kill(self.pid as i32, sig) == 0 }
    }
}

/// The processes of this user, each with its parent and its start as the system counts it.
pub fn own_processes() -> Vec<(u32, u32, u64)> {
    sys::list_pids()
        .into_iter()
        .filter_map(|pid| {
            let id = sys::identity(pid).filter(|i| i.ours)?;
            Some((pid, id.ppid, id.start))
        })
        .collect()
}

/// Signals the process only while the one that started at `start` has the pid. `None` when it
/// does not: it has ended. The error is the system's refusal.
pub fn signal_if_same(pid: u32, start: u64, sig: i32) -> Option<std::io::Result<()>> {
    let handle = Handle::open(pid).filter(|h| h.start == start)?;
    match handle.signal(sig) {
        true => Some(Ok(())),
        false => {
            let why = std::io::Error::last_os_error();
            handle.is_there().then_some(Err(why))
        }
    }
}

/// The path with every link resolved. A socket file may be gone already, so when the path itself
/// does not resolve its parent directory is resolved and the name put back.
pub(crate) fn resolve(path: &Path) -> Option<PathBuf> {
    if let Ok(resolved) = std::fs::canonicalize(path) {
        return Some(resolved);
    }
    let dir = std::fs::canonicalize(path.parent()?).ok()?;
    Some(dir.join(path.file_name()?))
}

/// `SWITCHYARD_SOCKET` of the process is an absolute path without `..` that resolves to `root`
/// or below it (`root` already resolved; compared by whole path parts, so `agents-other` is not
/// below `agents`). Missing, relative, given twice with different values, or unresolvable: no.
pub(crate) fn socket_is_below(env: &[Vec<u8>], root: &Path) -> bool {
    use std::path::Component;
    let Some(value) = env_value(env, "SWITCHYARD_SOCKET") else {
        return false;
    };
    let socket = Path::new(&value);
    if !socket.is_absolute()
        || socket
            .components()
            .any(|c| matches!(c, Component::ParentDir))
    {
        return false;
    }
    resolve(socket).is_some_and(|socket| socket.starts_with(root))
}

/// The value of the marker, whole. `None` when it is missing or given twice with different values
/// (then nobody can say which one the process meant).
pub(crate) fn marker_value(env: &[Vec<u8>]) -> Option<String> {
    env_value(env, MARKER)
}

/// The value of one variable, whole; `None` when missing or given twice with different values.
fn env_value(env: &[Vec<u8>], name: &str) -> Option<String> {
    let prefix = format!("{name}=");
    let mut found: Option<&[u8]> = None;
    for entry in env {
        if let Some(v) = entry.strip_prefix(prefix.as_bytes()) {
            match found {
                Some(prev) if prev != v => return None,
                _ => found = Some(v),
            }
        }
    }
    String::from_utf8(found?.to_vec()).ok()
}

/// A found process, ready to be signalled.
struct Target {
    cand: Candidate,
    /// The resolved socket scope, checked again before every signal.
    root: PathBuf,
    #[cfg(target_os = "linux")]
    pidfd: Option<std::os::fd::OwnedFd>,
}

impl Target {
    fn open(cand: Candidate, root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
            #[cfg(target_os = "linux")]
            pidfd: sys::pidfd_open(cand.pid),
            cand,
        }
    }

    /// Still the process that was found: same start time, ours, not ended.
    fn is_there(&self) -> bool {
        same_process(sys::identity(self.cand.pid).as_ref(), self.cand.start)
    }

    /// The environment is read again: the marker is the same and the socket is still in scope.
    /// Unreadable is "no".
    fn still_ours(&self) -> bool {
        match sys::environment(self.cand.pid) {
            Some(env) => {
                marker_value(&env).as_deref() == Some(self.cand.session_id.as_str())
                    && socket_is_below(&env, &self.root)
            }
            None => false,
        }
    }

    /// Sends `sig` only if the process is still the one that was found, checked right now.
    fn signal(&self, sig: i32) -> bool {
        if !self.is_there() || !self.still_ours() {
            return false;
        }
        #[cfg(target_os = "linux")]
        if let Some(fd) = &self.pidfd {
            return sys::pidfd_signal(fd, sig);
        }
        // SAFETY: plain kill(2) on a pid whose identity was checked just above.
        unsafe { libc::kill(self.cand.pid as i32, sig) == 0 }
    }

    #[cfg(test)]
    fn with_start(mut self, start: u64) -> Self {
        self.cand.start = start;
        self
    }
}

/// The rule behind every signal: unknown identity, another user or another start time is "no".
pub(crate) fn same_process(now: Option<&Identity>, start_when_found: u64) -> bool {
    matches!(now, Some(i) if i.ours && i.start == start_when_found)
}

mod sys {
    #[cfg(target_os = "linux")]
    pub use linux::*;
    #[cfg(target_os = "macos")]
    pub use macos::*;

    /// `/proc/<pid>/environ`: entries separated by NUL.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub fn split_environ(buf: &[u8]) -> Vec<Vec<u8>> {
        buf.split(|b| *b == 0)
            .filter(|e| !e.is_empty())
            .map(|e| e.to_vec())
            .collect()
    }

    /// The environment part of a `KERN_PROCARGS2` buffer: `argc` (i32), the executable path,
    /// NUL padding, `argc` arguments, then the environment up to the first empty string.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub fn parse_procargs2(buf: &[u8]) -> Option<Vec<Vec<u8>>> {
        let argc = i32::from_ne_bytes(buf.get(..4)?.try_into().ok()?);
        if argc < 0 {
            return None;
        }
        let mut rest = &buf[4..];
        fn take(rest: &mut &[u8]) -> Option<Vec<u8>> {
            let end = rest.iter().position(|b| *b == 0)?;
            let s = rest[..end].to_vec();
            *rest = &rest[end + 1..];
            Some(s)
        }
        take(&mut rest)?; // executable path
        while rest.first() == Some(&0) {
            rest = &rest[1..];
        }
        for _ in 0..argc {
            take(&mut rest)?;
        }
        let mut env = Vec::new();
        while let Some(e) = take(&mut rest) {
            if e.is_empty() {
                break;
            }
            env.push(e);
        }
        Some(env)
    }

    #[cfg(target_os = "linux")]
    mod linux {
        use super::super::Identity;
        use std::os::fd::{FromRawFd, OwnedFd};

        pub fn list_pids() -> Vec<u32> {
            std::fs::read_dir("/proc")
                .into_iter()
                .flatten()
                .flatten()
                .filter_map(|e| e.file_name().to_str()?.parse().ok())
                .collect()
        }

        /// `None` when the process is gone, ended (zombie) or its counters are unreadable.
        pub fn identity(pid: u32) -> Option<Identity> {
            let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
            let (ppid, start) = parse_stat(&stat)?;
            let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
            let (real, effective) = parse_uids(&status)?;
            // SAFETY: getuid/geteuid have no preconditions.
            let (ruid, euid) = unsafe { (libc::getuid(), libc::geteuid()) };
            Some(Identity {
                ppid,
                start,
                ours: real == ruid && effective == euid && ruid == euid,
            })
        }

        /// (ppid, start ticks since boot); `None` for zombies and dead processes. The name is in
        /// parentheses and may hold spaces and parentheses, so fields count from the last `)`.
        pub fn parse_stat(text: &str) -> Option<(u32, u64)> {
            let close = text.rfind(')')?;
            let rest: Vec<&str> = text[close + 1..].split_whitespace().collect();
            if matches!(rest.first(), Some(&"Z" | &"X" | &"x")) {
                return None;
            }
            // rest[0] is field 3 (state): ppid is field 4, starttime field 22
            Some((rest.get(1)?.parse().ok()?, rest.get(19)?.parse().ok()?))
        }

        /// (real, effective) from the `Uid:` line.
        pub fn parse_uids(status: &str) -> Option<(u32, u32)> {
            let line = status.lines().find_map(|l| l.strip_prefix("Uid:"))?;
            let mut f = line.split_whitespace();
            Some((f.next()?.parse().ok()?, f.next()?.parse().ok()?))
        }

        pub fn environment(pid: u32) -> Option<Vec<Vec<u8>>> {
            let buf = std::fs::read(format!("/proc/{pid}/environ")).ok()?;
            Some(super::split_environ(&buf))
        }

        pub fn pidfd_open(pid: u32) -> Option<OwnedFd> {
            // SAFETY: pidfd_open takes a pid and flags and returns a new descriptor or -1.
            let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid as libc::c_int, 0) };
            // SAFETY: a non-negative result is a descriptor that only we own.
            (fd >= 0).then(|| unsafe { OwnedFd::from_raw_fd(fd as i32) })
        }

        pub fn pidfd_signal(fd: &OwnedFd, sig: i32) -> bool {
            use std::os::fd::AsRawFd;
            // SAFETY: the descriptor is valid; no siginfo and no flags.
            unsafe {
                libc::syscall(
                    libc::SYS_pidfd_send_signal,
                    fd.as_raw_fd(),
                    sig,
                    std::ptr::null::<libc::c_void>(),
                    0,
                ) == 0
            }
        }
    }

    #[cfg(target_os = "macos")]
    mod macos {
        use super::super::Identity;
        use std::ffi::c_void;

        pub fn list_pids() -> Vec<u32> {
            // SAFETY: a null buffer asks for the size only.
            let size = unsafe { libc::proc_listpids(1, 0, std::ptr::null_mut(), 0) };
            if size <= 0 {
                return Vec::new();
            }
            let mut pids = vec![0i32; size as usize / 4 + 64];
            // SAFETY: the buffer is `pids.len() * 4` bytes long.
            let got = unsafe {
                libc::proc_listpids(1, 0, pids.as_mut_ptr().cast(), (pids.len() * 4) as i32)
            };
            pids.truncate(got.max(0) as usize / 4);
            pids.into_iter()
                .filter(|p| *p > 0)
                .map(|p| p as u32)
                .collect()
        }

        pub fn identity(pid: u32) -> Option<Identity> {
            // SAFETY: an all-zero proc_bsdinfo is a valid value for this plain C struct.
            let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
            let want = std::mem::size_of::<libc::proc_bsdinfo>() as i32;
            // SAFETY: `info` is `want` bytes.
            let got = unsafe {
                libc::proc_pidinfo(
                    pid as i32,
                    libc::PROC_PIDTBSDINFO,
                    0,
                    (&mut info as *mut libc::proc_bsdinfo).cast::<c_void>(),
                    want,
                )
            };
            // 5 is SZOMB: ended and only waiting to be collected
            if got != want || info.pbi_status == 5 {
                return None;
            }
            let start = info.pbi_start_tvsec * 1_000_000 + info.pbi_start_tvusec;
            if start == 0 {
                return None;
            }
            // SAFETY: getuid/geteuid have no preconditions.
            let (ruid, euid) = unsafe { (libc::getuid(), libc::geteuid()) };
            Some(Identity {
                ppid: info.pbi_ppid,
                start,
                ours: info.pbi_ruid == ruid && info.pbi_uid == euid && ruid == euid,
            })
        }

        pub fn environment(pid: u32) -> Option<Vec<Vec<u8>>> {
            let mut max: libc::c_int = 0;
            let mut len = std::mem::size_of::<libc::c_int>();
            let mut mib = [libc::CTL_KERN, libc::KERN_ARGMAX];
            // SAFETY: reads one int into `max`.
            let rc = unsafe {
                libc::sysctl(
                    mib.as_mut_ptr(),
                    2,
                    (&mut max as *mut libc::c_int).cast(),
                    &mut len,
                    std::ptr::null_mut(),
                    0,
                )
            };
            if rc != 0 || max <= 0 {
                return None;
            }
            let mut buf = vec![0u8; max as usize];
            let mut len = buf.len();
            let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid as libc::c_int];
            // SAFETY: `buf` is `len` bytes.
            let rc = unsafe {
                libc::sysctl(
                    mib.as_mut_ptr(),
                    3,
                    buf.as_mut_ptr().cast(),
                    &mut len,
                    std::ptr::null_mut(),
                    0,
                )
            };
            if rc != 0 {
                return None;
            }
            buf.truncate(len);
            super::parse_procargs2(&buf)
        }
    }
}

// Rule for every test here: no test may call `sweep_all`, or `sweep_filtered` with `|_| true`,
// with a scope outside its own temporary directory. A sweep ends processes.
#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use std::process::{Child, Command, Stdio};

    fn new_id() -> String {
        uuid::Uuid::new_v4().to_string()
    }

    /// The directory the tests treat as "ours" (and a lookalike and a stranger beside it). One per
    /// test binary run; only processes the tests start are ever matched by it.
    struct Dirs {
        _tmp: tempfile::TempDir,
        ours: PathBuf,
        lookalike: PathBuf,
        stranger: PathBuf,
    }
    fn dirs() -> &'static Dirs {
        static D: std::sync::OnceLock<Dirs> = std::sync::OnceLock::new();
        D.get_or_init(|| {
            let tmp = tempfile::tempdir().unwrap();
            let base = std::fs::canonicalize(tmp.path()).unwrap();
            let make = |n: &str| {
                let d = base.join(n);
                std::fs::create_dir(&d).unwrap();
                d
            };
            Dirs {
                ours: make("agents"),
                lookalike: make("agents-other"),
                stranger: make("elsewhere"),
                _tmp: tmp,
            }
        })
    }
    fn scope() -> PathBuf {
        dirs().ours.clone()
    }
    fn own_socket() -> PathBuf {
        dirs().ours.join(format!("{}.sock", new_id()))
    }

    /// A process the test started; ended at the end of the test whatever happens.
    struct Started(Child);
    impl Drop for Started {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    /// The test binary starts itself as the long-lived process: macOS hides the environment of
    /// Apple's own programs (`/bin/sh`, `sleep`), so only a program of ours can carry a marker
    /// there. `helper_process` below does the work when `SWEEP_TEST_MODE` is set.
    fn command(mode: &str, marker: Option<&str>) -> Command {
        command_with(mode, marker, Some(own_socket()))
    }
    fn command_with(mode: &str, marker: Option<&str>, socket: Option<PathBuf>) -> Command {
        let mut c = Command::new(std::env::current_exe().unwrap());
        c.args([
            "--exact",
            "sweep::tests::helper_process",
            "--nocapture",
            "--test-threads=1",
        ])
        .env("SWEEP_TEST_MODE", mode)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
        c.env_remove(MARKER).env_remove("SWITCHYARD_SOCKET");
        if let Some(m) = marker {
            c.env(MARKER, m);
        }
        if let Some(socket) = socket {
            c.env("SWITCHYARD_SOCKET", socket);
        }
        c
    }
    fn start(mode: &str, marker: Option<&str>) -> Started {
        Started(command(mode, marker).spawn().unwrap())
    }
    fn start_with(mode: &str, marker: &str, socket: Option<PathBuf>) -> Started {
        Started(command_with(mode, Some(marker), socket).spawn().unwrap())
    }

    /// Not a test: the process the others start. Does nothing in a normal run.
    #[test]
    fn helper_process() {
        let Ok(mode) = std::env::var("SWEEP_TEST_MODE") else {
            return;
        };
        if mode == "ignore_term" {
            // SAFETY: ignoring a signal is always allowed.
            unsafe { libc::signal(libc::SIGTERM, libc::SIG_IGN) };
        }
        if mode == "orphan" {
            // Leaves a child behind and ends: the child has no parent from the test any more.
            let mut c = command("sleep", None);
            c.env(MARKER, std::env::var(MARKER).unwrap());
            c.env(
                "SWITCHYARD_SOCKET",
                std::env::var("SWITCHYARD_SOCKET").unwrap(),
            );
            println!("ORPHAN {}", c.spawn().unwrap().id());
            return;
        }
        std::thread::sleep(Duration::from_secs(300));
    }
    /// Not yet ended (a killed child is collected here, so this is exact).
    fn running(p: &mut Started) -> bool {
        p.0.try_wait().unwrap().is_none()
    }
    fn wait_ended(p: &mut Started) -> bool {
        for _ in 0..100 {
            if !running(p) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        false
    }
    /// Waits until the process shows its marker (the shell has started and run `exec`).
    fn wait_found(id: &str, pid: u32) {
        for _ in 0..100 {
            if processes_of_session(id)
                .unwrap()
                .iter()
                .any(|p| p.pid == pid)
            {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("process {pid} never showed its marker");
    }
    fn live_of(ids: &[&str]) -> HashSet<RunKey> {
        ids.iter()
            .map(|i| RunKey {
                session_id: i.to_string(),
            })
            .collect()
    }
    fn quick(id: &str, live: &HashSet<RunKey>) -> Vec<Killed> {
        sweep_filtered(live, Duration::from_millis(600), &|s| s == id, &scope())
    }

    #[test]
    fn empty_or_malformed_ids_are_refused() {
        for bad in [
            "",
            " ",
            "*",
            "abc",
            "12345678-1234-1234-1234-12345678901",
            "../etc",
            "12345678-1234-1234-1234-1234567890zz",
            "12345678-1234-1234-1234-123456789012\n",
            "12345678-1234-1234-1234-123456789012 ",
        ] {
            assert_eq!(
                processes_of_session(bad),
                Err(SweepError::InvalidSessionId),
                "{bad:?}"
            );
            assert_eq!(
                sweep_session(bad, &HashSet::new(), &scope()),
                Err(SweepError::InvalidSessionId),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn finds_a_detached_process_by_marker() {
        let id = new_id();
        let mut shell = command("orphan", Some(&id))
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut out = String::new();
        shell
            .stdout
            .take()
            .unwrap()
            .read_to_string(&mut out)
            .unwrap();
        shell.wait().unwrap();
        let orphan: u32 = out
            .lines()
            .find_map(|l| l.split_once("ORPHAN ").map(|(_, pid)| pid))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        wait_found(&id, orphan);
        let killed = quick(&id, &HashSet::new());
        assert!(
            killed.iter().any(|k| k.pid == orphan && k.session_id == id),
            "{killed:?}"
        );
        std::thread::sleep(Duration::from_millis(200));
        assert!(processes_of_session(&id).unwrap().is_empty());
    }

    #[test]
    fn leaves_processes_of_live_runs_alone() {
        let (live_id, other_id) = (new_id(), new_id());
        let mut live = start("sleep", Some(&live_id));
        let mut other = start("sleep", Some(&other_id));
        wait_found(&live_id, live.0.id());
        wait_found(&other_id, other.0.id());
        // Both ids are asked for; the one with a live run is skipped.
        let both = |s: &str| s == live_id || s == other_id;
        let killed = sweep_filtered(
            &live_of(&[&live_id]),
            Duration::from_millis(600),
            &both,
            &scope(),
        );
        assert!(
            killed.iter().all(|k| k.session_id == other_id),
            "{killed:?}"
        );
        assert!(wait_ended(&mut other));
        assert!(running(&mut live));
    }

    #[test]
    fn other_users_and_unmarked_processes_are_untouched() {
        let id = new_id();
        let mut unmarked = start("sleep", None);
        let mut lookalike = start("sleep", Some(&format!("{id}x")));
        let mut marked = start("sleep", Some(&id));
        wait_found(&id, marked.0.id());
        let killed = quick(&id, &HashSet::new());
        assert_eq!(killed.len(), 1, "{killed:?}");
        assert!(wait_ended(&mut marked));
        assert!(running(&mut unmarked));
        assert!(running(&mut lookalike));
        // Another user, or an unknown one, is never "ours".
        let theirs = Identity {
            ppid: 1,
            start: 7,
            ours: false,
        };
        assert!(!same_process(Some(&theirs), 7));
    }

    /// The marker says "started for some session", not "started by this Core or Runner": another
    /// Switchyard of the same user has processes with the same marker.
    #[test]
    fn a_marked_process_of_another_directory_survives_and_ours_ends() {
        let id = new_id();
        let mut ours = start_with("sleep", &id, Some(own_socket()));
        let mut elsewhere = start_with(
            "sleep",
            &id,
            Some(dirs().stranger.join(format!("{id}.sock"))),
        );
        let mut no_socket = start_with("sleep", &id, None);
        // A directory whose name only starts like ours.
        let mut lookalike = start_with(
            "sleep",
            &id,
            Some(dirs().lookalike.join(format!("{id}.sock"))),
        );
        // Any `..` in the value is refused, whether it ends up inside or outside.
        let mut dotdot_in = start_with(
            "sleep",
            &id,
            Some(dirs().ours.join("../agents").join(format!("{id}.sock"))),
        );
        let mut dotdot_out = start_with(
            "sleep",
            &id,
            Some(dirs().ours.join("../elsewhere").join(format!("{id}.sock"))),
        );
        // A relative socket path is nobody's.
        let mut relative = start_with("sleep", &id, Some(PathBuf::from("agents/x.sock")));
        for p in [
            &ours,
            &elsewhere,
            &no_socket,
            &lookalike,
            &dotdot_in,
            &dotdot_out,
            &relative,
        ] {
            wait_found(&id, p.0.id());
        }
        let killed = quick(&id, &HashSet::new());
        let ended: HashSet<u32> = killed.iter().map(|k| k.pid).collect();
        assert!(wait_ended(&mut ours));
        assert_eq!(ended, HashSet::from([ours.0.id()]), "{killed:?}");
        for (name, p) in [
            ("another directory", &mut elsewhere),
            ("no socket variable", &mut no_socket),
            ("a directory named like ours", &mut lookalike),
            ("a path with .. that stays inside", &mut dotdot_in),
            ("a path leaving ours by ..", &mut dotdot_out),
            ("a relative path", &mut relative),
        ] {
            assert!(running(p), "{name} was ended");
        }
    }

    #[test]
    fn a_socket_reached_through_a_link_out_of_the_directory_is_not_ours() {
        let id = new_id();
        let link = dirs().ours.join(format!("link-{id}"));
        std::os::unix::fs::symlink(&dirs().stranger, &link).unwrap();
        let mut through_link = start_with("sleep", &id, Some(link.join(format!("{id}.sock"))));
        wait_found(&id, through_link.0.id());
        let killed = quick(&id, &HashSet::new());
        assert!(killed.is_empty(), "{killed:?}");
        assert!(running(&mut through_link));
        let _ = std::fs::remove_file(link);
    }

    #[test]
    fn a_directory_that_cannot_be_resolved_matches_nothing() {
        let id = new_id();
        let mut p = start_with("sleep", &id, Some(own_socket()));
        wait_found(&id, p.0.id());
        let nowhere = dirs().ours.join("does-not-exist");
        let killed = sweep_filtered(
            &HashSet::new(),
            Duration::from_millis(300),
            &|s| s == id,
            &nowhere,
        );
        assert!(killed.is_empty());
        assert!(running(&mut p));
    }

    #[test]
    fn a_scope_that_is_empty_relative_or_the_root_is_refused() {
        // Only `check_scope` is asked about bad scopes. Never call `sweep_all`, or `sweep_filtered`
        // with `|_| true`, with a scope outside this test module's own temporary directory: if the
        // check ever regressed, the test itself would end every agent of whoever runs it.
        for bad in ["", "/", "agents", "./agents", "/tmp/../tmp"] {
            assert_eq!(
                check_scope(Path::new(bad)),
                Err(SweepError::BadScope),
                "{bad:?}"
            );
        }
        assert!(check_scope(&dirs().ours).is_ok());
        // The public entry points refuse before looking at any process; a fresh random id means
        // that nothing could match even if they did not.
        let fresh = new_id();
        for bad in ["", "/", "agents"] {
            assert_eq!(
                sweep_session(&fresh, &HashSet::new(), Path::new(bad)),
                Err(SweepError::BadScope),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn the_marker_counts_only_with_this_socket() {
        let id = new_id();
        let mine = own_socket();
        let ours = start_with("sleep", &id, Some(mine.clone()));
        let other = start_with("sleep", &id, Some(own_socket()));
        let no_socket = start_with("sleep", &id, None);
        let no_marker = start("sleep", None);
        let malformed = start_with("sleep", "not-an-id", Some(mine.clone()));
        wait_found(&id, ours.0.id());
        assert_eq!(marker_of(ours.0.id(), &mine), Some(id));
        for p in [&other, &no_socket, &no_marker, &malformed] {
            assert_eq!(marker_of(p.0.id(), &mine), None);
        }
        assert_eq!(marker_of(0x3fff_fff0, &mine), None);
    }

    /// Core passes the exact socket of one session: a process with that socket is its own, the
    /// same session id with another socket (a second Core) is not. The file need not exist.
    #[test]
    fn the_scope_may_be_one_socket_that_is_already_gone() {
        let id = new_id();
        let mine = own_socket();
        let mut ours = start_with("sleep", &id, Some(mine.clone()));
        let mut second_core = start_with("sleep", &id, Some(own_socket()));
        wait_found(&id, ours.0.id());
        wait_found(&id, second_core.0.id());
        let killed = sweep_session(&id, &HashSet::new(), &mine).unwrap();
        assert_eq!(killed.len(), 1, "{killed:?}");
        assert!(wait_ended(&mut ours));
        assert!(running(&mut second_core));
    }

    /// The socket is looked at again right before the signal, not only when the process was found.
    #[test]
    fn a_process_that_is_not_in_scope_at_signal_time_is_not_signalled() {
        let id = new_id();
        let mut p = start_with("sleep", &id, Some(own_socket()));
        wait_found(&id, p.0.id());
        let found = scan(&|s| s == id, None)
            .into_iter()
            .find(|c| c.pid == p.0.id())
            .unwrap();
        let resolved_other = std::fs::canonicalize(&dirs().stranger).unwrap();
        let target = Target::open(found.clone(), &resolved_other);
        assert!(!target.signal(libc::SIGKILL));
        assert!(running(&mut p));
        let resolved_ours = std::fs::canonicalize(&dirs().ours).unwrap();
        assert!(Target::open(found, &resolved_ours).signal(libc::SIGKILL));
        assert!(wait_ended(&mut p));
    }

    #[test]
    fn the_socket_is_compared_by_whole_components() {
        let root = std::fs::canonicalize(&dirs().ours).unwrap();
        let e = |p: &Path| format!("SWITCHYARD_SOCKET={}", p.display()).into_bytes();
        assert!(socket_is_below(&[e(&root.join("a.sock"))], &root));
        assert!(!socket_is_below(
            &[e(&dirs().lookalike.join("a.sock"))],
            &root
        ));
        assert!(!socket_is_below(&[b"SWITCHYARD_SOCKET=".to_vec()], &root));
        assert!(!socket_is_below(&[], &root));
        // given twice with different values: unknown, so no
        assert!(!socket_is_below(
            &[e(&root.join("a.sock")), e(&root.join("b.sock"))],
            &root
        ));
    }

    #[test]
    fn pid_reuse_is_not_killed() {
        let id = new_id();
        let mut p = start("sleep", Some(&id));
        wait_found(&id, p.0.id());
        let found = scan(&|s| s == id, None)
            .into_iter()
            .find(|c| c.pid == p.0.id())
            .unwrap();
        // The same pid with another start time is another process.
        let reused = Target::open(found.clone(), &scope()).with_start(found.start + 1);
        assert!(!reused.signal(libc::SIGKILL));
        assert!(!reused.signal(libc::SIGTERM));
        assert!(running(&mut p));
        // The right start time is signalled.
        assert!(Target::open(found, &scope()).signal(libc::SIGKILL));
        assert!(wait_ended(&mut p));
    }

    #[test]
    fn unknown_start_or_identity_is_not_enough() {
        assert!(!same_process(None, 7));
        let i = Identity {
            ppid: 1,
            start: 7,
            ours: true,
        };
        assert!(same_process(Some(&i), 7));
        assert!(!same_process(Some(&i), 8));
    }

    #[test]
    fn a_process_that_ignores_sigterm_gets_sigkill() {
        let id = new_id();
        let mut p = start("ignore_term", Some(&id));
        wait_found(&id, p.0.id());
        std::thread::sleep(Duration::from_millis(200)); // let the trap be set
        let killed = sweep_filtered(
            &HashSet::new(),
            Duration::from_millis(500),
            &|s| s == id,
            &scope(),
        );
        let mine = killed.iter().find(|k| k.pid == p.0.id()).unwrap();
        assert_eq!(mine.outcome, Outcome::Killed);
        assert!(wait_ended(&mut p));
    }

    #[test]
    fn the_marker_is_compared_whole() {
        let e = |s: &str| s.as_bytes().to_vec();
        assert_eq!(
            marker_value(&[e("A=1"), e("SWITCHYARD_SESSION_ID=abc")]),
            Some("abc".into())
        );
        assert_eq!(marker_value(&[e("XSWITCHYARD_SESSION_ID=abc")]), None);
        assert_eq!(marker_value(&[e("SWITCHYARD_SESSION_ID_2=abc")]), None);
        assert_eq!(marker_value(&[]), None);
        // twice with different values: ambiguous, so unknown
        assert_eq!(
            marker_value(&[e("SWITCHYARD_SESSION_ID=a"), e("SWITCHYARD_SESSION_ID=b")]),
            None
        );
        assert_eq!(
            marker_value(&[e("SWITCHYARD_SESSION_ID=a"), e("SWITCHYARD_SESSION_ID=a")]),
            Some("a".into())
        );
    }

    #[test]
    fn environment_buffers_are_parsed() {
        let env = sys::split_environ(b"A=1\0SWITCHYARD_SESSION_ID=x\0\0");
        assert_eq!(
            env,
            vec![b"A=1".to_vec(), b"SWITCHYARD_SESSION_ID=x".to_vec()]
        );
        // KERN_PROCARGS2: argc, path, padding, argv, env, then more strings that are not env
        let mut buf = 2i32.to_ne_bytes().to_vec();
        buf.extend(b"/bin/sh\0\0\0sh\0-c\0A=1\0B=2\0\0apple=/bin/sh\0");
        assert_eq!(
            sys::parse_procargs2(&buf),
            Some(vec![b"A=1".to_vec(), b"B=2".to_vec()])
        );
        assert_eq!(sys::parse_procargs2(b"\x02\0\0\0/bin/sh\0"), None); // cut short
        assert_eq!(sys::parse_procargs2(b"\x01"), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_stat_and_status_lines_are_parsed() {
        let stat = "123 (a) b (c)) S 77 123 123 0 -1 4194560 100 0 0 0 1 2 0 0 20 0 1 0 9876 1000 10 18446744073709551615";
        assert_eq!(sys::parse_stat(stat), Some((77, 9876)));
        assert_eq!(
            sys::parse_stat("1 (x) Z 1 1 1 0 -1 0 0 0 0 0 0 0 0 0 20 0 1 0 5 0 0"),
            None
        );
        assert_eq!(
            sys::parse_uids("Name:\tx\nUid:\t1000\t1001\t1000\t1000\n"),
            Some((1000, 1001))
        );
        assert_eq!(sys::parse_uids("Name:\tx\n"), None);
    }
}
