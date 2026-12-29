//! Git worktrees, scratch folders, diffs, graduate and discard, with the owner's own `git`.
//!
//! Git runs as it does in the owner's terminal: their configuration, hooks and filters apply. It
//! only never asks on a terminal, ignores `GIT_*` variables of whoever started Switchyard, and
//! does not run for ever.

use crate::{Result, WorkspaceError};
use chrono::NaiveDate;
use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub mod ignored;
mod watch;
pub use watch::{ChangedFile, Changes};

const EXCLUDE_LINE: &str = ".switchyard/";
/// What an ended git command says.
pub(crate) const TOOK_TOO_LONG: &str = "took too long";
pub(crate) const QUICK: Duration = Duration::from_secs(60);
/// For what copies files or talks to another computer.
pub(crate) const LONG: Duration = Duration::from_secs(600);
const MAX_OUTPUT: usize = 16 * 1024 * 1024;
/// Untracked files larger than this are listed, not diffed.
const MAX_UNTRACKED_FILE: u64 = 1024 * 1024;
const MAX_UNTRACKED_FILES: usize = 500;
const IMPORT_MESSAGE: &str = "chore: import scratch folder into a repository";

fn invalid(what: &'static str, reason: impl Into<String>) -> WorkspaceError {
    WorkspaceError::Invalid {
        what,
        reason: reason.into(),
    }
}

fn not_a_repository(error: &WorkspaceError) -> bool {
    matches!(error, WorkspaceError::Command { message, .. } if message.contains("not a git repository"))
}

/// Opens a regular file, without waiting for the other end of a pipe.
fn open_regular(
    options: &mut fs::OpenOptions,
    path: &Path,
    follow_link: bool,
) -> std::io::Result<fs::File> {
    let no_follow = if follow_link { 0 } else { libc::O_NOFOLLOW };
    let file = options
        .custom_flags(no_follow | libc::O_NONBLOCK)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(std::io::Error::other(format!(
            "{} is not a regular file",
            path.display()
        )));
    }
    Ok(file)
}

// ---------------------------------------------------------------- naming

/// Lowercase, hyphen-separated, `[a-z0-9-]` only.
pub fn slugify(text: &str) -> String {
    let mut slug = String::new();
    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
        } else if !slug.ends_with('-') {
            slug.push('-');
        }
    }
    slug.trim_matches('-').to_string()
}

/// `DO-4631` + `Dev Mongo to DocDB` becomes `DO-4631-dev-mongo-to-docdb`.
/// The ticket key keeps its case; anything outside `[A-Za-z0-9_-]` is replaced.
pub fn branch_name(key: &str, title: &str) -> String {
    let key: String = key
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let key = key.trim_matches('-');
    let mut title = slugify(title);
    if title.len() > 40 {
        title.truncate(40);
        title = title.trim_end_matches('-').to_string();
    }
    match (key.is_empty(), title.is_empty()) {
        (true, true) => "task".to_string(),
        (true, false) => title,
        (false, true) => key.to_string(),
        (false, false) => format!("{key}-{title}"),
    }
}

