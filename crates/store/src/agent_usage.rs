//! The last totals an agent reported of a conversation. Stubs: the table and the
//! statements come with the usage of OpenCode agents.

use super::{Result, Store};

/// Kept as it is reported.
pub type Totals = switchyard_proto::UsageTotals;

impl Store {
    pub fn usage_seen(&self, _session_id: &str, _conversation_id: &str) -> Result<Option<Totals>> {
        Ok(None)
    }

    /// The conversation is that of `totals`.
    pub fn set_usage_seen(&self, _session_id: &str, _totals: &Totals) -> Result<()> {
        Ok(())
    }
}
