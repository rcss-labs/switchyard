//! Agents that open and list agents (`agents.open`, `agents.list`). Over a host's link this is the
//! only way to Core's sessions, so it gives that computer nothing but agents of itself.

use super::*;
use switchyard_proto::{CreateSession, NoticeKind, OpenAgent};

/// The version that brought the relay of these two methods.
const BROUGHT_IN: (u32, u32, u32) = (0, 1, 20);

/// What a host cannot ask for: all but the agent's own computer is Core's.
fn kept_to_host(session: &CreateSession, host: &str) -> Result<(), RpcError> {
    if session.host.as_ref().is_some_and(|named| named != host) {
        return Err(invalid("from a host, agents are opened on that host only"));
    }
    // Attachments and bundles are files of Core's computer.
    if session.source_item_id.is_some()
        || !session.attachments.is_empty()
        || !session.bundles.is_empty()
    {
        return Err(invalid(
            "an inbox item, attachments and bundles cannot be named from a host",
        ));
    }
    Ok(())
}

impl Engine {
    /// Whether the Runner of a computer relays `agents.*`.
    // For the text that tells an agent of these commands.
    #[allow(dead_code)]
    pub(in crate::engine) fn runner_opens_agents(&self, host: &str) -> bool {
        self.runner_is_new_enough(host, BROUGHT_IN)
    }

    /// The dispatcher has checked that the opener of a call over a link is on that host.
    pub(super) async fn agents_open(&self, scope: &Scope, asked: OpenAgent) -> ApiResult {
        let OpenAgent {
            opener,
            mut session,
        } = asked;
        let opener = self.session(&opener)?;
        let host = match scope {
            Scope::Host(host) => {
                kept_to_host(&session, host)?;
                Some(host.clone())
            }
            Scope::Local => session.host.take().or_else(|| Some(opener.host.clone())),
        };
        session.host = host;
        let answer = self.sessions_create(session).await?;
        let opened: Session = serde_json::from_value(answer.clone()).map_err(internal)?;
        self.notice(
            NoticeKind::AgentOpened,
            &opened,
            "Opened by an agent",
            &format!("{} opened the agent {}", opener.name, opened.name),
        );
        Ok(answer)
    }

    pub(super) fn agents_list(&self, scope: &Scope, opener: &str) -> ApiResult {
        self.session(opener)?;
        match scope {
            Scope::Host(host) => self.sessions_list(Some(host)),
            Scope::Local => self.sessions_list(None),
        }
    }
}
