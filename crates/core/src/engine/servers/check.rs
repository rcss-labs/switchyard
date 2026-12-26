//! "Try" and "Open", and the RDP program of Core's computer.

use super::super::*;
use super::not_built;
use crate::call::ServersRefParams;
use switchyard_proto::{RdpProgram, Servers};

#[derive(Default)]
pub(crate) struct Kept {}

impl Engine {
    pub(crate) async fn servers_try(&self, _p: ServersRefParams) -> Result<Servers, RpcError> {
        Err(not_built())
    }

    /// `{argv}`.
    pub(crate) async fn servers_open(&self, _p: ServersRefParams) -> ApiResult {
        Err(not_built())
    }

    /// `Servers.rdp_program`.
    #[allow(dead_code)]
    pub(crate) async fn servers_rdp_program(&self) -> Option<RdpProgram> {
        None
    }
}
