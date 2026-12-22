//! The git layout of the sessions: when it is recorded, made for an agent and given back. The work
//! itself is done on the agent's computer (`switchyard_runner::gitrec`); Core knows which agents
//! run and keeps the origin URL that was pinned.

use super::*;
use std::path::{Path, PathBuf};
use switchyard_proto::LOCAL_HOST;
use switchyard_runner::gitrec::{self, GitSession};
pub(crate) use switchyard_runner::gitrec::{GitRecord, SessionGit};

fn origin_file(data_dir: &Path, id: &str) -> PathBuf {
    data_dir
        .join("sessions")
        .join(id)
        .join(".switchyard/origin-url")
}

/// The origin URL of a session on another host, as it was when the workspace was made. Kept here,
/// because every tool call is judged with it.
pub(crate) fn save_origin(data_dir: &Path, id: &str, url: &str) {
    let file = origin_file(data_dir, id);
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
        let _ = write_private(&file, url.as_bytes());
    }
}

/// The origin URL pinned for a session, local or remote.
pub(crate) fn origin_url(data_dir: &Path, id: &str) -> Option<String> {
    GitRecord::load(data_dir, id)
        .and_then(|r| r.push_url)
        .or_else(|| {
            std::fs::read_to_string(origin_file(data_dir, id))
                .ok()
                .map(|t| t.trim().to_string())
                .filter(|t| !t.is_empty())
        })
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

    /// Pins the git layout and push URL of a new workspace, on its computer; the agent controls
    /// the workspace from then on.
    pub(crate) async fn record_git(&self, session: &Session, ws: &Workspace) -> Result<(), String> {
        let origin = ws.record_git(session.into()).await.map_err(|e| e.0)?;
        if let (Some(url), true) = (origin, session.host != LOCAL_HOST) {
            let (data_dir, id) = (self.cfg.data_dir.clone(), session.id.clone());
            let _ = tokio::task::spawn_blocking(move || save_origin(&data_dir, &id, &url)).await;
        }
        Ok(())
    }

    /// What the sandbox may write of the session's repository, judged on its computer.
    pub(crate) async fn session_git(
        &self,
        session: &Session,
        ws: &Workspace,
    ) -> Result<SessionGit, String> {
        if session.host != LOCAL_HOST {
            let turn = self.git_turn(&session.host);
            let _settling = turn.lock().await;
            return ws.session_git(session.into()).await.map_err(|e| e.0);
        }
        let (data_dir, git, engine) = (self.cfg.data_dir.clone(), session.into(), self.arc());
        tokio::task::spawn_blocking(move || {
            let _settling = engine.git_layout.lock().unwrap();
            gitrec::session_git(
                &data_dir,
                &git,
                switchyard_policies::SandboxPlatform::host(),
            )
        })
        .await
        .map_err(|e| e.to_string())
    }

    /// One at a time on every host: without this an agent could start between the look at who
    /// works in a repository and the release of its layout.
    fn git_turn(&self, host: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut turns = self.git_turns.lock().unwrap();
        turns.entry(host.to_string()).or_default().clone()
    }

    /// The folders on the session's host in which other agents work or are being started.
    fn folders_in_use(&self, session: &Session) -> Option<Vec<String>> {
        let others = self.store.list_sessions().ok()?;
        let starting = self.starting.lock().unwrap();
        let works = |s: &Session| {
            s.id != session.id
                && s.host == session.host
                && (!super::is_over(s.state) || starting.contains(&s.id))
        };
        let others = others.into_iter().filter(works);
        Some(others.map(|s| s.path).collect())
    }

    pub(crate) fn release_git_of(&self, session: &Session) {
        let _settling = self.git_layout.lock().unwrap();
        // Without the list nobody knows who else works there; the next start releases it.
        if let Some(in_use) = self.folders_in_use(session) {
            gitrec::release_git(&session.into(), &in_use);
        }
    }

    /// The same on another host. When it cannot be asked, the next connection does it.
    pub(crate) async fn release_git_on_host(&self, session: &Session, ws: &Workspace) {
        let turn = self.git_turn(&session.host);
        let _settling = turn.lock().await;
        if let Some(in_use) = self.folders_in_use(session) {
            let _ = ws.release_git(session.into(), in_use).await;
        }
    }

    /// Core starts: a crash may have left a repository without an agent in the layout that
    /// `session_git` made. Call after the sessions are recovered and before requests are served,
    /// so that no agent starts meanwhile. Where it cannot be told whether an agent runs, nothing
    /// changes.
    pub(crate) async fn release_left_git(&self) {
        let sessions = self.sessions_on(LOCAL_HOST);
        let (data_dir, engine) = (self.cfg.data_dir.clone(), self.arc());
        let _ = tokio::task::spawn_blocking(move || {
            let git: Vec<GitSession> = sessions.iter().map(GitSession::from).collect();
            gitrec::release_left_git(&data_dir, &git, |at| engine.works(&sessions[at]));
        })
        .await;
    }

    /// A host is connected again: agents may have ended there while nobody could be told.
    pub(crate) async fn release_left_git_on(&self, host: &str) {
        let Ok(ws) = self.workspace(host) else {
            return;
        };
        let turn = self.git_turn(host);
        let _settling = turn.lock().await;
        let with_state = |s: Session| {
            let starts = self.starting.lock().unwrap().contains(&s.id);
            (GitSession::from(&s), starts || self.works(&s))
        };
        let sessions = self.sessions_on(host).into_iter().map(with_state);
        let sessions: Vec<(GitSession, bool)> = sessions.collect();
        if !sessions.is_empty() {
            let _ = ws.release_left_git(sessions).await;
        }
    }

    fn sessions_on(&self, host: &str) -> Vec<Session> {
        let mut sessions = self.store.list_sessions().unwrap_or_default();
        // One whose preparation was given up has no path any more, but still its record.
        sessions.retain(|s| s.host == host);
        sessions
    }

    fn works(&self, session: &Session) -> bool {
        !super::is_over(session.state) || self.may_run(session)
    }

    /// False only when the session's agent process is known to be gone.
    fn may_run(&self, session: &Session) -> bool {
        // An agent that an earlier version ran in tmux has no record.
        self.run_may_remain(&session.id)
            .unwrap_or_else(|| self.old_agent_remains(session).is_some())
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
            && !matches!(s, "." | "..")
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
        assert_eq!(github_repo("https://github.com/acme/.."), None);
        assert_eq!(github_repo("https://me:secret@github.com/acme/app"), None);
    }
}
