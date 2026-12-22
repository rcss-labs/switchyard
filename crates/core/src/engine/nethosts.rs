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
use switchyard_proto::{Approval, ApprovalDecision, Capability};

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

    /// Opens the approved hosts of an approval in the session's profile. The caller restarts the
    /// agent. `Always` adds them to the policy's allowlist instead of the session's list.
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
            let _ = self.save_net_hosts(session, ws, &current).await;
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
                if keep.len() != current.len() && engine.turn_is_over(&id) {
                    engine.refuse_spent_hosts(&session).await;
                    // Never under the owner's hands: what they typed and did not send would be
                    // lost. With their next message at the latest it is closed. An agent that
                    // does not run closes it at its next start.
                    let live = matches!(engine.run_liveness(&id), RunLiveness::Live { .. });
                    if live && !engine.may_be_on_screen(&id) && engine.pending_for(&id).is_empty() {
                        engine.restart_run(&id, None).await;
                    }
                }
                tokio::time::sleep(engine.cfg.once_retry_ttl.min(SPENT_HOST_LOOK)).await;
            }
            engine.watching.lock().unwrap().remove(&id);
        });
    }

    /// Refuses spent hosts in the background, so the Stop hook is answered first.
    pub(crate) fn close_spent_hosts_later(&self, session: &Session) {
        if let Some(engine) = self.me.upgrade() {
            let session = session.clone();
            tokio::spawn(async move {
                engine.refuse_spent_hosts(&session).await;
            });
        }
    }

    /// An agent keeps a spent `once` host in its sandbox until its next start; from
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

    /// Hosts this session may not call right now because they are about to be closed.
    pub(crate) fn refused_hosts(&self, session_id: &str) -> Vec<String> {
        self.refusing
            .lock()
            .unwrap()
            .get(session_id)
            .cloned()
            .unwrap_or_default()
    }
}
