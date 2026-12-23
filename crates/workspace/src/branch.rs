//! One commit on a branch of Switchyard's own, made in a worktree that is removed again. The
//! owner's checkout, its index and its branch are not touched, and nothing is ever forced.

use crate::git::Git;
use crate::{Result, WorkspaceError};
use std::path::{Path, PathBuf};
use std::time::Duration;

const LIMIT: Duration = Duration::from_secs(120);

fn refused(message: impl Into<String>) -> WorkspaceError {
    WorkspaceError::Command {
        program: "git".into(),
        message: message.into(),
    }
}

/// The base branch of a repository: its name, and the revision to start from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Base {
    pub name: String,
    /// `origin/<name>` when there is one: what is not pushed is not part of it.
    pub rev: String,
}

impl Git {
    pub fn is_repository(&self, dir: &Path) -> bool {
        self.run(dir, &["rev-parse", "--git-dir"]).is_ok()
    }

    /// The repository and its other worktrees.
    pub fn worktree_folders(&self, repo: &Path) -> Vec<PathBuf> {
        let listed = self.run(repo, &["worktree", "list", "--porcelain"]);
        listed
            .unwrap_or_default()
            .lines()
            .filter_map(|l| l.strip_prefix("worktree "))
            .map(PathBuf::from)
            .collect()
    }

    pub fn base_of(&self, repo: &Path) -> Option<Base> {
        let head = |name: &str| {
            self.run(repo, &["symbolic-ref", "--quiet", "--short", name])
                .ok()
        };
        let there = head("refs/remotes/origin/HEAD")
            .and_then(|name| Some(name.strip_prefix("origin/")?.to_string()));
        let exists = |name: &str| self.commit_of(repo, name).is_some();
        let name = there.or_else(|| {
            let usual = ["main", "master"];
            let known = usual
                .into_iter()
                .find(|n| exists(&format!("refs/remotes/origin/{n}")) || exists(n));
            known.map(str::to_string).or_else(|| head("HEAD"))
        })?;
        let remote = format!("origin/{name}");
        let rev = if exists(&format!("refs/remotes/{remote}")) {
            remote
        } else {
            name.clone()
        };
        exists(&rev).then_some(Base { name, rev })
    }

    /// Brings the remote-tracking branches up to date. What cannot be fetched stays as it was.
    pub fn fetch_origin(&self, repo: &Path) {
        if self.origin_url(repo).is_some() {
            let args = ["fetch", "--quiet", "--prune", "origin"];
            let _ = self.output(repo, &args, &[], LIMIT);
        }
    }

    /// The text of a file as `rev` has it.
    pub fn file_at(&self, repo: &Path, rev: &str, file: &str) -> Option<String> {
        let spec = format!("{rev}:{file}");
        let args = ["cat-file", "blob", &spec];
        Some(self.output(repo, &args, &[], LIMIT).ok()?.text())
    }

    /// Commits what `write` changes on `branch`, which starts at `base` or goes on where it is,
    /// with `base` merged in. `write` answers the files it wrote; with none, nothing changes.
    /// `scratch` is a folder that does not exist yet, outside the repository.
    pub fn commit_on_branch(
        &self,
        repo: &Path,
        scratch: &Path,
        branch: &str,
        base: &str,
        message: &str,
        write: impl FnOnce(&Path) -> std::io::Result<Vec<String>>,
    ) -> Result<Vec<String>> {
        let full = format!("refs/heads/{branch}");
        let listed = self.run(repo, &["worktree", "list", "--porcelain"])?;
        if listed.lines().any(|l| l == format!("branch {full}")) {
            return Err(refused(format!(
                "the branch {branch} is checked out; switch that folder to another branch"
            )));
        }
        let old = self.commit_of(repo, &full);
        let there = self.commit_of(repo, &format!("refs/remotes/origin/{branch}"));
        let contains = |a: &str, b: &str| {
            self.run(repo, &["merge-base", "--is-ancestor", b, a])
                .is_ok()
        };
        let start = match (&old, &there) {
            (Some(old), Some(there)) if contains(there, old) => there.clone(),
            (Some(old), _) => old.clone(),
            (None, Some(there)) => there.clone(),
            (None, None) => base.to_string(),
        };
        let folder = scratch.to_string_lossy();
        self.output(
            repo,
            &["worktree", "add", "--quiet", "--detach", &folder, &start],
            &[],
            LIMIT,
        )?;
        let done = self.commit_there(scratch, base, message, write);
        let done = done.and_then(|files| {
            if !files.is_empty() {
                let new = self.run(scratch, &["rev-parse", "HEAD"])?;
                // Only when the branch is still where it was.
                let old = old.clone().unwrap_or_default();
                self.run(repo, &["update-ref", &full, &new, &old])?;
            }
            Ok(files)
        });
        // Best effort: a worktree that stays is only in Switchyard's own data folder.
        let _ = self.run(repo, &["worktree", "remove", "--force", &folder]);
        done
    }

    fn commit_there(
        &self,
        dir: &Path,
        base: &str,
        message: &str,
        write: impl FnOnce(&Path) -> std::io::Result<Vec<String>>,
    ) -> Result<Vec<String>> {
        // Where both changed the same lines, the base branch is right.
        let merge = ["merge", "--quiet", "--no-edit", "-X", "theirs", base];
        self.output(dir, &merge, &[], LIMIT)?;
        let files = write(dir)?;
        if files.is_empty() {
            return Ok(files);
        }
        let mut add = vec!["add", "--force", "--"];
        add.extend(files.iter().map(String::as_str));
        self.run(dir, &add)?;
        // With the owner's identity and the repository's hooks; their words are passed on.
        let done = self.output(dir, &["commit", "--quiet", "-m", message], &[1], LIMIT)?;
        if done.code != 0 {
            let said = format!(
                "{}\n{}",
                String::from_utf8_lossy(&done.stderr).trim(),
                done.text()
            );
            return Err(refused(format!("the commit was refused: {}", said.trim())));
        }
        Ok(files)
    }
}
