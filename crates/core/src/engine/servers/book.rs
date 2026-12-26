//! The list of an agent's servers: read, add, change, remove, and the event.

use super::super::*;
use super::not_built;
use crate::call::{ServersRefParams, ServersSaveParams};
use switchyard_proto::{Servers, PROTOCOLS};

#[derive(Default)]
pub(crate) struct Kept {}

impl Engine {
    pub(crate) async fn servers_list(&self, _session_id: &str) -> Result<Servers, RpcError> {
        Ok(Servers {
            servers: Vec::new(),
            protocols: PROTOCOLS.iter().map(|p| p.to_string()).collect(),
            computer: String::new(),
            secret_store: String::new(),
            usable: false,
            note: None,
            rdp_program: None,
        })
    }

    pub(crate) async fn servers_save(&self, _p: ServersSaveParams) -> Result<Servers, RpcError> {
        Err(not_built())
    }

    pub(crate) async fn servers_remove(&self, _p: ServersRefParams) -> Result<Servers, RpcError> {
        Err(not_built())
    }

    /// Sends `servers_changed`, at most once a second for a session.
    #[allow(dead_code)]
    pub(crate) fn server_changed(&self, _session_id: &str) {}
}
