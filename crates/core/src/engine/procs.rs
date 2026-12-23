//! Questions about single processes: who started them and when. Used to tell what may be
//! signalled.

use super::machine::process;
use std::time::Duration;

/// A process as Core will find it again: the pid alone may have been given to another one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct ProcId {
    pub pid: u32,
    /// Unix microseconds, as the machine screen reports it.
    pub start: u64,
}

/// Start times read twice may differ by the resolution of the clock they are derived from.
const SAME_START_MICROS: u64 = 2_000_000;

impl ProcId {
    /// The process that has this pid now; `None` when there is none (or it has ended and only
    /// waits to be collected).
    pub fn of(pid: u32) -> Option<ProcId> {
        process(pid).map(|p| ProcId {
            pid,
            start: p.start_unix_micros,
        })
    }

    /// Is this very process still there?
    pub fn alive(&self) -> bool {
        ProcId::of(self.pid).is_some_and(|now| now.start.abs_diff(self.start) < SAME_START_MICROS)
    }

    fn signal(&self, signal: i32) {
        if self.pid > 1 && self.alive() {
            // SAFETY: a plain signal to a pid that was just seen to be this process.
            unsafe { libc::kill(self.pid as i32, signal) };
        }
    }

    /// SIGTERM, a wait, then SIGKILL. True when the process is gone.
    pub async fn end(&self, wait: Duration) -> bool {
        for (signal, wait) in [
            (libc::SIGTERM, wait),
            (libc::SIGKILL, Duration::from_secs(2)),
        ] {
            self.signal(signal);
            let until = tokio::time::Instant::now() + wait;
            while tokio::time::Instant::now() < until {
                if !self.alive() {
                    return true;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }
        !self.alive()
    }
}

/// The parent of any process of any user; `None` when there is no such process or the system does
/// not tell.
#[cfg(target_os = "linux")]
pub(crate) fn parent(pid: u32) -> Option<u32> {
    let text = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // the name in parentheses may hold spaces and parentheses: count from the last one
    let rest = &text[text.rfind(')')? + 1..];
    rest.split_whitespace().nth(1)?.parse().ok()
}

#[cfg(target_os = "macos")]
pub(crate) fn parent(pid: u32) -> Option<u32> {
    // `struct proc_bsdshortinfo`; unlike PROC_PIDTBSDINFO it is answered for other users'
    // processes too (`login`, which runs as root, stands above every shell in Terminal).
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

/// `pid` and everything above it, nearest first. `None` when `pid` itself cannot be looked up.
pub(crate) fn ancestry(pid: u32) -> Option<Vec<u32>> {
    let mut chain = Vec::new();
    for _ in 0..5 {
        chain = vec![pid];
        let mut next = parent(pid)?;
        // 0 is above the first process
        while next > 0 && !chain.contains(&next) && chain.len() < 256 {
            chain.push(next);
            if next == 1 {
                return Some(chain);
            }
            match parent(next) {
                Some(up) => next = up,
                // It ended while we looked, so its child has a new parent: look again.
                None => break,
            }
        }
        if next == 0 {
            return Some(chain);
        }
    }
    // Not readable up to the first process. An agent and its descendants belong to this user
    // and are always readable, so what is missing is above them.
    Some(chain)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::process::{Child, Command, Stdio};

    struct Tree(Child);
    impl Drop for Tree {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    /// A shell that starts another shell that starts a sleep; the pids of the inner two.
    fn tree() -> (Tree, u32, u32) {
        let mut child = Command::new("/bin/sh")
            .args(["-c", "/bin/sh -c 'sleep 30 & echo $$ $!; wait' & wait"])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let pids: Vec<u32> = line
            .split_whitespace()
            .map(|p| p.parse().unwrap())
            .collect();
        (Tree(child), pids[0], pids[1])
    }

    #[test]
    fn the_ancestry_of_a_real_process_goes_up_to_the_first_one() {
        let (tree, shell, sleep) = tree();
        let chain = ancestry(sleep).unwrap();
        assert_eq!(chain[..3], [sleep, shell, tree.0.id()]);
        assert_eq!(chain[3], std::process::id(), "{chain:?}");
        // On macOS this crosses processes of other users (launchd is root's).
        assert_eq!(*chain.last().unwrap(), 1, "{chain:?}");
        let _ = ProcId::of(sleep).map(|p| p.signal(libc::SIGKILL));
    }

    #[test]
    fn a_process_that_does_not_exist_has_no_ancestry() {
        assert_eq!(ancestry(0x3fff_fff0), None);
    }

    #[tokio::test]
    async fn a_process_is_recognised_by_its_start_time_and_only_that_one_is_ended() {
        let mut child = Command::new("sleep").arg("30").spawn().unwrap();
        let real = ProcId::of(child.id()).unwrap();
        assert!(real.alive());
        let reused = ProcId {
            start: real.start - 60_000_000,
            ..real
        };
        assert!(!reused.alive());
        assert!(reused.end(Duration::from_millis(100)).await, "it is gone");
        assert!(real.alive(), "the process that has the pid now was not hit");
        assert!(real.end(Duration::from_secs(5)).await);
        child.wait().unwrap();
        assert!(!real.alive());
    }
}