pub fn scratch_branch_name(date: NaiveDate, n: u32) -> String {
    format!("scratch/{}-{}", date.format("%Y-%m-%d"), n)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diff {
    /// The commit the patch is relative to.
    pub base: String,
    pub patch: String,
}

/// The owner's `git`.
#[derive(Debug, Clone, Default)]
pub struct Git {
    env: BTreeMap<String, String>,
}

impl Git {
    /// `env` is what the owner's shell adds to the environment of this process, so that git finds
    /// the filters and credential helpers it finds in their terminal.
    pub fn new(env: BTreeMap<String, String>) -> Self {
        Self { env }
    }

    fn command(&self, dir: &Path) -> Command {
        let mut cmd = Command::new("git");
        cmd.envs(&self.env);
        let inherited = std::env::vars_os().map(|(name, _)| name);
        for name in inherited.chain(self.env.keys().map(Into::into)) {
            if name.to_string_lossy().starts_with("GIT_") {
                cmd.env_remove(name);
            }
        }
        cmd.env("GIT_TERMINAL_PROMPT", "0")
            .env("LC_ALL", "C")
            .current_dir(dir)
            .arg("--no-pager");
        switchyard_proto::process::close_inherited_fds(&mut cmd);
        cmd
    }

    /// Runs git; exit codes in `ok_codes` count as success besides 0.
    pub(crate) fn output(
        &self,
        dir: &Path,
        args: &[&str],
        ok_codes: &[i32],
        limit: Duration,
    ) -> Result<Out> {
        let mut cmd = self.command(dir);
        cmd.args(args);
        let out = run_bounded(cmd, MAX_OUTPUT, limit)?;
        if out.over_cap || out.code == 0 || ok_codes.contains(&out.code) {
            return Ok(out);
        }
        let message = if out.timed_out {
            TOOK_TOO_LONG.to_string()
        } else {
            String::from_utf8_lossy(&out.stderr).trim().to_string()
        };
        Err(WorkspaceError::Command {
            program: format!("git {}", args.first().copied().unwrap_or("")),
            message,
        })
    }

    pub(crate) fn run(&self, dir: &Path, args: &[&str]) -> Result<String> {
        Ok(self.output(dir, args, &[], QUICK)?.text())
    }

    pub(crate) fn commit_of(&self, dir: &Path, name: &str) -> Option<String> {
        let name = format!("{name}^{{commit}}");
        let args = [
            "rev-parse",
            "--verify",
            "--quiet",
            "--end-of-options",
            &name,
        ];
        self.run(dir, &args).ok()
    }

    /// First `scratch/<date>-<n>` that does not exist as a local branch of `repo`.
    pub fn next_scratch_branch(&self, repo: &Path, date: NaiveDate) -> Result<String> {
        let taken = self.run(
            repo,
            &[
                "for-each-ref",
                "--format=%(refname:short)",
                "refs/heads/scratch",
            ],
        )?;
        (1..10_000)
            .map(|n| scratch_branch_name(date, n))
            .find(|name| !taken.lines().any(|t| t == name))
            .ok_or_else(|| invalid("scratch branch", "no free number"))
    }

    /// The same for a folder that Switchyard did not make, when it is in a work tree.
    pub fn ignore_state_dir_in_work_tree(&self, dir: &Path) -> Result<()> {
        match self.run(dir, &["rev-parse", "--is-inside-work-tree"]) {
            Ok(answer) if answer.trim() == "true" => self.ignore_state_dir(dir, false),
            Ok(_) => Ok(()),
            Err(e) if not_a_repository(&e) => Ok(()),
            Err(e) => Err(e),
        }
    }

    /// Whether git has files below `.switchyard` in its index, or cannot say.
    pub fn state_dir_is_tracked(&self, dir: &Path) -> bool {
        match self.run(dir, &["ls-files", "--", ".switchyard"]) {
            Ok(files) => !files.is_empty(),
            Err(e) => !not_a_repository(&e),
        }
    }

    /// Keeps Switchyard's own files in a workspace out of `git status`. The exclude file can be
    /// the owner's own: it is only added to, and only when it is a regular file.
    /// `follow_link`: a link there, as dotfile managers make, is written through.
    fn ignore_state_dir(&self, dir: &Path, follow_link: bool) -> Result<()> {
        let file = dir.join(self.run(dir, &["rev-parse", "--git-path", "info/exclude"])?);
        let mut text = Vec::new();
        match open_regular(fs::OpenOptions::new().read(true), &file, follow_link) {
            Ok(mut open) => {
                open.read_to_end(&mut text)?;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
        let mut lines = text.split(|byte| *byte == b'\n');
        if lines.any(|line| line.trim_ascii() == EXCLUDE_LINE.as_bytes()) {
            return Ok(());
        }
        let ended = text.is_empty() || text.ends_with(b"\n");
        let start = if ended { "" } else { "\n" };
        if let Some(info) = file.parent() {
            fs::create_dir_all(info)?;
        }
        let mut append = fs::OpenOptions::new();
        append.append(true).create(true);
        let mut open = open_regular(&mut append, &file, follow_link)?;
        Ok(open.write_all(format!("{start}{EXCLUDE_LINE}\n").as_bytes())?)
    }

    /// Creates `<worktree_root>/<branch with '/' as '-'>` on a new `branch` from `base`.
    pub fn create_worktree(
        &self,
        repo: &Path,
        worktree_root: &Path,
        branch: &str,
        base: &str,
    ) -> Result<PathBuf> {
        if self.commit_of(repo, base).is_none() {
            return Err(invalid("base branch", format!("{base:?} does not exist")));
        }
        fs::create_dir_all(worktree_root)?;
        let destination = fs::canonicalize(worktree_root)?.join(branch.replace('/', "-"));
        if fs::symlink_metadata(&destination).is_ok() {
            return Err(WorkspaceError::DestinationExists(destination));
        }
        let path = destination.to_string_lossy();
        let args = [
            "worktree",
            "add",
            "--no-track",
            "-b",
            branch,
            "--",
            &path,
            base,
        ];
        self.output(repo, &args, &[], LONG)?;
        self.ignore_state_dir(&destination, true)?;
        Ok(destination)
    }

    /// Whether the work tree differs from HEAD, including untracked files.
    pub fn is_dirty(&self, path: &Path) -> Result<bool> {
        let args = ["status", "--porcelain", "--untracked-files=all"];
        let out = self.output(path, &args, &[], QUICK)?;
        Ok(out.over_cap || !out.stdout.is_empty())
    }

    /// Removes a linked worktree and keeps its branch. One with uncommitted changes, with
    /// ignored files that are not build output, or with commits that only it holds is only
    /// removed with `force`.
    pub fn remove_worktree(&self, repo: &Path, path: &Path, force: bool) -> Result<()> {
        if !force {
            return self.remove_clean_worktree(repo, path, &[]);
        }
        self.run_remove(repo, path, force)
    }

    /// Removes a worktree that holds nothing to lose; `build_names` are what else counts as
    /// build output.
    pub fn remove_clean_worktree(
        &self,
        repo: &Path,
        path: &Path,
        build_names: &[String],
    ) -> Result<()> {
        if path.exists() && self.is_dirty(path)? {
            return Err(WorkspaceError::Dirty(path.to_path_buf()));
        }
        if path.exists() {
            crate::copies::only_one_disk(path)?;
            let changed = self.hidden_changes(path)?;
            if changed.files > 0 {
                return Err(WorkspaceError::Keeps(changed.said("changed")));
            }
            let ignored = self.ignored_work(path, build_names)?;
            if ignored.files > 0 {
                return Err(WorkspaceError::Keeps(ignored.said("git ignores")));
            }
            let stray = self.stray_commits(path)?;
            if stray.files > 0 {
                let what = match stray.files {
                    1 => "1 commit made here is".to_string(),
                    n => format!("{n} commits made here are"),
                };
                let names = stray.names.join(", ");
                let why = format!("{what} on no branch: {names}");
                return Err(WorkspaceError::Keeps(why));
            }
        }
        match self.run_remove(repo, path, false) {
            Err(_) if self.is_gone(repo, path) => Ok(()),
            result => result,
        }
    }

    /// Whether nothing is left of a worktree: no folder, and git does not name it. One that git
    /// still names may only be out of reach, as a locked one on a disk that is not connected.
    fn is_gone(&self, repo: &Path, path: &Path) -> bool {
        let missing =
            fs::symlink_metadata(path).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound);
        // Git names the real path; the folder it was in may still be there to ask.
        let real = |path: &Path| match (path.parent().map(fs::canonicalize), path.file_name()) {
            (Some(Ok(parent)), Some(name)) => parent.join(name),
            _ => path.to_path_buf(),
        };
        missing
            && self
                .linked(repo)
                .is_ok_and(|all| all.iter().all(|w| real(&w.path) != real(path)))
    }

    fn run_remove(&self, repo: &Path, path: &Path, force: bool) -> Result<()> {
        let shown = path.to_string_lossy();
        let mut args = vec!["worktree", "remove"];
        if force {
            args.push("--force");
        }
        args.extend(["--", &shown]);
        self.output(repo, &args, &[], LONG)?;
        Ok(())
    }

    /// Deletes `branch` only when it holds nothing of its own: every commit on it is already in
    /// `base`. Used to undo a worktree that never ran an agent. Returns whether it was deleted.
    pub fn delete_branch_without_commits(
        &self,
        repo: &Path,
        branch: &str,
        base: &str,
    ) -> Result<bool> {
        let tip = self.commit_of(repo, &format!("refs/heads/{branch}"));
        let (Some(tip), Some(base)) = (tip, self.commit_of(repo, base)) else {
            return Ok(false);
        };
        let own = self.run(repo, &["rev-list", "--count", &format!("{base}..{tip}")])?;
        if own != "0" {
            return Ok(false);
        }
        self.run(repo, &["branch", "-D", "--", branch])?;
        Ok(true)
    }

    /// How many commits `HEAD` has that `base` has not; `None` when one of them is not there.
    pub fn commits_since(&self, path: &Path, base: &str) -> Result<Option<u32>> {
        let (Some(base), Some(head)) = (self.commit_of(path, base), self.commit_of(path, "HEAD"))
        else {
            return Ok(None);
        };
        let range = format!("{base}..{head}");
        Ok(self
            .run(path, &["rev-list", "--count", &range])?
            .parse()
            .ok())
    }

    /// Patch of the working tree against the merge base with `base_branch`, including untracked
    /// files. Large files are listed rather than diffed, and the total is capped.
    pub fn diff_vs_base(&self, path: &Path, base_branch: &str) -> Result<Diff> {
        // Paths in the patch and of the untracked files are relative to the top of the work tree.
        let top = PathBuf::from(self.run(path, &["rev-parse", "--show-toplevel"])?);
        // Without the base branch or a first commit everything shows as added.
        let base = match (
            self.commit_of(&top, base_branch),
            self.commit_of(&top, "HEAD"),
        ) {
            (Some(base), Some(head)) => self.run(&top, &["merge-base", &base, &head])?,
            _ => self.run(&top, &["hash-object", "-t", "tree", "/dev/null"])?,
        };
        let plain = ["--no-color", "--no-ext-diff"];
        let tracked = self.output(&top, &["diff", plain[0], plain[1], &base], &[], QUICK)?;
        let mut patch = String::from_utf8_lossy(&tracked.stdout).into_owned();
        if tracked.over_cap {
            patch.push_str("\n[diff truncated]\n");
        }
        let args = ["ls-files", "--others", "--exclude-standard", "-z"];
        let untracked = self.output(&top, &args, &[], QUICK)?;
        if untracked.over_cap {
            patch.push_str("[untracked file list truncated]\n");
        }
        let names = untracked.stdout.split(|b| *b == 0);
        for (count, name) in names.filter(|n| !n.is_empty()).enumerate() {
            let name = String::from_utf8_lossy(name).into_owned();
            if count >= MAX_UNTRACKED_FILES {
                patch.push_str("[more untracked files not shown]\n");
                break;
            }
            // A pipe or a device would never end, and a nested repository is a folder.
            match fs::symlink_metadata(top.join(&name)) {
                Ok(m) if m.is_symlink() => {}
                Ok(m) if m.is_file() && m.len() > MAX_UNTRACKED_FILE => {
                    patch.push_str(&format!("[untracked file too large to show: {name}]\n"));
                    continue;
                }
                Ok(m) if m.is_file() => {}
                _ => continue,
            }
            // `--no-index` exits with 1 when the files differ.
            let args = [
                "diff",
                plain[0],
                plain[1],
                "--no-index",
                "--",
                "/dev/null",
                &name,
            ];
            let out = self.output(&top, &args, &[1], QUICK)?;
            patch.push_str(&String::from_utf8_lossy(&out.stdout));
            if patch.len() > MAX_OUTPUT {
                patch.push_str("\n[diff truncated]\n");
                break;
            }
        }
        Ok(Diff { base, patch })
    }

    /// The tags that hold `commit`, and which of `names` there are. Only reads. A commit that
    /// is not in the repository, or not yet, is held by none.
    pub fn tags_with(
        &self,
        repo: &Path,
        commit: Option<&str>,
        names: &[String],
    ) -> Result<switchyard_proto::TagsFound> {
        const MOST: usize = 50;
        let all = self.run(repo, &["tag", "--list", "--sort=creatordate"])?;
        let present = all
            .lines()
            .filter(|tag| names.iter().any(|n| n == tag))
            .map(str::to_string)
            .collect();
        let commit = commit.filter(|c| c.len() >= 7 && c.bytes().all(|b| b.is_ascii_hexdigit()));
        let holding = commit.and_then(|commit| {
            let args = ["tag", "--list", "--sort=creatordate", "--contains", commit];
            self.run(repo, &args).ok()
        });
        let holding = holding.unwrap_or_default();
        Ok(switchyard_proto::TagsFound {
            holding: holding.lines().take(MOST).map(str::to_string).collect(),
            present,
        })
    }

    /// Where `origin` of the repository at `path` is.
    pub fn origin_url(&self, path: &Path) -> Option<String> {
        self.run(path, &["remote", "get-url", "origin"]).ok()
    }

    /// The name on `origin` of the branch checked out at `path`, when it is there.
    pub fn pushed_branch(&self, path: &Path) -> Option<String> {
        let current = self
            .run(path, &["symbolic-ref", "--quiet", "--short", "HEAD"])
            .ok()?;
        let there = format!("refs/remotes/origin/{current}");
        if self.commit_of(path, &there).is_some() {
            return Some(current);
        }
        let upstream = self
            .run(path, &["rev-parse", "--abbrev-ref", "@{upstream}"])
            .ok()?;
        let name = upstream.strip_prefix("origin/")?;
        self.pushed_under(path, &current, &upstream)
            .then(|| name.to_string())
    }

    /// Whether `upstream` is where the work of the branch `current` was pushed, and not only
    /// what it started from: a branch made from `origin/develop` tracks that one.
    fn pushed_under(&self, path: &Path, current: &str, upstream: &str) -> bool {
        let contains = ["merge-base", "--is-ancestor", "HEAD", upstream];
        if self.run(path, &contains).is_err() {
            return false;
        }
        let branch = format!("refs/heads/{current}");
        let Ok(log) = self.run(path, &["reflog", "show", "--format=%gs", &branch]) else {
            return false;
        };
        let from_it = |entry: &str| {
            entry
                .strip_prefix("branch: Created from ")
                .is_some_and(|base| base.strip_prefix("refs/remotes/").unwrap_or(base) == upstream)
        };
        let own = |entry: &str| {
            ["commit", "cherry-pick", "revert", "am:"]
                .iter()
                .any(|made| entry.starts_with(made))
        };
        log.lines().any(own) && !log.lines().any(from_it)
    }

    /// Pushes `branch` to `origin` under the same name.
    pub fn push(&self, path: &Path, branch: &str) -> Result<()> {
        let branch = format!("refs/heads/{branch}");
        self.output(path, &["push", "origin", &branch], &[], LONG)?;
        Ok(())
    }

    /// Creates the repository `<scratch_root>/<id>`.
    pub fn init_scratch(&self, scratch_root: &Path, id: &str) -> Result<PathBuf> {
        fs::create_dir_all(scratch_root)?;
        let dir = fs::canonicalize(scratch_root)?.join(id);
        fs::create_dir(&dir).map_err(|e| {
            if e.kind() == std::io::ErrorKind::AlreadyExists {
                WorkspaceError::DestinationExists(dir.clone())
            } else {
                e.into()
            }
        })?;
        self.run(&dir, &["init", "--quiet", "--initial-branch=main"])?;
        self.ignore_state_dir(&dir, true)?;
        Ok(dir)
    }

    /// Moves a scratch folder to `<graduate_root>/<folder>`, keeping its history, and records an
    /// import commit. Returns the new path.
    pub fn graduate(
        &self,
        scratch_root: &Path,
        scratch_path: &Path,
        graduate_root: &Path,
        folder: &str,
    ) -> Result<PathBuf> {
        if folder.is_empty() || matches!(folder, "." | "..") || folder.contains('/') {
            return Err(invalid("name", "not a folder name"));
        }
        let source = scratch_folder(scratch_root, scratch_path)?;
        fs::create_dir_all(graduate_root)?;
        let graduate_root = fs::canonicalize(graduate_root)?;
        if graduate_root.starts_with(fs::canonicalize(scratch_root)?) {
            return Err(invalid("destination", "it is inside the scratch root"));
        }
        let destination = graduate_root.join(folder);
        if fs::symlink_metadata(&destination).is_ok() {
            return Err(WorkspaceError::DestinationExists(destination));
        }
        move_dir(&source, &destination)?;
        self.output(&destination, &["add", "-A"], &[], LONG)?;
        let mut commit = vec!["commit", "--quiet", "--allow-empty", "-m", IMPORT_MESSAGE];
        // An owner who never told git their name can still keep a scratch folder.
        if self.run(&destination, &["config", "user.email"]).is_err() {
            commit.splice(
                0..0,
                [
                    "-c",
                    "user.name=Switchyard",
                    "-c",
                    "user.email=switchyard@localhost",
                ],
            );
        }
        self.output(&destination, &commit, &[], LONG)?;
        Ok(destination)
    }
}

/// The real path of a scratch folder. Only a repository directly under `scratch_root` is one:
/// what is discarded is deleted with everything in it.
fn scratch_folder(scratch_root: &Path, path: &Path) -> Result<PathBuf> {
    let real = fs::canonicalize(path)?;
    if real.parent() != Some(&fs::canonicalize(scratch_root)?) || !real.join(".git").is_dir() {
        return Err(invalid("scratch folder", path.display().to_string()));
    }
    Ok(real)
}

/// Deletes a scratch folder.
pub fn discard_scratch(scratch_root: &Path, path: &Path) -> Result<()> {
    Ok(fs::remove_dir_all(scratch_folder(scratch_root, path)?)?)
}

fn move_dir(source: &Path, destination: &Path) -> Result<()> {
    match fs::rename(source, destination) {
        Ok(()) => Ok(()),
        // EXDEV: different filesystems. Copy, then remove the source only on success.
        Err(e) if e.raw_os_error() == Some(18) => {
            if let Err(copy_err) = copy_dir(source, destination) {
                let _ = fs::remove_dir_all(destination);
                return Err(copy_err.into());
            }
            fs::remove_dir_all(source)?;
            Ok(())
        }
        Err(e) => Err(e.into()),
    }
}

/// Recursive copy that recreates symlinks instead of following them.
fn copy_dir(source: &Path, destination: &Path) -> std::io::Result<()> {
    fs::create_dir(destination)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let target = destination.join(entry.file_name());
        let kind = entry.file_type()?;
        if kind.is_symlink() {
            std::os::unix::fs::symlink(fs::read_link(entry.path())?, &target)?;
        } else if kind.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), &target)?;
        }
    }
    fs::set_permissions(destination, fs::metadata(source)?.permissions())?;
    Ok(())
}

