//! Child processes must not inherit Core's descriptors.
//!
//! Rust sets close-on-exec when it opens a file, but not always atomically: on macOS a socket is
//! created first and marked close-on-exec in a second step, so a process started by another thread
//! in between keeps the listening socket, an accepted connection or a database handle for as long
//! as it lives. A tmux server or an agent holding Core's main socket could then talk to Core or
//! stop a replacement from starting. Every child Core starts therefore closes all descriptors
//! above stderr when it starts the program.

use std::os::unix::process::CommandExt;
use std::process::Command;

/// Makes the child lose every descriptor above 2 when it runs the program.
///
/// They are marked close-on-exec rather than closed: one of them is the pipe through which the
/// standard library reports that the program could not be started.
pub fn close_inherited_fds(command: &mut Command) -> &mut Command {
    // Read here, not in the child: only async-signal-safe calls are allowed after fork.
    // SAFETY: getdtablesize has no preconditions.
    let limit = unsafe { libc::getdtablesize() }.clamp(256, 4096);
    // SAFETY: the closure only calls fcntl(2), which is async-signal-safe.
    unsafe {
        command.pre_exec(move || {
            for fd in 3..limit {
                libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
            }
            Ok(())
        });
    }
    command
}

/// The parent of any process of any user; `None` when there is no such process or the system does
/// not tell.
#[cfg(target_os = "linux")]
pub fn parent(pid: u32) -> Option<u32> {
    let text = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // the name in parentheses may hold spaces and parentheses: count from the last one
    let rest = &text[text.rfind(')')? + 1..];
    rest.split_whitespace().nth(1)?.parse().ok()
}

#[cfg(target_os = "macos")]
pub fn parent(pid: u32) -> Option<u32> {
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
pub fn ancestry(pid: u32) -> Option<Vec<u32>> {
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

/// Is `pid` the process `top`, or one started below it?
pub fn at_or_below(pid: u32, top: u32) -> bool {
    pid == top || ancestry(pid).is_some_and(|chain| chain.contains(&top))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::os::fd::AsRawFd;
    use std::process::{Child, Stdio};

    #[test]
    fn a_missing_program_is_still_reported() {
        let mut cmd = Command::new("/nonexistent/program");
        assert!(close_inherited_fds(&mut cmd).spawn().is_err());
    }

    #[test]
    fn a_child_is_below_its_parent_and_the_parent_is_not_below_the_child() {
        let mut child = Command::new("sleep").arg("30").spawn().unwrap();
        let own = std::process::id();
        let below = child.id();
        assert!(at_or_below(below, own));
        assert!(!at_or_below(own, below));
        assert!(at_or_below(own, own));
        let _ = child.kill();
        let _ = child.wait();
    }

    /// Without the helper the child sees the descriptor; with it, it does not.
    #[test]
    fn a_child_does_not_inherit_descriptors() {
        let file = std::fs::File::open("/dev/null").unwrap();
        // A high descriptor that is not close-on-exec, as a socket is for a moment on macOS.
        // SAFETY: duplicates a valid descriptor to a free number; the copy has no FD_CLOEXEC.
        let leaked = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_DUPFD, 200) };
        assert!(leaked >= 200);
        let sees = |helper: bool| {
            let mut cmd = Command::new("/bin/sh");
            cmd.args(["-c", &format!("[ -e /dev/fd/{leaked} ]")]);
            if helper {
                close_inherited_fds(&mut cmd);
            }
            cmd.status().unwrap().success()
        };
        assert!(sees(false), "the test needs a leaking descriptor");
        assert!(!sees(true), "descriptor {leaked} reached the child");
        // SAFETY: closing the duplicate made above.
        unsafe { libc::close(leaked) };
    }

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
        let _ = unsafe { libc::kill(sleep as i32, libc::SIGKILL) };
    }

    #[test]
    fn a_process_that_does_not_exist_has_no_ancestry() {
        assert_eq!(ancestry(0x3fff_fff0), None);
    }
}
