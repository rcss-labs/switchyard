//! Questions about single processes: who started them and when. Used to tell what may be
//! signalled.

use super::machine::process;
use std::time::Duration;

pub(crate) use switchyard_proto::process::ancestry;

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

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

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
