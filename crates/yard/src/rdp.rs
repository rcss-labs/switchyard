//! RDP: the server's certificate, and the check an agent gets.

use crate::commands::Ctx;
use std::time::Duration;
use switchyard_proto::Server;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RdpError {
    /// With the `detail` of `servers.result`.
    Unreachable(String),
    NotRdp,
    Failed(String),
}

/// The server's certificate (DER), read without a login.
pub fn certificate(_address: &str, _port: u16, _limit: Duration) -> Result<Vec<u8>, RdpError> {
    Err(RdpError::Failed("servers are not built yet".into()))
}

/// What `yard connect NAME` does for an RDP server.
pub fn check(_ctx: &Ctx, _server: &Server) -> i32 {
    eprintln!("yard connect: servers are not built yet");
    255
}

/// The sentence for `yard connect NAME -- COMMAND` on an RDP server.
pub fn takes_no_command(_server: &Server) -> String {
    String::new()
}
