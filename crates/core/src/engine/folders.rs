//! Folders the owner opens for a session (docs/workspaces.md, Part 2).
//!
//! An approved folder is fully open to the agent for that session. What Core sees to is that it is
//! the folder the owner approved: every launch, resume and hook check resolves it again, and one
//! that became a link elsewhere or vanished is left closed and named in `known_gaps`. Local
//! sessions only: nothing resolves paths on a remote host.

use super::*;
use std::path::{Path, PathBuf};
use std::time::Duration;
use switchyard_policies::{
    about_folder, folder_candidates, is_own_place, leads_to, outside_git_record, visible,
};
use switchyard_proto::{ApprovalFolder, CreateSession, LOCAL_HOST};
use switchyard_workspace::safegit::{is_strictly_inside, same_file};

/// The opened folders of a session as they are now, and a line for each thing the owner should
/// know about them.
#[derive(Debug, Default, Clone)]
pub(crate) struct UsableFolders {
    pub folders: Vec<PathBuf>,
    pub gaps: Vec<String>,
}

const OWN_PLACE: &str = "it belongs to Switchyard itself: an agent that can write there could \
                         approve folders without you";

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

/// The two paths are the same place or one holds the other, as the disk sees it.
fn overlap(a: &Path, b: &Path) -> bool {
    same_file(a, b) || is_strictly_inside(a, b) || is_strictly_inside(b, a)
}

impl Engine {
    /// The only places an approval never opens: whoever can write here can give approvals. A
    /// folder above them opens without them. To drop the exception, return an empty list.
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

    /// Resolves a folder the owner named. The answer is the real path; a refusal says why in
    /// words.
    pub(crate) async fn check_folder(&self, raw: &str) -> Result<PathBuf, String> {
        let wanted = switchyard_workspace::expand_tilde(raw.trim(), &self.cfg.home);
        if raw.trim().is_empty() || !wanted.is_absolute() {
            return Err(format!("{raw}: a folder must be given as an absolute path"));
        }
        let own = self.own_places();
        let raw = raw.to_string();
        tokio::task::spawn_blocking(move || {
            let real = std::fs::canonicalize(&wanted)
                .map_err(|_| format!("{raw}: the folder does not exist or cannot be read"))?;
            if !real.is_dir() {
                return Err(format!("{raw}: it is not a folder"));
            }
            if is_own_place(&real, &own) {
                return Err(format!("{}: {OWN_PLACE}", real.display()));
            }
            Ok(real)
        })
        .await
        .map_err(|e| e.to_string())?
    }

