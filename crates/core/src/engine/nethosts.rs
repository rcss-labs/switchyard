//! Hosts the owner approved for a Codex session.
//!
//! Codex's own network proxy answers 403 for a host that is not in its profile, so approving a
//! network command in the hook is not enough: the host has to be in the profile Codex was
//! started with. Core adds exactly that host to the session's profile and restarts Codex with its
//! conversation. `once` hosts are closed again when the retried call is used up; `session` hosts
//! stay until the session ends; `always` hosts join the policy's own allowlist.

use super::runs::RunLiveness;
use super::*;
use serde::{Deserialize, Serialize};
use switchyard_proto::{Approval, ApprovalDecision, Capability, NoticeKind};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct NetHost {
    pub host: String,
    /// Closed again once its approved call has been used up.
    pub once: bool,
}

/// Every host an approval would open: the hosts the policy decision carried for its own part and
/// each `also` part. Never parsed out of the text of a command.
pub(crate) fn approved_hosts(approval: &Approval) -> Vec<String> {
    std::iter::once((approval.capability, approval.host.as_ref()))
        .chain(
            approval
                .also
                .iter()
                .map(|g| (g.capability, g.host.as_ref())),
        )
        .filter(|(c, _)| *c == Capability::NetworkOutsideAllowlist)
        .filter_map(|(_, h)| h.cloned())
        .collect()
}

/// What the owner is told an approval opens, for network approvals.
pub(crate) fn warning_for(
    capability: Capability,
    host: Option<&str>,
    detail: &str,
) -> Option<String> {
    if capability != Capability::NetworkOutsideAllowlist {
        return None;
    }
    let Some(host) = host else {
        // A fetch made by the agent itself (WebFetch) is not in the sandbox: only this call.
        return detail
            .starts_with("web fetch")
            .then(|| "Approving allows only this fetch. Nothing else is opened.".to_string());
    };
    Some(format!(
        "Approving opens {host} in the agent's whole sandbox, not only for this command: any \
         command or script it runs can reach it (once: until its turn ends; session: until the \
         session ends). The agent is restarted with its conversation."
    ))
}

/// Between two looks at whether a spent host can be closed.
const SPENT_HOST_LOOK: std::time::Duration = std::time::Duration::from_secs(5);

fn only_in_first(current: &[NetHost], keep: &[NetHost]) -> Vec<String> {
    current
        .iter()
        .filter(|h| !keep.contains(h))
        .map(|h| h.host.clone())
        .collect()
}

impl Engine {
    async fn net_hosts_file(&self, session: &Session, ws: &Workspace) -> Option<String> {
        let private = self.private_dir(session, ws).await.ok()?;
        Some(format!("{private}/net-hosts.json"))
    }

    pub(crate) async fn net_hosts(&self, session: &Session, ws: &Workspace) -> Vec<NetHost> {
        let Some(path) = self.net_hosts_file(session, ws).await else {
            return Vec::new();
        };
        match ws.read_file(&path).await {
            Ok(Some(text)) => serde_json::from_str(&text).unwrap_or_default(),
            _ => Vec::new(),
        }
    }

    pub(crate) async fn save_net_hosts(
        &self,
        session: &Session,
        ws: &Workspace,
        hosts: &[NetHost],
    ) -> Result<(), String> {
        let path = self
            .net_hosts_file(session, ws)
            .await
            .ok_or("no private directory")?;
        let text = serde_json::to_string(hosts).map_err(|e| e.to_string())?;
        ws.write_file(&path, &text, 0o600).await.map_err(|e| e.0)
    }

    /// Opens the approved hosts of an approval in the session's profile and, for an agent in tmux,
    /// restarts it with its conversation (the caller restarts a directly run one, see
    /// `after_host_approval`). `Always` adds them to the policy's allowlist instead of the session's list.
    pub(crate) async fn open_approved_hosts(
        &self,
        ws: &Workspace,
        session: &Session,
        approval: &Approval,
        decision: ApprovalDecision,
    ) {
        let hosts = approved_hosts(approval);
        if hosts.is_empty() || decision == ApprovalDecision::Deny {
            return;
        }
        if decision == ApprovalDecision::Always {
            if let Ok(mut profile) = self.profile(&session.policy) {
                for h in &hosts {
                    if !profile.network_allowlist.contains(h) {
                        profile.network_allowlist.push(h.clone());
                    }
                }
                let _ = self.store.upsert_policy_profile(&profile);
            }
        } else {
            let mut current = self.net_hosts(session, ws).await;
            for h in &hosts {
                let once = decision == ApprovalDecision::Once;
                match current.iter_mut().find(|x| &x.host == h) {
                    // a longer-lived approval is never shortened by a later `once`
                    Some(existing) => existing.once = existing.once && once,
                    None => current.push(NetHost {
                        host: h.clone(),
                        once,
                    }),
                }
            }
            if self.save_net_hosts(session, ws, &current).await.is_err() {
                return;
            }
        }
        if !self.direct() {
            let _ = self.restart_with_resume(&session.id).await;
        }
    }

