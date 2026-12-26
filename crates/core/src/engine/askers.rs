//! Which process asked: Core's own, an agent's run, a process below one, or one of no run.

use super::procs::ancestry;
use super::*;
use crate::peer::{self, Peer};

#[allow(dead_code)] // used by the next change
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Asker {
    Inside,
    Outside,
    Run(String),
    Below(String),
    Unreadable,
}

/// Where `pid` stands, given `chain` (`pid` first, then its parents) and each live run's `yard run`.
#[allow(dead_code)] // used by the next change
pub(super) fn placed(pid: u32, chain: &[u32], yards: &[(String, u32)]) -> Asker {
    if let Some((session, _)) = yards.iter().find(|(_, yard)| *yard == pid) {
        return Asker::Run(session.clone());
    }
    for above in chain.iter().skip(1) {
        if let Some((session, _)) = yards.iter().find(|(_, yard)| yard == above) {
            return Asker::Below(session.clone());
        }
    }
    Asker::Outside
}

fn refused(message: &str) -> RpcError {
    rpc(error_code::CALLER_REFUSED, message)
}

impl Engine {
    #[allow(dead_code)] // used by the next change
    pub(super) fn asker(&self) -> Asker {
        match peer::current() {
            Peer::Inside => Asker::Inside,
            Peer::Unknown => Asker::Unreadable,
            Peer::Process(pid) => match ancestry(pid) {
                None => Asker::Unreadable,
                Some(chain) => placed(pid, &chain, &self.run_yards()),
            },
        }
    }

    /// Refuses a caller that is below an agent's run, or whose parents cannot be read.
    #[allow(dead_code)] // used by the next change
    pub(super) fn not_an_agent(&self, session_id: &str) -> Result<(), RpcError> {
        let asker = self.asker();
        match asker {
            Asker::Below(_) | Asker::Unreadable => {
                tracing::warn!(session = session_id, peer = ?peer::current(), "answer refused: caller is an agent's process");
                Err(refused(
                    "A process of an agent cannot answer a question. Answer in Switchyard or in the agent's terminal.",
                ))
            }
            Asker::Inside | Asker::Outside | Asker::Run(_) => Ok(()),
        }
    }

    /// Refuses a caller that is not the run of this session, nor below it.
    #[allow(dead_code)] // used by the next change
    pub(super) fn asked_by_its_run(&self, session_id: &str) -> Result<(), RpcError> {
        let peer = peer::current();
        let Some(yard) = self
            .run_yards()
            .into_iter()
            .find(|(session, _)| session == session_id)
            .map(|(_, pid)| pid)
        else {
            return Ok(());
        };
        match peer {
            Peer::Inside => Ok(()),
            Peer::Process(pid) if ancestry(pid).is_some_and(|chain| chain.contains(&yard)) => {
                Ok(())
            }
            _ => {
                tracing::warn!(session = session_id, peer = ?peer, "wait or close refused: caller is not the session's run");
                Err(refused(
                    "Only the agent's own run can wait for this answer.",
                ))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn yards(pairs: &[(&str, u32)]) -> Vec<(String, u32)> {
        pairs.iter().map(|(s, p)| (s.to_string(), *p)).collect()
    }

    #[test]
    fn a_caller_below_a_run_is_named_with_its_session() {
        let asker = placed(30, &[30, 20, 10, 1], &yards(&[("a", 10)]));
        assert_eq!(asker, Asker::Below("a".to_string()));
    }

    #[test]
    fn the_run_itself_is_not_below() {
        let asker = placed(10, &[10, 1], &yards(&[("a", 10)]));
        assert_eq!(asker, Asker::Run("a".to_string()));
    }

    #[test]
    fn the_nearest_run_wins() {
        let asker = placed(30, &[30, 20, 10, 1], &yards(&[("a", 10), ("b", 20)]));
        assert_eq!(asker, Asker::Below("b".to_string()));
    }

    #[test]
    fn a_caller_under_no_run_is_outside() {
        let asker = placed(30, &[30, 20, 1], &yards(&[("a", 10)]));
        assert_eq!(asker, Asker::Outside);
    }
}
