//! Which saved connections an agent was lent. A routine lends them to the agent of one run; no
//! method does, or an agent could lend itself some.
//!
//! A grant is a row that names a session and a saved connection, never a copy: what ends with the
//! agent is the grant, and nothing of the connection.

use super::super::*;
use super::book::Row;
use super::keys::waits_for_the_owner;
use super::life::finished;
use super::owner::Owner;
use switchyard_proto::{AUTH_PASSWORD, LOCAL_HOST};

/// Why a run cannot start with a saved connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedProblem {
    pub id: String,
    /// A sentence for the owner. It names the connection, unless that is gone.
    pub text: String,
}

fn found<'a>(book: &'a [Row], id: &str) -> Option<&'a Row> {
    book.iter().find(|row| row.stored.server.id == id)
}

/// The server that `row` goes through, when it is not among those chosen.
fn way_not_chosen<'a>(book: &'a [Row], row: &Row, chosen: &[String]) -> Option<&'a str> {
    let through = row.stored.server.through.as_ref()?;
    let missing = !chosen.contains(through);
    missing.then(|| found(book, through).map_or("another server", |way| &way.stored.server.name))
}

impl Engine {
    /// Lends an agent exactly these saved connections; what it was lent before is taken back.
    /// Call it when the session is stored and before its launch is offered. All or nothing.
    pub fn grant_saved_servers(
        &self,
        session_id: &str,
        saved_ids: &[String],
    ) -> Result<(), RpcError> {
        {
            // No connection and no own server is renamed or removed meanwhile.
            let _rows = self.servers.book.rows.lock().unwrap();
            // Of a session that is not stored yet, a start of Core would sweep the grants away.
            let session = self.session(session_id)?;
            if finished(session.state) {
                return Err(conflict("This agent is finished."));
            }
            if session.host != LOCAL_HOST && !saved_ids.is_empty() {
                return Err(conflict(
                    "Saved connections can only be used on this computer.",
                ));
            }
            let book = self.own_rows(&Owner::Saved)?;
            let own = self.own_rows(&Owner::session(session_id))?;
            for id in saved_ids {
                let row = found(&book, id).ok_or_else(|| not_found("saved connection"))?;
                let name = &row.stored.server.name;
                if let Some(way) = way_not_chosen(&book, row, saved_ids) {
                    return Err(conflict(format!(
                        "{name} goes through {way}. Choose {way} too."
                    )));
                }
                if own.iter().any(|own| own.is_named(name)) {
                    return Err(conflict(format!(
                        "This agent already has a server named {name}."
                    )));
                }
            }
            self.store
                .set_grants(session_id, saved_ids)
                .map_err(store_err)?;
        }
        self.server_changed(session_id);
        Ok(())
    }

    /// Takes back every saved connection an agent was lent. Connections that are open end within
    /// about 20 seconds. The saved connections themselves stay as they are.
    pub fn end_saved_grants(&self, session_id: &str) -> Result<(), RpcError> {
        let had = {
            let _rows = self.servers.book.rows.lock().unwrap();
            self.store.delete_grants_of(session_id).map_err(store_err)?
        };
        if had {
            self.server_changed(session_id);
        }
        Ok(())
    }

    /// Takes back what an agent was lent and is not in `chosen`, and what goes through that. It
    /// lends nothing.
    pub fn narrow_saved_grants(&self, session_id: &str, chosen: &[String]) -> Result<(), RpcError> {
        {
            let _rows = self.servers.book.rows.lock().unwrap();
            let lent = self.store.saved_servers_of(session_id).map_err(store_err)?;
            let book = self.lent_rows(session_id)?;
            let goes = |id: &String| !chosen.contains(id) && lent.iter().any(|row| row.id == *id);
            let way_goes = |id: &String| {
                let way = found(&book, id).and_then(|row| row.stored.server.through.as_ref());
                way.is_some_and(goes)
            };
            let kept: Vec<String> = lent
                .iter()
                .map(|row| row.id.clone())
                .filter(|id| !goes(id) && !way_goes(id))
                .collect();
            if kept.len() == lent.len() {
                return Ok(());
            }
            self.store
                .set_grants(session_id, &kept)
                .map_err(store_err)?;
        }
        self.server_changed(session_id);
        Ok(())
    }

    /// Looks at the connections chosen for a run, before its agent is made: the first one that
    /// only the owner can put right. It connects to nothing.
    pub fn saved_servers_problem(
        &self,
        saved_ids: &[String],
    ) -> Result<Option<SavedProblem>, RpcError> {
        let book = self.own_rows(&Owner::Saved)?;
        let why = |id: &String| {
            let Some(row) = found(&book, id) else {
                return Some("A chosen connection is not in Settings any more.".to_string());
            };
            let name = &row.stored.server.name;
            if let Some(why) = waits_for_the_owner(&row.stored) {
                return Some(format!("{name}: {why}"));
            }
            let server = &row.stored.server;
            if server.auth == AUTH_PASSWORD && !server.has_secret {
                return Some(format!(
                    "{name}: No password is saved. Enter one in Settings."
                ));
            }
            let way = way_not_chosen(&book, row, saved_ids)?;
            Some(format!("{name} goes through {way}, which is not chosen."))
        };
        Ok(saved_ids.iter().find_map(|id| {
            let text = why(id)?;
            Some(SavedProblem {
                id: id.clone(),
                text,
            })
        }))
    }

    /// The saved connections that a session was lent, as they are now.
    pub(super) fn lent_rows(&self, session_id: &str) -> Result<Vec<Row>, RpcError> {
        let rows = self.store.saved_servers_of(session_id).map_err(store_err)?;
        Ok(rows.into_iter().filter_map(Row::of_book).collect())
    }

    /// Refuses what a session may do only with servers of its own.
    pub(super) fn not_lent(&self, session_id: &str, id: &str) -> Result<(), RpcError> {
        match found(&self.lent_rows(session_id)?, id) {
            Some(_) => Err(conflict(
                "This connection is saved in Settings. Change it there.",
            )),
            None => Ok(()),
        }
    }
}
