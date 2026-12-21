//! The git layout and push URL of a local session, recorded when the session is created.
//!
//! The agent controls its workspace, including `.git`. Core therefore never decides later where
//! to push or which repository to read from what it finds there: it uses this record, which lives
//! in the session's private directory, and all git runs through `switchyard_workspace::safegit`.

use super::*;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use switchyard_proto::WorkspaceKind;
use switchyard_workspace::safegit::{Checkout, RemoteUrl};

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
