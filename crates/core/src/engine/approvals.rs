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
        // Claude shows no dialog for this one, and could not write the one file if it were allowed.
        let in_words = super::hooks::only_whole_folder(&approval);
        if in_words && d.decision != ApprovalDecision::Deny && !d.open_folder {
            return Err(invalid(
                "this tool cannot be allowed one file: open the folder or deny",
            ));
        }
        // Opening a folder is its own decision, and only ever for what Core offered with the
        // approval: the folder is never taken from the request.
        let folder_to_open = self.folder_to_open(&session, &approval, &d).await?;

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
        // The folder joins the session before anything is recorded: the agent's sandbox is
        // widened by the restart below, and the next hook check sees it at once. A decision
        // that then fails to be recorded takes it back.
        let opened_now = match &folder_to_open {
            Some(path) => self.add_extra_folder(&session.id, path)?,
            None => false,
        };
        // An open_folder decision never answers the dialog on screen: it is gone, or about to
        // be (another decision for this folder restarts the agent).
        let restart_running = self.opening_folder.lock().unwrap().contains(&session.id)
            || self.resuming.lock().unwrap().contains(&session.id);
        // A folder that is already open in the running agent's sandbox needs no restart: for
        // Claude the dialog on screen is answered like any other.
        let open_in_agent = folder_to_open.as_ref().is_some_and(|p| {
            !opened_now
                && self.session(&session.id).is_ok_and(|s| {
                    s.folders_in_agent
                        .contains(&p.to_string_lossy().into_owned())
                })
        });
        let restart_flow = codex
            || in_words
            || opens_hosts
            || (folder_to_open.is_some() && (restart_running || !open_in_agent));

        // Only the newest pending approval can be the prompt on screen. Older ones are stale
        // (the agent has moved on) and are only recorded.
        let pending = self.pending_for(&session.id);
        let newest = pending
            .iter()
            .rfind(|a| !super::hooks::only_whole_folder(a))
            .map(|a| a.id.clone());
        let answer_on_screen = !restart_flow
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

        let decided = match self.store.decide_approval(
            &approval.id,
            d.decision,
            d.answered_from,
            d.note.as_deref(),
            self.now(),
        ) {
            Ok(decided) => decided,
            Err(e) => {
                if let (true, Some(path)) = (opened_now, &folder_to_open) {
                    self.remove_extra_folder(&session.id, path);
                }
                return Err(store_err(e));
            }
        };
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

        if opened_now {
            self.opening_folder
                .lock()
                .unwrap()
                .insert(session.id.clone());
        }
        if restart_flow {
            // The restart and the retry nudge take a while; the owner's answer does not wait.
            if let Some(engine) = self.me.upgrade() {
                let (ws, session, approval, d) =
                    (ws.clone(), session.clone(), approval.clone(), d.clone());
                let folder = folder_to_open.clone().map(|p| (p, opened_now));
                tokio::spawn(async move {
                    engine
                        .after_codex_decision(&ws, &session, &approval, &d, folder)
                        .await;
                });
            }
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

    /// The folder this decision opens, checked again now (the computer may have changed since
    /// the approval was asked): `None` for every decision that does not open one.
    async fn folder_to_open(
        &self,
        session: &Session,
        approval: &Approval,
        d: &DecideApproval,
    ) -> Result<Option<std::path::PathBuf>, RpcError> {
        if !d.open_folder {
            return Ok(None);
        }
        if d.decision != ApprovalDecision::Session {
            return Err(invalid(
                "open_folder goes with the decision \"session\" only",
            ));
        }
        let Some(folder) = &approval.folder else {
            return Err(invalid("this approval has no folder to open"));
        };
        if !matches!(
            session.state,
            SessionState::Planning | SessionState::Running | SessionState::WaitingOnMe
        ) {
            return Err(conflict("the session is not running"));
        }
        if self.plan_gated(session) {
            return Err(conflict("approve the plan before a folder is opened"));
        }
        let real = self
            .check_folder(
                &session.id,
                &folder.path,
                &super::folders::PlannedWorkspace::default(),
            )
            .await
            .map_err(invalid)?;
        // what the owner was shown must be what is opened: a folder that has become a link since
        // the approval was asked leads somewhere else now
        if real.to_string_lossy().to_lowercase() != folder.path.to_lowercase() {
            return Err(conflict(format!(
                "the folder {} now leads to {}; it was not opened",
                folder.path,
                real.display()
            )));
        }
        Ok(Some(real))
    }

    /// Adds `path` to the session's folders; true when it was not there before.
    fn add_extra_folder(&self, id: &str, path: &std::path::Path) -> Result<bool, RpcError> {
        let text = path.to_string_lossy().into_owned();
        let mut added = false;
        self.update_session(id, |s| {
            if s.extra_folders.contains(&text) {
                return false;
            }
            s.extra_folders.push(text.clone());
            s.extra_folder_git
                .insert(text.clone(), super::folders::git_record(path));
            added = true;
            true
        })?;
        Ok(added)
    }

    fn remove_extra_folder(&self, id: &str, path: &std::path::Path) {
        let text = path.to_string_lossy().into_owned();
        let _ = self.update_session(id, |s| {
            let before = s.extra_folders.len();
            s.extra_folders.retain(|f| *f != text);
            s.extra_folder_git.remove(&text);
            s.extra_folders.len() != before
        });
    }

    /// Codex was denied with "wait and retry": arm the exact call so its retry passes (a `once`
    /// grant is used up by that one retry), then tell the agent to go ahead.
    async fn after_codex_decision(
        &self,
        ws: &Workspace,
        session: &Session,
        approval: &Approval,
        d: &DecideApproval,
        folder: Option<(std::path::PathBuf, bool)>,
    ) {
        use ApprovalDecision::*;
        let newly_opened = folder.as_ref().is_some_and(|(_, newly)| *newly);
        let opened_folder = folder.map(|(path, _)| path);
        if d.open_folder && !newly_opened {
            // The folder is open already. A restart that is under way tells the agent. Without
            // one, the agent is told here, after a restart if its sandbox does not hold the
            // folder yet (Core stopped before the restart that was meant to follow).
            if self.opening_folder.lock().unwrap().contains(&session.id)
                || self.resuming.lock().unwrap().contains(&session.id)
            {
                return;
            }
            let held = opened_folder.as_ref().is_some_and(|p| {
                self.session(&session.id).is_ok_and(|s| {
                    s.folders_in_agent
                        .contains(&p.to_string_lossy().into_owned())
                })
            });
            if !held {
                self.restart_with_resume(&session.id).await;
            }
        }
        // Codex's own network proxy refuses a host that is not in its profile, whatever the hook
        // said: open exactly the approved host(s) first.
        self.open_approved_hosts(ws, session, approval, d.decision)
            .await;
        // A folder the owner just opened is in the agent's sandbox only after a restart with its
        // conversation.
        if newly_opened {
            self.restart_with_resume(&session.id).await;
            self.opening_folder.lock().unwrap().remove(&session.id);
        }
        let text = if d.decision == Deny {
            let note = d.note.as_deref().filter(|n| !n.trim().is_empty());
            format!(
                "The approval was denied.{}",
                note.map(|n| format!(" Reason: {n}")).unwrap_or_default()
            )
        } else {
            if d.decision == Once {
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
            match &opened_folder {
                // the path is the one Core resolved, never text from the agent; a name with a
                // line break would become a second message
                Some(path) if !path.to_string_lossy().chars().any(char::is_control) => format!(
                    "The approval was granted: {} is now open for writing in this session. Retry the same call now.",
                    path.display()
                ),
                _ => "The approval was granted. Retry the same call now.".to_string(),
            }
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
