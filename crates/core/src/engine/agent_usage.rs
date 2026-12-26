//! Usage that an agent reports itself, as totals of a conversation (docs/api.md, "OpenCode").

use super::*;
use switchyard_proto::Session;

impl Engine {
    /// Adds what the totals of a `Usage` event grew by to the day. A stub: nothing is counted
    /// until OpenCode agents report.
    #[allow(dead_code)] // no kind sends the event yet
    pub(crate) fn agent_usage(&self, _session: &Session, _payload: &Value) -> Result<(), RpcError> {
        Ok(())
    }
}
