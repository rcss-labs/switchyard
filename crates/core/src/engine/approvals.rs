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
        let approval = self
            .store
            .get_approval(&d.id)
            .map_err(store_err)?
            .ok_or_else(|| not_found("approval"))?;
        if approval.decision.is_some() {
            return Err(conflict("the approval is already decided"));
        }
        let session = self.session(&approval.session_id)?;

        if d.decision == ApprovalDecision::Always {
            let profile = self.profile(&session.policy)?;
            let approvable = profile
                .rules
                .get(&approval.capability)
                .is_some_and(|r| r.approvable);
            // An approved unknown command must never become "every local command, always".
            if !approvable || approval.capability == switchyard_proto::Capability::LocalCommands {
                return Err(invalid(
                    "this approval cannot be made permanent; allow it for the session instead",
                ));
            }
        }
        let codex = session.agent == switchyard_proto::AgentKind::Codex;

        // Only the newest pending approval can be the prompt on screen. Older ones are stale
        // (the agent has moved on) and are only recorded.
        let newest = self.pending_for(&session.id).last().map(|a| a.id.clone());
        let answer_on_screen = !codex
            && newest.as_deref() == Some(approval.id.as_str())
            && matches!(
                session.state,
                SessionState::WaitingOnMe | SessionState::Running
            );
        let ws = self.workspace(&session.host)?;
        if answer_on_screen {
            self.confirm_prompt(&ws, &session, &approval, d.decision)
                .await?;
        }
        let shown = self.shown_text(&approval);

        let decided = self
            .store
            .decide_approval(
                &approval.id,
                d.decision,
                d.answered_from,
                d.note.as_deref(),
                self.now(),
            )
            .map_err(store_err)?;
        if d.decision == ApprovalDecision::Always {
            // Takes effect on the next hook.check, which reads the profile fresh.
            let mut profile = self.profile(&session.policy)?;
            if let Some(rule) = profile.rules.get_mut(&approval.capability) {
                rule.mode = switchyard_proto::RuleMode::Allow;
            }
            self.store
                .upsert_policy_profile(&profile)
                .map_err(store_err)?;
        }
        self.bus.publish(&Event::ApprovalDecided(decided.clone()));
        self.reset_state_if_idle(&session.id);

        if codex {
            self.after_codex_decision(&ws, &session, &approval, &d)
                .await;
        }
        if answer_on_screen {
            // The check above passed moments ago; this re-checks and sends in one step.
            let outcome = ws
                .tmux_answer(&session.tmux_target, d.decision, Some(&shown))
                .await
                .map_err(|e| internal(e.0))?;
            if let (Answered::Sent { .. }, ApprovalDecision::Deny, Some(note)) =
                (&outcome, d.decision, d.note.as_deref())
            {
                if !note.trim().is_empty() {
                    tokio::time::sleep(Duration::from_millis(700)).await;
                    let _ = self.type_into_agent(&ws, &session, note).await;
                }
            }
        }
        to_value(&decided)
    }

    /// Codex was denied with "wait and retry": arm the exact call so its retry passes (a `once`
    /// grant is used up by that one retry), then tell the agent to go ahead.
    async fn after_codex_decision(
        &self,
        ws: &Workspace,
        session: &Session,
        approval: &Approval,
        d: &DecideApproval,
    ) {
        use ApprovalDecision::*;
        let text = if d.decision == Deny {
            let note = d.note.as_deref().filter(|n| !n.trim().is_empty());
            format!(
                "The approval was denied.{}",
                note.map(|n| format!(" Reason: {n}")).unwrap_or_default()
            )
        } else {
            if d.decision == Once {
                self.armed.lock().unwrap().push((
                    session.id.clone(),
                    approval.capability,
                    approval.detail.clone(),
                ));
            }
            "The approval was granted. Retry the same call now.".to_string()
        };
        let _ = self.type_into_agent(ws, session, &text).await;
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
            let shown = self.shown_text(approval);
            let check = ws
                .tmux_check_prompt(&session.tmux_target, decision, Some(&shown))
                .await
                .map_err(|e| internal(e.0))?;
            match check {
                Answered::Sent { .. } => return Ok(()),
                Answered::DetailMismatch => {
                    return Err(conflict(
                        "a different prompt is on screen; the approval was not answered",
                    ));
                }
                Answered::NoPrompt if attempt == 7 => {
                    return Err(conflict(
                        "the prompt is no longer on screen (answered in the terminal?)",
                    ));
                }
                Answered::NoPrompt => tokio::time::sleep(Duration::from_millis(250)).await,
            }
        }
        Err(conflict("the prompt is no longer on screen"))
    }
}
