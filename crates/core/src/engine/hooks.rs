//! `hook.check` and `hook.event`: policy evaluation, approvals and state transitions driven by
//! the agent's own hooks.

use super::asked::ToolCall;
use super::*;
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};
use switchyard_proto::clock::Moment;
use switchyard_proto::{
    AgentKind, AnsweredFrom, Approval, ApprovalDecision, ApprovalFolder, Capability, HookCheck,
    HookEvent, HookPermission, HookPermissionVerdict, HookVerdict, NoticeKind, PermissionAnswer,
    RuleMode, SessionState, TerminalStatus, WaitingReason,
};
use switchyard_runner::host::{CallToClassify, ClassifiedCall};

/// The longest a hook waits for the owner: an hour less the minute `yard` keeps for itself.
const MAX_HOLD: Duration = Duration::from_secs(3540);
/// A run that has said nothing after this long is probably asking something before any hook runs
/// (Claude's trust dialog, a login, an update notice).
pub(crate) const SILENT_START: Duration = Duration::from_secs(5);

/// Per directly run session: when its run began and whether its first hook event has come.
#[derive(Default)]
pub(crate) struct DirectWatch {
    since: HashMap<String, Instant>,
    spoke: HashSet<String>,
}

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

/// No dialog is on screen for this question and no hook waits for its answer.
fn asked_without_dialog(approval: &Approval) -> bool {
    approval.folder.as_ref().is_some_and(|f| f.no_dialog)
}

/// Claude was started with `blockWritesOutsideWorkingDirectories` (`claude_settings`): so it is
/// without an opened folder.
fn refuses_outside_file_tools(session: &Session) -> bool {
    session.agent == AgentKind::Claude && session.folders_in_agent.is_empty()
}

fn answer(answer: PermissionAnswer, message: Option<String>) -> ApiResult {
    to_value(&HookPermissionVerdict { answer, message })
}

fn block(capability: Capability, reason: impl Into<String>) -> ApiResult {
    to_value(&HookVerdict {
        mode: RuleMode::Block,
        capability,
        reason: reason.into(),
        approval_id: None,
        also: Vec::new(),
        no_dialog: false,
    })
}

impl Engine {
    pub(crate) async fn hook_check(&self, check: HookCheck) -> ApiResult {
        let id = check.session_id.clone();
        let call = ToolCall::new(&check.tool_name, &check.tool_input, check.cwd.as_deref());
        let verdict = self.judge_call(check).await;
        if !verdict.as_ref().is_ok_and(|v| v["mode"] == "allow") {
            self.forget_open_calls(&id, &call);
        }
        verdict
    }

