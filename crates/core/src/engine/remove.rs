//! `sessions.remove`: takes finished sessions off the list for good. It never deletes the owner's
//! work (worktree, branch, folder, scratch folder: that is what finish and discard are for) and
//! never stops anything that runs.

use super::*;
use switchyard_proto::{KeptSession, RemoveSessionsResult, LOCAL_HOST};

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
        let may_run = self
            .run_may_remain(id)
            .unwrap_or_else(|| self.old_agent_remains(&session).is_some());
        if may_run {
            return Err("its agent process is still running; nothing was stopped".into());
        }
        if !self.host_connected(&session.host) {
            return Err(format!(
                "it could not be checked whether its agent still runs: {} is not connected",
                session.host
            ));
        }

        // The last of its usage is recorded before the logs Core reads it from are deleted.
        if session.host == LOCAL_HOST {
            let engine = self.arc();
            let mine = session.clone();
            let _ = tokio::task::spawn_blocking(move || engine.ingest_session_usage(&mine)).await;
        } else {
            let mine = vec![session.clone()];
            let read = self.ingest_usage_of(&session.host, mine).await;
            read.map_err(|e| format!("its usage could not be read on {}: {e}", session.host))?;
        }

        {
            let _guard = self.session_lock.lock().unwrap();
            self.store
                .delete_session_at(id, self.now())
                .map_err(|e| format!("it could not be removed: {e}"))?;
        }
        // The usage history keeps what it needs: the store's delete_session sees to that.
        let freed = self.free_inbox_item(&session);
        self.pulls.forget(|other| other != id);
        self.bus
            .publish(&Event::SessionRemoved { id: id.to_string() });
        if freed {
            self.publish_unseen();
        }
        self.forget_session(&session, Some(&ws)).await;
        Ok(())
    }

    /// Forgets every agent of a host that is not connected and does not come back, in any state.
    /// Only Core's own records: what is left on that computer is out of reach.
    pub(crate) async fn drop_agents_of(&self, host: &str) {
        let sessions = self.store.list_sessions().unwrap_or_default();
        for session in sessions.into_iter().filter(|s| s.host == host) {
            let id = session.id.clone();
            {
                let _guard = self.session_lock.lock().unwrap();
                if self.store.delete_session_at(&id, self.now()).is_err() {
                    continue;
                }
            }
            let freed = self.free_inbox_item(&session);
            self.pulls.forget(|other| other != id);
            self.bus.publish(&Event::SessionRemoved { id });
            if freed {
                self.publish_unseen();
            }
            self.forget_session(&session, None).await;
        }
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
    async fn forget_session(&self, session: &Session, ws: Option<&Workspace>) {
        self.agent_envs.forget(&session.id);
        self.accounts.forget(&session.id);
        self.toolboxes.forget(&session.id);
        self.files_seen.forget(&session.id);
        self.running.forget(&session.id);
        self.timeline.forget(&session.id);
        let id = session.id.as_str();
        self.last_events.lock().unwrap().remove(id);
        self.resume_log.lock().unwrap().remove(id);
        self.resume_notes.lock().unwrap().remove(id);
        self.told_credentials
            .lock()
            .unwrap()
            .retain(|(session, _)| session != id);
        self.forget_watch(id);
        self.forget_run(id);
        self.limits.forget(id);
        self.collisions.forget(id);
        self.servers_forget(id).await;

        // A folder that is kept may be shared: only this agent's history goes.
        if let (Some(ws), false) = (ws, session.path.is_empty()) {
            let history = format!("{}/.switchyard/handover-{id}.md", session.path);
            if let Err(e) = ws.remove_file(&history).await {
                tracing::warn!(session = %id, "the history file stays: {}", e.0);
            }
        }
        if let (Some(ws), switchyard_proto::WorkspaceKind::Folder) = (ws, session.workspace_kind) {
            self.take_back_attachments(session, ws).await;
            self.take_back_bundles(session, ws).await;
        }
        self.forget_bundles(session, ws).await;
        if let (Some(ws), true) = (ws, session.host != LOCAL_HOST) {
            if let Err(e) = ws.forget_session(id).await {
                tracing::warn!(session = %id, "files left on {}: {}", session.host, e.0);
            }
        }
        let _ = std::fs::remove_file(self.cfg.requests_dir().join(format!("{id}.json")));
        let _ = std::fs::remove_file(self.unbegun_note(id));
        // Ids Core made are plain; anything that could leave the folder is not touched.
        if id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
            let _ = std::fs::remove_dir_all(self.cfg.data_dir.join("sessions").join(id));
            self.progress.forget(id);
            self.drop_staged(id);
            let attached = self.cfg.data_dir.join("attachments");
            let _ = std::fs::remove_file(attached.join(format!("{id}.json")));
            self.attaching.lock().unwrap().remove(id);
        }
    }
}
