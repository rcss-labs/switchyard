//! Who is on the other end of `run.sock`: is it a process an agent started?
//!
//! `run.sock` hands out launches, and a launch holds secrets. Only the `yard run --host` that
//! ssh started may take one. An agent runs as the same user, so the user check is not enough:
//! a connection is refused when the peer, or any process above it, is a registered run's CLI or
//! shares its process group, or (Linux) carries `SWITCHYARD_SESSION_ID`, which every agent
//! process inherits. Anything that cannot be read counts as "agent": this check fails closed.

use std::collections::HashSet;

/// The variable every agent process carries.
pub const SESSION_MARKER: &str = "SWITCHYARD_SESSION_ID";
const MAX_DEPTH: usize = 64;

/// The parent of `pid`, or `None` when it cannot be read.
#[cfg(target_os = "linux")]
pub fn parent_of(pid: u32) -> Option<u32> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The command name is in parentheses and may contain spaces and parentheses itself.
    let after = &stat[stat.rfind(')')? + 1..];
    after.split_whitespace().nth(1)?.parse().ok()
}

#[cfg(not(target_os = "linux"))]
pub fn parent_of(pid: u32) -> Option<u32> {
    let out = std::process::Command::new("/bin/ps")
        .args(["-o", "ppid=", "-p", &pid.to_string()])
        .output()
        .ok()?;
    String::from_utf8(out.stdout).ok()?.trim().parse().ok()
}

/// `pid` and everything above it, nearest first. Ends at pid 1, at an unreadable process or after
/// `MAX_DEPTH` steps. The second value is false when the walk ended early on an unreadable one.
pub fn lineage(pid: u32) -> (Vec<u32>, bool) {
    let mut seen = vec![pid];
    let mut current = pid;
    while seen.len() < MAX_DEPTH {
        if current <= 1 {
            return (seen, true);
        }
        match parent_of(current) {
            Some(parent) if parent != current && !seen.contains(&parent) => {
                seen.push(parent);
                current = parent;
            }
            Some(_) => return (seen, true),
            None => return (seen, false),
        }
    }
    (seen, false)
}

/// Whether `pid` has the agent marker in its environment. `None` when that cannot be told.
///
/// Every `yard run --host` runs under the sshd of its connection, which hides its environment:
/// the root-owned one (another user, so it cannot be an agent, which runs as this user) and the
/// one that changed to this user (it hides itself, and is called `sshd` or `sshd-session`).
/// Counting them as unknown would refuse every claim on a real host. Any other process of this
/// user that cannot be read stays unknown, and that fails closed.
#[cfg(target_os = "linux")]
fn carries_marker(pid: u32) -> Option<bool> {
    use std::os::unix::fs::MetadataExt;
    let environ = match std::fs::read(format!("/proc/{pid}/environ")) {
        Ok(environ) => environ,
        Err(_) => {
            let owner = std::fs::metadata(format!("/proc/{pid}")).ok()?.uid();
            // SAFETY: geteuid has no memory effects.
            if owner != unsafe { libc::geteuid() } {
                return Some(false);
            }
            let name = std::fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
            return name.trim().starts_with("sshd").then_some(false);
        }
    };
    let prefix = format!("{SESSION_MARKER}=");
    Some(
        environ
            .split(|b| *b == 0)
            .any(|entry| entry.starts_with(prefix.as_bytes())),
    )
}

#[cfg(not(target_os = "linux"))]
fn carries_marker(_pid: u32) -> Option<bool> {
    // No portable way to read another process's environment here; hosts are Linux.
    Some(false)
}

/// What a live run looks like from outside: its CLI and that CLI's process group.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RunProcess {
    pub pid: u32,
    pub pgid: u32,
}

fn group_of(pid: u32) -> Option<u32> {
    // SAFETY: getpgid has no memory effects.
    let g = unsafe { libc::getpgid(pid as libc::pid_t) };
    (g > 0).then_some(g as u32)
}