    async fn judge_call(&self, check: HookCheck) -> ApiResult {
        let mut session = self.session(&check.session_id)?;
        self.mark_started(&mut session);
        self.note_hook_event(&session.id, "PreToolUse");
        self.note_has_spoken(&session.id);
        let call = ToolCall::new(&check.tool_name, &check.tool_input, check.cwd.as_deref());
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
        let classified = match self.look_at_call(&session, &check).await {
            Ok(classified) => classified,
            Err(why) => {
                return block(
                    Capability::LocalCommands,
                    format!("this call could not be checked: {why}"),
                )
            }
        };
        let items = &classified.items;
        // Nothing the owner could answer would let it through, whatever the policy says.
        if !super::folders::may_open_folders(&session.host)
            && items.iter().any(|i| i.outside_write.is_some())
        {
            return block(
                Capability::FilesOutsideWorkspace,
                format!(
                    "{}. Write inside the workspace instead.",
                    super::folders::NOT_ON_HOSTS
                ),
            );
        }
        let evaluate = |grants: &[switchyard_policies::Grant]| {
            crate::policy::evaluate(&check, items, &profile, &session.overrides, grants)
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
                    .filter(|a| a.call.as_ref().is_none_or(|c| *c == call))
                    .map(|a| crate::policy::exact_grant(a.capability, &a.detail)),
            );
            let eval = evaluate(&with_armed);
            if eval.verdict.mode == RuleMode::Allow
                && evaluate(&grants).verdict.mode != RuleMode::Allow
            {
                // Use up the grant of every part this call needed, not just the deciding one.
                armed.retain(|a| {
                    !(a.session_id == session.id
                        && a.call.as_ref().is_none_or(|c| *c == call)
                        && items
                            .iter()
                            .any(|i| i.capability == a.capability && i.detail == a.detail))
                });
            }
            eval
        };
        let mut verdict = eval.verdict;
        // The folder an approval could open comes from the policy decision, never from the text of
        // a command, and only when the outside write is all that is asked.
        let may_open = profile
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
            folder.no_dialog = true;
            verdict.mode = RuleMode::Ask;
            verdict.capability = Capability::FilesOutsideWorkspace;
            verdict.no_dialog = true;
        }
        // Allowed once after its hook had stopped waiting: this is that one call.
        if verdict.mode == RuleMode::Ask
            && !verdict.no_dialog
            && self.take_ticket_for(&session.id, &call)
        {
            verdict.mode = RuleMode::Allow;
        }
        if verdict.mode == RuleMode::Ask {
            let mut existing = None;
            if let Some(folder) = &folder {
                // Every file in the folder is the same question, and no hook waits for its answer.
                existing = mine.iter().find(|a| {
                    a.decision.is_none()
                        && asked_without_dialog(a)
                        && a.folder.as_ref().is_some_and(|f| f.path == folder.path)
                });
            } else {
                let shown_alike = mine.iter().filter(|a| {
                    a.decision.is_none()
                        && a.capability == verdict.capability
                        && a.detail == eval.detail
                });
                // What is shown may be cut: only the very same call shares an approval, and only
                // while no hook waits for it. One from before a Core restart cannot be compared,
                // and whoever waited for it is gone.
                for a in shown_alike {
                    if self.asked_for(&a.id, &call).is_none() {
                        self.settle(&a.id, ApprovalDecision::Deny, None);
                    } else if self.asked_already(&a.id, &call) {
                        existing = Some(a);
                    }
                }
            }
            let approval = match existing {
                Some(a) => a.clone(),
                None => {
                    let folder = match (folder, &eval.outside_write) {
                        (None, Some(path)) if may_open => {
                            let folder = self.folder_for_write(&session, path).await;
                            // The hook can let one file through, the sandbox around a command
                            // cannot. Only Claude's file tools work outside of it.
                            let sandboxed = session.agent != AgentKind::Claude
                                || !crate::policy::is_file_tool(&check.tool_name);
                            folder.map(|folder| ApprovalFolder {
                                only_whole_folder: sandboxed,
                                ..folder
                            })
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
                    self.note_asked(&approval, call.clone());
                    self.store.upsert_approval(&approval).map_err(store_err)?;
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
        if verdict.mode == RuleMode::Allow
            && session.agent == AgentKind::Claude
            && classified.writes_only_in_opened
        {
            self.note_open_call(&session.id, call);
        }
        if check.tool_name == "AskUserQuestion" && verdict.mode != RuleMode::Block {
            if let Ok(fresh) = self.session(&session.id) {
                self.set_waiting(&fresh, WaitingReason::Question, None);
            }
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
        let mut session = self.session(&event.session_id)?;
        // A CLI that started and was given nothing to do has no conversation to lose yet.
        if !matches!(event.event.as_str(), "SessionStart" | "SessionEnd") {
            self.mark_started(&mut session);
        }
        let turn_was_over = self.turn_is_over(&session.id);
        if event.event == "UserPromptSubmit" && turn_was_over {
            // What an earlier turn asked and nobody answered: its call is not made any more. (A
            // message sent during a turn is queued, and what that turn asked stays open.)
            self.resolve_pending(&session.id, ApprovalDecision::Deny);
            self.forget_asked(&session.id);
            let prompt = event.payload.get("prompt").and_then(|p| p.as_str());
            if let Some(reason) = self
                .hold_prompt_for_closing(&session, prompt.map(str::to_string))
                .await
            {
                return Ok(json!({ "block": reason }));
            }
        }
        self.last_events
            .lock()
            .unwrap()
            .insert(session.id.clone(), event.event.clone());
        self.note_hook_event(&session.id, &event.event);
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
        self.apply_event(&session, &event).await;
        empty()
    }

    /// The whole state table of a directly run agent (docs/direct-terminal.md, section 3): what
    /// Core shows follows from the hook events and from nothing on a screen.
    pub(crate) async fn apply_event(&self, session: &Session, event: &HookEvent) {
        let id = session.id.as_str();
        self.note_has_spoken(id);
        let now = self.now();
        let _ = self.update_session(id, |s| {
            s.last_event_at = Some(now);
            true
        });
        let text = |key: &str| {
            event
                .payload
                .get(key)
                .and_then(|v| v.as_str())
                .filter(|v| !v.trim().is_empty())
                .map(str::to_string)
        };
        match event.event.as_str() {
            "SessionStart" => {
                if let Some(conversation) = text("session_id") {
                    let _ = self.update_session(id, |s| {
                        if s.conversation_id.is_none() {
                            s.conversation_id = Some(conversation);
                            true
                        } else {
                            false
                        }
                    });
                }
                // It says that the CLI is up, not that it works: what else the session waits for
                // (Continue after an interruption, the owner's next message) stays.
                self.leave_waiting(id, &[WaitingReason::Terminal]);
                let nothing_to_do = self.turn_is_over(id)
                    && self
                        .session(id)
                        .is_ok_and(|s| s.state == SessionState::Running);
                if nothing_to_do {
                    if let Ok(fresh) = self.session(id) {
                        self.set_waiting(&fresh, WaitingReason::Question, None);
                    }
                }
            }
            "UserPromptSubmit" | "PostToolUseFailure" => self.mark_working(id),
            "PostToolUse" => {
                self.resolve_after_tool(session, &event.payload);
                self.mark_working(id);
            }
            "Stop" => {
                if let Some(message) = text("last_assistant_message") {
                    let _ = self.update_session(id, |s| {
                        s.last_message = Some(message);
                        true
                    });
                }
                // The turn is over: nothing Claude asked is still open (a Codex call that was
                // denied "ask again later" keeps its approval for the retry), and hosts opened
                // for one call close again.
                if session.agent == AgentKind::Claude {
                    self.resolve_dialogs(id, ApprovalDecision::Deny);
                }
                let unused = self.forget_asked(id);
                if session.agent == AgentKind::Codex && !unused.is_empty() {
                    // Allowed after the agent was told to ask later, and it did not ask again.
                    self.tell_granted(session, unused, None);
                }
                self.close_spent_hosts_later(session);
                if session.state == SessionState::Planning {
                    self.plan_ready(id, Some(&event.payload)).await;
                } else {
                    self.mark_idle(id, "waiting for you");
                }
            }
            "Interrupt" => {
                self.resolve_pending(id, ApprovalDecision::Deny);
                self.forget_asked(id);
                self.mark_idle(id, "interrupted");
            }
            "StopFailure" => {
                let error = [text("error"), text("error_details")]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join(": ");
                let shown = if error.is_empty() {
                    "the turn ended with an error".to_string()
                } else {
                    format!("The turn ended with an error: {error}")
                };
                self.resolve_pending(id, ApprovalDecision::Deny);
                self.forget_asked(id);
                let message = shown.clone();
                let _ = self.update_session(id, |s| {
                    s.last_message = Some(message);
                    true
                });
                self.mark_idle(id, &shown);
            }
            "Notification" => {
                let kind = text("notification_type").unwrap_or_default();
                if matches!(kind.as_str(), "permission_prompt" | "elicitation_dialog")
                    && self.pending_for(id).is_empty()
                {
                    if let Ok(fresh) = self.session(id) {
                        if fresh.state == SessionState::Running {
                            self.set_waiting(&fresh, WaitingReason::Terminal, None);
                        }
                    }
                }
            }
            // The run's end is reported by `yard run`; this is only extra.
            _ => {}
        }
    }

    /// The agent is at work: whatever the owner was asked is answered (or never was a question).
    fn mark_working(&self, id: &str) {
        let mut answered = vec![
            WaitingReason::Question,
            WaitingReason::Terminal,
            WaitingReason::Interrupted,
        ];
        if self.pending_for(id).is_empty() {
            answered.push(WaitingReason::Approval);
        }
        self.leave_waiting(id, &answered);
    }

    fn leave_waiting(&self, id: &str, reasons: &[WaitingReason]) {
        let Ok(session) = self.session(id) else {
            return;
        };
        let resumed = self.active_state(&session);
        let _ = self.update_session(id, |s| {
            let leaves = s.state == SessionState::WaitingOnMe
                && s.waiting_reason.is_some_and(|r| reasons.contains(&r));
            if leaves {
                s.state = resumed;
                s.waiting_reason = None;
            }
            leaves
        });
    }

    /// The agent waits for the owner's next message. A plan or missing credentials keep their
    /// own reason: they wait for something else.
    fn mark_idle(&self, id: &str, text: &str) {
        let Ok(seen) = self.session(id) else { return };
        if matches!(
            (seen.state, seen.waiting_reason),
            (
                SessionState::WaitingOnMe,
                Some(WaitingReason::PlanReady | WaitingReason::CredentialsUnavailable)
            )
        ) || self.pending_for(id).iter().any(asked_without_dialog)
            || !matches!(
                seen.state,
                SessionState::Running | SessionState::WaitingOnMe | SessionState::Planning
            )
        {
            return;
        }
        self.set_waiting(
            &seen,
            WaitingReason::Question,
            Some((NoticeKind::AgentFinished, text)),
        );
    }

    /// A hook that waits for the owner's answer to a pending approval: `yard hook permission`
    /// (Claude's `PermissionRequest`) and a Codex `PreToolUse` check that gave `approval_id`.
    ///
    /// Only an approval for this very call is answered here (`asked.rs`), and "Allow once" allows
    /// one waiting hook. A dialog with no approval of Core's behind it is the terminal's (the
    /// state says so). Answers `allow` for an owner's decision only, or at once for a call that
    /// `hook.check` has just allowed and that writes only in opened folders; and `deny` when the
    /// session is gone.
    pub(crate) async fn hook_permission(&self, p: HookPermission) -> ApiResult {
        use super::asked::NoClaim;
        let session = self.session(&p.session_id)?;
        self.mark_started(&mut session.clone());
        let limit = Duration::from_secs(u64::from(p.wait_seconds.unwrap_or(3540))).min(MAX_HOLD);
        let started = Moment::now();
        let named = p.approval_id.is_some();
        let launch = self.launch_number(&session.id);
        let call = ToolCall::new(&p.tool_name, &p.tool_input, p.cwd.as_deref());
        if !named
            && live(session.state)
            && self.take_open_call(&session.id, &call)
            && self.writes_only_in_opened(&session, &p).await?
        {
            return answer(PermissionAnswer::Allow, None);
        }
        let ask_again = || {
            answer(
                PermissionAnswer::Deny,
                Some(
                    "this approval is not for this call any more; make the call again to ask"
                        .into(),
                ),
            )
        };
        let claim = match self.claim_answer(&session.id, p.approval_id.as_deref(), &call) {
            Ok(claim) => claim,
            Err(NoClaim::NotAsked | NoClaim::Taken) if named => return ask_again(),
            Err(_) => {
                if let Ok(fresh) = self.session(&session.id) {
                    if fresh.state == SessionState::Running {
                        self.set_waiting(&fresh, WaitingReason::Terminal, None);
                    }
                }
                return answer(PermissionAnswer::Undecided, None);
            }
        };
        loop {
            // The limit first: an answer nobody waits for any more must not be used up here.
            if started.left(limit).is_zero() {
                return answer(PermissionAnswer::Undecided, None);
            }
            let decided = self
                .store
                .get_approval(&claim.approval_id)
                .map_err(store_err)?
                .filter(|a| a.decision.is_some());
            if let Some(decided) = decided {
                return match decided.decision {
                    Some(ApprovalDecision::Deny) | None => {
                        answer(PermissionAnswer::Deny, decided.note)
                    }
                    Some(_) if super::approvals::answered_by_restart(&decided) => answer(
                        PermissionAnswer::Deny,
                        Some(super::approvals::APPROVED_RESTART.into()),
                    ),
                    Some(_) if self.restarts_since(&session.id, launch) => answer(
                        PermissionAnswer::Deny,
                        Some(super::approvals::APPROVED_RESTART.into()),
                    ),
                    Some(ApprovalDecision::Once) if !self.take_ticket(&claim.approval_id) => {
                        // Used already, or answered in the terminal, where the call has run.
                        if named {
                            ask_again()
                        } else {
                            answer(PermissionAnswer::Undecided, None)
                        }
                    }
                    Some(_) => answer(PermissionAnswer::Allow, None),
                };
            }
            match self.session(&session.id) {
                Ok(s) if live(s.state) => {}
                _ => {
                    return answer(
                        PermissionAnswer::Deny,
                        Some("this session is not running".into()),
                    )
                }
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    /// What a call needs and where it writes. Paths, links and opened folders are looked at on the
    /// agent's own computer, at every check; what it cannot say is never replaced by what this one
    /// shows.
    async fn look_at_call(
        &self,
        session: &Session,
        check: &HookCheck,
    ) -> Result<ClassifiedCall, String> {
        // The push URL recorded at creation, never what the agent may have written to `.git`.
        let (dir, id) = (self.cfg.data_dir.clone(), session.id.clone());
        let origin_url = tokio::task::spawn_blocking(move || super::gitrec::origin_url(&dir, &id))
            .await
            .ok()
            .flatten();
        let call = CallToClassify {
            check: check.clone(),
            workspace: session.path.clone().into(),
            branch: session.branch.clone(),
            profile: self.profile(&session.policy).map_err(|e| e.message)?,
            origin_url,
            folders: super::sessions::stored_folders(session),
        };
        let ws = self.workspace(&session.host).map_err(|e| e.message)?;
        ws.classify_call(call).await.map_err(|e| e.0)
    }

    /// Does the call write nothing but what lies, at this moment, in folders opened for the session?
    async fn writes_only_in_opened(
        &self,
        session: &Session,
        p: &HookPermission,
    ) -> Result<bool, RpcError> {
        if session.extra_folders.is_empty() {
            return Ok(false);
        }
        let check = HookCheck {
            session_id: p.session_id.clone(),
            tool_name: p.tool_name.clone(),
            tool_input: p.tool_input.clone(),
            cwd: p.cwd.clone(),
        };
        // Not known is not yes: the question then goes to the owner.
        let looked = self.look_at_call(session, &check).await;
        Ok(looked.is_ok_and(|call| call.writes_only_in_opened))
    }

    /// A run began (`runs.started`): the 5 s without a `SessionStart` count from now.
    pub fn note_run_started(&self, session_id: &str) {
        let mut watch = self.direct_watch.lock().unwrap();
        watch.since.insert(session_id.to_string(), Instant::now());
        watch.spoke.remove(session_id);
    }

    pub(crate) fn forget_watch(&self, session_id: &str) {
        let mut watch = self.direct_watch.lock().unwrap();
        watch.since.remove(session_id);
        watch.spoke.remove(session_id);
    }

    pub(crate) fn note_has_spoken(&self, session_id: &str) {
        let mut watch = self.direct_watch.lock().unwrap();
        watch.spoke.insert(session_id.to_string());
    }

    /// One look of the monitor at a directly run session: a run that is alive and has not said
    /// `SessionStart` within 5 s is asking something in the terminal.
    pub(crate) fn watch_direct(&self, session: &Session) {
        let silent = {
            let mut watch = self.direct_watch.lock().unwrap();
            if !matches!(
                session.terminal,
                TerminalStatus::Live | TerminalStatus::Elsewhere
            ) {
                watch.since.remove(&session.id);
                watch.spoke.remove(&session.id);
                return;
            }
            let Some(since) = watch.since.get(&session.id) else {
                return;
            };
            !watch.spoke.contains(&session.id) && since.elapsed() >= SILENT_START
        };
        if silent
            && matches!(
                session.state,
                SessionState::Running | SessionState::Planning
            )
        {
            self.set_waiting(session, WaitingReason::Terminal, None);
        }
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
            cwd: payload
                .get("cwd")
                .and_then(|v| v.as_str())
                .map(str::to_string),
        };
        let call = ToolCall::new(&check.tool_name, &check.tool_input, check.cwd.as_deref());
        self.take_open_call(&session.id, &call);
        let ran = crate::policy::fallback_detail(&check);
        for approval in self.pending_for(&session.id) {
            if self
                .asked_for(&approval.id, &call)
                .unwrap_or_else(|| approval.detail == ran)
            {
                self.settle(&approval.id, ApprovalDecision::Once, None);
                break;
            }
        }
        self.reset_state_if_idle(&session.id);
    }

    pub(crate) fn resolve_pending(&self, session_id: &str, decision: ApprovalDecision) {
        for approval in self.pending_for(session_id) {
            self.settle(&approval.id, decision, None);
        }
        self.reset_state_if_idle(session_id);
    }

    /// The agent is started again: its calls end unanswered, which the hooks that wait must not
    /// take for a refusal by the owner.
    pub(crate) fn close_pending_for_restart(&self, session_id: &str) {
        for approval in self.pending_for(session_id) {
            let why = super::approvals::UNANSWERED_RESTART;
            self.settle(&approval.id, ApprovalDecision::Deny, Some(why));
        }
        self.reset_state_if_idle(session_id);
    }

    /// Like `resolve_pending`, for the approvals Claude shows a dialog for. One it shows none for
    /// waits for the owner's answer in Switchyard, also after the turn has ended.
    fn resolve_dialogs(&self, session_id: &str, decision: ApprovalDecision) {
        for approval in self.pending_for(session_id) {
            if !asked_without_dialog(&approval) {
                self.settle(&approval.id, decision, None);
            }
        }
        self.reset_state_if_idle(session_id);
    }

    /// Records a decision made in the agent's own prompt.
    fn settle(&self, approval_id: &str, decision: ApprovalDecision, note: Option<&str>) {
        if let Ok(done) = self.store.decide_approval(
            approval_id,
            decision,
            AnsweredFrom::Terminal,
            note,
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
            let over = self.turn_is_over(session_id);
            let _ = self.update_session(session_id, |s| {
                if s.state == SessionState::WaitingOnMe
                    && s.waiting_reason == Some(WaitingReason::Approval)
                {
                    // the agent was told to stop and wait for this answer
                    if over {
                        s.waiting_reason = Some(WaitingReason::Question);
                    } else {
                        s.state = resumed;
                        s.waiting_reason = None;
                    }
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