    /// The folders a new session asks for, resolved; `-32602` for the first one that
    /// cannot be opened.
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
        let mut out: Vec<String> = Vec::new();
        for raw in &req.extra_folders {
            let real = self
                .check_folder(raw)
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
    pub(crate) async fn usable_folders(&self, session: &Session) -> UsableFolders {
        if session.extra_folders.is_empty() || session.host != LOCAL_HOST {
            return UsableFolders::default();
        }
        let own = self.own_places();
        let stored = session.extra_folders.clone();
        let recorded = session.extra_folder_git.clone();
        tokio::task::spawn_blocking(move || {
            let mut out = UsableFolders::default();
            for stored in stored {
                let path = Path::new(&stored);
                let verdict = match std::fs::canonicalize(path) {
                    Err(_) => Err("it no longer exists".to_string()),
                    Ok(real) if !leads_to(path, &real) => {
                        Err(format!("it now leads to {}", real.display()))
                    }
                    Ok(real) if !real.is_dir() => Err("it is no longer a folder".to_string()),
                    Ok(real) if is_own_place(&real, &own) => Err(OWN_PLACE.to_string()),
                    Ok(real) => Ok(real),
                };
                let real = match verdict {
                    Ok(real) => real,
                    Err(why) => {
                        out.gaps.push(format!(
                            "The folder {stored} was opened for this session but is closed now: \
                             {why}."
                        ));
                        continue;
                    }
                };
                out.gaps.push(format!(
                    "The agent has full access to {}. It can also change git hooks and settings \
                     there, which your own git then runs.",
                    visible(&stored)
                ));
                let pointer = path.join(".git").is_file();
                let git = outside_git_record(&real);
                if pointer && (git.is_empty() || recorded.get(&stored) != Some(&git)) {
                    out.gaps.push(format!(
                        "The .git file of {stored} leads to a repository outside the folder that \
                         does not name this folder, or not the one it had when you opened it. \
                         That repository is closed to the agent, so commits there fail."
                    ));
                }
                out.folders.push(real);
            }
            out
        })
        .await
        .unwrap_or_default()
    }

    /// The folder an approval for writing `path` could open, or `None` when there is none.
    pub(crate) async fn folder_for_write(
        &self,
        session: &Session,
        path: &Path,
    ) -> Option<ApprovalFolder> {
        if session.host != LOCAL_HOST || session.path.is_empty() {
            return None;
        }
        let own = self.own_places();
        let path = path.to_path_buf();
        let (folder, is_repo, git, holds_own) = tokio::task::spawn_blocking(move || {
            let (folder, is_repo) = folder_candidates(&path)
                .into_iter()
                .find(|(folder, _)| !is_own_place(folder, &own))?;
            let git = outside_git_record(&folder);
            let holds_own = own.iter().any(|place| overlap(&folder, place));
            Some((folder, is_repo, git, holds_own))
        })
        .await
        .ok()
        .flatten()?;
        // `yard hook check` denies after 5 s without an answer, and then no hook waits for the
        // owner: a huge repository must not take that long. Not knowing is not "clean".
        let dirty = async {
            if !is_repo {
                return false;
            }
            let repo = folder.clone();
            let check = tokio::task::spawn_blocking(move || {
                switchyard_workspace::git::is_dirty(&repo).unwrap_or(true)
            });
            tokio::time::timeout(Duration::from_secs(2), check)
                .await
                .map_or(true, |done| done.unwrap_or(true))
        };
        let (dirty, about) = tokio::join!(dirty, self.about(&folder));
        let shown_path = visible(&folder.to_string_lossy());
        let mut access = format!(
            "If you open it, the agent gets full access to {shown_path} and everything in it for \
             this session. It can change and delete anything there, also git hooks and settings, \
             which your own git then runs."
        );
        if !git.is_empty() {
            access.push_str(&format!(
                " This also opens what the folder needs of the repository it belongs to, in {}.",
                visible(&git)
            ));
        }
        if holds_own {
            access.push_str(" Switchyard's own data and sockets in it stay closed.");
        }
        // For the button "Allow <name> for this session": the home folder's own name is the
        // owner's, and `/` has none.
        let home = std::fs::canonicalize(&self.cfg.home).unwrap_or_else(|_| self.cfg.home.clone());
        let name = match folder.file_name() {
            None => "whole computer".into(),
            Some(_) if folder == home => "home folder".into(),
            Some(name) => visible(&name.to_string_lossy()),
        };
        Some(ApprovalFolder {
            path: folder.to_string_lossy().into_owned(),
            name,
            shown_path,
            access,
            about,
            is_repo,
            dirty,
            other_agents: self.other_agents_in(&session.id, std::slice::from_ref(&folder)),
            only_whole_folder: false,
        })
    }

    /// What a special folder is. The owner's search path comes from their shell, which can take a
    /// while the first time: the sentence about programs then uses what this process knows.
    async fn about(&self, folder: &Path) -> Option<String> {
        let programs = self.cfg.programs.clone();
        let path = tokio::task::spawn_blocking(move || programs.path());
        let path = match tokio::time::timeout(Duration::from_secs(2), path).await {
            Ok(Ok(path)) => path,
            _ => std::env::var("PATH").unwrap_or_default(),
        };
        let (folder, home) = (folder.to_path_buf(), self.cfg.home.clone());
        tokio::task::spawn_blocking(move || {
            let dirs: Vec<PathBuf> = std::env::split_paths(&path).collect();
            about_folder(&folder, &home, &dirs)
        })
        .await
        .ok()
        .flatten()
    }
}
