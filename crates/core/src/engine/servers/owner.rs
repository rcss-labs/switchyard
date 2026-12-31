//! Whose list a server stands in: an agent's, or the book of connections saved in Settings.
//!
//! The two have tables of their own, and the owner says which one is read, written and deleted
//! from. What ends with an agent asks for the agent's own rows, so it cannot reach a saved one.

use super::super::askers::Asker;
use super::super::runs::is_live;
use super::super::*;
use super::book::{Row, Stored};
use crate::peer::{self, Peer};
use switchyard_proto::process::at_or_below;
use switchyard_proto::SAVED_OWNER;
use switchyard_store::{SavedServer, StoredServer};

const NOT_ITS_RUN: &str = "Only the agent that was given this saved connection can use it.";

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum Owner {
    Session(String),
    /// The book. It ends with no agent.
    Saved,
}

impl Owner {
    pub(super) fn session(id: &str) -> Owner {
        Owner::Session(id.to_string())
    }

    /// The first part of the names of its key store entries.
    pub(super) fn name(&self) -> &str {
        match self {
            Owner::Session(id) => id,
            Owner::Saved => SAVED_OWNER,
        }
    }

    /// Whose key store entry this is, by its name.
    pub(super) fn of_entry(account: &str) -> Owner {
        match account.split('.').next().unwrap_or_default() {
            SAVED_OWNER => Owner::Saved,
            session_id => Owner::session(session_id),
        }
    }
}

/// Who asks about a server.
pub(super) enum Caller {
    Agent(Box<Session>),
    /// The `yard` that Core started for a "Try" in Settings.
    Try,
}

impl Caller {
    /// Whether it may be given a secret at all.
    pub(super) fn is_live(&self) -> bool {
        match self {
            Caller::Agent(session) => is_live(session.state),
            Caller::Try => true,
        }
    }

    pub(super) fn session_id(&self) -> Option<&str> {
        match self {
            Caller::Agent(session) => Some(&session.id),
            Caller::Try => None,
        }
    }
}

/// Is the caller Core, or a process that Core started?
fn started_by_core() -> bool {
    match peer::current() {
        Peer::Inside => true,
        Peer::Process(pid) => at_or_below(pid, std::process::id()),
        Peer::Unknown => false,
    }
}

impl Engine {
    /// Who speaks with this session id. The book speaks as `saved`, over the socket that agents
    /// use too: only while a try of a saved connection runs, only for what Core itself started, and
    /// never for an agent's process. To anyone else it is a session that nobody knows.
    pub(super) fn servers_caller(&self, session_id: &str) -> Result<Caller, RpcError> {
        if session_id != SAVED_OWNER {
            return Ok(Caller::Agent(Box::new(self.session(session_id)?)));
        }
        let of_an_agent = || matches!(self.asker(), Asker::Below(_) | Asker::Unreadable);
        match self.tried_in_book().is_empty() || !started_by_core() || of_an_agent() {
            true => Err(not_found("session")),
            false => Ok(Caller::Try),
        }
    }

    /// What is said and asked about a saved connection counts for every agent that has it, so only
    /// the run of an agent speaks for one that this agent was lent.
    pub(super) fn may_speak_for(&self, caller: &Caller, row: &Row) -> Result<(), RpcError> {
        match caller {
            Caller::Agent(session)
                if row.owner == Owner::Saved && !self.is_of_its_run(&session.id) =>
            {
                tracing::warn!(session = %session.id, peer = ?peer::current(), "refused: caller is not the run that was lent the connection");
                Err(rpc(error_code::CALLER_REFUSED, NOT_ITS_RUN))
            }
            _ => Ok(()),
        }
    }

    /// What a try in Settings reaches: the connections that are tried now, and the servers they
    /// go through.
    pub(super) fn tried_rows(&self) -> Result<Vec<Row>, RpcError> {
        let mut reached = self.tried_in_book();
        let mut rows = self.own_rows(&Owner::Saved)?;
        let tried = rows
            .iter()
            .filter(|row| reached.contains(&row.stored.server.id));
        let ways: Vec<String> = tried
            .filter_map(|row| row.stored.server.through.clone())
            .collect();
        reached.extend(ways);
        rows.retain(|row| reached.contains(&row.stored.server.id));
        Ok(rows)
    }

    /// The servers in the list of `owner`, and no others: not those an agent was lent.
    pub(super) fn own_rows(&self, owner: &Owner) -> Result<Vec<Row>, RpcError> {
        Ok(match owner {
            Owner::Session(id) => {
                let rows = self.store.servers_of(id).map_err(store_err)?;
                rows.into_iter().filter_map(Row::of_session).collect()
            }
            Owner::Saved => {
                let rows = self.store.saved_servers().map_err(store_err)?;
                rows.into_iter().filter_map(Row::of_book).collect()
            }
        })
    }

    pub(super) fn own_row(&self, owner: &Owner, id: &str) -> Result<Row, RpcError> {
        self.own_rows(owner)?
            .into_iter()
            .find(|row| row.stored.server.id == id)
            .ok_or_else(|| not_found("server"))
    }

    /// Writes a row to the list it came from.
    pub(super) fn put_server_row(&self, row: &Row) -> Result<(), RpcError> {
        let (id, position, data) = (row.stored.server.id.clone(), row.position, row.data()?);
        match &row.owner {
            Owner::Session(session_id) => self.store.put_server(&StoredServer {
                session_id: session_id.clone(),
                id,
                position,
                data,
            }),
            Owner::Saved => self
                .store
                .put_saved_server(&SavedServer { id, position, data }),
        }
        .map_err(store_err)
    }

    /// Read, change, write and tell, of a server in the list of `owner`. `change` answers false
    /// when it changed nothing.
    pub(super) fn change_own_server(
        &self,
        owner: &Owner,
        id: &str,
        change: impl FnOnce(&mut Stored) -> bool,
    ) -> Result<Row, RpcError> {
        let _rows = self.servers.book.rows.lock().unwrap();
        self.change_row(self.own_row(owner, id)?, change)
    }

    /// The caller holds `rows` since before it read `row`.
    pub(super) fn change_row(
        &self,
        mut row: Row,
        change: impl FnOnce(&mut Stored) -> bool,
    ) -> Result<Row, RpcError> {
        if change(&mut row.stored) {
            self.put_server_row(&row)?;
            self.list_changed(&row.owner);
        }
        Ok(row)
    }

    /// Whether a server in the list of the entry's owner names this key store entry: then it is
    /// in use, and is never deleted.
    pub(super) fn entry_is_named(&self, account: &str) -> Result<bool, RpcError> {
        match Owner::of_entry(account) {
            // Also in a row that only a newer version can read: a saved password has no agent
            // whose end would excuse deleting it, and nobody types it again unasked.
            Owner::Saved => {
                let rows = self.store.saved_servers().map_err(store_err)?;
                Ok(rows.iter().any(|row| row.data.contains(account)))
            }
            owner => {
                let rows = self.own_rows(&owner)?;
                let mut entries = rows.iter().filter_map(|row| row.stored.entry.as_deref());
                Ok(entries.any(|entry| entry == account))
            }
        }
    }
}
