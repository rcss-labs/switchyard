//! The git layout and push URL of a local session, recorded when the session is created.
//!
//! The agent controls its workspace, including `.git`. Core therefore never decides later where
//! to push or which repository to read from what it finds there: it uses this record, which lives
//! in the session's private directory, and all git runs through `switchyard_workspace::safegit`.

use super::*;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use switchyard_policies::{git_places, own_git_dirs, GitPlaces, SandboxPlatform};
use switchyard_proto::WorkspaceKind;
use switchyard_workspace::safegit::{same_file, Checkout, RemoteUrl};
use switchyard_workspace::WorkspaceError;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct GitRecord {
    pub checkout: Checkout,
    /// `remote.origin.url` as it was when the session was created.
    pub push_url: Option<String>,
}

impl GitRecord {
    fn file(data_dir: &Path, id: &str) -> PathBuf {
        data_dir
            .join("sessions")
            .join(id)
            .join(".switchyard/git.json")
    }

    /// Records the checkout of a freshly created local workspace. A folder that is not a git
    /// repository simply has no record.
    pub(crate) fn capture(
        data_dir: &Path,
        session: &Session,
        repo_path: Option<&str>,
    ) -> Option<Self> {
        let path = Path::new(&session.path);
        let checkout = match (session.workspace_kind, repo_path) {
            (WorkspaceKind::Worktree, Some(repo)) => {
                Checkout::open_worktree(Path::new(repo), path, None).ok()?
            }
            _ => Checkout::open_main(path)
                .or_else(|_| Checkout::open_standalone(path))
                .ok()?,
        };
        let push_url = checkout
            .read_remote_url("origin")
            .ok()
            .map(|u| u.as_str().to_string());
        let record = Self { checkout, push_url };
        let file = Self::file(data_dir, &session.id);
        let dir = file.parent()?;
        std::fs::create_dir_all(dir).ok()?;
        let tmp = file.with_extension("tmp");
        let json = serde_json::to_vec(&record).ok()?;
        write_private(&tmp, &json).ok()?;
        std::fs::rename(&tmp, &file).ok()?;
        Some(record)
    }

    fn origin_file(data_dir: &Path, id: &str) -> PathBuf {
        data_dir
            .join("sessions")
            .join(id)
            .join(".switchyard/origin-url")
    }

    /// Remote hosts keep only the origin URL, read on the host when the workspace was made.
    pub(crate) fn save_origin(data_dir: &Path, id: &str, url: &str) {
        let file = Self::origin_file(data_dir, id);
        if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir);
            let _ = write_private(&file, url.as_bytes());
        }
    }

    /// The origin URL pinned for a session, local or remote.
    pub(crate) fn origin_url(data_dir: &Path, id: &str) -> Option<String> {
        Self::load(data_dir, id)
            .and_then(|r| r.push_url)
            .or_else(|| {
                std::fs::read_to_string(Self::origin_file(data_dir, id))
                    .ok()
                    .map(|t| t.trim().to_string())
                    .filter(|t| !t.is_empty())
            })
    }

    pub(crate) fn load(data_dir: &Path, id: &str) -> Option<Self> {
        serde_json::from_slice(&std::fs::read(Self::file(data_dir, id)).ok()?).ok()
    }

    pub(crate) fn remote(&self) -> Result<RemoteUrl, String> {
        RemoteUrl::parse(
            self.push_url
                .as_deref()
                .ok_or("the repository had no origin remote")?,
        )
        .map_err(|e| e.to_string())
    }
}

/// What the sandbox is told about a local session's repository, and what the owner should know.
#[derive(Debug, Default)]
pub(crate) struct SessionGit {
    pub places: GitPlaces,
    pub gaps: Vec<String>,
}

