//! `hook.check` and `hook.event`: policy evaluation, approvals and state transitions driven by
//! the agent's own hooks.

use super::*;
use std::path::Path;
use switchyard_proto::{
    Approval, ApprovalDecision, AnsweredFrom, Capability, HookCheck, HookEvent, HookVerdict, NoticeKind, RuleMode,
    SessionState, WaitingReason,
};

/// Tools an agent may use while its plan is not approved.
const READ_ONLY_TOOLS: &[&str] = &["Read", "Glob", "Grep", "LS", "NotebookRead", "TodoWrite", "WebSearch", "WebFetch"];
const FILE_WRITE_TOOLS: &[&str] = &["Write", "Edit", "MultiEdit"];

fn live(state: SessionState) -> bool {
    matches!(state, SessionState::Planning | SessionState::Running | SessionState::WaitingOnMe)
}

fn block(capability: Capability, reason: impl Into<String>) -> ApiResult {
    to_value(&HookVerdict { mode: RuleMode::Block, capability, reason: reason.into(), approval_id: None })
}

/// While planning only reads and the plan file are allowed. This is Core's own plan mode: it
/// holds for Claude and (where hooks exist) Codex alike, and does not depend on a CLI dialog.
fn planning_allows(check: &HookCheck, session: &Session) -> bool {
    if READ_ONLY_TOOLS.contains(&check.tool_name.as_str()) {
        return true;
    }
    if FILE_WRITE_TOOLS.contains(&check.tool_name.as_str()) {
        let Some(path) = check.tool_input.get("file_path").and_then(|v| v.as_str()) else { return false };
        let plan = Path::new(&session.path).join(".switchyard/plan.md");
        let given = Path::new(path);
        return given == plan || (given.starts_with(&session.path) && given.ends_with(".switchyard/plan.md") && !path.contains(".."));
    }
    false
}

impl Engine {
    pub(crate) async fn hook_check(&self, check: HookCheck) -> ApiResult {
        let session = self.session(&check.session_id)?;
        if !live(session.state) {
            return block(Capability::LocalCommands, "this session is not running");
        }
        if session.state == SessionState::Planning && !planning_allows(&check, &session) {
            return block(
                Capability::WorkspaceFiles,
                "The plan is not approved yet. Write your plan to .switchyard/plan.md, then stop and wait.",
            );
        }
        let profile = self.profile(&session.policy)?;
        let approvals = self.store.list_approvals().map_err(store_err)?;
        let mine: Vec<Approval> = approvals.into_iter().filter(|a| a.session_id == session.id).collect();
        let grants = crate::policy::grants_from(&mine);
        let eval = crate::policy::evaluate(
            &check,
            Path::new(&session.path),
            session.branch.clone(),
            profile,
            &session.overrides,
            &grants,
        );
        let mut verdict = eval.verdict;
        if verdict.mode == RuleMode::Ask {
            // A retried hook for the same pending question reuses its approval.
            let existing = mine
                .iter()
                .find(|a| a.decision.is_none() && a.capability == verdict.capability && a.detail == eval.detail);
            let approval = match existing {
                Some(a) => a.clone(),
                None => {
                    let approval = Approval {
                        id: uuid::Uuid::new_v4().to_string(),
                        session_id: session.id.clone(),
                        capability: verdict.capability,
                        detail: eval.detail.clone(),
                        requested_at: self.now(),
                        decision: None,
                        answered_from: None,
                        note: None,
                        decided_at: None,
                    };
                    self.store.upsert_approval(&approval).map_err(store_err)?;
                    self.bus.publish(&Event::ApprovalRequested(approval.clone()));
                    if let Ok(s) = self.update_session(&session.id, |s| {
                        s.state = SessionState::WaitingOnMe;
                        s.waiting_reason = Some(WaitingReason::Approval);
                        true
                    }) {
                        self.notice(NoticeKind::ApprovalNeeded, &s, "approval needed", &eval.detail);
                    }
                    approval
                }
            };
            verdict.approval_id = Some(approval.id);
        } else if session.state == SessionState::WaitingOnMe
            && matches!(session.waiting_reason, Some(WaitingReason::Question | WaitingReason::Approval))
            && self.pending_for(&session.id).is_empty()
        {
            let _ = self.update_session(&session.id, |s| {
                s.state = SessionState::Running;
                s.waiting_reason = None;
                true
            });
        }
        to_value(&verdict)
    }

    pub(crate) fn pending_for(&self, session_id: &str) -> Vec<Approval> {
        let mut pending: Vec<Approval> = self
            .store
            .list_pending_approvals()
            .unwrap_or_default()
            .into_iter()
            .filter(|a| a.session_id == session_id)
            .collect();
        pending.sort_by_key(|a| a.requested_at);
        pending
    }

    pub(crate) async fn hook_event(&self, event: HookEvent) -> ApiResult {
        let session = self.session(&event.session_id)?;
        self.last_events.lock().unwrap().insert(session.id.clone(), event.event.clone());
        match event.event.as_str() {
            "PostToolUse" => self.resolve_after_tool(&session, &event.payload),
            // The agent moved on without the approval being used: it was answered "no".
            "Stop" | "UserPromptSubmit" => self.resolve_pending(&session.id, ApprovalDecision::Deny),
            _ => {}
        }
        if event.event == "Stop" && session.state == SessionState::Planning {
            self.plan_ready(&session.id).await;
        } else {
            self.refresh_session(&session.id).await;
        }
        empty()
    }

    fn resolve_after_tool(&self, session: &Session, payload: &serde_json::Value) {
        let check = HookCheck {
            session_id: session.id.clone(),
            tool_name: payload.get("tool_name").and_then(|v| v.as_str()).unwrap_or_default().to_string(),
            tool_input: payload.get("tool_input").cloned().unwrap_or_default(),
            cwd: None,
        };
        let ran = crate::policy::fallback_detail(&check);
        for approval in self.pending_for(&session.id) {
            if approval.detail == ran || ran.contains(&approval.detail) {
                self.settle(&approval.id, ApprovalDecision::Once);
                break;
            }
        }
        self.reset_state_if_idle(&session.id);
    }

    fn resolve_pending(&self, session_id: &str, decision: ApprovalDecision) {
        for approval in self.pending_for(session_id) {
            self.settle(&approval.id, decision);
        }
        self.reset_state_if_idle(session_id);
    }

    /// Records a decision made in the agent's own prompt.
    fn settle(&self, approval_id: &str, decision: ApprovalDecision) {
        if let Ok(done) = self.store.decide_approval(approval_id, decision, AnsweredFrom::Terminal, None, self.now()) {
            self.bus.publish(&Event::ApprovalDecided(done));
        }
    }

    pub(crate) fn reset_state_if_idle(&self, session_id: &str) {
        if self.pending_for(session_id).is_empty() {
            let _ = self.update_session(session_id, |s| {
                if s.state == SessionState::WaitingOnMe && s.waiting_reason == Some(WaitingReason::Approval) {
                    s.state = SessionState::Running;
                    s.waiting_reason = None;
                    true
                } else {
                    false
                }
            });
        }
    }
}
