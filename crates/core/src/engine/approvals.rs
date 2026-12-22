//! `approvals.list` and `approvals.decide` (docs/api.md, "Answering an approval").

use super::*;
use crate::call::ApprovalsListParams;
use switchyard_proto::{Approval, ApprovalDecision, DecideApproval};
use switchyard_runner::host::CheckedFolder;

const GRANTED: &str = "The approval was granted.";

/// Goes with every message after a restart: the restart ends all calls that wait, not only the
/// approved one.
pub(crate) const RETRY: &str = "Retry the same call now. Any other call that waited for an \
                                approval was ended by the restart, not refused: make it again too.";
/// What a hook that waits is told when its call was approved and the agent is started again.
pub(crate) const APPROVED_RESTART: &str =
    "The owner approved this call; it was not refused. It has not run yet, because the agent is \
     started again first. Make the same call again after that.";
/// The same for a call that nobody had answered.
pub(crate) const UNANSWERED_RESTART: &str =
    "This call was not refused: the agent is started again before the owner has answered. Make \
     the same call again after that.";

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
        // The one file could not be written if it were allowed.
        let only_whole_folder = approval
            .folder
            .as_ref()
            .is_some_and(|f| f.only_whole_folder);
        if only_whole_folder && d.decision != ApprovalDecision::Deny && !d.open_folder {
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
        // Approving a network host means opening it in the agent's own sandbox, which only a
        // restart with the changed profile does. Every other answer reaches the agent through its
        // own hook, which waits for the decision recorded below.
        let opens_hosts = d.decision != ApprovalDecision::Deny
            && !super::nethosts::approved_hosts(&approval).is_empty();
        // The folder joins the session before anything is recorded: the next hook check sees it at
        // once, and the restart below puts it into the agent's sandbox. A decision that then fails
        // to be recorded takes it back.
        let opened_now = match &folder_to_open {
            Some(folder) => self.add_extra_folder(&session.id, folder)?,
            None => false,
        };
        // A folder that was open already needs no restart if the agent was started with it, or if
        // the restart that brings it is still to come (that one also tells the agent to go on).
        let folder_to_open = folder_to_open.map(|folder| folder.path);
        let opening = folder_to_open
            .as_ref()
            .map(|path| (session.id.clone(), path.clone()));
        let restart_is_coming = opening
            .as_ref()
            .is_some_and(|o| !opened_now && self.opening_folder.lock().unwrap().contains(o));
        let opens_folder = folder_to_open
            .as_ref()
            .is_some_and(|path| !restart_is_coming && !self.folder_in_agent(&session.id, path));

        // No hook waits any longer and the turn is over: the agent was told to ask again later.
        let late = d.decision != ApprovalDecision::Deny
            && !self.hook_waits_for(&approval.id)
            && self.turn_is_over(&session.id)
            && !restart_is_coming;
        // "Allow once" is one ticket: for the hook that waits, else for the same call made again.
        let ticket = d.decision == ApprovalDecision::Once && !opens_hosts && !late;
        // Before the decision can be seen: the hook that waits for it must not let the call run in
        // the sandbox that lacks the folder.
        if let (true, Some(opening)) = (opens_folder, &opening) {
            self.opening_folder.lock().unwrap().insert(opening.clone());
        }
        let decided = match self.decide_with_ticket(&approval.id, ticket, || {
            self.store.decide_approval(
                &approval.id,
                d.decision,
                d.answered_from,
                d.note.as_deref(),
                self.now(),
            )
        }) {
            Ok(decided) => decided,
            Err(e) => {
                if let (true, Some(opening)) = (opens_folder, &opening) {
                    self.opening_folder.lock().unwrap().remove(opening);
                }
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

        if opens_hosts || opens_folder || late {
            self.tell_granted(&session, vec![decided.clone()], folder_to_open);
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
    ) -> Result<Option<CheckedFolder>, RpcError> {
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
        let found = self.check_folder(&session.host, &folder.path).await?;
        // what the owner was shown must be what is opened: a folder that has become a link since
        // the approval was asked leads somewhere else now
        if !found.is_that_place {
            return Err(conflict(format!(
                "the folder {} now leads to {}; it was not opened",
                folder.path,
                found.path.display()
            )));
        }
        Ok(Some(found))
    }

    /// Adds the folder to the session's; true when it was not there before.
    fn add_extra_folder(&self, id: &str, folder: &CheckedFolder) -> Result<bool, RpcError> {
        let text = folder.path.to_string_lossy().into_owned();
        let mut added = false;
        self.update_session(id, |s| {
            if s.extra_folders.contains(&text) {
                return false;
            }
            s.extra_folders.push(text.clone());
            s.extra_folder_git.insert(text.clone(), folder.git.clone());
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

    /// Was the running agent started with this folder in its sandbox?
    fn folder_in_agent(&self, id: &str, path: &std::path::Path) -> bool {
        self.session(id).is_ok_and(|s| {
            s.folders_in_agent
                .contains(&path.to_string_lossy().into_owned())
        })
    }

    /// Is the agent being started again, or was it since launch number `launch`? What was approved
    /// meanwhile then runs after it: a call let through now would be cut off, and made a second
    /// time.
    pub(crate) fn restarts_since(&self, id: &str, launch: u64) -> bool {
        // In this order: a folder is taken off the list only once the run is marked.
        self.opening_folder
            .lock()
            .unwrap()
            .iter()
            .any(|(s, _)| s == id)
            || self.run_is_restarting(id)
            || self.launch_number(id) != launch
    }

    /// Restarts a directly run agent to make approved calls that no hook waits for: the host or
    /// the folder has to be opened in its sandbox first, or it has ended its turn since it asked.
    pub(crate) fn tell_granted(
        &self,
        session: &Session,
        approvals: Vec<Approval>,
        folder: Option<std::path::PathBuf>,
    ) {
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
            // The path is the one Core resolved, never text from the agent; a name with a line
            // break would become a second message.
            let told = match &folder {
                Some(path) if !path.to_string_lossy().chars().any(char::is_control) => format!(
                    "The approval was granted: {} is now open for writing in this session. {RETRY}",
                    path.display()
                ),
                _ => format!("{GRANTED} {RETRY}"),
            };
            engine.restart_run(&session.id, Some(told)).await;
            if let Some(path) = folder {
                let opened = (session.id.clone(), path);
                engine.opening_folder.lock().unwrap().remove(&opened);
            }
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
