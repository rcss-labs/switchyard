//! What the app says where a function does not cover agents on another computer yet, in one place.

use switchyard_proto::*;

/// On the pages about the files, skills and programs of this computer.
pub const ONLY_THIS_COMPUTER: &str =
    "For this computer only. Agents on other computers do not use it.";
/// On the Machine page while such an agent runs.
pub const NOT_MEASURED: &str = "Agents on other computers are not measured yet";

/// Why something is off for an agent; None for one on this computer.
pub fn not_yet(host: &str) -> Option<String> {
    (host != LOCAL_HOST).then(|| format!("Not available for agents on {host} yet"))
}

/// The line for a page about this computer. Somebody without another host does not need it.
pub fn only_this_computer(hosts: &[Host]) -> Option<&'static str> {
    let other = hosts.iter().any(|h| h.name != LOCAL_HOST);
    other.then_some(ONLY_THIS_COMPUTER)
}

/// The line for the Machine page, only while an agent runs on another computer.
pub fn not_measured<'a>(sessions: impl IntoIterator<Item = &'a Session>) -> Option<&'static str> {
    let runs = |s: &Session| {
        !matches!(s.state, SessionState::Done | SessionState::Failed)
            && s.waiting_reason != Some(WaitingReason::Interrupted)
    };
    let mut sessions = sessions.into_iter();
    let other = sessions.any(|s| s.host != LOCAL_HOST && runs(s));
    other.then_some(NOT_MEASURED)
}

/// An agent of another computer than this one.
pub fn elsewhere(host: &str) -> bool {
    !host.is_empty() && host != LOCAL_HOST
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_agent_on_another_computer_is_told_that_something_is_not_available() {
        assert_eq!(not_yet(LOCAL_HOST), None);
        assert_eq!(
            not_yet("build-box").as_deref(),
            Some("Not available for agents on build-box yet")
        );
    }

    #[test]
    fn the_machine_page_speaks_of_other_computers_only_while_an_agent_runs_there() {
        let mut session = crate::testing::sample_data().sessions.remove(0);
        session.state = SessionState::Running;
        session.waiting_reason = None;
        session.host = LOCAL_HOST.into();
        assert_eq!(not_measured(&[session.clone()]), None);
        session.host = "build-box".into();
        assert_eq!(not_measured(&[session.clone()]), Some(NOT_MEASURED));
        session.state = SessionState::Done;
        assert_eq!(not_measured(&[session]), None);
    }

    #[test]
    fn the_pages_of_this_computer_say_so_only_when_there_is_another_host() {
        let mut hosts = crate::testing::sample_data().hosts;
        assert!(hosts.iter().any(|h| h.name != LOCAL_HOST));
        assert_eq!(only_this_computer(&hosts), Some(ONLY_THIS_COMPUTER));
        hosts.retain(|h| h.name == LOCAL_HOST);
        assert_eq!(only_this_computer(&hosts), None);
    }
}
