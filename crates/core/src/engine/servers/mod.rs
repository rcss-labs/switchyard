//! `servers.*`: the machines one agent may reach by a name, with the login kept by Core
//! (docs/api.md, "Servers").

pub(crate) mod book;
mod check;
mod database;
mod keys;
pub(crate) mod life;
mod secret;
pub(crate) mod told;

/// The first release whose Runner passes the server methods on and runs a try.
// The coordinator sets it to the release that carries this.
pub(crate) const SERVERS_BROUGHT_IN: (u32, u32, u32) = (0, 1, 23);

/// The first release whose Runner brings a `yard` that reads databases.
// The coordinator sets it to the release that carries this.
#[allow(dead_code)] // until the tasks of databases use it
pub(crate) const DATABASES_BROUGHT_IN: (u32, u32, u32) = (0, 1, 24);

/// What the servers keep in memory; each part belongs to the file it is named after.
#[derive(Default)]
pub(crate) struct State {
    pub(crate) book: book::Kept,
    pub(crate) secret: secret::Kept,
    pub(crate) check: check::Kept,
    pub(crate) life: life::Kept,
}
