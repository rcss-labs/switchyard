//! `sessions.remove`: takes finished sessions off the list for good. It never deletes the owner's
//! work (worktree, branch, folder, scratch folder: that is what finish and discard are for) and
//! never stops anything that runs.

use super::*;
use switchyard_proto::{KeptSession, RemoveSessionsResult, LOCAL_HOST};

/// Files Core keeps for a session on a remote host, inside its private directory.
const REMOTE_PRIVATE_FILES: &[&str] = &[
    "scrollback.txt",
    "claude-settings.json",
    "aws-config",
    "net-hosts.json",
];

/// How long removing waits for a session that something else is working on.
const BUSY_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

impl Engine {
    pub(crate) async fn sessions_remove(&self, ids: Vec<String>) -> ApiResult {
        let mut result = RemoveSessionsResult::default();
        let mut seen = std::collections::HashSet::new();
        for id in ids {
            if !seen.insert(id.clone()) {
                continue;
            }
            match self.remove_one(&id).await {
                Ok(()) => result.removed.push(id),
                Err(reason) => result.kept.push(KeptSession { id, reason }),
            }
        }
        to_value(&result)
    }

    async fn remove_one(&self, id: &str) -> Result<(), String> {
        let not_over = |state: SessionState| match state {
            SessionState::Done | SessionState::Failed => Ok(()),
            SessionState::Preparing => Err("it is still being prepared".to_string()),
            _ => Err("it has not finished yet: finish or discard it first".to_string()),
        };
        let read = || {
            self.store
                .get_session(id)
                .map_err(|e| format!("it could not be read: {e}"))?
                .ok_or_else(|| "there is no such agent (it may already be removed)".to_string())
        };
        not_over(read()?.state)?;
        // From here the monitor leaves the session alone, and the state is read again. Ending an
        // agent keeps it busy for a moment, and that is when the owner clears the list.
        let started = std::time::Instant::now();
        let _busy = loop {
            match self.mark_busy(id) {
                Ok(busy) => break busy,
                Err(_) if started.elapsed() < BUSY_WAIT => {
                    tokio::time::sleep(std::time::Duration::from_millis(50)).await
                }
                Err(_) => return Err("it is busy right now; try again in a moment".to_string()),
            }
        };
        let session = read()?;
        not_over(session.state)?;
        let ws = self.workspace(&session.host).map_err(|e| e.message)?;
        if self.direct() {
            if self.run_may_remain(id).unwrap_or(false) {
                return Err("its agent process is still running; nothing was stopped".into());
            }
            if !self.host_connected(&session.host) {
                return Err(format!(
                    "it could not be checked whether its agent still runs: {} is not connected",
                    session.host
                ));
            }
        } else {
            self.nothing_in_tmux(&session, &ws).await?;
        }

        // The last of its usage is recorded before the logs Core reads it from are deleted.
        if session.host == LOCAL_HOST {
            let engine = self.arc();
            let mine = session.clone();
            let _ = tokio::task::spawn_blocking(move || engine.ingest_session_usage(&mine)).await;
        }

        // Before the row goes: a Core that stops in between still knows the repository.
        if session.host == LOCAL_HOST && !session.path.is_empty() {
            self.release_git_of(&session);
        }
        {
            let _guard = self.session_lock.lock().unwrap();
            self.store
                .delete_session(id)
                .map_err(|e| format!("it could not be removed: {e}"))?;
        }
        // The usage history keeps what it needs (the store's delete_session sees to that); a
        // question nobody can answer any more goes with the session.
        if let Ok(pending) = self.store.list_pending_approvals() {
            for approval in pending.into_iter().filter(|a| a.session_id == id) {
                let _ = self.store.delete_approval(&approval.id);
            }
        }
        let freed = self.free_inbox_item(&session);
        self.bus
            .publish(&Event::SessionRemoved { id: id.to_string() });
        if freed {
            self.publish_unseen();
        }
        self.forget_session(&session, &ws).await;
        Ok(())
    }

    async fn nothing_in_tmux(&self, session: &Session, ws: &Workspace) -> Result<(), String> {
        match ws.tmux_status(&session.tmux_target).await {
            Ok(Some(pane)) if !pane.dead => {
                return Err("its agent process is still running; nothing was stopped".into());
            }
            // A finished process waiting to be collected: only its leftover window goes.
            Ok(Some(_)) => {
                let _ = ws.tmux_kill(&session.tmux_target).await;
            }
            Ok(None) => {}
            // "No tmux server" is not an error (it answers None above). Any other failure means we cannot
            // tell whether the agent still runs, and a running agent is never dropped from the list.
            Err(e) => {
                return Err(format!(
                    "it could not be checked whether its agent still runs: {}",
                    e.0
                ));
            }
        }
        Ok(())
    }

    /// The item the session was working on can be sent again.
    fn free_inbox_item(&self, session: &Session) -> bool {
        let Some(item_id) = &session.source_item_id else {
            return false;
        };
        match self.store.get_source_item(item_id) {
            Ok(Some(item)) if item.session_id.as_deref() == Some(session.id.as_str()) => {
                self.store.set_source_item_session(item_id, None).is_ok()
            }
            _ => false,
        }
    }

    /// Core's own files and memory of the session. Only what Core made for it: never its
    /// workspace.
    async fn forget_session(&self, session: &Session, ws: &Workspace) {
        let id = session.id.as_str();
        self.close_session_socket(session);
        self.scrollback_saved.lock().unwrap().remove(id);
        self.last_events.lock().unwrap().remove(id);
        self.screen_text.lock().unwrap().remove(id);
        self.resume_log.lock().unwrap().remove(id);
        self.resume_notes.lock().unwrap().remove(id);
        self.refusing.lock().unwrap().remove(id);
        for set in [
            &self.keeping_once,
            &self.closing,
            &self.watching,
            &self.replacing,
        ] {
            set.lock().unwrap().remove(id);
        }
        self.armed.lock().unwrap().retain(|a| a.session_id != id);
        self.forget_asked(id);
        self.forget_watch(id);
        self.forget_run(id);

        if session.host != LOCAL_HOST {
            if let Ok(dir) = self.private_dir(session, ws).await {
                for name in REMOTE_PRIVATE_FILES {
                    let _ = ws.remove_file(&format!("{dir}/{name}")).await;
                }
            }
            return;
        }
        let _ = std::fs::remove_file(self.agent_socket_path(id));
        let _ = std::fs::remove_file(self.cfg.requests_dir().join(format!("{id}.json")));
        // Ids Core made are plain; anything that could leave the folder is not touched.
        if id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
            let _ = std::fs::remove_dir_all(self.cfg.data_dir.join("sessions").join(id));
        }
    }
}
