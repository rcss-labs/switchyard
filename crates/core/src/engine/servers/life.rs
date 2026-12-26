//! What becomes of the servers when an agent ends, and whether they can be used now.
//!
//! A password must not outlive its agent. Every entry is therefore written down as left over
//! before anything else happens to it, and struck off only when the key store has deleted it:
//! what a stop or a failing key store leaves is deleted at the next start.

use super::super::*;
use super::SERVERS_BROUGHT_IN;
use switchyard_proto::{HostStatus, LOCAL_HOST};
use switchyard_secrets::server_account;

#[derive(Default)]
pub(crate) struct Kept {
    /// One end of an agent at a time: the sweep at start may meet one that happens now.
    turn: tokio::sync::Mutex<()>,
}

/// The agent has been finished or discarded and cannot run again. One whose pull request is
/// being reviewed is finished too.
pub(crate) fn finished(state: SessionState) -> bool {
    matches!(state, SessionState::Done | SessionState::Review)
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

    /// The session became `done`: its secrets are deleted, its list stays.
    pub(crate) async fn servers_of_done(&self, session_id: &str) {
        let _turn = self.servers.life.turn.lock().await;
        let accounts = self.server_accounts(session_id);
        self.end_secrets(session_id, &accounts).await;
    }

    /// The same at a start, for what a stop left undone. Only what is still there is touched:
    /// a key store can ask the owner to unlock it before it is written to.
    async fn servers_of_done_before(&self, session_id: &str) {
        let _turn = self.servers.life.turn.lock().await;
        let mut there = Vec::new();
        for account in self.server_accounts(session_id) {
            let (broker, entry) = (self.broker.clone(), account.clone());
            let read = blocking(self.cfg.secret_timeout, move || {
                broker.server_secret(&entry)
            });
            // One that cannot be read may be there.
            if !matches!(read.await, Ok(Ok(None))) {
                there.push(account);
            }
        }
        self.end_secrets(session_id, &there).await;
    }

    async fn end_secrets(&self, session_id: &str, accounts: &[String]) {
        if accounts.is_empty() {
            return;
        }
        self.note_leftovers(accounts);
        if let Err(e) = self.servers_secrets_gone(session_id) {
            tracing::warn!(session = %session_id, "servers not marked: {}", e.message);
        }
        self.delete_server_secrets(accounts).await;
    }

    /// The session is removed: rows and secrets.
    pub(crate) async fn servers_forget(&self, session_id: &str) {
        let _turn = self.servers.life.turn.lock().await;
        let accounts = self.server_accounts(session_id);
        self.note_leftovers(&accounts);
        if let Err(e) = self.store.delete_servers_of(session_id) {
            tracing::warn!(session = %session_id, "servers not deleted: {e}");
        }
        self.delete_server_secrets(&accounts).await;
        self.servers_forget_session(session_id);
    }

    /// At Core's start: leftovers, then what belongs to no session or to a finished one.
    pub(crate) async fn servers_sweep(&self) {
        {
            let _turn = self.servers.life.turn.lock().await;
            let leftovers = self.store.secret_leftovers().unwrap_or_default();
            self.delete_server_secrets(&leftovers).await;
        }
        for id in self.store.sessions_with_servers().unwrap_or_default() {
            // A session that cannot be read, as one of a later version, is left alone.
            match self.store.get_session(&id) {
                Ok(None) => self.servers_forget(&id).await,
                Ok(Some(session)) if finished(session.state) => {
                    self.servers_of_done_before(&id).await
                }
                _ => {}
            }
        }
    }

    fn server_accounts(&self, session_id: &str) -> Vec<String> {
        match self.store.servers_of(session_id) {
            Ok(rows) => rows
                .iter()
                .filter_map(|row| server_account(session_id, &row.id))
                .collect(),
            Err(e) => {
                tracing::warn!(session = %session_id, "servers not read: {e}");
                Vec::new()
            }
        }
    }

    fn note_leftovers(&self, accounts: &[String]) {
        for account in accounts {
            if let Err(e) = self.store.note_secret_leftover(account) {
                tracing::warn!("a key store entry was not noted for deleting: {e}");
            }
        }
    }

    /// Deletes the entries, and strikes off each one that is gone.
    async fn delete_server_secrets(&self, accounts: &[String]) {
        for account in accounts {
            let (broker, entry) = (self.broker.clone(), account.clone());
            let deleted = blocking(self.cfg.secret_timeout, move || {
                broker.delete_server_secret(&entry)
            })
            .await;
            match deleted {
                Ok(Ok(())) => {
                    let _ = self.store.clear_secret_leftover(account);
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
