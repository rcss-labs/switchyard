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

/// The branch a commit goes to.
#[derive(Debug, Clone, Copy)]
pub struct OwnBranch<'a> {
    pub name: &'a str,
    /// Its tip when it was last pushed.
    pub published: Option<&'a str>,
}

/// The name of a base branch without the remote it was taken from: GitHub and the refs of a
/// repository know `origin/dev` as `dev`.
pub fn plain_base(base: &str) -> &str {
    base.strip_prefix("origin/").unwrap_or(base)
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

    fn head_name(&self, repo: &Path, head: &str) -> Option<String> {
        self.run(repo, &["symbolic-ref", "--quiet", "--short", head])
            .ok()
    }

    /// The default branch as `origin/HEAD` names it, or the usual one.
    fn default_name(&self, repo: &Path) -> Option<String> {
        let exists = |name: &str| self.commit_of(repo, name).is_some();
        // It can name a branch that was renamed there and is gone here.
        let there = self
            .head_name(repo, "refs/remotes/origin/HEAD")
            .filter(|name| exists(&format!("refs/remotes/{name}")))
            .and_then(|name| Some(name.strip_prefix("origin/")?.to_string()));
        there.or_else(|| {
            let known = ["main", "master"]
                .into_iter()
                .find(|n| exists(&format!("refs/remotes/origin/{n}")) || exists(n));
            known.map(str::to_string)
        })
    }

    pub fn base_of(&self, repo: &Path) -> Option<Base> {
        let exists = |name: &str| self.commit_of(repo, name).is_some();
        let name = self
            .default_name(repo)
            .or_else(|| self.head_name(repo, "HEAD"))?;
        let remote = format!("origin/{name}");
        let rev = if exists(&format!("refs/remotes/{remote}")) {
            remote
        } else {
            name.clone()
        };
        exists(&rev).then_some(Base { name, rev })
    }

    /// `configured` when it is there, otherwise the repository's default branch; either as the
    /// local one, or as `origin/<name>` when it was never checked out. `None` when there is
    /// neither, or when a clone does not say which branch is its default.
    pub fn base_or_default(&self, repo: &Path, configured: &str) -> Option<String> {
        let there = |name: &str| {
            let remote = format!("origin/{name}");
            if self.commit_of(repo, name).is_some() {
                return Some(name.to_string());
            }
            self.commit_of(repo, &format!("refs/remotes/{remote}"))
                .map(|_| remote)
        };
        there(configured).or_else(|| {
            let default = self.default_name(repo).or_else(|| {
                // What is checked out of a clone may be anybody's unfinished work.
                let remotes = self.run(repo, &["remote"]).ok()?;
                let own = remotes.is_empty();
                own.then(|| self.head_name(repo, "HEAD")).flatten()
            })?;
            there(&default)
        })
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

    /// Removes a worktree that `commit_on_branch` made and did not get to remove.
    pub fn remove_leftover_worktree(&self, worktree: &Path) -> Result<()> {
        let args = ["rev-parse", "--path-format=absolute", "--git-common-dir"];
        let repository = PathBuf::from(self.run(worktree, &args)?);
        let folder = worktree.to_string_lossy();
        self.run(&repository, &["worktree", "remove", "--force", &folder])?;
        Ok(())
    }

    pub fn branch_tip(&self, repo: &Path, branch: &str) -> Option<String> {
        self.commit_of(repo, &format!("refs/heads/{branch}"))
    }

    /// Whether `origin` answers that it has no such branch. No answer is no.
    fn gone_from_origin(&self, repo: &Path, full: &str) -> bool {
        self.origin_url(repo).is_some()
            && self
                .run(repo, &["ls-remote", "origin", full])
                .is_ok_and(|listed| listed.is_empty())
    }

    /// Commits what `write` changes on `branch`, which starts at `base` or goes on where it is,
    /// with `base` merged in. A branch that was pushed at `published` and is gone from `origin`
    /// was closed there: it starts from `base` again, and `write` is told. `write` answers the
    /// files it wrote; with none, a branch that goes on does not change.
    /// `scratch` is a folder that does not exist yet, outside the repository.
    pub fn commit_on_branch(
        &self,
        repo: &Path,
        scratch: &Path,
        branch: OwnBranch<'_>,
        base: &str,
        message: &str,
        write: impl FnOnce(&Path, bool) -> std::io::Result<Vec<String>>,
    ) -> Result<Vec<String>> {
        let OwnBranch {
            name: branch,
            published,
        } = branch;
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
        let anew = published
            .is_some_and(|sent| old.as_ref().is_some_and(|old| contains(old, sent)))
            && self.gone_from_origin(repo, &full);
        let start = match (&old, &there) {
            _ if anew => base.to_string(),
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
        let done = self.commit_there(scratch, base, message, |dir| write(dir, anew));
        let done = done.and_then(|files| {
            if !files.is_empty() || anew {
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