/// Judges the session's repository again at every launch. A repository outside the workspace is
/// opened only when it names this checkout and is the one recorded when the session was made.
pub(crate) fn session_git(
    data_dir: &Path,
    session: &Session,
    platform: SandboxPlatform,
) -> SessionGit {
    let workspace = Path::new(&session.path);
    let mut gaps = Vec::new();
    let own = session.workspace_kind == WorkspaceKind::Scratch && session.graduated_to.is_none();
    let hold = platform == SandboxPlatform::Linux;
    let found = own_git_dirs(workspace);
    let git = found.clone().filter(|dirs| {
        dirs.git_dir == dirs.common_dir
            || GitRecord::load(data_dir, &session.id).is_some_and(|record| {
                record.checkout.git_dir == dirs.git_dir
                    && record.checkout.common_dir == dirs.common_dir
                    && record.checkout.verify().is_ok()
            })
    });
    let settled = match &git {
        Some(_) => Checkout::open_standalone(workspace)
            .and_then(|checkout| checkout.settle_pointers(hold, own))
            .map_err(|e| e.to_string()),
        None => Ok(()),
    };
    let has_pointer = std::fs::symlink_metadata(workspace.join(".git")).is_ok();
    match &git {
        Some(_) => {
            if let Err(why) = settled {
                gaps.push(format!(
                    "The files that tell git which settings to use here are not fully protected \
                     ({why}). Check this folder's .git before you use git in it."
                ));
            }
        }
        None if has_pointer => gaps.push(
            "This folder's .git does not lead to the repository recorded for this session, so \
             that repository is closed to the agent and commits here fail."
                .into(),
        ),
        _ => {}
    }
    SessionGit {
        places: git_places(workspace, git.as_ref(), platform),
        gaps,
    }
}

/// An agent ended: the owner's repository gets back the layout it had, unless another agent still
/// works in it or `starts` there (its state may still say that it failed).
fn release_git(session: &Session, others: &[Session], starts: impl Fn(&str) -> bool) {
    let path = Path::new(&session.path);
    let in_use = others.iter().any(|other| {
        other.id != session.id
            && other.host == session.host
            && (!super::is_over(other.state) || starts(&other.id))
            && same_file(Path::new(&other.path), path)
    });
    if session.workspace_kind == WorkspaceKind::Worktree || in_use {
        return;
    }
    if let Err(e) = Checkout::open_main(path).and_then(|c| c.release_pointers()) {
        tracing::debug!(session = %session.id, "git layout not released: {e}");
    }
}

/// A session whose agent is being started, whatever its stored state says.
pub(crate) struct Starting<'a> {
    engine: &'a Engine,
    id: String,
}

impl Drop for Starting<'_> {
    fn drop(&mut self) {
        let mut starting = self.engine.starting.lock().unwrap();
        if let Some(at) = starting.iter().position(|id| *id == self.id) {
            starting.swap_remove(at);
        }
    }
}

