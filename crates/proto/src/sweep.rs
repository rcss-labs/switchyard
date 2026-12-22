//! Finding and ending what an agent left behind.
//!
//! Every process Switchyard starts for an agent carries `SWITCHYARD_SESSION_ID=<session id>` in its
//! environment, and the variable is inherited by everything the agent starts. When a run ends,
//! when Core or the Runner starts, and when a host reconnects, [`sweep`] ends the processes that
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
}

impl std::fmt::Display for SweepError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SweepError::InvalidSessionId => f.write_str("not a valid session id"),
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

/// The processes of this user that carry the marker of `id`, whether or not a run is live.
pub fn processes_of_session(id: &str) -> Result<Vec<ProcInfo>, SweepError> {
    if !is_valid_session_id(id) {
        return Err(SweepError::InvalidSessionId);
    }
    Ok(scan(&|s| s == id)
        .into_iter()
        .map(|c| ProcInfo {
            pid: c.pid,
            ppid: c.ppid,
            start: c.start,
        })
        .collect())
}

/// Ends the processes of one session unless a run for it is live.
pub fn sweep_session(id: &str, live: &HashSet<RunKey>) -> Result<Vec<Killed>, SweepError> {
    if !is_valid_session_id(id) {
        return Err(SweepError::InvalidSessionId);
    }
    Ok(sweep_filtered(live, TERM_GRACE, &|s| s == id))
}

/// Ends every marked process of this user that belongs to no live run.
pub fn sweep(live: &HashSet<RunKey>) -> Vec<Killed> {
    sweep_filtered(live, TERM_GRACE, &|_| true)
}

fn sweep_filtered(
    live: &HashSet<RunKey>,
    grace: Duration,
    accept: &dyn Fn(&str) -> bool,
) -> Vec<Killed> {
    let live_ids: HashSet<&str> = live.iter().map(|k| k.session_id.as_str()).collect();
    let targets: Vec<Target> = scan(&|s| accept(s) && !live_ids.contains(s))
        .into_iter()
        .map(Target::open)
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
    ppid: u32,
    start: u64,
    session_id: String,
}

/// All marked processes of this user whose session passes `accept`; never the caller or its
/// ancestors.
fn scan(accept: &dyn Fn(&str) -> bool) -> Vec<Candidate> {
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
        out.push(Candidate {
            pid,
            ppid: id.ppid,
            start: id.start,
            session_id: session,
        });
    }
    out
}

/// The value of the marker, whole. `None` when it is missing or given twice with different values
/// (then nobody can say which one the process meant).
pub(crate) fn marker_value(env: &[Vec<u8>]) -> Option<String> {
    let prefix = format!("{MARKER}=");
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
    #[cfg(target_os = "linux")]
    pidfd: Option<std::os::fd::OwnedFd>,
}

impl Target {
    fn open(cand: Candidate) -> Self {
        Self {
            #[cfg(target_os = "linux")]
            pidfd: sys::pidfd_open(cand.pid),
            cand,
        }
    }

    /// Still the process that was found: same start time, ours, not ended.
    fn is_there(&self) -> bool {
        same_process(sys::identity(self.cand.pid).as_ref(), self.cand.start)
    }

    /// Sends `sig` only if the process is still the one that was found, checked right now.
    fn signal(&self, sig: i32) -> bool {
        if !self.is_there() {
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use std::process::{Child, Command, Stdio};

    fn new_id() -> String {
        uuid::Uuid::new_v4().to_string()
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
        c.env_remove(MARKER);
        if let Some(m) = marker {
            c.env(MARKER, m);
        }
        c
    }
    fn start(mode: &str, marker: Option<&str>) -> Started {
        Started(command(mode, marker).spawn().unwrap())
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
        sweep_filtered(live, Duration::from_millis(600), &|s| s == id)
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
                sweep_session(bad, &HashSet::new()),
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
        let killed = sweep_filtered(&live_of(&[&live_id]), Duration::from_millis(600), &both);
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

    #[test]
    fn pid_reuse_is_not_killed() {
        let id = new_id();
        let mut p = start("sleep", Some(&id));
        wait_found(&id, p.0.id());
        let found = scan(&|s| s == id)
            .into_iter()
            .find(|c| c.pid == p.0.id())
            .unwrap();
        // The same pid with another start time is another process.
        let reused = Target::open(found.clone()).with_start(found.start + 1);
        assert!(!reused.signal(libc::SIGKILL));
        assert!(!reused.signal(libc::SIGTERM));
        assert!(running(&mut p));
        // The right start time is signalled.
        assert!(Target::open(found).signal(libc::SIGKILL));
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
        let killed = sweep_filtered(&HashSet::new(), Duration::from_millis(500), &|s| s == id);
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
