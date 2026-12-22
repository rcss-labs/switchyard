//! Folders the owner opens for a session (docs/workspaces.md, Part 2).
//!
//! Opening a folder widens what a sandboxed agent may write, so a folder is only ever used when it
//! is still what the owner opened: every launch, resume and hook check resolves it again, and a
//! folder that became a link elsewhere, vanished or is no longer allowed is left closed and named
//! in `known_gaps`. Local sessions only: nothing resolves paths on a remote host.

use super::*;
use std::path::{Path, PathBuf};
use switchyard_policies::{folder_candidates, holds_repository, why_not_openable, FolderLimits};
use switchyard_proto::{ApprovalFolder, CreateSession, WorkspaceRequest, LOCAL_HOST};

/// The opened folders of a session that are still fit to be written, and a line for each that is
/// not.
#[derive(Debug, Default, Clone)]
pub(crate) struct UsableFolders {
    pub folders: Vec<PathBuf>,
    pub gaps: Vec<String>,
}

/// What the request names about the workspace before it exists.
#[derive(Debug, Default, Clone)]
pub(crate) struct PlannedWorkspace {
    /// A folder the session will work in.
    pub path: Option<PathBuf>,
    /// The repository a worktree will be made from.
    pub repo: Option<PathBuf>,
}

/// What is recorded about the repository of a folder at the moment it is opened.
pub(crate) fn git_record(folder: &Path) -> String {
    switchyard_policies::own_git_dirs(folder)
        .map(|g| g.common_dir.to_string_lossy().into_owned())
        .unwrap_or_default()
}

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

/// The two paths are the same place or one holds the other, by the names on disk.
fn overlap(a: &Path, b: &Path) -> bool {
    let key = |p: &Path| -> Vec<String> {
        std::fs::canonicalize(p)
            .unwrap_or_else(|_| p.to_path_buf())
            .components()
            .map(|c| c.as_os_str().to_string_lossy().to_lowercase())
            .collect()
    };
    let (a, b) = (key(a), key(b));
    a.starts_with(&b) || b.starts_with(&a)
}

impl Engine {
    /// The names of the other running agents that have one of `folders` open, as their
    /// workspace or an opened folder. Said to the owner; never a reason to refuse.
    pub(crate) fn other_agents_in(&self, except: &str, folders: &[PathBuf]) -> Vec<String> {
        let mut names: Vec<String> = Vec::new();
        for s in self.store.list_sessions().unwrap_or_default() {
            if s.id == except || s.host != LOCAL_HOST || !runs_an_agent(&s) {
                continue;
            }
            let shares = folders.iter().any(|folder| {
                (!s.path.is_empty() && overlap(Path::new(&s.path), folder))
                    || s.extra_folders
                        .iter()
                        .any(|f| overlap(Path::new(f), folder))
            });
            if shares && !names.contains(&s.name) {
                names.push(s.name);
            }
        }
        names
    }

    /// Everything that must stay out of reach of a folder, as known on this computer now.
    async fn folder_limits(
        &self,
        session_id: &str,
        workspace: PathBuf,
        repo: Option<PathBuf>,
    ) -> FolderLimits {
        let cfg_home = self.cfg.home.clone();
        let mut protected: Vec<(PathBuf, String)> = vec![
            (self.cfg.data_dir.clone(), "Switchyard's own data".into()),
            (
                self.cfg.agent_socket_dir.clone(),
                "the agents' sockets".into(),
            ),
        ];
        for socket in [&self.cfg.socket_path, &self.cfg.tmux_socket] {
            if let Some(dir) = socket.parent() {
                protected.push((dir.to_path_buf(), "Switchyard's own sockets".into()));
            }
        }
        for other in self.store.list_sessions().unwrap_or_default() {
            // a workspace another agent works in may be shared (it is only said); one that no
            // agent works in any more is not the owner's to hand to a new agent through this
            if other.id != session_id
                && other.host == LOCAL_HOST
                && !other.path.is_empty()
                && !runs_an_agent(&other)
            {
                protected.push((
                    PathBuf::from(&other.path),
                    "it is another session's workspace".into(),
                ));
            }
        }
        // Folders the owner's own Claude settings open in every session are never the agent's.
        if let Ok(ws) = self.workspace(LOCAL_HOST) {
            let project = (!workspace.as_os_str().is_empty())
                .then(|| workspace.to_string_lossy().into_owned());
            if let Ok(files) = ws.claude_settings(project.as_deref()).await {
                for dir in super::extradirs::collect(&files, &cfg_home).dirs {
                    protected.push((
                        dir,
                        "your own Claude settings already open it for writing".into(),
                    ));
                }
            }
        }
        let home = cfg_home.clone();
        let links =
            tokio::task::spawn_blocking(move || switchyard_policies::protected_link_targets(&home))
                .await
                .unwrap_or_default();
        for link in links {
            protected.push((
                link,
                "it is where a link in ~/.claude or ~/.codex leads".into(),
            ));
        }
        let common = tokio::task::spawn_blocking(move || {
            let basis = if workspace.as_os_str().is_empty() {
                repo
            } else {
                Some(workspace.clone())
            };
            (
                workspace,
                basis.and_then(|b| switchyard_policies::git_common_dir(&b)),
            )
        })
        .await
        .unwrap_or_default();
        FolderLimits {
            home: cfg_home,
            workspace: common.0,
            protected,
            workspace_common_dir: common.1,
        }
    }

