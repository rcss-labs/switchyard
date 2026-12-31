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

/// Does the caller belong to the live run of `session_id`? `chain` is the caller and its parents,
/// and `marker` the session whose agent a process was started for. The nearest run decides. A
/// caller that has left every run is known by the marker of the outermost process that has one: a
/// `yard connect --session` gives its helpers the marker of the session it names.
pub(super) fn belongs_to(
    session_id: &str,
    chain: &[u32],
    yards: &[(String, u32)],
    marker: impl Fn(u32) -> Option<String>,
) -> bool {
    let is_run = |pid: &&u32| yards.iter().any(|(_, yard)| yard == *pid);
    let mut its_yards = yards.iter().filter(|(session, _)| session == session_id);
    match chain.iter().find(is_run) {
        Some(nearest) => its_yards.any(|(_, yard)| yard == nearest),
        None => {
            let outermost = chain.iter().rev().find_map(|pid| marker(*pid));
            its_yards.next().is_some() && outermost.as_deref() == Some(session_id)
        }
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

    /// Refuses a caller that is below an agent's run, or whose parents cannot be read, with `refusal`.
    pub(super) fn not_an_agent(&self, session_id: &str, refusal: &str) -> Result<(), RpcError> {
        let asker = self.asker();
        match asker {
            Asker::Below(_) | Asker::Unreadable => {
                tracing::warn!(session = session_id, peer = ?peer::current(), "refused: caller is an agent's process");
                Err(refused(refusal))
            }
            Asker::Inside | Asker::Outside | Asker::Run(_) => Ok(()),
        }
    }

    /// Refuses a caller that stands below the run of another agent: who holds the run of a session
    /// speaks for its agent. Only for taking a run over: on Linux an app that an agent started
    /// stays below that agent's run, and it starts them all. Only the parents count, so a process
    /// that has left its run is not refused.
    pub(super) fn not_of_another_run(&self, session_id: &str) -> Result<(), RpcError> {
        let Peer::Process(pid) = peer::current() else {
            return Ok(());
        };
        let chain = ancestry(pid).unwrap_or_default();
        match placed(pid, &chain, &self.run_yards()) {
            Asker::Below(other) if other != session_id => {
                tracing::warn!(
                    session = session_id,
                    pid,
                    "refused: caller is another agent's process"
                );
                Err(refused(
                    "An agent cannot take over the run of another agent.",
                ))
            }
            _ => Ok(()),
        }
    }

    /// Is the caller the run of this session? A session with no run yet is answered for by anyone.
    pub(super) fn is_its_run(&self, session_id: &str) -> bool {
        is_run_of(peer::current(), session_id, &self.run_yards())
    }

    /// Is the caller the live run of this session, or started by its agent? Never when the session
    /// has no run, or when the system does not name the caller.
    pub(super) fn is_of_its_run(&self, session_id: &str) -> bool {
        let Peer::Process(pid) = peer::current() else {
            return false;
        };
        ancestry(pid).is_some_and(|chain| {
            belongs_to(session_id, &chain, &self.run_yards(), |pid| {
                marker_of(pid, &self.cfg.socket_path)
            })
        })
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
    fn the_nearest_run_says_whose_a_caller_is() {
        let yards = yards(&[("a", 10), ("b", 20)]);
        let nothing = |_: u32| None;
        let below_b = [30, 20, 10, 1];
        assert!(belongs_to("b", &below_b, &yards, nothing));
        assert!(!belongs_to("a", &below_b, &yards, nothing));
        assert!(belongs_to("a", &[10, 1], &yards, nothing));
        assert!(!belongs_to("a", &[30, 1], &yards, nothing));
        // A marker does not count against the run that the caller is in.
        let of_a = |_: u32| Some("a".to_string());
        assert!(!belongs_to("a", &below_b, &yards, of_a));
    }

    #[test]
    fn a_caller_that_left_its_run_is_known_by_its_outermost_marker() {
        let yards = yards(&[("a", 10), ("b", 20)]);
        let marks = |pid: u32| match pid {
            30 | 50 => Some("a".to_string()),
            40 => Some("b".to_string()),
            60 => Some("over".to_string()),
            _ => None,
        };
        assert!(belongs_to("a", &[31, 30, 1], &yards, marks));
        // The helper of a `yard connect --session a` that the agent of `b` started.
        assert!(!belongs_to("a", &[50, 40, 1], &yards, marks));
        assert!(!belongs_to("over", &[60, 1], &yards, marks));
    }

    #[test]
    fn a_caller_under_no_run_is_outside() {
        let asker = placed(30, &[30, 20, 1], &yards(&[("a", 10)]));
        assert_eq!(asker, Asker::Outside);
    }
}
