//! Whose agent is on the other end of an agent socket?
//!
//! Every agent of the owner runs as the same user, and on Linux a sandbox cannot say which
//! sockets a command may reach. So the socket's name proves nothing: a caller has to run below
//! the session's own run. Core and the Runner both ask this, each with the runs it knows.

/// A live run, as far as it is known: its CLI and its `yard run`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunProcesses {
    pub session: String,
    pub pids: Vec<u32>,
}

/// May a process speak for the agent of `session`? `chain` is the process and what stands above
/// it, nearest first; `mark` is the session a process carries in its environment.
///
/// The nearest process that belongs to a run decides. Without one (a hook that outlives its run
/// for a moment, or a run that has not been adopted yet after a restart) every mark in the chain
/// has to name the session, and there has to be one. On Linux an agent cannot get out of its
/// chain to use this: what it orphans stays below its `yard run`.
pub fn speaks_for(
    session: &str,
    chain: &[u32],
    runs: &[RunProcesses],
    mark: impl Fn(u32) -> Option<String>,
) -> bool {
    for pid in chain {
        let mut of_a_run = runs.iter().filter(|r| r.pids.contains(pid)).peekable();
        if of_a_run.peek().is_some() {
            return of_a_run.any(|r| r.session == session);
        }
    }
    let marks: Vec<String> = chain.iter().filter_map(|pid| mark(*pid)).collect();
    !marks.is_empty() && marks.iter().all(|m| m == session)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asks(chain: &[u32], marks: &[(u32, &str)]) -> bool {
        // s1: CLI 11 below `yard run` 10; s2: CLI 21 below 20, started from s1's terminal
        let runs = [("s1", [10, 11]), ("s2", [20, 21])].map(|(session, pids)| RunProcesses {
            session: session.into(),
            pids: pids.into(),
        });
        speaks_for("s1", chain, &runs, |pid| {
            let found = marks.iter().find(|(p, _)| *p == pid)?;
            Some(found.1.to_string())
        })
    }

    #[test]
    fn the_nearest_run_decides_and_a_mark_does_not_outweigh_it() {
        assert!(asks(&[99, 11, 10, 1], &[]), "a hook of the CLI");
        assert!(asks(&[99, 10, 1], &[]), "an orphan the `yard run` took in");
        assert!(!asks(&[99, 21, 20, 1], &[(99, "s1")]), "another agent");
        assert!(!asks(&[99, 21, 20, 10, 1], &[]), "another agent below");
    }

    #[test]
    fn without_a_run_every_mark_has_to_name_the_session() {
        assert!(asks(&[99, 98, 1], &[(99, "s1"), (98, "s1")]));
        assert!(asks(&[99, 98, 1], &[(99, "s1")]));
        assert!(!asks(&[99, 98, 1], &[(99, "s1"), (98, "s2")]));
        assert!(!asks(&[99, 98, 1], &[]), "nobody can say who that is");
        assert!(!asks(&[], &[]), "a process that cannot be looked up");
    }
}