impl Engine {
    /// Hold it from before the layout is made until the state says that the agent runs.
    pub(crate) fn mark_starting(&self, id: &str) -> Starting<'_> {
        self.starting.lock().unwrap().push(id.to_string());
        Starting {
            engine: self,
            id: id.to_string(),
        }
    }

    pub(crate) fn release_git_of(&self, session: &Session) {
        // Without this an agent could start between the look and the removal.
        let _settling = self.git_layout.lock().unwrap();
        // Without the list nobody knows who else works there; the next start releases it.
        if let Ok(others) = self.store.list_sessions() {
            release_git(session, &others, |id| {
                self.starting.lock().unwrap().iter().any(|s| s == id)
            });
        }
    }

    /// Core starts: a crash may have left a repository without an agent in the layout that
    /// `session_git` made. Call after the sessions are recovered and before requests are served,
    /// so that no agent starts meanwhile. Where it cannot be told whether an agent runs, nothing
    /// changes.
    pub(crate) async fn release_left_git(&self) {
        let Ok(mut sessions) = self.store.list_sessions() else {
            return;
        };
        sessions.retain(|s| s.host == switchyard_proto::LOCAL_HOST);
        let data_dir = self.cfg.data_dir.clone();
        let read = tokio::task::spawn_blocking(move || {
            let recorded = |s: Session| {
                let record = GitRecord::load(&data_dir, &s.id).map(|r| r.checkout);
                (s, record)
            };
            sessions.into_iter().map(recorded).collect::<Vec<_>>()
        });
        let Ok(sessions) = read.await else {
            return;
        };
        let works_in = |(session, record): &(Session, Option<Checkout>), path: &Path| {
            same_file(Path::new(&session.path), path)
                || record.as_ref().is_some_and(|c| same_file(&c.path, path))
        };
        for (session, record) in &sessions {
            // A scratch folder that became a project has moved away from its record.
            let checkout = match (record, &session.graduated_to) {
                (_, Some(_)) => Checkout::open_main(Path::new(&session.path)).ok(),
                (Some(c), None) if c.verify().is_ok() => Checkout::open_main(&c.path).ok(),
                _ => None,
            };
            let Some(checkout) = checkout.filter(|c| c.git_dir.join("commondir").exists()) else {
                continue;
            };
            let mut in_use = false;
            for other in sessions.iter().filter(|s| works_in(s, &checkout.path)) {
                in_use = in_use || !super::is_over(other.0.state) || self.may_run(&other.0).await;
            }
            if in_use {
                continue;
            }
            if let Err(e) = checkout.release_pointers() {
                tracing::debug!(session = %session.id, "git layout not released: {e}");
            }
        }
    }

    /// False only when the session's agent process is known to be gone.
    async fn may_run(&self, session: &Session) -> bool {
        if self.direct() {
            // An agent of an earlier Core that used tmux has no record, and tmux is not asked.
            return self
                .run_may_remain(&session.id)
                .unwrap_or(!session.tmux_target.is_empty());
        }
        let Ok(ws) = self.workspace(&session.host) else {
            return true;
        };
        match ws.tmux_status(&session.tmux_target).await {
            Ok(Some(pane)) => !pane.dead,
            Err(_) => true,
            // This is also the answer when tmux could not be asked, so its own words decide.
            Ok(None) => {
                let binary = self.cfg.tmux_binary.as_deref();
                let Some(Ok(tmux)) = binary.map(|b| self.local_tmux(b)) else {
                    return true;
                };
                let name = session.tmux_target.clone();
                let asked = tokio::task::spawn_blocking(move || tmux.capture_pane(&name, 0)).await;
                !matches!(asked, Ok(Err(WorkspaceError::Command { message, .. }))
                    if message.starts_with("can't find session")
                        || message.starts_with("no server running"))
            }
        }
    }
}

fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?;
    f.write_all(bytes)
}

/// `owner/name` of a GitHub URL, so `gh` can be told the repository instead of reading it from
/// the agent's `.git`.
pub(crate) fn github_repo(url: &str) -> Option<String> {
    let rest = url
        .strip_prefix("https://github.com/")
        .or_else(|| url.strip_prefix("ssh://git@github.com/"))
        .or_else(|| url.strip_prefix("git@github.com:"))?;
    let rest = rest.trim_end_matches('/').trim_end_matches(".git");
    let mut parts = rest.split('/');
    let (owner, name) = (parts.next()?, parts.next()?);
    let ok = |s: &str| {
        !s.is_empty()
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
    };
    (parts.next().is_none() && ok(owner) && ok(name)).then(|| format!("{owner}/{name}"))
}

#[cfg(test)]
mod tests {
    use super::github_repo;

    #[test]
    fn github_urls_become_owner_slash_name_and_other_hosts_do_not() {
        assert_eq!(
            github_repo("https://github.com/acme/app.git").as_deref(),
            Some("acme/app")
        );
        assert_eq!(
            github_repo("git@github.com:acme/app.git").as_deref(),
            Some("acme/app")
        );
        assert_eq!(github_repo("https://example.com/acme/app"), None);
        assert_eq!(github_repo("https://github.com/acme/app/extra"), None);
    }
}
