//! `approvals.list` and `approvals.decide` (docs/api.md, "Answering an approval").

use super::*;
use crate::call::ApprovalsListParams;
use std::time::Duration;
use switchyard_proto::{Approval, ApprovalDecision, DecideApproval, SessionState};
use switchyard_runner::ops::Answered;

impl Engine {
    pub(crate) fn approvals_list(&self, p: ApprovalsListParams) -> ApiResult {
        let mut approvals = self.store.list_approvals().map_err(store_err)?;
        approvals.retain(|a| {
            p.session_id.as_deref().is_none_or(|s| a.session_id == s)
                && (!p.pending_only.unwrap_or(false) || a.decision.is_none())
        });
        to_value(&approvals)
    }

    pub(crate) async fn approvals_decide(&self, d: DecideApproval) -> ApiResult {
        let approval = self.store.get_approval(&d.id).map_err(store_err)?.ok_or_else(|| not_found("approval"))?;
        if approval.decision.is_some() {
            return Err(conflict("the approval is already decided"));
        }
        let session = self.session(&approval.session_id)?;

        if d.decision == ApprovalDecision::Always {
            let profile = self.profile(&session.policy)?;
            let approvable = profile.rules.get(&approval.capability).is_some_and(|r| r.approvable);
            if !approvable {
                return Err(invalid("this capability cannot be allowed permanently"));
            }
        }

        // Only the newest pending approval can be the prompt on screen. Older ones are stale
        // (the agent has moved on) and are only recorded.
        let newest = self.pending_for(&session.id).last().map(|a| a.id.clone());
        let answer_on_screen = newest.as_deref() == Some(approval.id.as_str())
            && matches!(session.state, SessionState::WaitingOnMe | SessionState::Running);
        let ws = self.workspace(&session.host)?;
        if answer_on_screen {
            self.confirm_prompt(&ws, &session, &approval, d.decision).await?;
        }

        let decided = self
            .store
            .decide_approval(&approval.id, d.decision, d.answered_from, d.note.as_deref(), self.now())
            .map_err(store_err)?;
        if d.decision == ApprovalDecision::Always {
            // Takes effect on the next hook.check, which reads the profile fresh.
            let mut profile = self.profile(&session.policy)?;
            if let Some(rule) = profile.rules.get_mut(&approval.capability) {
                rule.mode = switchyard_proto::RuleMode::Allow;
            }
            self.store.upsert_policy_profile(&profile).map_err(store_err)?;
        }
        self.bus.publish(&Event::ApprovalDecided(decided.clone()));
        self.reset_state_if_idle(&session.id);

        if answer_on_screen {
            // The check above passed moments ago; this re-checks and sends in one step.
            let outcome = ws.tmux_answer(&session.tmux_target, d.decision, Some(&approval.detail)).await.map_err(|e| internal(e.0))?;
            if let (Answered::Sent { .. }, ApprovalDecision::Deny, Some(note)) = (&outcome, d.decision, d.note.as_deref()) {
                if !note.trim().is_empty() {
                    tokio::time::sleep(Duration::from_millis(700)).await;
                    let _ = self.type_into_agent(&ws, &session, note).await;
                }
            }
        }
        to_value(&decided)
    }

    /// Confirms the approval's prompt is on screen before anything is recorded, waiting briefly
    /// for a prompt that has not been drawn yet.
    async fn confirm_prompt(
        &self,
        ws: &Workspace,
        session: &Session,
        approval: &Approval,
        decision: ApprovalDecision,
    ) -> Result<(), RpcError> {
        for attempt in 0..8 {
            let check = ws
                .tmux_check_prompt(&session.tmux_target, decision, Some(&approval.detail))
                .await
                .map_err(|e| internal(e.0))?;
            match check {
                Answered::Sent { .. } => return Ok(()),
                Answered::DetailMismatch => {
                    return Err(conflict("a different prompt is on screen; the approval was not answered"));
                }
                Answered::NoPrompt if attempt == 7 => {
                    return Err(conflict("the prompt is no longer on screen (answered in the terminal?)"));
                }
                Answered::NoPrompt => tokio::time::sleep(Duration::from_millis(250)).await,
            }
        }
        Err(conflict("the prompt is no longer on screen"))
    }
}
