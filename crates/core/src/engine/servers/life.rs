//! What becomes of the servers when an agent ends, and whether they can be used now.
//!
//! A password must not outlive its agent. The list (book.rs) knows which entries of the key store
//! a session has, and writes each down before it deletes it; what a stop or a failing key store
//! leaves is deleted at the next start.

use super::super::*;
use super::book::settle;
use super::owner::Owner;
use super::SERVERS_BROUGHT_IN;
use switchyard_proto::{is_database, Host, HostStatus, LOCAL_HOST, PROBLEM_CAN_WRITE};

#[derive(Default)]
pub(crate) struct Kept {
    /// One end of an agent at a time: the sweep at start may meet one that happens now.
    turn: tokio::sync::Mutex<()>,
    /// What the last list of each session said about using its servers.
    told: Mutex<HashMap<String, Use>>,
}

/// `usable`, `note` and `update_command` of a list.
pub(super) type Use = (bool, Option<String>, Option<String>);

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

    /// `Servers.update_command`: when `servers_refusal` asks for an update of the host.
    pub(crate) fn servers_update_command(&self, session: &Session) -> Option<String> {
        let name = session.host.as_str();
        if finished(session.state) || name == LOCAL_HOST {
            return None;
        }
        let hosts = self.links()?.hosts();
        let host = hosts.into_iter().find(|h| h.name == name)?;
        let old = match host.status {
            HostStatus::NeedsUpdate => true,
            HostStatus::Connected => !self.runner_is_new_enough(name, SERVERS_BROUGHT_IN),
            _ => false,
        };
        old.then(|| Host::update_command_for(name, &host.ssh_target))
    }

    pub(super) fn servers_use(&self, session: &Session) -> Use {
        let (usable, note) = self.servers_usable(session);
        (usable, note, self.servers_update_command(session))
    }

    /// A list goes out. One that says something else than the one before is told to the others.
    pub(super) fn servers_listed(&self, session_id: &str, said: &Use) {
        let told = &self.servers.life.told;
        let before = told
            .lock()
            .unwrap()
            .insert(session_id.to_string(), said.clone());
        match before {
            Some(before) if before != *said => self.server_changed(session_id),
            // The first of this session: a change since it was read found nothing to compare.
            None => {
                if let Ok(session) = self.session(session_id) {
                    self.servers_session_changed(&session);
                }
            }
            _ => {}
        }
    }

    /// The session or its host changed: `servers_changed` when the last list of the session
    /// would say something else now. Nothing is asked of a session whose list nobody read.
    pub(crate) fn servers_session_changed(&self, session: &Session) {
        let told = &self.servers.life.told;
        let Some(before) = told.lock().unwrap().get(&session.id).cloned() else {
            return;
        };
        let now = self.servers_use(session);
        if now != before {
            told.lock().unwrap().insert(session.id.clone(), now);
            self.server_changed(&session.id);
        }
    }

    /// The status or the version of a host changed.
    pub(crate) fn servers_host_changed(&self, host: &str) {
        let listed: Vec<String> = self
            .servers
            .life
            .told
            .lock()
            .unwrap()
            .keys()
            .cloned()
            .collect();
        for id in listed {
            if let Ok(session) = self.session(&id) {
                if session.host == host {
                    self.servers_session_changed(&session);
                }
            }
        }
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
                self.end_grants(session_id);
                self.end_secrets(session_id).await;
            }
        }
    }

    /// The session is removed: rows and secrets.
    pub(crate) async fn servers_forget(&self, session_id: &str) {
        let _turn = self.servers.life.turn.lock().await;
        self.end_grants(session_id);
        // The rows name the entries, so the entries go first, and the rows stay for the next
        // start when they could not.
        // Rows that a newer version wrote stay for it: only they say what their entries are.
        if self.end_secrets(session_id).await && !self.server_rows_unread(session_id) {
            if let Err(e) = self.store.delete_servers_of(session_id) {
                tracing::warn!(session = %session_id, "servers not deleted: {e}");
            }
        }
        self.servers_forget_session(session_id);
        self.servers.life.told.lock().unwrap().remove(session_id);
    }

    /// At Core's start: leftovers, then what belongs to no session or to a finished one.
    pub(crate) async fn servers_sweep(&self) {
        // Looked for now, so that the first list shows it.
        self.servers_rdp_program(None).await;
        {
            let _turn = self.servers.life.turn.lock().await;
            self.delete_leftovers().await;
        }
        let mut sessions = self.store.sessions_with_servers().unwrap_or_default();
        sessions.extend(self.store.sessions_with_grants().unwrap_or_default());
        sessions.sort();
        sessions.dedup();
        for id in sessions {
            // A session that cannot be read, as one of a later version, is left alone.
            match self.store.get_session(&id) {
                Ok(None) => self.servers_forget(&id).await,
                Ok(Some(session)) if finished(session.state) => self.servers_of_done(&id).await,
                _ => {}
            }
        }
    }

    /// Whatever the key store does: a finished agent uses no saved connection. Only the grants
    /// go, never what they name.
    fn end_grants(&self, session_id: &str) {
        if let Err(e) = self.end_saved_grants(session_id) {
            tracing::warn!(session = %session_id, "saved connections stay lent: {}", e.message);
        }
    }

    /// False when the secrets could not be deleted.
    async fn end_secrets(&self, session_id: &str) -> bool {
        if let Err(e) = self.servers_secrets_gone(session_id).await {
            tracing::warn!(session = %session_id, "server secrets not deleted: {}", e.message);
            return false;
        }
        if let Err(e) = self.end_access(session_id) {
            tracing::warn!(session = %session_id, "database checks not forgotten: {}", e.message);
        }
        true
    }

    /// What was found about a database's login goes with its password, and what was held back
    /// because of it.
    fn end_access(&self, session_id: &str) -> Result<(), RpcError> {
        // Its own rows only, as the passwords that go are its own.
        let owner = Owner::session(session_id);
        for row in self.own_rows(&owner)? {
            self.change_own_server(&owner, &row.stored.server.id, |stored| {
                if !is_database(&stored.server.protocol) || stored.server.access.take().is_none() {
                    return false;
                }
                let can_write = |p: &switchyard_proto::ServerProblem| p.kind == PROBLEM_CAN_WRITE;
                if stored.refused.as_ref().is_some_and(can_write) {
                    stored.refused = None;
                }
                if stored.server.problem.as_ref().is_some_and(can_write) {
                    settle(stored);
                }
                true
            })?;
        }
        Ok(())
    }

    /// Deletes the entries that are noted. A note of one that a row names, as a stop just
    /// after a save leaves it, is only struck off.
    async fn delete_leftovers(&self) {
        let mut noted = self.store.secret_leftovers().unwrap_or_default();
        noted.extend(self.store.saved_secret_leftovers().unwrap_or_default());
        for account in noted {
            match self.server_entry_delete(&account).await {
                Ok(true) => {}
                // A key store that does not answer would be waited for once for each entry.
                Ok(false) => break,
                Err(e) => tracing::warn!("a server's secret stays noted: {}", e.message),
            }
        }
    }
}

fn update_needed(host: &str) -> RpcError {
    conflict(format!("Update Switchyard on {host} to use servers."))
}
