//! `saved_servers.*`: the connections that the owner keeps in Settings, for no agent in particular
//! (docs/api.md, "Saved connections").

use super::super::*;
use super::database;
use super::owner::Owner;
use crate::call::{SavedServersAcceptParams, SavedServersSaveParams};
use switchyard_proto::{Server, Servers, DATABASE_PROTOCOLS, LOCAL_HOST, PROTOCOL_SSH};

/// The book is closed to agents, reading too: it names every machine the owner can log in to.
const OWNER_KEEPS_THE_BOOK: &str =
    "Only the user can see, try or change the connections saved in Settings.";

impl Engine {
    /// The connections saved in Settings, in the order they were added.
    pub fn saved_connections(&self) -> Result<Vec<Server>, RpcError> {
        let rows = self.own_rows(&Owner::Saved)?;
        Ok(rows.into_iter().map(|row| row.stored.server).collect())
    }

    pub(crate) fn saved_servers_list(&self) -> Result<Servers, RpcError> {
        self.not_an_agent("", OWNER_KEEPS_THE_BOOK)?;
        Ok(self.book_answer(self.saved_connections()?))
    }

    pub(crate) async fn saved_servers_save(
        &self,
        p: SavedServersSaveParams,
    ) -> Result<Servers, RpcError> {
        self.not_an_agent("", OWNER_KEEPS_THE_BOOK)?;
        self.save_server(&Owner::Saved, p.server, p.secret, p.forget_secret)
            .await?;
        Ok(self.book_answer(self.saved_connections()?))
    }

    pub(crate) async fn saved_servers_remove(&self, id: &str) -> Result<Servers, RpcError> {
        self.not_an_agent("", OWNER_KEEPS_THE_BOOK)?;
        self.routines_note_removed(id).await;
        self.remove_server(&Owner::Saved, id).await?;
        Ok(self.book_answer(self.saved_connections()?))
    }

    pub(crate) fn saved_servers_accept_key(
        &self,
        p: SavedServersAcceptParams,
    ) -> Result<Servers, RpcError> {
        self.not_an_agent("", OWNER_KEEPS_THE_BOOK)?;
        self.accept_key_of(&Owner::Saved, &p.id, &p.fingerprint)?;
        Ok(self.book_answer(self.saved_connections()?))
    }

    /// Needs no agent: `yard` runs on this computer and speaks for the book itself.
    pub(crate) async fn saved_servers_try(&self, id: &str) -> Result<Servers, RpcError> {
        self.not_an_agent("", OWNER_KEEPS_THE_BOOK)?;
        self.try_server(&Owner::Saved, id, LOCAL_HOST).await?;
        Ok(self.book_answer(self.saved_connections()?))
    }

    /// `Servers` for the book. It has no RDP: an agent cannot work with it.
    pub(super) fn book_answer(&self, servers: Vec<Server>) -> Servers {
        Servers {
            servers,
            protocols: vec![PROTOCOL_SSH.into()],
            computer: "this computer".into(),
            secret_store: self.broker.secret_store_name().into(),
            usable: true,
            note: None,
            update_command: None,
            rdp_program: None,
            database_protocols: DATABASE_PROTOCOLS.iter().map(|p| p.to_string()).collect(),
            database_howto: database::howto(),
        }
    }
}