    /// Resolves a folder the owner named and checks it may be opened. The answer is the real
    /// path; a refusal says why in words.
    pub(crate) async fn check_folder(
        &self,
        session_id: &str,
        raw: &str,
        planned: &PlannedWorkspace,
    ) -> Result<PathBuf, String> {
        let wanted = switchyard_workspace::expand_tilde(raw.trim(), &self.cfg.home);
        if raw.trim().is_empty() || !wanted.is_absolute() {
            return Err(format!("{raw}: a folder must be given as an absolute path"));
        }
        let real = {
            let wanted = wanted.clone();
            tokio::task::spawn_blocking(move || std::fs::canonicalize(&wanted))
                .await
                .map_err(|e| e.to_string())?
        }
        .map_err(|_| format!("{raw}: the folder does not exist or cannot be read"))?;
        if !real.is_dir() {
            return Err(format!("{raw}: it is not a folder"));
        }
        // a folder given through a link is judged by where it leads
        let workspace = match (&planned.path, self.session(session_id)) {
            (_, Ok(s)) if !s.path.is_empty() => PathBuf::from(s.path),
            (Some(p), _) => std::fs::canonicalize(p).unwrap_or_else(|_| p.clone()),
            _ => PathBuf::new(),
        };
        let limits = self
            .folder_limits(session_id, workspace, planned.repo.clone())
            .await;
        if let Some(why) = why_not_openable(&real, &limits) {
            return Err(format!("{}: {why}", real.display()));
        }
        let probe = real.clone();
        let holds = tokio::task::spawn_blocking(move || holds_repository(&probe))
            .await
            .unwrap_or_else(|_| Some("it could not be searched".into()));
        match holds {
            Some(why) => Err(format!("{}: {why}", real.display())),
            None => Ok(real),
        }
    }

    /// The folders a new session asks for, resolved and checked; `-32602` for the first one that
    /// may not be opened.
    pub(crate) async fn requested_folders(
        &self,
        host: &str,
        req: &CreateSession,
    ) -> Result<Vec<String>, RpcError> {
        if req.extra_folders.is_empty() {
            return Ok(Vec::new());
        }
        if host != LOCAL_HOST {
            return Err(invalid(
                "extra_folders are only available on this computer: nothing on a remote host can \
                 check where a folder really leads",
            ));
        }
        let planned = match &req.workspace {
            WorkspaceRequest::Folder { path } => PlannedWorkspace {
                path: Some(switchyard_workspace::expand_tilde(path, &self.cfg.home)),
                repo: None,
            },
            WorkspaceRequest::Worktree { repo_path, .. } => PlannedWorkspace {
                path: None,
                repo: Some(switchyard_workspace::expand_tilde(
                    repo_path,
                    &self.cfg.home,
                )),
            },
            WorkspaceRequest::Scratch => PlannedWorkspace::default(),
        };
        let mut out: Vec<String> = Vec::new();
        for raw in &req.extra_folders {
            let real = self
                .check_folder("", raw, &planned)
                .await
                .map_err(invalid)?
                .to_string_lossy()
                .into_owned();
            if !out.contains(&real) {
                out.push(real);
            }
        }
        Ok(out)
    }