/// True when `pid` may be an agent, or something an agent started. `check_marker` is off only in
/// tests that themselves run inside an agent.
pub fn is_agent_process(pid: u32, runs: &[RunProcess], check_marker: bool) -> bool {
    let (lineage, complete) = lineage(pid);
    if !complete {
        return true;
    }
    let pids: HashSet<u32> = runs.iter().map(|r| r.pid).collect();
    let groups: HashSet<u32> = runs.iter().map(|r| r.pgid).collect();
    if lineage.iter().any(|p| pids.contains(p)) {
        return true;
    }
    for p in &lineage {
        if group_of(*p).is_some_and(|g| groups.contains(&g)) {
            return true;
        }
        if check_marker && carries_marker(*p) != Some(false) {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};

    /// A process of another user, such as the root-owned sshd a real host has above every
    /// `yard run --host`. Without one (a test run as the only user) the test has nothing to check.
    #[cfg(target_os = "linux")]
    fn pid_of_another_user() -> Option<u32> {
        use std::os::unix::fs::MetadataExt;
        // SAFETY: geteuid has no memory effects.
        let me = unsafe { libc::geteuid() };
        std::fs::read_dir("/proc").ok()?.flatten().find_map(|e| {
            let pid: u32 = e.file_name().to_str()?.parse().ok()?;
            (e.metadata().ok()?.uid() != me).then_some(pid)
        })
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_process_of_another_user_is_not_an_agent_but_an_unreadable_one_of_ours_is_unknown() {
        if let Some(other) = pid_of_another_user() {
            assert_eq!(carries_marker(other), Some(false), "pid {other}");
        }
        assert_eq!(carries_marker(u32::MAX - 1), None, "no such process");
    }

    /// A forked child that hides its environment (as sshd's session process does after it has
    /// changed user) and carries the name `name`. Returns its pid; the caller kills it.
    #[cfg(target_os = "linux")]
    fn hidden_child_named(name: &'static [u8]) -> libc::pid_t {
        // SAFETY: the child calls only prctl and pause, which are async-signal-safe.
        unsafe {
            let pid = libc::fork();
            if pid == 0 {
                libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0);
                libc::prctl(libc::PR_SET_NAME, name.as_ptr(), 0, 0, 0);
                loop {
                    libc::pause();
                }
            }
            assert!(pid > 0);
            std::thread::sleep(std::time::Duration::from_millis(300));
            pid
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_sshd_session_of_our_own_user_is_not_an_agent_but_another_unreadable_process_is_unknown() {
        let sshd = hidden_child_named(b"sshd\0");
        let other = hidden_child_named(b"worker\0");
        let (of_sshd, of_other) = (carries_marker(sshd as u32), carries_marker(other as u32));
        for pid in [sshd, other] {
            // SAFETY: plain signals to children this test made.
            unsafe {
                libc::kill(pid, libc::SIGKILL);
                libc::waitpid(pid, std::ptr::null_mut(), 0);
            }
        }
        assert_eq!(of_sshd, Some(false), "sshd of this user");
        assert_eq!(of_other, None, "anything else unreadable fails closed");
    }

    #[test]
    fn lineage_reaches_this_process_through_a_child() {
        let mut child = Command::new("/bin/sh")
            .args(["-c", "sleep 5 & wait"])
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(300));
        let (lin, complete) = lineage(child.id());
        let _ = child.kill();
        let _ = child.wait();
        assert!(complete);
        assert!(lin.contains(&std::process::id()), "{lin:?}");
    }

    #[test]
    fn a_process_under_a_run_cli_is_an_agent_and_this_one_is_not() {
        // `sh` is the run's CLI; the `sleep` it starts is something the agent left running.
        let mut cli = Command::new("/bin/sh")
            .args(["-c", "sleep 5 & wait"])
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(300));
        let run = RunProcess {
            pid: cli.id(),
            pgid: 0,
        };
        let pgrep = Command::new("pgrep")
            .args(["-P", &cli.id().to_string()])
            .output()
            .unwrap();
        let grandchild: u32 = String::from_utf8_lossy(&pgrep.stdout)
            .lines()
            .next()
            .and_then(|l| l.trim().parse().ok())
            .expect("the CLI shell has a child");
        let under = is_agent_process(grandchild, &[run], false);
        let mine = is_agent_process(std::process::id(), &[run], false);
        let _ = cli.kill();
        let _ = cli.wait();
        assert!(under, "a child of the run's CLI is an agent");
        assert!(!mine, "the test process is not under that run");
    }

    #[test]
    fn the_run_cli_itself_and_its_group_are_agents() {
        let me = std::process::id();
        assert!(is_agent_process(
            me,
            &[RunProcess { pid: me, pgid: 0 }],
            false
        ));
        let g = group_of(me).unwrap();
        let other = RunProcess {
            pid: 999_999,
            pgid: g,
        };
        assert!(is_agent_process(me, &[other], false));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_process_carrying_the_session_marker_is_an_agent() {
        let mut marked = Command::new("/bin/sh")
            .args(["-c", "sleep 5"])
            .env(SESSION_MARKER, "11111111-1111-1111-1111-111111111111")
            .spawn()
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(200));
        let verdict = is_agent_process(marked.id(), &[], true);
        let _ = marked.kill();
        let _ = marked.wait();
        assert!(verdict);
    }

    #[test]
    fn an_unreadable_process_counts_as_an_agent() {
        assert!(is_agent_process(4_000_000, &[], false));
    }
}
