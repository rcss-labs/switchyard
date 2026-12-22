//! `approvals.list` and `approvals.decide` (docs/api.md, "Answering an approval").

use super::*;
use crate::call::ApprovalsListParams;
use switchyard_proto::{Approval, ApprovalDecision, DecideApproval};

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
        // Approving a network host means opening it in the agent's own sandbox, which only a
        // restart with the changed profile does. Every other answer reaches the agent through its
        // own hook, which waits for the decision recorded below.
        let opens_hosts = d.decision != ApprovalDecision::Deny
            && !super::nethosts::approved_hosts(&approval).is_empty();

        // No hook waits any longer and the turn is over: the agent was told to ask again later.
        let late = d.decision != ApprovalDecision::Deny
            && !self.hook_waits_for(&approval.id)
            && self.turn_is_over(&session.id);
        // "Allow once" is one ticket: for the hook that waits, else for the same call made again.
        let ticket = d.decision == ApprovalDecision::Once && !opens_hosts && !late;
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

        if opens_hosts || late {
            self.tell_granted(&session, vec![decided.clone()]);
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
}
