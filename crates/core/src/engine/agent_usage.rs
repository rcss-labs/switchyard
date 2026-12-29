//! Usage that an agent reports itself, as totals of a conversation (docs/api.md, "OpenCode").

use super::*;
use switchyard_proto::{AgentKind, Session, UsageTotals};

impl Engine {
    /// Adds what the totals of a `Usage` event grew by to today.
    pub(crate) fn agent_usage(&self, session: &Session, payload: &Value) -> Result<(), RpcError> {
        // What the others used is read from their logs. A paused OpenCode may still report.
        let has_opencode = session.agent == AgentKind::Opencode
            || session
                .engines
                .iter()
                .any(|tab| tab.agent == AgentKind::Opencode);
        if !has_opencode {
            return Ok(());
        }
        let totals: UsageTotals = serde_json::from_value(payload.clone())
            .map_err(|e| invalid(format!("the usage cannot be read: {e}")))?;
        if totals.conversation_id.is_empty() || totals.model.is_empty() {
            return Err(invalid("usage needs a conversation and a model"));
        }
        let day = self.zone().day_of(self.now());
        self.store
            .count_usage(&session.id, AgentKind::Opencode, day, &totals)
            .map_err(store_err)?;
        let total = self
            .store
            .usage_for_session(&session.id)
            .map_err(store_err)?;
        self.update_session(&session.id, |s| {
            let grew = s.usage != total;
            if grew {
                s.usage = total.clone();
            }
            grew
        })?;
        Ok(())
    }
}