    /// A `once` host lives for one approved call. Any resume that is not the deliberate restart of
    /// an approval or of a closing (a reboot, a crash, a retry) drops them: the approval is gone
    /// with the turn it was for.
    pub(crate) async fn drop_once_hosts(&self, session: &Session) {
        if self.keeping_once.lock().unwrap().contains(&session.id) {
            return;
        }
        let Ok(ws) = self.workspace(&session.host) else {
            return;
        };
        self.armed
            .lock()
            .unwrap()
            .retain(|a| a.session_id != session.id);
        let current = self.net_hosts(session, &ws).await;
        let keep: Vec<NetHost> = current.iter().filter(|h| !h.once).cloned().collect();
        if keep.len() != current.len() {
            let _ = self.save_net_hosts(session, &ws, &keep).await;
        }
    }

    /// Closes the session's once-hosts when the approved call has expired, even if the agent
    /// never retries and no turn ends: waits for the expiry, then keeps trying (the agent may be
    /// busy) until none is left open or the session is over.
    pub(crate) fn watch_once_hosts(&self, session: &Session) {
        let Some(engine) = self.me.upgrade() else {
            return;
        };
        if !self.watching.lock().unwrap().insert(session.id.clone()) {
            return;
        }
        let id = session.id.clone();
        tokio::spawn(async move {
            tokio::time::sleep(engine.cfg.once_retry_ttl + std::time::Duration::from_millis(500))
                .await;
            loop {
                let Ok(session) = engine.session(&id) else {
                    break;
                };
                let Ok(ws) = engine.workspace(&session.host) else {
                    break;
                };
                if !matches!(
                    session.state,
                    SessionState::Planning | SessionState::Running | SessionState::WaitingOnMe
                ) {
                    break;
                }
                let (current, keep) = engine.spent_hosts(&session, &ws).await;
                if !current.iter().any(|h| h.once) {
                    break;
                }
                if engine.direct() {
                    if keep.len() != current.len() && engine.turn_is_over(&id) {
                        engine.refuse_spent_hosts(&session).await;
                        // Never under the owner's hands: what they typed and did not send would
                        // be lost. With their next message at the latest it is closed.
                        // An agent that does not run closes it at its next start.
                        let live = matches!(engine.run_liveness(&id), RunLiveness::Live { .. });
                        if live
                            && !engine.may_be_on_screen(&id)
                            && engine.pending_for(&id).is_empty()
                        {
                            engine.restart_run(&id, None).await;
                        }
                    }
                    tokio::time::sleep(engine.cfg.once_retry_ttl.min(SPENT_HOST_LOOK)).await;
                    continue;
                }
                if keep.len() != current.len() {
                    engine.close_spent_hosts(&session).await;
                }
                tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            }
            engine.watching.lock().unwrap().remove(&id);
        });
    }

    /// Closes spent hosts in the background, so the Stop hook is answered first.
    pub(crate) fn close_spent_hosts_later(&self, session: &Session) {
        if let Some(engine) = self.me.upgrade() {
            let session = session.clone();
            tokio::spawn(async move {
                if engine.direct() {
                    engine.refuse_spent_hosts(&session).await;
                } else {
                    engine.close_spent_hosts(&session).await;
                }
            });
        }
    }

    /// A directly run agent keeps a spent `once` host in its sandbox until its next start; from
    /// now on no call to it is let through.
    pub(crate) async fn refuse_spent_hosts(&self, session: &Session) {
        let Ok(ws) = self.workspace(&session.host) else {
            return;
        };
        let (current, keep) = self.spent_hosts(session, &ws).await;
        let spent = only_in_first(&current, &keep);
        let mut refusing = self.refusing.lock().unwrap();
        if spent.is_empty() {
            refusing.remove(&session.id);
        } else {
            refusing.insert(session.id.clone(), spent);
        }
    }

