//! What becomes of the servers when an agent ends, and whether they can be used now.

use super::super::*;

#[derive(Default)]
pub(crate) struct Kept {}

#[allow(dead_code)]
impl Engine {
    /// `Servers.usable` and `Servers.note`.
    pub(crate) fn servers_usable(&self, _session: &Session) -> (bool, Option<String>) {
        (false, None)
    }

    /// The session became `done`: its secrets are deleted, its list stays.
    pub(crate) async fn servers_of_done(&self, _session_id: &str) {}

    /// The session is removed: rows and secrets.
    pub(crate) async fn servers_forget(&self, _session_id: &str) {}

    /// At Core's start: leftovers, then what belongs to no session.
    pub(crate) async fn servers_sweep(&self) {}
}
