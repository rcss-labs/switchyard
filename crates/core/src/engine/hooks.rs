//! `hook.check` and `hook.event`: policy evaluation, approvals and state transitions driven by
//! the agent's own hooks.

use super::*;
use switchyard_proto::{
    AgentKind, AnsweredFrom, Approval, ApprovalDecision, Capability, HookCheck, HookEvent,
    HookVerdict, NoticeKind, RuleMode, SessionState, WaitingReason,
};

/// Tools Claude may use while its plan is not approved: nothing that changes anything.
const READ_ONLY_TOOLS: &[&str] = &[
    "Read",
    "Glob",
    "Grep",
    "LS",
    "NotebookRead",
    "TodoWrite",
    "WebSearch",
    "WebFetch",
];

fn live(state: SessionState) -> bool {
    matches!(
        state,
        SessionState::Planning | SessionState::Running | SessionState::WaitingOnMe
    )
}

/// The question can only be answered with the whole folder or no, and no dialog is on screen for it.
pub(crate) fn only_whole_folder(approval: &Approval) -> bool {
    approval
        .folder
        .as_ref()
        .is_some_and(|f| f.only_whole_folder)
}

/// Claude was started with `blockWritesOutsideWorkingDirectories` (`claude_settings`): so it is
/// without an opened folder.
fn refuses_outside_file_tools(session: &Session) -> bool {
    session.agent == AgentKind::Claude && session.folders_in_agent.is_empty()
}

fn block(capability: Capability, reason: impl Into<String>) -> ApiResult {
    to_value(&HookVerdict {
        mode: RuleMode::Block,
        capability,
        reason: reason.into(),
        approval_id: None,
        also: Vec::new(),
        no_dialog: false,
        in_opened_folder: false,
    })
}

