//! `servers.*`: the machines one agent may reach by a name, with the login kept by Core
//! (docs/api.md, "Servers").

pub(crate) mod book;
mod check;
mod keys;
pub(crate) mod life;
mod secret;
pub(crate) mod told;

/// The first release whose Runner passes the server methods on and runs a try.
// The coordinator sets it to the release that carries this.
pub(crate) const SERVERS_BROUGHT_IN: (u32, u32, u32) = (0, 1, 23);

/// What the servers keep in memory; each part belongs to the file it is named after.
#[derive(Default)]
#[allow(dead_code)]
pub(crate) struct State {
    pub(crate) book: book::Kept,
    pub(crate) secret: secret::Kept,
    pub(crate) check: check::Kept,
    pub(crate) life: life::Kept,
}

fn not_built() -> switchyard_proto::RpcError {
    super::conflict("Servers are not built yet.")
}
