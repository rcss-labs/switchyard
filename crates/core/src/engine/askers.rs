//! Which process asked: Core's own, an agent's run, a process below one, or one of no run.

use super::procs::ancestry;
use super::*;
use crate::peer::{self, Peer};
use switchyard_proto::process::at_or_below;
use switchyard_proto::sweep::marker_of;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Asker {
    Inside,
    Outside,
    Run(String),
    Below(String),
    Unreadable,
}

/// Where `pid` stands, given `chain` (`pid` first, then its parents) and each live run's `yard run`.
/// A `yard run` that an agent started is below that agent's run.
pub(super) fn placed(pid: u32, chain: &[u32], yards: &[(String, u32)]) -> Asker {
    let session_of = |pid: u32| yards.iter().find(|(_, yard)| *yard == pid);
    if let Some((session, _)) = chain.iter().skip(1).find_map(|above| session_of(*above)) {
        return Asker::Below(session.clone());
    }
    match session_of(pid) {
        Some((session, _)) => Asker::Run(session.clone()),
        None => Asker::Outside,
    }
}

/// Is the caller the run of `session_id`? Only the process of that run, or any caller while the
/// session has no run. A process below another run is not, even when it stands below one.
pub(super) fn is_run_of(peer: Peer, session_id: &str, yards: &[(String, u32)]) -> bool {
    let its_yard = yards
        .iter()
        .find(|(session, _)| session == session_id)
        .map(|(_, yard)| *yard);
    match (peer, its_yard) {
        (Peer::Inside, _) => true,
        (Peer::Process(pid), Some(yard)) => pid == yard,
        (Peer::Process(_), None) => true,
        (Peer::Unknown, None) => true,
        (Peer::Unknown, Some(_)) => false,
    }
}

fn refused(message: &str) -> RpcError {
    rpc(error_code::CALLER_REFUSED, message)
}

impl Engine {
    pub(super) fn asker(&self) -> Asker {
        match peer::current() {
            Peer::Inside => Asker::Inside,
            Peer::Unknown => Asker::Unreadable,
            Peer::Process(pid) => match ancestry(pid) {
                None => Asker::Unreadable,
                Some(chain) => {
                    let yards = self.run_yards();
                    match placed(pid, &chain, &yards) {
                        Asker::Outside => self.marked(pid, &yards),
                        placed => placed,
                    }
                }
            },
        }
    }

    /// A process that left its run still carries the environment it was started with.
    fn marked(&self, pid: u32, yards: &[(String, u32)]) -> Asker {
        marker_of(pid, &self.cfg.socket_path)
            .filter(|session| yards.iter().any(|(live, _)| live == session))
            .map_or(Asker::Outside, Asker::Below)
    }

    /// Refuses a caller that is below an agent's run, or whose parents cannot be read.
    pub(super) fn not_an_agent(&self, session_id: &str) -> Result<(), RpcError> {
        let asker = self.asker();
        match asker {
            Asker::Below(_) | Asker::Unreadable => {
                tracing::warn!(session = session_id, peer = ?peer::current(), "answer refused: caller is an agent's process");
                Err(refused(
                    "A process of an agent cannot answer a question. If this is your Switchyard, start it from the desktop, not from an agent's terminal.",
                ))
            }
            Asker::Inside | Asker::Outside | Asker::Run(_) => Ok(()),
        }
    }

    /// Is the caller the run of this session? A session with no run yet is answered for by anyone.
    pub(super) fn is_its_run(&self, session_id: &str) -> bool {
        is_run_of(peer::current(), session_id, &self.run_yards())
    }

    /// Refuses a caller that is not the run of this session, nor below it.
    pub(super) fn asked_by_its_run(&self, session_id: &str) -> Result<(), RpcError> {
        let peer = peer::current();
        let allowed = match peer {
            Peer::Inside => true,
            Peer::Unknown => false,
            Peer::Process(pid) => self
                .run_yards()
                .into_iter()
                .find(|(session, _)| session == session_id)
                .is_none_or(|(_, yard)| at_or_below(pid, yard)),
        };
        if allowed {
            return Ok(());
        }
        tracing::warn!(session = session_id, peer = ?peer, "wait or close refused: caller is not the session's run");
        Err(refused(
            "Only the agent's own run can wait for this answer.",
        ))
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
    fn a_run_started_below_a_run_is_below_it() {
        let asker = placed(20, &[20, 10, 1], &yards(&[("a", 10), ("b", 20)]));
        assert_eq!(asker, Asker::Below("a".to_string()));
    }

    #[test]
    fn a_run_below_another_run_is_the_run_of_its_own_session() {
        let yards = yards(&[("a", 10), ("b", 20)]);
        assert!(is_run_of(Peer::Process(20), "b", &yards));
    }

    #[test]
    fn a_process_below_a_run_is_not_the_run_of_its_session() {
        let yards = yards(&[("a", 10), ("b", 20)]);
        assert!(!is_run_of(Peer::Process(30), "b", &yards));
        assert!(!is_run_of(Peer::Process(10), "b", &yards));
    }

    #[test]
    fn a_session_without_a_run_is_answered_for_by_any_caller() {
        let yards = yards(&[("a", 10)]);
        assert!(is_run_of(Peer::Process(30), "b", &yards));
        assert!(is_run_of(Peer::Unknown, "b", &yards));
    }

    #[test]
    fn an_unknown_caller_is_not_the_run_of_a_session_that_has_one() {
        let yards = yards(&[("b", 20)]);
        assert!(!is_run_of(Peer::Unknown, "b", &yards));
        assert!(is_run_of(Peer::Inside, "b", &yards));
    }

    #[test]
    fn a_caller_under_no_run_is_outside() {
        let asker = placed(30, &[30, 20, 1], &yards(&[("a", 10)]));
        assert_eq!(asker, Asker::Outside);
    }
}
