//! What Core does only for OpenCode agents (docs/api.md, "OpenCode").

use super::*;
use switchyard_proto::{
    AgentKind, CliCheck, LaunchHelper, Session, HELPER_OPENCODE_SERVER, LOCAL_HOST,
};
use switchyard_workspace::launch::opencode_server;

/// The first release whose `yard` and Runner start an OpenCode agent.
const OPENCODE_BROUGHT_IN: (u32, u32, u32) = (0, 1, 28);

/// Why a computer gets no OpenCode launch.
pub(super) const UPDATE_FOR_OPENCODE: &str = "Update Switchyard on this computer to use OpenCode.";

/// The id of a new conversation, which Core makes: OpenCode refuses one that does not begin with
/// `ses`.
pub(super) fn new_conversation_id() -> String {
    format!("ses_{}", uuid::Uuid::new_v4().simple())
}

/// The row of `hosts.check` for OpenCode: a Runner of an earlier version leaves it out.
pub(super) fn check_row(found: Option<CliCheck>) -> CliCheck {
    found.unwrap_or_else(|| {
        let problem = Some("Update Switchyard on this computer".into());
        super::programs::unusable(AgentKind::Opencode, problem)
    })
}

impl Engine {
    /// The server that goes into the `Launch` of an OpenCode agent. `program` is the one the
    /// screen is started with, so that both are the same OpenCode.
    pub(crate) fn opencode_helper(&self, session: &Session, program: &str) -> Option<LaunchHelper> {
        (session.agent == AgentKind::Opencode).then(|| LaunchHelper {
            kind: HELPER_OPENCODE_SERVER.into(),
            argv: opencode_server(program),
            first_message: None,
            next_message: None,
        })
    }

    /// Whether the computer's Switchyard is known to be too old for such an agent: asked before
    /// anything is made or changed. One that is not reached says no version and is not judged.
    pub(super) fn opencode_too_old(&self, agent: AgentKind, host: &str) -> bool {
        if agent != AgentKind::Opencode || host == LOCAL_HOST {
            return false;
        }
        let hosts = self.links().map(|l| l.hosts()).unwrap_or_default();
        let version_known = hosts
            .iter()
            .any(|h| h.name == host && h.daemon_version.is_some());
        version_known && !self.runner_starts_opencode(host)
    }

    pub(super) fn runner_starts_opencode(&self, host: &str) -> bool {
        self.runner_is_new_enough(host, OPENCODE_BROUGHT_IN)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_that_a_runner_leaves_out_says_to_update_it() {
        let left_out = check_row(None);
        assert_eq!(left_out.agent, AgentKind::Opencode);
        assert!(!left_out.found);
        assert_eq!(
            left_out.problem.as_deref(),
            Some("Update Switchyard on this computer")
        );
        let told = CliCheck {
            found: true,
            problem: None,
            ..left_out
        };
        assert_eq!(check_row(Some(told.clone())), told);
    }
}