// ---------------------------------------------------------------- processes

pub(crate) struct Out {
    pub(crate) code: i32,
    pub(crate) stdout: Vec<u8>,
    pub(crate) stderr: Vec<u8>,
    /// The command was killed at the time limit: its result is unknown.
    timed_out: bool,
    /// Standard output hit the size cap: it is incomplete but non-empty.
    pub(crate) over_cap: bool,
}

impl Out {
    pub(crate) fn text(&self) -> String {
        String::from_utf8_lossy(&self.stdout).trim_end().to_string()
    }
}

/// Reads beside the command, so that the reader never has to be waited for.
fn read_capped(mut reader: impl Read, max: usize, over: Arc<AtomicBool>, to: Sender<Vec<u8>>) {
    let mut length = 0;
    let mut chunk = [0u8; 16 * 1024];
    loop {
        match reader.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                let full = length + n > max;
                let n = n.min(max - length);
                length += n;
                if full {
                    over.store(true, Ordering::Relaxed);
                }
                if to.send(chunk[..n].to_vec()).is_err() || full {
                    break;
                }
            }
        }
    }
}

/// What arrived until the pipe ended, fell quiet or `until` was reached.
fn collect(output: &Receiver<Vec<u8>>, until: Instant) -> Vec<u8> {
    let mut bytes = Vec::new();
    loop {
        let left = until.saturating_duration_since(Instant::now());
        match output.recv_timeout(left.min(QUIET)) {
            Ok(more) => bytes.extend(more),
            Err(_) => return bytes,
        }
    }
}

