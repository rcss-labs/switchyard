//! The way to a database through an SSH server of the agent: `ssh -W`.

use super::transport::Stream;
use crate::commands::{Ctx, Failure};
use switchyard_proto::Server;

/// The `ssh` that carries the stream. It ends when this is dropped.
pub struct Tunnel {
    _private: (),
}

impl Tunnel {
    /// After the stream broke: what `ssh` says of it, if the failure is its server's.
    pub fn failure(&mut self) -> Option<Failure> {
        None
    }
}

/// Starts the `ssh` of `jump` with `-W` to `target`.
pub fn open(
    _ctx: &Ctx,
    _session: &str,
    _jump: &Server,
    _target: (&str, u16),
) -> Result<(Box<dyn Stream>, Tunnel), Failure> {
    Err(Failure::new("A database behind a server is not built yet."))
}
