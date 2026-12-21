//! Hosts the owner approved for a Codex session.
//!
//! Codex's own network proxy answers 403 for a host that is not in its profile, so approving a
//! network command in the hook is not enough: the host has to be in the profile Codex was
//! started with. Core adds exactly that host to the session's profile and restarts Codex with its
//! conversation. `once` hosts are closed again when the retried call is used up; `session` hosts
//! stay until the session ends; `always` hosts join the policy's own allowlist.

use super::*;
use serde::{Deserialize, Serialize};
use switchyard_proto::{Approval, ApprovalDecision, Capability, NoticeKind};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct NetHost {
    pub host: String,
    /// Closed again once its approved call has been used up.
    pub once: bool,
}

/// The host in an approval detail of the form `<what> to <host>`, if it is a plain host name.
pub(crate) fn host_of_detail(detail: &str) -> Option<String> {
    let host = detail.rsplit_once(" to ")?.1.trim().to_ascii_lowercase();
    let valid = !host.is_empty()
        && host.len() <= 253
        && host.contains('.')
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
        && !host.starts_with(['.', '-'])
        && host.parse::<std::net::IpAddr>().is_err();
    valid.then_some(host)
}

/// Every host an approval would open: its own part and each `also` part.
pub(crate) fn approved_hosts(approval: &Approval) -> Vec<String> {
    std::iter::once((approval.capability, approval.detail.as_str()))
        .chain(
            approval
                .also
                .iter()
                .map(|g| (g.capability, g.detail.as_str())),
        )
        .filter(|(c, _)| *c == Capability::NetworkOutsideAllowlist)
        .filter_map(|(_, d)| host_of_detail(d))
        .collect()
}

/// What the owner is told an approval opens, for network approvals.
pub(crate) fn warning_for(capability: Capability, detail: &str) -> Option<String> {
    if capability != Capability::NetworkOutsideAllowlist {
        return None;
    }
    let host = host_of_detail(detail)?;
    Some(format!(
        "Approving opens {host} in the agent's whole sandbox, not only for this command: any \
         command or script it runs can reach it (once: until its turn ends; session: until the \
         session ends). The agent is restarted with its conversation."
    ))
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

    /// Opens the approved hosts of a Codex approval in its profile and restarts Codex with its
    /// conversation. `Always` adds them to the policy's allowlist instead of the session's list.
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
        let _ = self.restart_with_resume(&session.id).await;
    }

    /// After a turn ends: close `once` hosts whose approved call is no longer armed.
    pub(crate) async fn close_spent_hosts(&self, session: &Session) {
        let Ok(ws) = self.workspace(&session.host) else {
            return;
        };
        let current = self.net_hosts(session, &ws).await;
        let armed: Vec<String> = self
            .armed
            .lock()
            .unwrap()
            .iter()
            .filter(|a| a.session_id == session.id)
            .filter_map(|a| host_of_detail(&a.detail))
            .collect();
        let keep: Vec<NetHost> = current
            .iter()
            .filter(|h| !h.once || armed.contains(&h.host))
            .cloned()
            .collect();
        if keep.len() != current.len() && self.save_net_hosts(session, &ws, &keep).await.is_ok() {
            let _ = self.restart_with_resume(&session.id).await;
        }
    }

    /// Restarts the agent with its conversation so a changed profile takes effect, then waits for
    /// its input box.
    pub(crate) async fn restart_with_resume(&self, id: &str) -> bool {
        if !self.resuming.lock().unwrap().insert(id.to_string()) {
            return false;
        }
        let outcome = self.resume_session(id, false).await;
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
