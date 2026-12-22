//! The first start after an update from a version that ran agents in tmux: they are ended, so that
//! none of them shares its conversation with its resumed copy.

use super::*;
use std::time::Duration;
use switchyard_proto::oldtmux::{agent_may_remain, end_old_server, OldServer};

/// What an agent gets to save its conversation, as when its terminal closes.
const PATIENCE: Duration = Duration::from_secs(5);

impl Engine {
    /// Before the sessions are recovered: ends the private tmux server of this data folder and
    /// the agents in it.
    pub(super) async fn end_old_tmux(&self) {
        let socket = self.cfg.old_tmux_socket();
        let ended = tokio::task::spawn_blocking(move || end_old_server(&socket, None, PATIENCE))
            .await
            .unwrap_or(OldServer::Unknown("it could not be asked"));
        match &ended {
            OldServer::None => {}
            OldServer::Ended => tracing::info!("the agents of the earlier version were ended"),
            OldServer::Unknown(why) => tracing::warn!("the earlier version's agents: {why}"),
        }
        *self.old_tmux.lock().unwrap() = ended;
    }

    /// Why the agent of this session may still run in the terminal an earlier version gave it.
    /// `None`: it does not, or never did.
    pub(super) fn old_agent_remains(&self, session: &Session) -> Option<String> {
        if session.tmux_target.is_empty() {
            return None;
        }
        if session.host != switchyard_proto::LOCAL_HOST {
            return self.links()?.old_agents(&session.host)?;
        }
        if let OldServer::Unknown(why) = &*self.old_tmux.lock().unwrap() {
            return Some(why.to_string());
        }
        self.old_agent_works(session)
            .then(|| "one of its programs is still there".to_string())
    }

    /// A program of this session is there that uses the agent socket of an earlier version.
    pub(super) fn old_agent_works(&self, session: &Session) -> bool {
        !session.tmux_target.is_empty()
            && session.host == switchyard_proto::LOCAL_HOST
            && agent_may_remain(&session.id, &self.old_agent_socket_path(&session.id))
    }
}