impl Engine {
    pub(crate) async fn hook_check(&self, check: HookCheck) -> ApiResult {
        let mut session = self.session(&check.session_id)?;
        self.mark_started(&mut session);
        if !live(session.state) {
            return block(Capability::LocalCommands, "this session is not running");
        }
        // Core's own plan mode for Claude (its built-in one ends in a dialog with several "Yes"
        // options that cannot be answered reliably). Codex gets plan-first through its prompt.
        let plan_unapproved = self.plan_gated(&session);
        if plan_unapproved
            && session.agent == AgentKind::Claude
            && !READ_ONLY_TOOLS.contains(&check.tool_name.as_str())
        {
            return block(
                Capability::WorkspaceFiles,
                "The plan is not approved yet. Reply with your plan as a message and stop to wait for approval.",
            );
        }
        // Leaving the sandbox drops the file restrictions too; a network approval never means that.
        if session.agent == AgentKind::Codex
            && check.tool_input.to_string().contains("require_escalated")
        {
            return block(
                Capability::TamperWithGuardrails,
                "Running outside the sandbox (sandbox_permissions: require_escalated) is not allowed. If the owner approved a host, retry the same command without it.",
            );
        }
        let refused = self.refused_hosts(&session.id);
        if !refused.is_empty() {
            let call = check.tool_input.to_string();
            if let Some(host) = refused.iter().find(|h| call.contains(h.as_str())) {
                return block(
                    Capability::NetworkOutsideAllowlist,
                    format!("{host} was approved for one call and is being closed again. Ask for approval again if the owner still wants it."),
                );
            }
        }
        let profile = self.profile(&session.policy)?;
        let mine: Vec<Approval> = self
            .store
            .list_approvals()
            .map_err(store_err)?
            .into_iter()
            .filter(|a| a.session_id == session.id)
            .collect();
        let grants = crate::policy::grants_from(&mine);
        let profile_for_retry = profile.clone();
        let workspace = std::path::Path::new(&session.path);
        // The push URL recorded at creation, never what the agent may have written to `.git`.
        let origin_url = {
            let (dir, id) = (self.cfg.data_dir.clone(), session.id.clone());
            tokio::task::spawn_blocking(move || super::gitrec::GitRecord::origin_url(&dir, &id))
                .await
                .ok()
                .flatten()
        };
        // Links inside ~/.claude and ~/.codex are resolved at every check, so a change the owner
        // makes is seen at once. A remote host's links cannot be resolved from here.
        let protected_links = if session.host == switchyard_proto::LOCAL_HOST {
            let home = self.cfg.home.clone();
            tokio::task::spawn_blocking(move || switchyard_policies::protected_link_targets(&home))
                .await
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        // Folders the owner opened are looked at again at every check: one that became a link
        // elsewhere is not written to.
        let opened_folders = self.usable_folders(&session).await.folders;
        let own_places = if session.host == switchyard_proto::LOCAL_HOST {
            self.own_places()
        } else {
            Vec::new()
        };
        let evaluate = |grants: &[switchyard_policies::Grant]| {
            crate::policy::evaluate(
                &check,
                workspace,
                session.branch.clone(),
                profile_for_retry.clone(),
                &session.overrides,
                grants,
                crate::policy::Surroundings {
                    origin_url: origin_url.clone(),
                    protected_links: protected_links.clone(),
                    opened_folders: opened_folders.clone(),
                    own_places: own_places.clone(),
                },
            )
        };
        // Approved-once calls (Codex) are checked and used up under one lock, so two parallel
        // retries cannot both pass. Entries are per session, capability and exact detail, and
        // expire.
        let eval = {
            let mut armed = self.armed.lock().unwrap();
            let now = std::time::Instant::now();
            armed.retain(|a| a.expires > now);
            let mut with_armed = grants.clone();
            with_armed.extend(
                armed
                    .iter()
                    .filter(|a| a.session_id == session.id)
                    .map(|a| crate::policy::exact_grant(a.capability, &a.detail)),
            );
            let eval = evaluate(&with_armed);
            if eval.verdict.mode == RuleMode::Allow
                && evaluate(&grants).verdict.mode != RuleMode::Allow
            {
                // Use up the grant of every part this call needed, not just the deciding one.
                let parts = crate::policy::parts_of(
                    &check,
                    workspace,
                    session.branch.clone(),
                    profile_for_retry.clone(),
                    &opened_folders,
                    &own_places,
                );
                armed.retain(|a| {
                    !(a.session_id == session.id
                        && parts
                            .iter()
                            .any(|(c, d)| *c == a.capability && *d == a.detail))
                });
            }
            eval
        };
        let mut verdict = eval.verdict;
        if check.permission_request {
            verdict.in_opened_folder = crate::policy::writes_only_in_opened(
                &check,
                workspace,
                profile_for_retry.clone(),
                &opened_folders,
                &own_places,
            );
            return to_value(&verdict);
        }
        // The folder an approval could open comes from the policy decision, never from the text of
        // a command, and only when the outside write is all that is asked.
        let may_open = profile_for_retry
            .rules
            .get(&Capability::FilesOutsideWorkspace)
            .is_some_and(|r| r.approvable);
        // Without an opened folder Claude refuses its file tools outside the workspace, whatever
        // the hook answers, and shows no dialog. Only opening a folder changes that.
        let mut folder = None;
        if let Some(path) = eval
            .file_tool_outside
            .as_ref()
            .filter(|_| verdict.mode != RuleMode::Block && refuses_outside_file_tools(&session))
        {
            if may_open {
                folder = self.folder_for_write(&session, path).await;
            }
            let Some(folder) = &mut folder else {
                return block(
                    Capability::FilesOutsideWorkspace,
                    format!(
                        "{} is outside the workspace, in a place that cannot be opened for this session. Write inside the workspace instead.",
                        path.display()
                    ),
                );
            };
            folder.only_whole_folder = true;
            verdict.mode = RuleMode::Ask;
            verdict.capability = Capability::FilesOutsideWorkspace;
            verdict.no_dialog = true;
        }
        if verdict.mode == RuleMode::Ask {
            let existing = mine.iter().find(|a| {
                let asked = a.folder.as_ref().filter(|f| f.only_whole_folder);
                a.decision.is_none()
                    && match (&folder, asked) {
                        // every file in the folder is the same question
                        (Some(wanted), Some(asked)) => wanted.path == asked.path,
                        (None, None) => {
                            a.capability == verdict.capability && a.detail == eval.detail
                        }
                        _ => false,
                    }
            });
            let approval = match existing {
                Some(a) => a.clone(),
                None => {
                    let folder = match (folder, &eval.outside_write) {
                        (None, Some(path)) if may_open => {
                            self.folder_for_write(&session, path).await
                        }
                        (folder, _) => folder,
                    };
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
                        also: verdict.also.clone(),
                        host: eval.host.clone(),
                        warning: crate::engine::nethosts::warning_for(
                            verdict.capability,
                            eval.host.as_deref(),
                            &eval.detail,
                        ),
                        folder,
                    };
                    self.store.upsert_approval(&approval).map_err(store_err)?;
                    self.screen_text
                        .lock()
                        .unwrap()
                        .insert(approval.id.clone(), crate::policy::fallback_detail(&check));
                    self.bus
                        .publish(&Event::ApprovalRequested(approval.clone()));
                    if let Ok(s) = self.update_session(&session.id, |s| {
                        s.state = SessionState::WaitingOnMe;
                        s.waiting_reason = Some(WaitingReason::Approval);
                        true
                    }) {
                        self.notice(
                            NoticeKind::ApprovalNeeded,
                            &s,
                            "approval needed",
                            &eval.detail,
                        );
                    }
                    approval
                }
            };
            verdict.approval_id = Some(approval.id);
        } else if session.state == SessionState::WaitingOnMe
            && matches!(
                session.waiting_reason,
                Some(WaitingReason::Question | WaitingReason::Approval)
            )
            && self.pending_for(&session.id).is_empty()
        {
            let resumed = self.active_state(&session);
            let _ = self.update_session(&session.id, |s| {
                s.state = resumed;
                s.waiting_reason = None;
                true
            });
        }
        to_value(&verdict)
    }

