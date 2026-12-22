//! Folders the owner opens for a session (docs/workspaces.md, Part 2).
//!
//! An approved folder is fully open to the agent for that session. What Core sees to is that it is
//! the folder the owner approved: every launch, resume and hook check resolves it again, and one
//! that became a link elsewhere or vanished is left closed and named in `known_gaps`. The folder is
//! always looked at on the computer the agent runs on (`switchyard_runner::host`).

use super::*;
use std::path::{Path, PathBuf};
use switchyard_policies::visible;
use switchyard_proto::{ApprovalFolder, CreateSession, LOCAL_HOST};
use switchyard_runner::host::{AgentFolders, CheckedFolder, UsableFolders};

/// Whether the owner can open folders for agents on this host. The one switch: what is behind it for
/// other computers is written, but not finished (docs/direct-terminal.md, planned for 0.1.3).
pub(crate) fn may_open_folders(host: &str) -> bool {
    host == LOCAL_HOST
}

pub(crate) const NOT_ON_HOSTS: &str = "Agents on other computers can't open other folders yet";

/// The agent of this session may be running.
fn runs_an_agent(session: &Session) -> bool {
    matches!(
        session.state,
        SessionState::Preparing
            | SessionState::Planning
            | SessionState::Running
            | SessionState::WaitingOnMe
    )
}

impl Engine {
    /// The only places on this computer an approval never opens: whoever can write here can give
    /// approvals. A folder above them opens without them. To drop the exception, return an empty
    /// list. A host's own are in `switchyard_runner::host::runner_facts`.
    pub(crate) fn own_places(&self) -> Vec<PathBuf> {
        // The data directory holds the run records; the Runner's one its `run.sock`.
        let mut places = vec![
            self.cfg.data_dir.clone(),
            self.cfg.agent_socket_dir.clone(),
            self.cfg.socket_path.clone(),
        ];
        places.extend(switchyard_policies::runner_dirs());
        places
    }

    /// The names of the other running agents on `host` that have one of `folders` open, as their
    /// workspace or an opened folder. Said to the owner; never a reason to refuse.
    pub(crate) async fn other_agents_in(
        &self,
        host: &str,
        except: &str,
        folders: Vec<String>,
    ) -> Vec<String> {
        let sessions = self.store.list_sessions().unwrap_or_default();
        let others = sessions
            .into_iter()
            .filter(|s| s.id != except && s.host == host && runs_an_agent(s));
        let agents: Vec<AgentFolders> = others
            .map(|s| AgentFolders {
                name: s.name,
                folders: std::iter::once(s.path)
                    .filter(|p| !p.is_empty())
                    .chain(s.extra_folders)
                    .collect(),
            })
            .collect();
        match self.workspace(host) {
            Ok(ws) if !agents.is_empty() && !folders.is_empty() => {
                ws.agents_in(folders, agents).await.unwrap_or_default()
            }
            _ => Vec::new(),
        }
    }

    /// Resolves a folder the owner named, on `host`. A refusal says why in words.
    pub(crate) async fn check_folder(
        &self,
        host: &str,
        folder: &str,
    ) -> Result<CheckedFolder, RpcError> {
        if !may_open_folders(host) {
            return Err(invalid(NOT_ON_HOSTS));
        }
        let looked = self.workspace(host)?.check_folder(folder).await;
        looked
            .map_err(|e| conflict(format!("the folder could not be looked at: {}", e.0)))?
            .map_err(invalid)
    }

    /// The folders a new session asks for, resolved; `-32602` for the first one that
    /// cannot be opened.
    pub(crate) async fn requested_folders(
        &self,
        host: &str,
        req: &CreateSession,
    ) -> Result<Vec<CheckedFolder>, RpcError> {
        let mut out: Vec<CheckedFolder> = Vec::new();
        for raw in &req.extra_folders {
            let folder = self.check_folder(host, raw).await?;
            if !out.iter().any(|f| f.path == folder.path) {
                out.push(folder);
            }
        }
        Ok(out)
    }

    /// The session's opened folders as they are now, on its own computer. Cheap when there are
    /// none; none when that cannot be asked.
    pub(crate) async fn usable_folders(&self, session: &Session) -> UsableFolders {
        let stored = super::sessions::stored_folders(session);
        match self.workspace(&session.host) {
            Ok(ws) if !stored.is_empty() => ws.usable_folders(stored).await.unwrap_or_default(),
            _ => UsableFolders::default(),
        }
    }

    /// The folder an approval for writing `path` could open, or `None` when there is none.
    pub(crate) async fn folder_for_write(
        &self,
        session: &Session,
        path: &Path,
    ) -> Option<ApprovalFolder> {
        if session.path.is_empty() || !may_open_folders(&session.host) {
            return None;
        }
        let ws = self.workspace(&session.host).ok()?;
        let found = ws.folder_to_offer(path).await.ok().flatten()?;
        let path = found.path.to_string_lossy().into_owned();
        let shown_path = visible(&path);
        // Which computer it is, unless it is this one.
        let on = match session.host.as_str() {
            LOCAL_HOST => String::new(),
            host => format!(" on {}", visible(host)),
        };
        let mut access = format!(
            "If you open it, the agent gets full access to {shown_path}{on} and everything in it \
             for this session. It can change and delete anything there, also git hooks and \
             settings, which your own git then runs."
        );
        if !found.git.is_empty() {
            access.push_str(&format!(
                " This also opens what the folder needs of the repository it belongs to, in {}.",
                visible(&found.git)
            ));
        }
        if found.holds_own {
            access.push_str(" Switchyard's own data and sockets in it stay closed.");
        }
        let other_agents = self
            .other_agents_in(&session.host, &session.id, vec![path.clone()])
            .await;
        Some(ApprovalFolder {
            path,
            name: format!("{}{on}", found.name),
            shown_path,
            access,
            about: found.about,
            is_repo: found.is_repo,
            dirty: found.dirty,
            other_agents,
            only_whole_folder: false,
            no_dialog: false,
        })
    }
}
