//! Who is on the other end of `run.sock`: is it a process an agent started?
//!
//! `run.sock` hands out launches, and a launch holds secrets. Only the `yard run --host` that
//! ssh started may take one. An agent runs as the same user, so the user check is not enough:
//! a connection is refused when the peer, or any process above it, is a registered run's CLI or
//! shares its process group, or (Linux) carries `SWITCHYARD_SESSION_ID`, which every agent
//! process inherits. So is one below a run's `yard run --host`: its CLI works before its start is
//! reported. Anything that cannot be read counts as "agent": this check fails closed.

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

#[cfg(target_os = "macos")]
pub fn parent_of(pid: u32) -> Option<u32> {
    // `struct proc_bsdshortinfo`; unlike PROC_PIDTBSDINFO it is answered for other users'
    // processes too, such as the `login` above every shell in Terminal.
    const PROC_PIDT_SHORTBSDINFO: i32 = 13;
    let mut info = [0u32; 16];
    let size = std::mem::size_of_val(&info) as i32;
    // SAFETY: the buffer is `size` bytes, the size of the structure this flavor fills in.
    let got = unsafe {
        libc::proc_pidinfo(
            pid as i32,
            PROC_PIDT_SHORTBSDINFO,
            0,
            info.as_mut_ptr().cast(),
            size,
        )
    };
    (got == size && info[0] == pid).then_some(info[1])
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

#[cfg(target_os = "linux")]
fn carries_marker(pid: u32) -> Option<bool> {
    let environ = std::fs::read(format!("/proc/{pid}/environ")).ok()?;
    let prefix = format!("{SESSION_MARKER}=");
    Some(
        environ
            .split(|b| *b == 0)
            .any(|entry| entry.starts_with(prefix.as_bytes())),
    )
}

/// The session that `pid` was started for; `None` when it says none or cannot be read.
#[cfg(target_os = "linux")]
pub fn marked_session(pid: u32) -> Option<String> {
    let environ = std::fs::read(format!("/proc/{pid}/environ")).ok()?;
    environ.split(|b| *b == 0).find_map(|entry| {
        let (name, value) = std::str::from_utf8(entry).ok()?.split_once('=')?;
        (name == SESSION_MARKER).then(|| value.to_owned())
    })
}

#[cfg(not(target_os = "linux"))]
pub fn marked_session(_pid: u32) -> Option<String> {
    None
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

/// A process as it is found again: the pid alone may have been given to another one.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Process {
    pub pid: u32,
    /// As the system reports it; only compared.
    start: String,
}

impl Process {
    /// The process that has this pid now.
    pub fn of(pid: u32) -> Option<Process> {
        Some(Process {
            pid,
            start: start_of(pid)?,
        })
    }

    pub fn is_there(&self) -> bool {
        start_of(self.pid).is_some_and(|now| now == self.start)
    }
}

#[cfg(target_os = "linux")]
fn start_of(pid: u32) -> Option<String> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let after = &stat[stat.rfind(')')? + 1..];
    after.split_whitespace().nth(19).map(str::to_owned)
}

#[cfg(target_os = "macos")]
fn start_of(pid: u32) -> Option<String> {
    // SAFETY: an all-zero proc_bsdinfo is a valid value for this plain C struct.
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as i32;
    // SAFETY: `info` is `size` bytes.
    let got = unsafe {
        libc::proc_pidinfo(
            pid as i32,
            libc::PROC_PIDTBSDINFO,
            0,
            (&mut info as *mut libc::proc_bsdinfo).cast(),
            size,
        )
    };
    (got == size).then(|| format!("{}.{:06}", info.pbi_start_tvsec, info.pbi_start_tvusec))
}

/// Is one of `above` really above `pid`? The process itself does not count.
pub fn is_below(pid: u32, above: &[Process]) -> bool {
    let (lineage, _) = lineage(pid);
    above
        .iter()
        .any(|p| lineage[1..].contains(&p.pid) && p.is_there())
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
