//! The git layout and push URL of a session, recorded on the agent's computer when the session is
//! created, and what follows from it there: the sandbox's git places, the diff, and giving the
//! owner's repository its layout back.
//!
//! The agent controls its workspace, including `.git`. Nobody therefore decides later where to
//! push or which repository to read from what is found there: the record is used, which lives in
//! the session's private directory, and all git runs through `switchyard_workspace::safegit`.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use switchyard_policies::{git_places, own_git_dirs, GitPlaces, SandboxPlatform};
use switchyard_proto::{Session, WorkspaceKind};
use switchyard_workspace::safegit::{same_file, Checkout, RemoteUrl};

/// What Core says about a session whose repository is looked at.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitSession {
    pub id: String,
    pub path: String,
    pub kind: WorkspaceKind,
    pub repo: Option<String>,
    /// A scratch folder that became a project of the owner.
    pub graduated: bool,
}

impl From<&Session> for GitSession {
    fn from(session: &Session) -> Self {
        Self {
            id: session.id.clone(),
            path: session.path.clone(),
            kind: session.workspace_kind,
            repo: session.repo_path.clone(),
            graduated: session.graduated_to.is_some(),
        }
    }
}

/// The private directory of a session under Switchyard's data folder. Ids Core made are plain;
/// anything that could leave the folder is refused.
pub fn session_dir(data_dir: &Path, id: &str) -> Option<PathBuf> {
    let plain = !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    plain.then(|| data_dir.join("sessions").join(id))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GitRecord {
    pub checkout: Checkout,
    /// `remote.origin.url` as it was when the session was created.
    pub push_url: Option<String>,
}

impl GitRecord {
    fn file(data_dir: &Path, id: &str) -> Option<PathBuf> {
        Some(session_dir(data_dir, id)?.join(".switchyard/git.json"))
    }

    /// Records the checkout of a freshly created workspace. A folder that is not a git
    /// repository simply has no record.
    pub fn capture(data_dir: &Path, session: &GitSession) -> Option<Self> {
        let path = Path::new(&session.path);
        let checkout = match (session.kind, &session.repo) {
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
        let file = Self::file(data_dir, &session.id)?;
        let dir = file.parent()?;
        std::fs::create_dir_all(dir).ok()?;
        let tmp = file.with_extension("tmp");
        let json = serde_json::to_vec(&record).ok()?;
        write_private(&tmp, &json).ok()?;
        std::fs::rename(&tmp, &file).ok()?;
        Some(record)
    }

    pub fn load(data_dir: &Path, id: &str) -> Option<Self> {
        serde_json::from_slice(&std::fs::read(Self::file(data_dir, id)?).ok()?).ok()
    }

    pub fn remote(&self) -> Result<RemoteUrl, String> {
        RemoteUrl::parse(
            self.push_url
                .as_deref()
                .ok_or("the repository had no origin remote")?,
        )
        .map_err(|e| e.to_string())
    }
}

/// What the sandbox is told about a session's repository, and what the owner should know.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct SessionGit {
    pub places: GitPlaces,
    pub gaps: Vec<String>,
}

/// Judges the session's repository again at every launch. A repository outside the workspace is
/// opened only when it names this checkout and is the one recorded when the session was made.
/// Core lets nothing else settle or release the layouts of this computer meanwhile.
pub fn session_git(data_dir: &Path, session: &GitSession, platform: SandboxPlatform) -> SessionGit {
    let workspace = Path::new(&session.path);
    let mut gaps = Vec::new();
    let own = session.kind == WorkspaceKind::Scratch && !session.graduated;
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

/// An agent ended: the owner's repository gets back the layout it had, unless another agent works
/// in one of `in_use`, as Core knows them.
pub fn release_git(session: &GitSession, in_use: &[String]) {
    let path = Path::new(&session.path);
    let used = in_use.iter().any(|other| same_file(Path::new(other), path));
    if session.kind == WorkspaceKind::Worktree || used {
        return;
    }
    if let Err(e) = Checkout::open_main(path).and_then(|c| c.release_pointers()) {
        tracing::debug!(session = %session.id, "git layout not released: {e}");
    }
}

/// A crash or a lost connection may have left a repository without an agent in the layout that
/// `session_git` made. `runs` says whether an agent works, or may work, in the session at that
/// place of the list.
pub fn release_left_git(data_dir: &Path, sessions: &[GitSession], runs: impl Fn(usize) -> bool) {
    let record = |s: &GitSession| GitRecord::load(data_dir, &s.id).map(|r| r.checkout);
    let records: Vec<Option<Checkout>> = sessions.iter().map(record).collect();
    for (session, record) in sessions.iter().zip(&records) {
        // A scratch folder that became a project has moved away from its record.
        let checkout = match record {
            _ if session.graduated => Checkout::open_main(Path::new(&session.path)).ok(),
            Some(c) if c.verify().is_ok() => Checkout::open_main(&c.path).ok(),
            _ => None,
        };
        let Some(checkout) = checkout.filter(|c| c.git_dir.join("commondir").exists()) else {
            continue;
        };
        let works_here = |at: usize| {
            same_file(Path::new(&sessions[at].path), &checkout.path)
                || records[at]
                    .as_ref()
                    .is_some_and(|c| same_file(&c.path, &checkout.path))
        };
        // Every one is asked: the answer can also note that a run is gone.
        let working = (0..sessions.len()).filter(|at| works_here(*at) && runs(*at));
        if working.count() > 0 {
            continue;
        }
        if let Err(e) = checkout.release_pointers() {
            tracing::debug!(session = %session.id, "git layout not released: {e}");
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