    /// The part of a restart that closes hosts: the launch that is built next opens only what is
    /// still approved.
    pub(crate) async fn close_spent_hosts_now(&self, session: &Session) {
        let Ok(ws) = self.workspace(&session.host) else {
            return;
        };
        let (current, keep) = self.spent_hosts(session, &ws).await;
        if keep.len() == current.len() || self.save_net_hosts(session, &ws, &keep).await.is_ok() {
            self.refusing.lock().unwrap().remove(&session.id);
        }
    }

    /// The owner sends the next message while a spent `once` host is still open: the message must
    /// not start a turn with it. Returns what the `UserPromptSubmit` hook tells the CLI to block
    /// the message with; the agent is then started again with the host closed and the same message.
    /// `None` lets the message through.
    pub(crate) async fn hold_prompt_for_closing(
        &self,
        session: &Session,
        prompt: Option<String>,
    ) -> Option<String> {
        let ws = self.workspace(&session.host).ok()?;
        let (current, keep) = self.spent_hosts(session, &ws).await;
        let spent = only_in_first(&current, &keep);
        if spent.is_empty() {
            return None;
        }
        self.refusing
            .lock()
            .unwrap()
            .insert(session.id.clone(), spent.clone());
        let prompt = prompt.filter(|p| !p.trim().is_empty());
        let (engine, id) = (self.arc(), session.id.clone());
        tokio::spawn(async move {
            // The hook that told us is still being answered: let it return first.
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            engine.restart_run(&id, prompt).await;
        });
        Some(format!(
            "{} was approved for one call and is closed now. The agent is started again with your              message.",
            spent.join(", ")
        ))
    }

    /// The `once` hosts of this session that are open but whose approved call is used up or
    /// expired.
    async fn spent_hosts(&self, session: &Session, ws: &Workspace) -> (Vec<NetHost>, Vec<NetHost>) {
        let current = self.net_hosts(session, ws).await;
        let armed: Vec<String> = self
            .armed
            .lock()
            .unwrap()
            .iter()
            .filter(|a| a.session_id == session.id && a.expires > std::time::Instant::now())
            .filter_map(|a| a.host.clone())
            .collect();
        let keep: Vec<NetHost> = current
            .iter()
            .filter(|h| !h.once || armed.contains(&h.host))
            .cloned()
            .collect();
        (current, keep)
    }

    /// A new turn starts while a spent `once` host is still open: no call to it is allowed from
    /// now on, and as soon as the UserPromptSubmit hook has returned the agent is restarted with
    /// the host closed and the submitted prompt typed again, so the turn never used the host.
    ///
    /// The closing after the previous turn may be running already. While it only waits it gives
    /// way (see `wait_until_idle`); once it restarts the agent, the prompt that the old agent
    /// took is typed again here, or the owner's message would be lost.
    pub(crate) async fn close_before_turn(&self, session: &Session, prompt: Option<String>) {
        let Ok(ws) = self.workspace(&session.host) else {
            return;
        };
        let (current, keep) = self.spent_hosts(session, &ws).await;
        let being_replaced = self.replacing.lock().unwrap().contains(&session.id);
        if keep.len() == current.len() && !being_replaced {
            return;
        }
        let spent: Vec<String> = current
            .iter()
            .filter(|h| !keep.iter().any(|k| k.host == h.host))
            .map(|h| h.host.clone())
            .collect();
        self.refusing
            .lock()
            .unwrap()
            .insert(session.id.clone(), spent.clone());
        let Some(engine) = self.me.upgrade() else {
            return;
        };
        let session = session.clone();
        tokio::spawn(async move {
            // The hook that told us is still being answered: let it return first.
            tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
            let mut mine = engine.closing.lock().unwrap().insert(session.id.clone());
            for _ in 0..600 {
                if mine {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(200)).await;
                mine = engine.closing.lock().unwrap().insert(session.id.clone());
            }
            if mine {
                let closed_here = engine.close_if_still_spent(&session, &ws).await;
                // Closed by the other closing, which restarted the agent that had the prompt. A
                // host that is still there was approved again: that turn goes on undisturbed.
                let now_open = engine.net_hosts(&session, &ws).await;
                let replaced = being_replaced
                    || (!spent.is_empty() && !now_open.iter().any(|h| spent.contains(&h.host)));
                if closed_here || replaced {
                    if let Some(text) = prompt.filter(|p| !p.trim().is_empty()) {
                        let _ = engine.type_into_agent(&ws, &session, &text).await;
                    }
                }
                engine.closing.lock().unwrap().remove(&session.id);
            }
            engine.refusing.lock().unwrap().remove(&session.id);
        });
    }

