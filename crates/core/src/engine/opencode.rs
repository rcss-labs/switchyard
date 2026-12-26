//! What Core does only for OpenCode agents (docs/api.md, "OpenCode").

use super::*;
use switchyard_proto::{LaunchHelper, Session};

impl Engine {
    /// The server that goes into the `Launch` of an OpenCode agent. `program` is the one the
    /// screen is started with, so that both are the same OpenCode. A stub until OpenCode can be
    /// started.
    #[allow(dead_code)] // nothing builds such a launch yet
    pub(crate) fn opencode_helper(
        &self,
        _session: &Session,
        _program: &str,
    ) -> Option<LaunchHelper> {
        None
    }
}
