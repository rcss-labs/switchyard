//! `approvals.list` and `approvals.decide` (docs/api.md, "Answering an approval").

use super::*;
use crate::call::ApprovalsListParams;
use std::time::Duration;
use switchyard_proto::{Approval, ApprovalDecision, DecideApproval, SessionState};
use switchyard_runner::ops::Answered;

const GRANTED: &str = "The approval was granted. Retry the same call now.";

/// Is this answer carried out by a restart (the host has to be opened in the agent's sandbox)? A
/// hook that waits for it must then deny the call, or it would run without the host and again
/// after the restart.
pub(crate) fn answered_by_restart(approval: &Approval) -> bool {
    approval
        .decision
        .is_some_and(|d| d != ApprovalDecision::Deny)
        && !super::nethosts::approved_hosts(approval).is_empty()
}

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
        // Approving a network host means opening it in the agent's own sandbox, which only a
        // restart with the changed profile does (Claude and Codex alike). The pending dialog dies
        // with the old terminal, so it is never answered on screen.
        let opens_hosts = d.decision != ApprovalDecision::Deny
            && !super::nethosts::approved_hosts(&approval).is_empty();
        // A directly run agent is answered by its own hook, which waits for the decision recorded
        // below, except when the answer needs a restart.
        let direct = self.direct();
        let restart_flow = (codex && !direct) || opens_hosts;

        // Only the newest pending approval can be the prompt on screen. Older ones are stale
        // (the agent has moved on) and are only recorded.
        let newest = self.pending_for(&session.id).last().map(|a| a.id.clone());
        let answer_on_screen = !direct
            && !restart_flow
            && newest.as_deref() == Some(approval.id.as_str())
            && matches!(
                session.state,
                SessionState::WaitingOnMe | SessionState::Running
            );
        let ws = if direct && !restart_flow {
            None
        } else {
            Some(self.workspace(&session.host)?)
        };
        if answer_on_screen {
            let ws = ws.as_ref().expect("a workspace for an answer on screen");
            self.confirm_prompt(ws, &session, &approval, d.decision)
                .await?;
        }
        let shown = self.shown_text(&approval);

        // No hook waits any longer and the turn is over: the agent was told to ask again later.
        let late = direct
            && d.decision != ApprovalDecision::Deny
            && !self.hook_waits_for(&approval.id)
            && self.turn_is_over(&session.id);
        // "Allow once" is one ticket: for the hook that waits, else for the same call made again.
        let ticket = direct && d.decision == ApprovalDecision::Once && !opens_hosts && !late;
        let decided = self
            .decide_with_ticket(&approval.id, ticket, || {
                self.store.decide_approval(
                    &approval.id,
                    d.decision,
                    d.answered_from,
                    d.note.as_deref(),
                    self.now(),
                )
            })
            .map_err(store_err)?;
        let hosts_open = !super::nethosts::approved_hosts(&approval).is_empty();
        if d.decision == ApprovalDecision::Always && !hosts_open {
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

        if direct {
            if opens_hosts || late {
                self.tell_granted(&session, vec![decided.clone()]);
            }
            return to_value(&decided);
        }
        if restart_flow {
            // The restart and the retry nudge take a while; the owner's answer does not wait.
            if let (Some(engine), Some(ws)) = (self.me.upgrade(), ws.clone()) {
                let (session, approval, d) = (session.clone(), approval.clone(), d.clone());
                tokio::spawn(async move {
                    engine
                        .after_codex_decision(&ws, &session, &approval, &d)
                        .await;
                });
            }
        }
        if answer_on_screen {
            // The check above passed moments ago; this re-checks and sends in one step.
            let ws = ws.as_ref().expect("a workspace for an answer on screen");
            let outcome = ws
                .tmux_answer(&session.tmux_target, d.decision, Some(&shown))
                .await
                .map_err(|e| internal(e.0))?;
            if let (Answered::Sent { .. }, ApprovalDecision::Deny, Some(note)) =
                (&outcome, d.decision, d.note.as_deref())
            {
                if !note.trim().is_empty() {
                    tokio::time::sleep(Duration::from_millis(700)).await;
                    let _ = self.type_into_agent(ws, &session, note).await;
                }
            }
        }
        to_value(&decided)
    }

    /// Restarts a directly run agent to make approved calls that no hook waits for: the host has
    /// to be opened in its sandbox first, or it has ended its turn since it asked.
    pub(crate) fn tell_granted(&self, session: &Session, approvals: Vec<Approval>) {
        let (engine, session) = (self.arc(), session.clone());
        tokio::spawn(async move {
            for approval in &approvals {
                let decision = approval.decision.unwrap_or(ApprovalDecision::Deny);
                if let Ok(ws) = engine.workspace(&session.host) {
                    engine
                        .open_approved_hosts(&ws, &session, approval, decision)
                        .await;
                }
                if decision == ApprovalDecision::Once {
                    engine.arm(&session, approval);
                }
            }
            engine.restart_run(&session.id, Some(GRANTED.into())).await;
        });
    }

    /// Lets the approved call pass once when it is made again.
    fn arm(&self, session: &Session, approval: &Approval) {
        let call = self.asked_call(&approval.id);
        // One entry per part: a compound command is retried as a whole.
        let parts = std::iter::once((
            approval.capability,
            approval.detail.clone(),
            approval.host.clone(),
        ))
        .chain(
            approval
                .also
                .iter()
                .map(|g| (g.capability, g.detail.clone(), g.host.clone())),
        );
        let mut armed = self.armed.lock().unwrap();
        for (capability, detail, host) in parts {
            armed.push(super::Armed {
                call: call.clone(),
                session_id: session.id.clone(),
                capability,
                detail,
                host,
                expires: std::time::Instant::now() + self.cfg.once_retry_ttl,
            });
        }
        drop(armed);
        self.watch_once_hosts(session);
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
        // Codex's own network proxy refuses a host that is not in its profile, whatever the hook
        // said: open exactly the approved host(s) first.
        self.open_approved_hosts(ws, session, approval, d.decision)
            .await;
        let text = if d.decision == Deny {
            let note = d.note.as_deref().filter(|n| !n.trim().is_empty());
            format!(
                "The approval was denied.{}",
                note.map(|n| format!(" Reason: {n}")).unwrap_or_default()
            )
        } else {
            if d.decision == Once {
                self.arm(session, approval);
            }
            GRANTED.to_string()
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
        // The app can answer before the CLI has drawn the prompt (or while an earlier prompt is
        // still being cleared), so poll for a while. Nothing has been recorded yet, so on
        // failure the approval stays pending and the owner can retry.
        let deadline = tokio::time::Instant::now() + self.cfg.prompt_wait;
        loop {
            let shown = self.shown_text(approval);
            let check = ws
                .tmux_check_prompt(&session.tmux_target, decision, Some(&shown))
                .await
                .map_err(|e| internal(e.0))?;
            let failure = match check {
                Answered::Sent { .. } => return Ok(()),
                Answered::DetailMismatch => {
                    "a different prompt is on screen; the approval was not answered. Answer it in the terminal (the approval stays pending until you do)"
                }
                Answered::NoPrompt => {
                    "the prompt is not on screen (not drawn yet, or answered in the terminal). Switchyard cannot read every prompt layout (MCP tools draw their own): answer it in the terminal"
                }
            };
            if tokio::time::Instant::now() >= deadline {
                return Err(conflict(failure));
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }
}