    /// The session's opened folders as they are now. Cheap when there are none.
    pub(crate) async fn usable_folders(&self, session: &Session, deep: bool) -> UsableFolders {
        let mut out = UsableFolders::default();
        if session.extra_folders.is_empty() || session.host != LOCAL_HOST {
            return out;
        }
        let limits = self
            .folder_limits(&session.id, PathBuf::from(&session.path), None)
            .await;
        for stored in &session.extra_folders {
            let stored_path = PathBuf::from(stored);
            let real = std::fs::canonicalize(&stored_path);
            let verdict = match &real {
                Err(_) => Err("it no longer exists".to_string()),
                Ok(real) if real.to_string_lossy().to_lowercase() != stored.to_lowercase() => {
                    Err(format!("it now leads to {}", real.display()))
                }
                Ok(real) if !real.is_dir() => Err("it is no longer a folder".to_string()),
                Ok(real) => match why_not_openable(real, &limits) {
                    Some(why) => Err(format!("it may not be opened any more: {why}")),
                    // the search reads the disk: when a folder is opened or the agent starts,
                    // not at every tool call
                    None if deep && holds_repository(real).is_some() => Err(format!(
                        "it may not be opened any more: {}",
                        holds_repository(real).unwrap_or_default()
                    )),
                    None => match switchyard_policies::own_git_dirs(real) {
                        // the repository behind a linked worktree is judged like a folder
                        Some(git) if !git.common_dir.starts_with(real) => {
                            match why_not_openable(&git.common_dir, &limits) {
                                Some(why) => Err(format!(
                                    "its repository in {} may not be opened: {why}",
                                    git.common_dir.display()
                                )),
                                None => Ok(real.clone()),
                            }
                        }
                        _ => Ok(real.clone()),
                    },
                },
            };
            match verdict {
                Ok(real) => {
                    let recorded = session.extra_folder_git.get(stored);
                    if recorded.is_some_and(|r| *r != git_record(&real)) {
                        out.gaps.push(format!(
                            "The git repository of {stored} is not the one it had when the folder \
                             was opened. Only the folder itself is open for writing; its git \
                             directory is not."
                        ));
                    }
                    out.folders.push(real)
                }
                Err(why) => out.gaps.push(format!(
                    "The folder {stored} was opened for this session but is closed now: {why}."
                )),
            }
        }
        out
    }

    /// The folder an approval for writing `path` could open, or `None` when none may be.
    pub(crate) async fn folder_for_write(
        &self,
        session: &Session,
        path: &Path,
    ) -> Option<ApprovalFolder> {
        if session.host != LOCAL_HOST || session.path.is_empty() {
            return None;
        }
        let limits = self
            .folder_limits(&session.id, PathBuf::from(&session.path), None)
            .await;
        let path = path.to_path_buf();
        let (folder, is_repo) = tokio::task::spawn_blocking(move || {
            folder_candidates(&path)
                .into_iter()
                .find(|(folder, is_repo)| {
                    why_not_openable(folder, &limits).is_none()
                        && (*is_repo || holds_repository(folder).is_none())
                })
        })
        .await
        .ok()
        .flatten()?;
        // The hook that asked is waiting for this answer: a huge repository must not make it
        // time out. Not knowing is not "clean".
        let dirty = is_repo && {
            let repo = folder.clone();
            let check = tokio::task::spawn_blocking(move || {
                switchyard_workspace::git::is_dirty(&repo).unwrap_or(true)
            });
            tokio::time::timeout(std::time::Duration::from_secs(5), check)
                .await
                .map_or(true, |done| done.unwrap_or(true))
        };
        let name = folder
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| folder.to_string_lossy().into_owned());
        Some(ApprovalFolder {
            path: folder.to_string_lossy().into_owned(),
            name,
            is_repo,
            dirty,
            other_agents: self.other_agents_in(&session.id, std::slice::from_ref(&folder)),
        })
    }
}