    /// Hosts this session may not call right now because they are about to be closed.
    pub(crate) fn refused_hosts(&self, session_id: &str) -> Vec<String> {
        self.refusing
            .lock()
            .unwrap()
            .get(session_id)
            .cloned()
            .unwrap_or_default()
    }

    /// After a turn ends: close `once` hosts whose approved call is no longer armed. The restart
    /// kills the agent, so it waits until the Stop hook that triggered it has returned and the
    /// agent sits idle at an empty input box. If the owner is typing and the box has not been
    /// empty for `close_idle_limit`, the host is closed anyway and the unsent text is put back
    /// into the box after the restart. Nothing is closed while the agent works.
    pub(crate) async fn close_spent_hosts(&self, session: &Session) {
        let Ok(ws) = self.workspace(&session.host) else {
            return;
        };
        let (current, keep) = self.spent_hosts(session, &ws).await;
        if keep.len() == current.len() {
            return;
        }
        if !self.closing.lock().unwrap().insert(session.id.clone()) {
            return;
        }
        if let Some(restore) = self.wait_until_idle(&ws, session).await {
            if self.close_if_still_spent(session, &ws).await && !restore.is_empty() {
                let _ = ws.tmux_send_text(&session.tmux_target, &restore).await;
            }
        }
        self.closing.lock().unwrap().remove(&session.id);
    }

    async fn close_if_still_spent(&self, session: &Session, ws: &Workspace) -> bool {
        // Re-read: a new approval may have armed the host again while we waited.
        let (current, keep) = self.spent_hosts(session, ws).await;
        if keep.len() == current.len() {
            return false;
        }
        // From here until the new agent is up, a prompt goes to an agent that is about to end.
        self.replacing.lock().unwrap().insert(session.id.clone());
        let closed = self.save_net_hosts(session, ws, &keep).await.is_ok()
            && self.restart_with_resume(&session.id).await;
        self.replacing.lock().unwrap().remove(&session.id);
        closed
    }

    /// Waits for the Stop hook to have returned and the agent to be idle at an empty input box.
    /// Returns the text to put back after the restart (empty when nothing was typed). After
    /// `close_idle_limit` an agent that is not working but holds the owner's unsent text counts as
    /// ready too; None when it never was (still working, or the screen cannot be read).
    async fn wait_until_idle(&self, ws: &Workspace, session: &Session) -> Option<String> {
        tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
        let started = tokio::time::Instant::now();
        loop {
            // A new turn has started: `close_before_turn` closes the host now, not after it.
            if self.refusing.lock().unwrap().contains_key(&session.id) {
                return None;
            }
            if let Ok(state) = ws.tmux_box(&session.tmux_target).await {
                if state.idle {
                    return Some(String::new());
                }
                if !state.busy && started.elapsed() >= self.cfg.close_idle_limit {
                    if let Some(typed) = state.typed.filter(|t| !t.is_empty()) {
                        return Some(typed);
                    }
                }
            }
            if started.elapsed() >= self.cfg.close_idle_limit * 3 {
                return None;
            }
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        }
    }

    /// Restarts the agent with its conversation so a changed profile takes effect, then waits for
    /// its input box.
    pub(crate) async fn restart_with_resume(&self, id: &str) -> bool {
        // Another restart may be running (a closing, a monitor resume): wait for it, then restart
        // again so this change is not lost.
        let mut waited = 0;
        while !self.resuming.lock().unwrap().insert(id.to_string()) {
            waited += 1;
            if waited > 600 {
                return false;
            }
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        }
        self.keeping_once.lock().unwrap().insert(id.to_string());
        let outcome = self.resume_session(id, false).await;
        self.keeping_once.lock().unwrap().remove(id);
        self.resuming.lock().unwrap().remove(id);
        if let Err(e) = outcome {
            if let Ok(s) = self.session(id) {
                self.notice(
                    NoticeKind::AgentFailed,
                    &s,
                    "could not restart the agent",
                    e.reason(),
                );
            }
            return false;
        }
        let Ok(session) = self.session(id) else {
            return false;
        };
        let Ok(ws) = self.workspace(&session.host) else {
            return false;
        };
        for _ in 0..80 {
            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
            if let Ok(screen) = ws.tmux_capture(&session.tmux_target, 0).await {
                if switchyard_workspace::state::input_box_ready(&screen) {
                    return true;
                }
            }
        }
        true
    }
}