/// After the command ended: this long without a byte is the end of its output, though something
/// it started still holds the pipe.
const QUIET: Duration = Duration::from_millis(200);

/// Runs a command with capped output and a time limit; past either it is killed, with whatever
/// it started.
fn run_bounded(mut cmd: Command, max_output: usize, timeout: Duration) -> Result<Out> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0);
    let mut child = cmd.spawn()?;
    let over = Arc::new(AtomicBool::new(false));
    let stdout = child.stdout.take().expect("piped");
    let stderr = child.stderr.take().expect("piped");
    let (to_out, out) = std::sync::mpsc::channel();
    let (to_err, err) = std::sync::mpsc::channel();
    {
        let over = over.clone();
        std::thread::spawn(move || read_capped(stdout, max_output, over, to_out));
        let over = Arc::new(AtomicBool::new(false));
        std::thread::spawn(move || read_capped(stderr, 64 * 1024, over, to_err));
    }
    let start = Instant::now();
    let mut killed = false;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if over.load(Ordering::Relaxed) || start.elapsed() > timeout {
            killed = true;
            // SAFETY: the process group made above for the child this function still holds.
            unsafe { libc::kill(-(child.id() as i32), libc::SIGKILL) };
            break child.wait()?;
        }
        std::thread::sleep(Duration::from_millis(2));
    };
    let until = start + timeout;
    let until = until.max(Instant::now() + QUIET);
    let stdout = collect(&out, until);
    let stderr = collect(&err, until);
    let over_cap = over.load(Ordering::Relaxed);
    Ok(Out {
        code: status.code().unwrap_or(-1),
        timed_out: killed && !over_cap,
        over_cap,
        stdout,
        stderr,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;
    use tempfile::TempDir;

    /// A hook or a helper that git started holds the pipes: neither the limit nor the end of git
    /// waits for it.
    #[test]
    fn a_child_of_the_command_does_not_outlast_the_limit() {
        let sh = |script: &str| {
            let mut cmd = Command::new("sh");
            cmd.args(["-c", script]);
            cmd
        };
        let started = Instant::now();
        let out = run_bounded(sh("sleep 20 & wait"), 1024, Duration::from_millis(300)).unwrap();
        assert!(out.timed_out);
        let out = run_bounded(sh("echo done; sleep 20 &"), 1024, Duration::from_secs(10)).unwrap();
        assert_eq!((out.code, out.stdout.as_slice()), (0, &b"done\n"[..]));
        assert!(started.elapsed() < Duration::from_secs(8));
    }

    fn run(cwd: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .arg("-C")
            .arg(cwd)
            .args(args)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@example.com")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@example.com")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    fn git() -> Git {
        Git::default()
    }

    /// A repo with one commit on `main`.
    fn repo(dir: &Path) -> PathBuf {
        let repo = dir.join("repo");
        fs::create_dir(&repo).unwrap();
        run(&repo, &["init", "-q", "--initial-branch=main"]);
        fs::write(repo.join("a.txt"), "one\n").unwrap();
        run(&repo, &["add", "."]);
        run(&repo, &["commit", "-q", "-m", "init"]);
        fs::canonicalize(repo).unwrap()
    }

    /// Every file under the repository with what it holds and when it was written.
    fn everything(dir: &Path) -> Vec<(PathBuf, Vec<u8>, std::time::SystemTime)> {
        let mut all = Vec::new();
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                all.extend(everything(&path));
            } else {
                let at = fs::metadata(&path).unwrap().modified().unwrap();
                all.push((path.clone(), fs::read(&path).unwrap(), at));
            }
        }
        all.sort();
        all
    }

    #[test]
    fn reading_tags_changes_nothing() {
        let tmp = TempDir::new().unwrap();
        let repo = repo(tmp.path());
        run(&repo, &["tag", "v1"]);
        fs::write(repo.join("a.txt"), "two\n").unwrap();
        run(&repo, &["commit", "-qam", "more"]);
        let merged = run(&repo, &["rev-parse", "HEAD"]);
        run(&repo, &["tag", "-a", "v2", "-m", "two"]);
        let before = everything(&repo);
        let names = ["v1".to_string(), "v9".to_string()];
        let found = git().tags_with(&repo, Some(&merged), &names).unwrap();
        // A tag made before the merge does not hold it.
        assert_eq!(found.holding, ["v2"]);
        assert_eq!(found.present, ["v1"]);
        // A commit that is not here, and what is not a commit, hold nothing.
        for unknown in ["0123456789012345678901234567890123456789", "--all"] {
            let found = git().tags_with(&repo, Some(unknown), &names).unwrap();
            assert!(found.holding.is_empty(), "{unknown}");
        }
        assert_eq!(everything(&repo), before);
    }

    #[test]
    fn branch_names_follow_the_ticket_pattern() {
        assert_eq!(
            branch_name("DO-4631", "Dev: Mongo to DocDB!"),
            "DO-4631-dev-mongo-to-docdb"
        );
        assert_eq!(branch_name("", "Fix  the   thing"), "fix-the-thing");
        assert_eq!(branch_name("a/b c", ""), "a-b-c");
        assert_eq!(branch_name("", "***"), "task");
        assert!(branch_name("X-1", &"word ".repeat(30)).len() <= 4 + 40);
        assert_eq!(
            scratch_branch_name(NaiveDate::from_ymd_opt(2026, 12, 21).unwrap(), 3),
            "scratch/2026-12-21-3"
        );
    }

    /// A worktree of a repository whose `.gitignore` holds `rules`.
    fn worktree_with(tmp: &TempDir, rules: &str) -> (PathBuf, PathBuf) {
        let repo = repo(tmp.path());
        fs::write(repo.join(".gitignore"), rules).unwrap();
        run(&repo, &["add", "."]);
        run(&repo, &["commit", "-q", "-m", "ignore"]);
        let wt = git()
            .create_worktree(&repo, &tmp.path().join("wt"), "feat/x", "main")
            .unwrap();
        (repo, wt)
    }

    fn put(dir: &Path, file: &str, text: &str) {
        let path = dir.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    /// What removing without force says; the worktree must still be there.
    fn kept(repo: &Path, wt: &Path) -> String {
        let why = git().remove_worktree(repo, wt, false).unwrap_err();
        assert!(wt.join("a.txt").exists(), "nothing was removed: {why}");
        why.to_string()
    }

    #[test]
    fn a_worktree_with_ignored_files_of_the_owner_is_not_removed() {
        let tmp = TempDir::new().unwrap();
        let (repo, wt) = worktree_with(&tmp, ".env\n*.sqlite\ntarget/\ndata/\n");
        put(&wt, ".env", "SECRET=1");
        put(&wt, "local.sqlite", "rows");
        put(&wt, "target/debug/x", "built");
        assert_eq!(kept(&repo, &wt), "2 files git ignores: .env, local.sqlite");
        fs::remove_file(wt.join(".env")).unwrap();
        fs::remove_file(wt.join("local.sqlite")).unwrap();
        // A folder is named as one, its files are counted.
        put(&wt, "data/a", "1");
        put(&wt, "data/b", "2");
        assert_eq!(kept(&repo, &wt), "2 files git ignores: data/");
        fs::remove_dir_all(wt.join("data")).unwrap();
        git().remove_worktree(&repo, &wt, false).unwrap();
        assert!(!wt.exists());
    }

    #[test]
    fn build_output_alone_does_not_keep_a_worktree() {
        let tmp = TempDir::new().unwrap();
        let (repo, wt) = worktree_with(&tmp, "node_modules/\n*.pyc\n/out\n");
        put(&wt, "web/node_modules/p/index.js", "x");
        put(&wt, "pkg/__pycache__/m.pyc", "x");
        put(&wt, "out/app", "x");
        put(&wt, ".switchyard/brief.md", "x");
        // A cache that ignores itself, as venv and pytest make it.
        put(&wt, ".venv/.gitignore", "*\n");
        put(&wt, ".venv/bin/python", "x");
        git().remove_worktree(&repo, &wt, false).unwrap();
        assert!(!wt.exists());
    }

    #[test]
    fn a_file_in_a_folder_that_only_has_a_build_name_is_not_build_output() {
        let tmp = TempDir::new().unwrap();
        // The folder `build` is not ignored, its file is.
        let (repo, wt) = worktree_with(&tmp, "*.env\n");
        put(&wt, "build/secret.env", "x");
        assert_eq!(kept(&repo, &wt), "1 file git ignores: build/");
    }

    #[test]
    fn a_build_name_inside_an_ignored_folder_does_not_make_build_output() {
        for rules in ["private/\n", "private/*\n", "*\n!.gitignore\n!a.txt\n"] {
            let tmp = TempDir::new().unwrap();
            let (repo, wt) = worktree_with(&tmp, rules);
            put(&wt, "private/out/report.txt", "mine");
            put(&wt, "private/build/keys.pem", "mine");
            assert!(kept(&repo, &wt).contains("2 files git ignores"), "{rules}");
        }
        // Ignored for their own names, as templates write them.
        let tmp = TempDir::new().unwrap();
        let (repo, wt) = worktree_with(&tmp, "[Bb]uild/\n**/out\n*.py[cod]\n");
        put(&wt, "build/x", "x");
        put(&wt, "web/out/x", "x");
        put(&wt, "pkg/m.pyc", "x");
        git().remove_worktree(&repo, &wt, false).unwrap();
    }

    #[test]
    fn a_folder_with_a_repository_of_its_own_is_not_build_output() {
        for at in ["target", "target/clone"] {
            let tmp = TempDir::new().unwrap();
            let (repo, wt) = worktree_with(&tmp, "target/\n");
            put(&wt, "target/debug/x", "built");
            put(&wt, &format!("{at}/mine.rs"), "work");
            run(&wt.join(at), &["init", "-q"]);
            assert!(kept(&repo, &wt).contains("git ignores: target/"), "{at}");
        }
    }

    /// `<dir>/upstream`: a module's repository with a tag, and history around it.
    fn upstream(dir: &Path) -> String {
        let up = dir.join("upstream");
        fs::create_dir(&up).unwrap();
        run(&up, &["init", "-q", "--initial-branch=main"]);
        commit(&up, "main.tf");
        commit(&up, "variables.tf");
        run(&up, &["tag", "-a", "v1.2.3", "-m", "v1.2.3"]);
        run(&up, &["tag", "light"]);
        commit(&up, "later.tf");
        format!("file://{}", up.display())
    }

    /// One of the ways a module is cloned: at a tag without history, at a lightweight one,
    /// whole and then checked out, and fetched into an empty repository.
    fn module(url: &str, into: &Path, way: usize) -> PathBuf {
        let name = ["shallow", "light", "whole", "fetched"][way];
        fs::create_dir_all(into).unwrap();
        let at = into.join(name);
        match way {
            0 | 1 => {
                let tag = ["v1.2.3", "light"][way];
                run(
                    into,
                    &["clone", "-q", "--depth", "1", "--branch", tag, url, name],
                );
            }
            2 => {
                run(into, &["clone", "-q", url, name]);
                run(&at, &["checkout", "-q", "v1.2.3"]);
            }
            _ => {
                fs::create_dir(&at).unwrap();
                run(&at, &["init", "-q"]);
                run(&at, &["remote", "add", "origin", url]);
                run(&at, &["fetch", "-q", "--depth", "1", "origin", "v1.2.3"]);
                run(&at, &["reset", "-q", "--hard", "FETCH_HEAD"]);
            }
        }
        at
    }

    #[test]
    fn module_clones_that_hold_nothing_of_their_own_do_not_keep_a_worktree() {
        let tmp = TempDir::new().unwrap();
        let (repo, wt) = worktree_with(&tmp, ".terraform/\n.build/\n");
        let url = upstream(tmp.path());
        for way in 0..4 {
            module(&url, &wt.join(".terraform/modules"), way);
        }
        module(&url, &wt.join(".build/checkouts"), 0);
        git().remove_worktree(&repo, &wt, false).unwrap();
        assert!(!wt.exists());
    }

    #[test]
    fn a_module_clone_with_work_of_its_own_keeps_the_worktree() {
        let tmp = TempDir::new().unwrap();
        let (repo, wt) = worktree_with(&tmp, ".terraform/\n");
        let url = upstream(tmp.path());
        type Work = fn(&Path);
        let works: [(&str, Work); 7] = [
            ("a commit", |at| commit(at, "mine.tf")),
            ("a commit that was left", |at| {
                commit(at, "mine.tf");
                run(at, &["reset", "-q", "--hard", "HEAD~1"]);
            }),
            ("a tagged commit", |at| {
                commit(at, "mine.tf");
                run(at, &["tag", "mine"]);
            }),
            ("a changed file", |at| put(at, "main.tf", "mine")),
            ("a new file", |at| put(at, "new.tf", "mine")),
            ("an ignored file", |at| {
                put(at, ".git/info/exclude", "*.tfvars\n");
                put(at, "my.tfvars", "mine");
            }),
            ("a stash", |at| {
                put(at, "main.tf", "mine");
                run(at, &["stash", "-q"]);
            }),
        ];
        for (what, work) in works {
            // Each way of cloning on its own, so that one does not keep it for another.
            for way in 0..4 {
                let at = module(&url, &wt.join(".terraform/modules"), way);
                work(&at);
                assert!(kept(&repo, &wt).contains(".terraform/"), "{what} in {at:?}");
                fs::remove_dir_all(wt.join(".terraform")).unwrap();
            }
        }
    }

    /// `git commit` of one new file.
    fn commit(dir: &Path, file: &str) {
        put(dir, file, file);
        run(dir, &["add", "--", file]);
        run(dir, &["commit", "-q", "-m", file]);
    }

    #[test]
    fn a_commit_made_on_a_detached_head_keeps_the_worktree() {
        let tmp = TempDir::new().unwrap();
        let (repo, wt) = worktree_with(&tmp, "");
        run(&wt, &["checkout", "-q", "--detach"]);
        commit(&wt, "lost.txt");
        run(&wt, &["checkout", "-q", "feat/x"]);
        let why = kept(&repo, &wt);
        assert!(why.contains("1 commit made here is on no branch"), "{why}");
        assert!(why.contains("lost.txt"), "{why}");
        // Once a branch has it, nothing is lost.
        run(&wt, &["branch", "saved", "HEAD@{1}"]);
        git().remove_worktree(&repo, &wt, false).unwrap();
    }

    #[test]
    fn a_commit_that_only_a_ref_of_the_worktree_holds_keeps_it() {
        for name in ["refs/worktree/mine", "refs/rewritten/mine"] {
            let tmp = TempDir::new().unwrap();
            let (repo, wt) = worktree_with(&tmp, "");
            let tree = run(&wt, &["rev-parse", "HEAD^{tree}"]);
            let made = run(&wt, &["commit-tree", &tree, "-p", "HEAD", "-m", "by hand"]);
            run(&wt, &["update-ref", name, &made]);
            assert!(kept(&repo, &wt).contains("on no branch"), "{name}");
        }
    }

    #[test]
    fn commits_that_work_on_a_branch_replaced_do_not_keep_a_worktree() {
        let tmp = TempDir::new().unwrap();
        let (repo, wt) = worktree_with(&tmp, "");
        commit(&wt, "one.txt");
        put(&wt, "one.txt", "again");
        run(&wt, &["commit", "-q", "-a", "--amend", "--no-edit"]);
        commit(&wt, "two.txt");
        commit(&repo, "main.txt");
        run(&wt, &["rebase", "-q", "--force-rebase", "main"]);
        run(&wt, &["reset", "-q", "--hard", "HEAD~1"]);
        // Looking at an older state and coming back makes nothing.
        run(&wt, &["checkout", "-q", "--detach", "HEAD~1"]);
        run(&wt, &["checkout", "-q", "feat/x"]);
        git().remove_worktree(&repo, &wt, false).unwrap();
        assert!(!wt.exists());
    }

    #[test]
    fn commits_that_pull_with_rebase_replaced_do_not_keep_a_worktree() {
        let tmp = TempDir::new().unwrap();
        let (repo, wt) = worktree_with(&tmp, "");
        commit(&wt, "one.txt");
        commit(&wt, "two.txt");
        for file in ["theirs.txt", "more.txt"] {
            commit(&repo, file);
            let from = repo.to_str().unwrap();
            run(&wt, &["pull", "-q", "--rebase", from, "main"]);
        }
        git().remove_worktree(&repo, &wt, false).unwrap();
    }

    /// `git gc` packs a tag made here like one that came with the clone.
    #[test]
    fn a_packed_tag_on_a_commit_of_nobody_else_keeps_the_worktree() {
        let tmp = TempDir::new().unwrap();
        let (repo, wt) = worktree_with(&tmp, ".terraform/\n");
        let url = upstream(tmp.path());
        for way in 0..4 {
            let at = module(&url, &wt.join(".terraform/modules"), way);
            let tree = run(&at, &["rev-parse", "HEAD^{tree}"]);
            let made = run(&at, &["commit-tree", &tree, "-p", "HEAD", "-m", "by hand"]);
            run(&at, &["tag", "mine", &made]);
            run(&at, &["pack-refs", "--all"]);
            assert!(kept(&repo, &wt).contains(".terraform/"), "{at:?}");
            fs::remove_dir_all(wt.join(".terraform")).unwrap();
        }
    }

    #[test]
    fn a_change_that_git_status_hides_keeps_the_worktree() {
        let tmp = TempDir::new().unwrap();
        let (repo, wt) = worktree_with(&tmp, "");
        for flag in ["--skip-worktree", "--assume-unchanged"] {
            run(&wt, &["update-index", flag, "a.txt"]);
            fs::write(wt.join("a.txt"), "mine\n").unwrap();
            assert_eq!(kept(&repo, &wt), "1 file changed: a.txt", "{flag}");
            fs::write(wt.join("a.txt"), "one\n").unwrap();
        }
        // Hidden and as committed: nothing is lost.
        git().remove_worktree(&repo, &wt, false).unwrap();
    }

    #[test]
    fn next_scratch_branch_skips_existing_numbers() {
        let tmp = TempDir::new().unwrap();
        let repo = repo(tmp.path());
        let date = NaiveDate::from_ymd_opt(2026, 12, 21).unwrap();
        run(&repo, &["branch", "scratch/2026-12-21-1"]);
        assert_eq!(
            git().next_scratch_branch(&repo, date).unwrap(),
            "scratch/2026-12-21-2"
        );
    }

    #[test]
    fn a_base_that_is_not_there_gives_way_to_the_default_branch() {
        let tmp = TempDir::new().unwrap();
        let repo = repo(tmp.path());
        assert_eq!(git().base_or_default(&repo, "main").unwrap(), "main");

        run(&repo, &["branch", "-m", "main", "dev"]);
        run(&repo, &["update-ref", "refs/remotes/origin/dev", "dev"]);
        let head = ["symbolic-ref", "refs/remotes/origin/HEAD"];
        run(&repo, &[head[0], head[1], "refs/remotes/origin/dev"]);
        run(&repo, &["checkout", "-q", "-b", "feat/open"]);
        assert_eq!(git().base_or_default(&repo, "main").unwrap(), "dev");

        // Never checked out here: only `origin` has it.
        run(&repo, &["branch", "-D", "dev"]);
        assert_eq!(git().base_or_default(&repo, "main").unwrap(), "origin/dev");

        // The configured one may also be only there. It is not given up for the default.
        run(&repo, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
        assert_eq!(git().base_or_default(&repo, "main").unwrap(), "origin/main");
    }

    #[test]
    fn the_default_branch_is_not_guessed_from_what_is_checked_out_of_a_clone() {
        let tmp = TempDir::new().unwrap();
        let repo = repo(tmp.path());
        run(&repo, &["branch", "-m", "main", "feat/open"]);
        assert_eq!(
            git().base_or_default(&repo, "main").unwrap(),
            "feat/open",
            "a repository of its own"
        );
        run(&repo, &["remote", "add", "origin", "/nowhere"]);
        assert_eq!(git().base_or_default(&repo, "main"), None);

        // What `origin/HEAD` names was renamed there and pruned here.
        let head = "refs/remotes/origin/HEAD";
        run(&repo, &["symbolic-ref", head, "refs/remotes/origin/old"]);
        assert_eq!(git().base_or_default(&repo, "main"), None);
        run(&repo, &["update-ref", "refs/remotes/origin/master", "HEAD"]);
        assert_eq!(
            git().base_or_default(&repo, "main").unwrap(),
            "origin/master"
        );
    }

    #[test]
    fn worktree_is_created_on_a_new_branch_and_ignores_switchyard_dir() {
        let tmp = TempDir::new().unwrap();
        let repo = repo(tmp.path());
        let root = tmp.path().join("wt");
        let wt = git()
            .create_worktree(&repo, &root, "feat/x", "main")
            .unwrap();
        assert_eq!(wt.file_name().unwrap(), "feat-x");
        assert_eq!(run(&wt, &["branch", "--show-current"]), "feat/x");
        fs::create_dir(wt.join(".switchyard")).unwrap();
        fs::write(wt.join(".switchyard/brief.md"), "brief").unwrap();
        assert!(
            !git().is_dirty(&wt).unwrap(),
            ".switchyard must be git-ignored"
        );
        // Once for the repository, however many worktrees it gets.
        git()
            .create_worktree(&repo, &root, "feat/y", "main")
            .unwrap();
        let exclude = run(&wt, &["rev-parse", "--git-path", "info/exclude"]);
        let exclude = if Path::new(&exclude).is_relative() {
            wt.join(exclude)
        } else {
            exclude.into()
        };
        assert_eq!(
            fs::read_to_string(exclude)
                .unwrap()
                .matches(".switchyard/")
                .count(),
            1
        );
    }

    #[test]
    fn an_exclude_file_that_is_not_utf8_keeps_its_content() {
        let tmp = TempDir::new().unwrap();
        let repo = repo(tmp.path());
        let exclude = repo.join(".git/info/exclude");
        fs::write(&exclude, b"caf\xe9/\n*.log").unwrap();
        for _ in 0..2 {
            git().ignore_state_dir_in_work_tree(&repo).unwrap();
        }
        assert_eq!(
            fs::read(&exclude).unwrap(),
            b"caf\xe9/\n*.log\n.switchyard/\n"
        );
    }

    #[test]
    fn an_exclude_that_is_not_a_regular_file_is_left_alone() {
        let tmp = TempDir::new().unwrap();
        let repo = repo(tmp.path());
        let exclude = repo.join(".git/info/exclude");
        let other = tmp.path().join("other");
        fs::write(&other, "kept\n").unwrap();
        fs::remove_file(&exclude).unwrap();
        std::os::unix::fs::symlink(&other, &exclude).unwrap();
        assert!(git().ignore_state_dir_in_work_tree(&repo).is_err());
        assert_eq!(fs::read_to_string(&other).unwrap(), "kept\n");

        fs::remove_file(&exclude).unwrap();
        let name = std::ffi::CString::new(exclude.to_str().unwrap()).unwrap();
        // SAFETY: a path that ends in NUL.
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        assert!(git().ignore_state_dir_in_work_tree(&repo).is_err());
    }

    #[test]
    fn a_linked_exclude_file_still_works_for_a_new_worktree() {
        let tmp = TempDir::new().unwrap();
        let repo = repo(tmp.path());
        let exclude = repo.join(".git/info/exclude");
        let dotfiles = tmp.path().join("dotfiles-exclude");
        fs::write(&dotfiles, "*.log\n").unwrap();
        fs::remove_file(&exclude).unwrap();
        std::os::unix::fs::symlink(&dotfiles, &exclude).unwrap();

        git()
            .create_worktree(&repo, &tmp.path().join("wt"), "feat/x", "main")
            .unwrap();

        assert_eq!(
            fs::read_to_string(&dotfiles).unwrap(),
            "*.log\n.switchyard/\n"
        );
        assert!(fs::symlink_metadata(&exclude).unwrap().is_symlink());
    }

    #[test]
    fn worktree_creation_rejects_bad_branch_and_existing_destination() {
        let tmp = TempDir::new().unwrap();
        let repo = repo(tmp.path());
        let root = tmp.path().join("wt");
        assert!(git()
            .create_worktree(&repo, &root, "-evil", "main")
            .is_err());
        assert!(git()
            .create_worktree(&repo, &root, "bad name", "main")
            .is_err());
        assert!(git()
            .create_worktree(&repo, &root, "ok", "--upload-pack=x")
            .is_err());
        git().create_worktree(&repo, &root, "ok", "main").unwrap();
        // Same directory name again (the branch differs only by '/' vs '-').
        assert!(git().create_worktree(&repo, &root, "ok", "main").is_err());
    }

    #[test]
    fn clean_worktree_is_removed_and_dirty_needs_force() {
        let tmp = TempDir::new().unwrap();
        let repo = repo(tmp.path());
        let root = tmp.path().join("wt");
        let clean = git()
            .create_worktree(&repo, &root, "clean", "main")
            .unwrap();
        git().remove_worktree(&repo, &clean, false).unwrap();
        assert!(!clean.exists());

        let dirty = git()
            .create_worktree(&repo, &root, "dirty", "main")
            .unwrap();
        fs::write(dirty.join("new.txt"), "x").unwrap();
        assert!(matches!(
            git().remove_worktree(&repo, &dirty, false),
            Err(WorkspaceError::Dirty(_))
        ));
        assert!(dirty.exists());
        git().remove_worktree(&repo, &dirty, true).unwrap();
        assert!(!dirty.exists());
    }

    #[test]
    fn removing_a_worktree_that_is_gone_is_no_error_unless_git_still_names_it() {
        let tmp = TempDir::new().unwrap();
        let repo = repo(tmp.path());
        let root = tmp.path().join("wt");
        let gone = git().create_worktree(&repo, &root, "gone", "main").unwrap();
        git().remove_worktree(&repo, &gone, false).unwrap();
        git().remove_worktree(&repo, &gone, false).unwrap();

        // As on a disk that is not connected now.
        let away = git().create_worktree(&repo, &root, "away", "main").unwrap();
        let shown = away.to_string_lossy();
        git()
            .run(&repo, &["worktree", "lock", "--", &shown])
            .unwrap();
        fs::remove_dir_all(&away).unwrap();
        assert!(git().remove_worktree(&repo, &away, false).is_err());
    }

    #[test]
    fn removal_refuses_an_unregistered_directory_inside_the_root() {
        let tmp = TempDir::new().unwrap();
        let repo = repo(tmp.path());
        let root = tmp.path().join("wt");
        let stray = root.join("stray");
        fs::create_dir_all(&stray).unwrap();
        fs::write(stray.join("keep"), "x").unwrap();
        assert!(git().remove_worktree(&repo, &stray, true).is_err());
        assert!(stray.join("keep").exists());
    }

    #[test]
    fn diff_includes_committed_modified_and_untracked_files() {
        let tmp = TempDir::new().unwrap();
        let repo = repo(tmp.path());
        let wt = git()
            .create_worktree(&repo, &tmp.path().join("wt"), "work", "main")
            .unwrap();
        fs::write(wt.join("b.txt"), "committed\n").unwrap();
        run(&wt, &["add", "b.txt"]);
        run(&wt, &["commit", "-q", "-m", "b"]);
        fs::write(wt.join("a.txt"), "one\ntwo\n").unwrap();
        fs::write(wt.join("untracked.txt"), "fresh\n").unwrap();
        fs::create_dir(wt.join(".switchyard")).unwrap();
        fs::write(wt.join(".switchyard/brief.md"), "secret brief").unwrap();

        let diff = git().diff_vs_base(&wt, "main").unwrap();
        assert_eq!(diff.base, run(&repo, &["rev-parse", "main"]));
        assert!(diff.patch.contains("+committed"));
        assert!(diff.patch.contains("+two"));
        assert!(diff.patch.contains("untracked.txt") && diff.patch.contains("+fresh"));
        assert!(!diff.patch.contains("brief"));
        // The index must be untouched.
        assert!(run(&wt, &["status", "--porcelain"]).contains("?? untracked.txt"));
    }

    #[test]
    fn scratch_is_a_git_repo_and_can_be_discarded() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().join("scratch");
        let dir = git().init_scratch(&root, "abc-1").unwrap();
        assert!(dir.join(".git").is_dir());
        fs::write(dir.join("f"), "x").unwrap();
        assert!(matches!(
            git().init_scratch(&root, "abc-1"),
            Err(WorkspaceError::DestinationExists(_))
        ));
        discard_scratch(&root, &dir).unwrap();
        assert!(!dir.exists());
        assert!(root.exists());
    }

    #[test]
    fn discard_refuses_everything_but_scratch_repos_directly_under_the_root() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().join("scratch");
        let dir = git().init_scratch(&root, "one").unwrap();
        let precious = tmp.path().join("precious");
        fs::create_dir(&precious).unwrap();
        fs::write(precious.join("keep"), "x").unwrap();
        run(&precious, &["init", "-q"]);
        let link = root.join("link");
        std::os::unix::fs::symlink(&precious, &link).unwrap();
        let nested = dir.join("sub");
        fs::create_dir_all(nested.join(".git")).unwrap();
        let plain = root.join("plain");
        fs::create_dir(&plain).unwrap();

        for target in [
            root.clone(),
            precious.clone(),
            link,
            nested,
            plain.clone(),
            root.join("../precious"),
            tmp.path().to_path_buf(),
        ] {
            assert!(discard_scratch(&root, &target).is_err(), "{target:?}");
        }
        assert!(precious.join("keep").exists() && plain.exists() && dir.exists());
    }

    #[test]
    fn graduate_moves_the_folder_keeps_history_and_adds_an_import_commit() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().join("scratch");
        let dir = git().init_scratch(&root, "one").unwrap();
        fs::write(dir.join("main.rs"), "fn main(){}\n").unwrap();
        run(&dir, &["add", "."]);
        run(&dir, &["commit", "-q", "-m", "early work"]);
        fs::write(dir.join("later.txt"), "uncommitted\n").unwrap();

        let groot = tmp.path().join("projects");
        let dest = git().graduate(&root, &dir, &groot, "my-cool-tool").unwrap();
        assert_eq!(dest.file_name().unwrap(), "my-cool-tool");
        assert!(!dir.exists());
        let log = run(&dest, &["log", "--format=%s"]);
        assert!(
            log.contains("early work") && log.starts_with("chore: import"),
            "{log}"
        );
        assert_eq!(run(&dest, &["status", "--porcelain"]), "");
        assert!(matches!(
            git().graduate(
                &root,
                &git().init_scratch(&root, "two").unwrap(),
                &groot,
                "my-cool-tool"
            ),
            Err(WorkspaceError::DestinationExists(_))
        ));
    }

    #[test]
    fn graduate_refuses_a_destination_inside_the_scratch_root() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().join("scratch");
        let dir = git().init_scratch(&root, "one").unwrap();
        assert!(git()
            .graduate(&root, &dir, &root.join("nested"), "x")
            .is_err());
        assert!(dir.exists());
    }

    #[test]
    fn hooks_and_filters_of_the_repository_run_as_in_a_terminal() {
        let tmp = TempDir::new().unwrap();
        let repo = repo(tmp.path());
        let hook = repo.join(".git/hooks/post-checkout");
        fs::create_dir_all(hook.parent().unwrap()).unwrap();
        fs::write(&hook, "#!/bin/sh\ntouch hook-ran\n").unwrap();
        fs::set_permissions(&hook, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        run(&repo, &["config", "filter.up.smudge", "tr a-z A-Z"]);
        fs::write(repo.join(".gitattributes"), "*.txt filter=up\n").unwrap();
        run(&repo, &["add", "."]);
        run(&repo, &["commit", "-q", "-m", "filter"]);
        let root = tmp.path().join("wt");
        let wt = git().create_worktree(&repo, &root, "x", "main").unwrap();
        assert!(wt.join("hook-ran").exists());
        assert_eq!(fs::read_to_string(wt.join("a.txt")).unwrap(), "ONE\n");
    }

    #[test]
    fn a_push_goes_to_origin_and_the_url_is_the_one_git_uses() {
        let tmp = TempDir::new().unwrap();
        let repo = repo(tmp.path());
        let bare = tmp.path().join("bare.git");
        run(tmp.path(), &["init", "-q", "--bare", "bare.git"]);
        assert_eq!(git().origin_url(&repo), None);
        run(&repo, &["remote", "add", "origin", bare.to_str().unwrap()]);
        assert_eq!(git().origin_url(&repo), Some(bare.display().to_string()));
        let root = tmp.path().join("wt");
        let wt = git().create_worktree(&repo, &root, "x", "main").unwrap();
        git().push(&wt, "x").unwrap();
        assert_eq!(
            run(&bare, &["rev-parse", "x"]),
            run(&repo, &["rev-parse", "x"])
        );
    }

    #[test]
    fn a_command_that_does_not_end_is_stopped() {
        let mut cmd = Command::new("/bin/sleep");
        cmd.arg("30");
        let out = run_bounded(cmd, 10, Duration::from_millis(100)).unwrap();
        assert!(out.timed_out && !out.over_cap);
    }

    #[test]
    fn copy_dir_preserves_symlinks_without_following_them() {
        let tmp = TempDir::new().unwrap();
        let src = tmp.path().join("src");
        fs::create_dir_all(src.join("d")).unwrap();
        fs::write(src.join("d/f"), "x").unwrap();
        std::os::unix::fs::symlink("/nonexistent-target", src.join("l")).unwrap();
        let dst = tmp.path().join("dst");
        copy_dir(&src, &dst).unwrap();
        assert_eq!(fs::read_to_string(dst.join("d/f")).unwrap(), "x");
        assert_eq!(
            fs::read_link(dst.join("l")).unwrap(),
            PathBuf::from("/nonexistent-target")
        );
    }
    #[test]
    fn a_branch_is_pushed_under_its_upstream_name_only_when_its_own_work_is_there() {
        let dir = tempfile::tempdir().unwrap();
        let repo = repo(dir.path());
        let remote = dir.path().join("remote.git");
        run(
            dir.path(),
            &["init", "-q", "--bare", &remote.display().to_string()],
        );
        run(
            &repo,
            &["remote", "add", "origin", &remote.display().to_string()],
        );
        run(&repo, &["push", "-q", "origin", "main", "main:develop"]);
        let commit = |message: &str| {
            run(&repo, &["commit", "-q", "--allow-empty", "-m", message]);
        };
        let pushed = || git().pushed_branch(&repo);

        // Started from a branch of origin: its pull request is not the agent's.
        run(
            &repo,
            &["checkout", "-q", "-b", "fix-export", "origin/develop"],
        );
        assert_eq!(pushed(), None);
        commit("work");
        assert_eq!(pushed(), None);
        // Even when the work went straight onto the branch it started from.
        run(&repo, &["push", "-q", "origin", "HEAD:develop"]);
        assert_eq!(pushed(), None);

        // Pushed under another name.
        run(
            &repo,
            &["push", "-q", "-u", "origin", "fix-export:dana/fix"],
        );
        assert_eq!(pushed(), Some("dana/fix".into()));
        // More work that has not been pushed there yet.
        commit("more");
        assert_eq!(pushed(), None);
        // Pushed under its own name.
        run(&repo, &["push", "-q", "origin", "fix-export"]);
        assert_eq!(pushed(), Some("fix-export".into()));

        // A branch without a commit of its own that follows another one.
        run(&repo, &["checkout", "-q", "-b", "look", "main"]);
        run(
            &repo,
            &["branch", "-q", "--set-upstream-to", "origin/develop"],
        );
        assert_eq!(pushed(), None);
    }

    #[test]
    fn a_mark_leaves_the_index_byte_for_byte() {
        let dir = TempDir::new().unwrap();
        let repo = dir.path();
        run(repo, &["init", "-q", "-b", "main"]);
        fs::write(repo.join("a b.txt"), "one\n").unwrap();
        run(repo, &["add", "."]);
        run(repo, &["commit", "-q", "-m", "one"]);
        // Same content, another time: a plain `git status` would now write the index again.
        let later = std::time::SystemTime::now() + Duration::from_secs(5);
        fs::File::options()
            .write(true)
            .open(repo.join("a b.txt"))
            .unwrap()
            .set_modified(later)
            .unwrap();
        let index = || fs::read(repo.join(".git/index")).unwrap();
        let before = index();
        let git = Git::default();
        let first = git.folder_mark(repo).unwrap().unwrap();
        assert_eq!(index(), before);
        assert_eq!(git.folder_mark(repo).unwrap().unwrap(), first);
        fs::write(repo.join("new\nfile"), "x").unwrap();
        let second = git.folder_mark(repo).unwrap().unwrap();
        assert_ne!(second, first);
        // A file that was already changed, changed again.
        fs::write(repo.join("new\nfile"), "xy").unwrap();
        assert_ne!(git.folder_mark(repo).unwrap().unwrap(), second);
        run(repo, &["add", "."]);
        run(repo, &["commit", "-q", "-m", "two"]);
        assert_ne!(git.folder_mark(repo).unwrap().unwrap(), second);
        assert_eq!(
            git.folder_mark(TempDir::new().unwrap().path()).unwrap(),
            None
        );
    }

    #[test]
    fn changed_lines_leaves_index_and_worktree_alone() {
        let dir = TempDir::new().unwrap();
        let repo = dir.path();
        run(repo, &["init", "-q", "-b", "main"]);
        let lines: String = (1..=20).map(|n| format!("line {n}\n")).collect();
        for name in ["kept", "a b \u{5e7}.txt", "old name", "gone", "data"] {
            fs::write(repo.join(name), &lines).unwrap();
        }
        fs::write(repo.join("data"), [0u8, 1, 2]).unwrap();
        run(repo, &["add", "."]);
        run(repo, &["commit", "-q", "-m", "one"]);
        run(repo, &["config", "diff.noprefix", "true"]);
        run(repo, &["config", "diff.interHunkContext", "50"]);
        run(repo, &["switch", "-q", "-c", "work"]);
        // Committed: two places of a file whose name has a space and a Hebrew letter.
        let edited = lines
            .replace("line 3\n", "line three\n")
            .replace("line 10\n", "line 10\nadded\n");
        fs::write(repo.join("a b \u{5e7}.txt"), edited).unwrap();
        run(repo, &["mv", "old name", "new name"]);
        run(repo, &["commit", "-q", "-am", "two"]);
        // Not committed.
        fs::remove_file(repo.join("gone")).unwrap();
        fs::write(repo.join("data"), [0u8, 3]).unwrap();
        fs::write(repo.join("new\nfile"), "x").unwrap();
        let all = || {
            let read = |n: &str| fs::read(repo.join(n)).unwrap();
            (read(".git/index"), read("kept"), read("new\nfile"))
        };
        let before = all();

        let git = Git::default();
        let changes = git.changed_lines(repo, "main").unwrap().unwrap();
        assert_eq!(changes.start, run(repo, &["rev-parse", "main"]));
        let file = |name: &str| changes.files.iter().find(|f| f.path == name).unwrap();
        let edit = file("a b \u{5e7}.txt");
        assert_eq!(
            (edit.whole, &edit.ranges[..]),
            (false, &[[3, 3], [10, 10]][..])
        );
        for name in ["old name", "new name", "gone", "data", "new\nfile"] {
            assert!(file(name).whole, "{name:?}");
        }
        assert_eq!(changes.files.len(), 6, "{changes:?}");

        let (patch, cut) = git.file_patch(repo, &changes.start, "new\nfile").unwrap();
        assert!(patch.contains("+x") && !cut, "{patch}");
        let (patch, _) = git
            .file_patch(repo, &changes.start, "a b \u{5e7}.txt")
            .unwrap();
        assert!(patch.contains("+line three"), "{patch}");
        assert_eq!(all(), before);
        assert!(git.changed_between(repo, "main", "work").unwrap().len() >= 3);
    }
}
