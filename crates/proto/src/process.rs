//! Child processes must not inherit Core's descriptors.
//!
//! Rust sets close-on-exec when it opens a file, but not always atomically: on macOS a socket is
//! created first and marked close-on-exec in a second step, so a process started by another thread
//! in between keeps the listening socket, an accepted connection or a database handle for as long
//! as it lives. A tmux server or an agent holding Core's main socket could then talk to Core or
//! stop a replacement from starting. Every child Core starts therefore closes all descriptors
//! above stderr as soon as it exists.

use std::os::unix::process::CommandExt;
use std::process::Command;

/// Closes every descriptor above 2 in the child before it runs the program.
pub fn close_inherited_fds(command: &mut Command) -> &mut Command {
    // Read here, not in the child: only async-signal-safe calls are allowed after fork.
    // SAFETY: getdtablesize has no preconditions.
    let limit = unsafe { libc::getdtablesize() }.clamp(256, 4096);
    // SAFETY: the closure only calls close(2), which is async-signal-safe.
    unsafe {
        command.pre_exec(move || {
            for fd in 3..limit {
                libc::close(fd);
            }
            Ok(())
        });
    }
    command
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::fd::AsRawFd;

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
}