    /// What the agent's own prompt shows for this approval.
    pub(crate) fn shown_text(&self, approval: &Approval) -> String {
        self.screen_text
            .lock()
            .unwrap()
            .get(&approval.id)
            .cloned()
            .unwrap_or_else(|| approval.detail.clone())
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
        let mut session = self.session(&event.session_id)?;
        self.mark_started(&mut session);
        self.last_events
            .lock()
            .unwrap()
            .insert(session.id.clone(), event.event.clone());
        // Codex cannot ask: it is denied and told to wait, so it stops with the approval still
        // pending. Only Claude's events say anything about its pending prompts.
        if session.agent == AgentKind::Codex && session.conversation_id.is_none() {
            if let Some(conversation) = event
                .payload
                .get("session_id")
                .and_then(|v| v.as_str())
                .filter(|v| !v.is_empty())
            {
                let _ = self.update_session(&session.id, |s| {
                    s.conversation_id = Some(conversation.to_string());
                    true
                });
            }
        }
        let prompts_on_screen = session.agent == AgentKind::Claude;
        match event.event.as_str() {
            "PostToolUse" => self.resolve_after_tool(&session, &event.payload),
            "Stop" if prompts_on_screen => {
                self.resolve_dialogs(&session.id, ApprovalDecision::Deny);
                // The turn is over: hosts opened for one call close again.
                self.close_spent_hosts_later(&session);
            }
            "Stop" => self.close_spent_hosts_later(&session),
            // Typing while a question is open queues the message and fires this event with the
            // dialog still up: only when the dialog is gone from the screen was it dismissed.
            "UserPromptSubmit" if prompts_on_screen => {
                if !self.dialog_on_screen(&session).await {
                    self.resolve_dialogs(&session.id, ApprovalDecision::Deny)
                }
                // A spent host must not serve this turn.
                let prompt = event
                    .payload
                    .get("prompt")
                    .and_then(|p| p.as_str())
                    .map(str::to_string);
                self.close_before_turn(&session, prompt).await;
            }
            _ => {}
        }
        if event.event == "Stop" && session.state == SessionState::Planning {
            self.plan_ready(&session.id, Some(&event.payload)).await;
        } else {
            self.refresh_session(&session.id).await;
        }
        empty()
    }

    /// Is a permission dialog still showing? Unknown (the screen cannot be read) counts as yes.
    async fn dialog_on_screen(&self, session: &Session) -> bool {
        let Ok(ws) = self.workspace(&session.host) else {
            return true;
        };
        !matches!(
            ws.tmux_check_prompt(&session.tmux_target, ApprovalDecision::Deny, None)
                .await,
            Ok(switchyard_runner::ops::Answered::NoPrompt)
        )
    }

    fn resolve_after_tool(&self, session: &Session, payload: &serde_json::Value) {
        let check = HookCheck {
            session_id: session.id.clone(),
            tool_name: payload
                .get("tool_name")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string(),
            tool_input: payload.get("tool_input").cloned().unwrap_or_default(),
            cwd: None,
            permission_request: false,
        };
        let ran = crate::policy::fallback_detail(&check);
        for approval in self.pending_for(&session.id) {
            if self.shown_text(&approval) == ran {
                self.settle(&approval.id, ApprovalDecision::Once);
                break;
            }
        }
        self.reset_state_if_idle(&session.id);
    }

    pub(crate) fn resolve_pending(&self, session_id: &str, decision: ApprovalDecision) {
        for approval in self.pending_for(session_id) {
            self.settle(&approval.id, decision);
        }
        self.reset_state_if_idle(session_id);
    }

    /// Like `resolve_pending`, for the approvals Claude shows a dialog for. One it shows none for
    /// waits for the owner's answer in Switchyard, also after the turn has ended.
    fn resolve_dialogs(&self, session_id: &str, decision: ApprovalDecision) {
        for approval in self.pending_for(session_id) {
            if !only_whole_folder(&approval) {
                self.settle(&approval.id, decision);
            }
        }
        self.reset_state_if_idle(session_id);
    }

    /// Records a decision made in the agent's own prompt.
    fn settle(&self, approval_id: &str, decision: ApprovalDecision) {
        if let Ok(done) = self.store.decide_approval(
            approval_id,
            decision,
            AnsweredFrom::Terminal,
            None,
            self.now(),
        ) {
            self.bus.publish(&Event::ApprovalDecided(done));
        }
    }

    pub(crate) fn reset_state_if_idle(&self, session_id: &str) {
        if self.pending_for(session_id).is_empty() {
            let resumed = self
                .session(session_id)
                .map(|s| self.active_state(&s))
                .unwrap_or(SessionState::Running);
            let _ = self.update_session(session_id, |s| {
                if s.state == SessionState::WaitingOnMe
                    && s.waiting_reason == Some(WaitingReason::Approval)
                {
                    s.state = resumed;
                    s.waiting_reason = None;
                    true
                } else {
                    false
                }
            });
        }
    }
}

impl Engine {
    /// The agent has spoken: from now on its conversation must not be silently replaced.
    fn mark_started(&self, session: &mut Session) {
        if !session.agent_started {
            if let Ok(updated) = self.update_session(&session.id, |s| {
                s.agent_started = true;
                true
            }) {
                *session = updated;
            }
        }
    }
}
