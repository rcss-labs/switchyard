//! `sessions.tell`: the owner's words for an agent that is working. Core only says what to type.

use super::*;
use switchyard_proto::{Step, SwitchPhase, TellSession, TerminalStatus, WaitingReason};

impl Engine {
    pub(super) fn sessions_tell(&self, call: &TellSession) -> ApiResult {
        let session = self.session(&call.id)?;
        let switching = session.switching.as_ref().map(|switching| switching.phase);
        if matches!(
            switching,
            Some(SwitchPhase::Stopping | SwitchPhase::Reading | SwitchPhase::Starting)
        ) {
            return Err(super::switch::busy());
        }
        if !matches!(
            session.terminal,
            TerminalStatus::Live | TerminalStatus::Elsewhere
        ) {
            return Err(conflict("the agent's program is not running"));
        }
        // A dialog would take the words as its answer.
        if self.questions.dialog_is_open(&call.id)
            || session.waiting_reason == Some(WaitingReason::Terminal)
        {
            return Err(conflict("the agent asks something in its terminal"));
        }
        let text = super::questions::typed(&call.text)?;
        Ok(json!({ "type": [Step::Paste(text), Step::Key("enter".into())] }))
    }
}
