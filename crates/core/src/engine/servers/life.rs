//! What becomes of the servers when an agent ends, and whether they can be used now.
//!
//! A password must not outlive its agent. The list (book.rs) knows which entries of the key store
//! a session has, and writes each down before it deletes it; what a stop or a failing key store
//! leaves is deleted at the next start.

use super::super::*;
use super::SERVERS_BROUGHT_IN;
use switchyard_proto::{
    HostStatus, ServerProblem, AUTH_KEY_FILE, HOST_KEY_CHANGED, HOST_KEY_OFFERED, LOCAL_HOST,
    PROBLEM_FAILED, STATE_NEEDS_YOU,
};

#[derive(Default)]
pub(crate) struct Kept {
    /// One end of an agent at a time: the sweep at start may meet one that happens now.
    turn: tokio::sync::Mutex<()>,
}

/// The agent has been finished or discarded, so its passwords go. Not `review`: such an agent is
/// taken up again with `pulls.send`, which can take up a `done` one with a pull request too.
pub(crate) fn finished(state: SessionState) -> bool {
    state == SessionState::Done
}

impl Engine {
    /// `Servers.usable` and `Servers.note`.
    pub(crate) fn servers_usable(&self, session: &Session) -> (bool, Option<String>) {
        match self.servers_refusal(session) {
            Some(refusal) => (false, Some(refusal.message)),
            None => (true, None),
        }
    }

    /// Why nothing can be tried or used for this agent now.
    pub(crate) fn servers_refusal(&self, session: &Session) -> Option<RpcError> {
        if finished(session.state) {
            return Some(conflict(
                "This agent is finished. Its passwords are deleted.",
            ));
        }
        let host = session.host.as_str();
        if host != LOCAL_HOST {
            let hosts = self.links().map(|l| l.hosts()).unwrap_or_default();
            let status = hosts.iter().find(|h| h.name == host).map(|h| h.status);
            match status {
                Some(HostStatus::Connected) => {}
                Some(HostStatus::NeedsUpdate) => return Some(update_needed(host)),
                _ => {
                    return Some(rpc(
                        switchyard_proto::error_code::CONNECTOR_UNREACHABLE,
                        format!("{host} is not connected."),
                    ))
                }
            }
            if !self.runner_is_new_enough(host, SERVERS_BROUGHT_IN) {
                return Some(update_needed(host));
            }
        }
        (!super::super::runs::is_live(session.state))
            .then(|| conflict("Start the agent to try the connection."))
    }

    /// The session became finished; does what has to follow, without holding up who made it so.
    pub(crate) fn servers_session_finished(&self, session_id: &str) {
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            let (engine, id) = (self.arc(), session_id.to_string());
            runtime.spawn(async move { engine.servers_of_done(&id).await });
        }
    }

    /// The session became `done`: its secrets are deleted, its list stays. At a start the
    /// same again, for what a stop left undone.
    pub(crate) async fn servers_of_done(&self, session_id: &str) {
        let _turn = self.servers.life.turn.lock().await;
        // Read again: it may have been taken up while this waited for its turn.
        if let Ok(Some(session)) = self.store.get_session(session_id) {
            if finished(session.state) {
                self.end_secrets(session_id);
            }
        }
    }

    /// The session is removed: rows and secrets.
    pub(crate) async fn servers_forget(&self, session_id: &str) {
        let _turn = self.servers.life.turn.lock().await;
        // The rows name the entries, so the entries go first, and the rows stay for the next
        // start when they could not.
        if self.end_secrets(session_id) {
            if let Err(e) = self.store.delete_servers_of(session_id) {
                tracing::warn!(session = %session_id, "servers not deleted: {e}");
            }
        }
        self.servers_forget_session(session_id);
    }

    /// At Core's start: leftovers, then what belongs to no session or to a finished one.
    pub(crate) async fn servers_sweep(&self) {
        // Looked for now, so that the first list shows it.
        self.servers_rdp_program().await;
        {
            let _turn = self.servers.life.turn.lock().await;
            self.delete_leftovers().await;
        }
        for id in self.store.sessions_with_servers().unwrap_or_default() {
            // A session that cannot be read, as one of a later version, is left alone.
            match self.store.get_session(&id) {
                Ok(None) => self.servers_forget(&id).await,
                Ok(Some(session)) if finished(session.state) => self.servers_of_done(&id).await,
                _ => {}
            }
        }
    }

    /// False when the secrets could not be deleted.
    fn end_secrets(&self, session_id: &str) -> bool {
        let had: Vec<(String, String)> = self
            .server_rows(session_id)
            .unwrap_or_default()
            .into_iter()
            .map(|row| row.stored.server)
            .filter(|server| server.has_secret)
            .map(|server| (server.id, server.auth))
            .collect();
        if let Err(e) = self.servers_secrets_gone(session_id) {
            tracing::warn!(session = %session_id, "server secrets not deleted: {}", e.message);
            return false;
        }
        for (id, auth) in had {
            // Fails when the session is being removed with its rows.
            let _ = self.say_secret_deleted(session_id, &id, &auth);
        }
        true
    }

    /// An agent that is taken up again shows why a server has no password any more.
    fn say_secret_deleted(&self, session_id: &str, id: &str, auth: &str) -> Result<(), RpcError> {
        let what = match auth == AUTH_KEY_FILE {
            true => "passphrase",
            false => "password",
        };
        self.change_server(session_id, id, |stored| {
            let server = &mut stored.server;
            // A key that waits for the owner is what stays shown.
            let key = [HOST_KEY_OFFERED, HOST_KEY_CHANGED];
            if key.contains(&server.host_key.state.as_str()) {
                return false;
            }
            server.state = STATE_NEEDS_YOU.into();
            server.problem = Some(ServerProblem {
                kind: PROBLEM_FAILED.into(),
                text: format!("Its {what} was deleted when the agent finished. Type it again."),
            });
            true
        })?;
        Ok(())
    }

    /// Deletes the entries that are noted, and strikes off each one that is gone.
    async fn delete_leftovers(&self) {
        for account in self.store.secret_leftovers().unwrap_or_default() {
            let (broker, entry) = (self.broker.clone(), account.clone());
            let deleted = blocking(self.cfg.secret_timeout, move || {
                broker.delete_server_secret(&entry)
            })
            .await;
            match deleted {
                Ok(Ok(())) => {
                    let _ = self.store.clear_secret_leftover(&account);
                }
                Ok(Err(e)) => tracing::warn!("a server's secret stays until the next start: {e}"),
                // A key store that does not answer would be waited for once for each entry.
                Err(e) => {
                    tracing::warn!("server secrets stay until the next start: {e}");
                    break;
                }
            }
        }
    }
}

fn update_needed(host: &str) -> RpcError {
    conflict(format!("Update Switchyard on {host} to use servers."))
}
