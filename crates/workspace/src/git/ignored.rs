//! What removing a worktree would take with it and `git status` does not say: ignored files that
//! are not build output, changes to files that git was told not to look at, and commits that
//! only the worktree holds. `git worktree remove` deletes them all without a word. Anything that cannot be told is an error, so that the
//! worktree stays.

use super::{Git, QUICK};
use crate::{Result, WorkspaceError};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Names of ignored folders and files that a build makes again, and Switchyard's own folder.
const BUILD_NAMES: [&str; 22] = [
    "target",
    "node_modules",
    "build",
    "dist",
    "out",
    ".build",
    ".next",
    ".nuxt",
    ".turbo",
    ".gradle",
    ".venv",
    "venv",
    "__pycache__",
    ".pytest_cache",
    ".mypy_cache",
    ".ruff_cache",
    ".tox",
    "DerivedData",
    ".terraform",
    "coverage",
    ".DS_Store",
    ".switchyard",
];
/// How many repositories in one build folder are looked into.
const REPOSITORIES: usize = 300;
/// How many names are said.
pub const NAMES: usize = 20;

fn is_build_name(name: &str, extra: &[String]) -> bool {
    BUILD_NAMES.contains(&name)
        || name.ends_with(".pyc")
        || name.ends_with(".o")
        || extra.iter().any(|e| e == name)
}

/// Files, counted, and what to call them: a folder that is ignored as a whole is one name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Found {
    pub files: u32,
    pub names: Vec<String>,
}

impl Found {
    fn add(&mut self, name: &str, files: usize) {
        self.files += files as u32;
        if self.names.len() < NAMES {
            self.names.push(name.to_string());
        }
    }

    /// "2 files git ignores: .env, local.sqlite"
    pub(crate) fn said(&self, what: &str) -> String {
        let files = if self.files == 1 { "file" } else { "files" };
        format!("{} {files} {what}: {}", self.files, self.names.join(", "))
    }
}

/// Whether git ignores the folders that are asked about, asked once for each.
struct Ignored<'a> {
    git: &'a Git,
    top: &'a Path,
    /// `None`: not ignored. `Some(true)`: ignored for its own name, or a cache that ignores
    /// itself; `Some(false)`: ignored by a rule that does not name it.
    asked: HashMap<String, Option<bool>>,
    /// Whether a folder with a build name holds a repository with work of its own.
    repositories: HashMap<String, bool>,
}

/// Whether the last part of an ignore rule names what it matched: `out/`, `[Bb]uild`,
/// `*.pyc`; not `private/*`, `*` or `tmp*`.
fn names_it(rule: &str) -> bool {
    let last = rule.trim_end().trim_end_matches('/').rsplit('/').next();
    let last = last.unwrap_or_default();
    let wild = |text: &str| text.contains(['*', '?']);
    !wild(last) || last.strip_prefix("*.").is_some_and(|end| !wild(end))
}

impl<'a> Ignored<'a> {
    fn new(git: &'a Git, top: &'a Path) -> Self {
        Self {
            git,
            top,
            asked: HashMap::new(),
            repositories: HashMap::new(),
        }
    }

    /// The rule that ignores this path; `None` when none does.
    fn rule(&self, path: &str) -> Result<Option<String>> {
        // `./` so that no name is read as pathspec magic.
        let path = format!("./{path}");
        let args = ["check-ignore", "--verbose", "--", &path];
        let out = self.git.output(self.top, &args, &[1], QUICK)?;
        if out.code != 0 {
            return Ok(None);
        }
        // `<file>:<line>:<rule>\t<path>`
        let line = String::from_utf8_lossy(&out.stdout);
        let before = line.split('\t').next().unwrap_or_default();
        let mut parts = before.split(':');
        parts.find(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
        let rule = parts.collect::<Vec<_>>().join(":");
        Ok((!rule.starts_with('!')).then_some(rule))
    }

    fn folder_or_file(&mut self, path: &str) -> Result<Option<bool>> {
        if let Some(known) = self.asked.get(path) {
            return Ok(*known);
        }
        let mut answer = self.rule(path)?.map(|rule| names_it(&rule));
        if answer != Some(true) {
            let own = format!("{path}/.gitignore");
            let all = std::fs::read_to_string(self.top.join(&own))
                .is_ok_and(|text| text.lines().any(|l| l.trim() == "*"));
            if all && self.rule(&own)?.is_some() {
                answer = Some(true);
            }
        }
        self.asked.insert(path.to_string(), answer);
        Ok(answer)
    }

    /// Build output: the outermost ignored folder or file on its path has a build name and is
    /// ignored for that name, and holds no repository of its own.
    fn build_output(&mut self, path: &str, extra: &[String]) -> Result<bool> {
        let path = path.trim_end_matches('/');
        let mut end = 0;
        for name in path.split('/') {
            end += name.len();
            if let Some(by_name) = self.folder_or_file(&path[..end])? {
                return Ok(by_name
                    && is_build_name(name, extra)
                    && !self.holds_work(&path[..end])?);
            }
            end += 1;
        }
        Ok(false)
    }

    /// Whether a repository below this folder holds anything that exists only in it. Stops at
    /// the first one; links are not followed.
    fn holds_work(&mut self, path: &str) -> Result<bool> {
        if let Some(known) = self.repositories.get(path) {
            return Ok(*known);
        }
        let start = self.top.join(path);
        let mut folders = Vec::new();
        if std::fs::symlink_metadata(&start)?.is_dir() {
            folders.push(start);
        }
        let (mut holds, mut repositories) = (false, 0);
        while let Some(folder) = folders.pop() {
            let mut own = false;
            for entry in std::fs::read_dir(&folder)? {
                let entry = entry?;
                if entry.file_name() == ".git" {
                    own = true;
                } else if entry.file_type()?.is_dir() {
                    folders.push(entry.path());
                }
            }
            if own {
                repositories += 1;
                // What cannot be told is work, and so is more than can be looked at.
                holds = repositories > REPOSITORIES || self.git.only_in(&folder).unwrap_or(true);
                if holds {
                    break;
                }
            }
        }
        self.repositories.insert(path.to_string(), holds);
        Ok(holds)
    }
}

/// Whether a line of a reflog says that a commit was made.
fn made(said: &str) -> bool {
    let made = ["commit", "cherry-pick", "revert", "am:"];
    let joined = said.starts_with("merge ") || said.starts_with("pull");
    made.iter().any(|m| said.starts_with(m)) || joined && !said.ends_with("Fast-forward")
}

impl Git {
    /// The NUL-separated answer of a listing, whole or not at all.
    pub(crate) fn listing(&self, dir: &Path, args: &[&str]) -> Result<Vec<String>> {
        let out = self.output(dir, args, &[], QUICK)?;
        if out.over_cap {
            return Err(WorkspaceError::Command {
                program: "git".into(),
                message: "its answer is too long".into(),
            });
        }
        Ok(out
            .stdout
            .split(|b| *b == 0)
            .filter(|p| !p.is_empty())
            .map(|p| String::from_utf8_lossy(p).into_owned())
            .collect())
    }

    /// Ignored files of the worktree `top` that are not build output.
    pub fn ignored_work(&self, top: &Path, extra: &[String]) -> Result<Found> {
        let others = [
            "ls-files",
            "--others",
            "--ignored",
            "--exclude-standard",
            "-z",
        ];
        let mut folded = others.to_vec();
        folded.extend(["--directory", "--no-empty-directory"]);
        let mut ignored = Ignored::new(self, top);
        let mut found = Found::default();
        for entry in self.listing(top, &folded)? {
            if ignored.build_output(&entry, extra)? {
                continue;
            }
            let name = entry.trim_end_matches('/').rsplit('/').next();
            // A folder that would be build output but for a repository in it is one thing.
            let repository = name.is_some_and(|n| is_build_name(n, extra))
                && ignored.folder_or_file(entry.trim_end_matches('/'))? == Some(true);
            if !entry.ends_with('/') || repository {
                found.add(&entry, 1);
                continue;
            }
            let only = format!(":(literal){entry}");
            let mut args = others.to_vec();
            args.extend(["--", &only]);
            let mut files = 0;
            for file in self.listing(top, &args)? {
                files += usize::from(!ignored.build_output(&file, extra)?);
            }
            if files > 0 {
                found.add(&entry, files);
            }
        }
        Ok(found)
    }

    /// Deletes the ignored folders and files of `top` that are build output. Links are
    /// removed, never followed.
    pub(crate) fn delete_build_output(&self, top: &Path, extra: &[String]) -> Result<()> {
        let args = [
            "ls-files",
            "--others",
            "--ignored",
            "--exclude-standard",
            "--directory",
            "-z",
        ];
        let mut ignored = Ignored::new(self, top);
        for entry in self.listing(top, &args)? {
            if !ignored.build_output(&entry, extra)? {
                continue;
            }
            // Without the slash, which would follow a link.
            let path = top.join(entry.trim_end_matches('/'));
            let removed = match std::fs::symlink_metadata(&path) {
                Ok(meta) if meta.is_dir() => std::fs::remove_dir_all(&path),
                Ok(_) => std::fs::remove_file(&path),
                Err(e) => Err(e),
            };
            match removed {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
                _ => {}
            }
        }
        Ok(())
    }

    /// Whether a repository that lies in a build folder holds anything that is only there: a
    /// changed, new or ignored file, a stash, or a commit that no remote of it gave it.
    fn only_in(&self, top: &Path) -> Result<bool> {
        // A broken `.git` would let git answer for the repository around it.
        let shown = self.run(top, &["rev-parse", "--show-toplevel"])?;
        if std::fs::canonicalize(shown)? != std::fs::canonicalize(top)? {
            return Ok(true);
        }
        let status = [
            "-c",
            "core.fsmonitor=false",
            "--no-optional-locks",
            "status",
            "--porcelain",
            "-z",
            "--untracked-files=all",
            "--ignore-submodules=none",
        ];
        if !self.listing(top, &status)?.is_empty()
            || self.hidden_changes(top)?.files > 0
            || self.ignored_work(top, &[])?.files > 0
            || self.commit_of(top, "refs/stash").is_some()
        {
            return Ok(true);
        }
        // Worktrees of it elsewhere would be left without it.
        let git_dir = PathBuf::from(self.run(top, &["rev-parse", "--absolute-git-dir"])?);
        if std::fs::read_dir(git_dir.join("worktrees")).is_ok_and(|mut d| d.next().is_some()) {
            return Ok(true);
        }

        // What the clone or a fetch brought is on the remote, also where no branch of the
        // remote says so: a shallow clone of a tag has none.
        let of_all = [
            "log",
            "-g",
            "-z",
            "--format=%H %gs",
            "HEAD",
            "--branches",
            "--",
        ];
        let log = self.listing(top, &of_all)?;
        let (mut made_here, mut brought) = (Vec::new(), Vec::new());
        for line in &log {
            let (sha, said) = line.split_once(' ').unwrap_or((line, ""));
            if said.starts_with("clone:") {
                brought.push(sha.to_string());
            } else if made(said) {
                made_here.push(sha.to_string());
            }
        }
        match std::fs::read_to_string(git_dir.join("FETCH_HEAD")) {
            Ok(text) => brought.extend(
                text.lines()
                    .filter_map(|line| line.split_whitespace().next())
                    .filter_map(|sha| self.commit_of(top, sha)),
            ),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
        // Tags that came with a clone are packed; one made here is not.
        if made_here.is_empty() {
            match std::fs::read_to_string(git_dir.join("packed-refs")) {
                Ok(text) => brought.extend(
                    text.lines()
                        .filter_map(|line| line.split_once(" refs/tags/"))
                        .filter_map(|(sha, _)| self.commit_of(top, sha)),
                ),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e.into()),
            }
        }
        // A commit that was made and left again is in no ref and only in the log.
        let mut args = vec!["rev-list", "--max-count=1", "HEAD", "--branches", "--tags"];
        args.extend(made_here.iter().map(String::as_str));
        args.extend(["--not", "--remotes"]);
        args.extend(brought.iter().map(String::as_str));
        Ok(!self.run(top, &args)?.is_empty())
    }

    /// Commits that only this worktree holds and that go with it: those made while HEAD was on
    /// no branch (not by a rebase that ended), and those of its own refs. Commits that work on
    /// a branch replaced (amend, rebase, reset) are in that branch's log and do not count.
    pub fn stray_commits(&self, top: &Path) -> Result<Found> {
        let log = [
            "log",
            "-g",
            "-z",
            "--no-show-signature",
            "--format=%H %gs",
            "HEAD",
            "--",
        ];
        let mut own = Vec::new();
        let mut rebasing: Option<Vec<String>> = None;
        for line in self.listing(top, &log)?.iter().rev() {
            let (sha, said) = line.split_once(' ').unwrap_or((line, ""));
            if said.starts_with("rebase") && said.contains("(start)") {
                own.extend(rebasing.replace(Vec::new()).unwrap_or_default());
            } else if said.starts_with("rebase") && said.contains("(finish)") {
                rebasing = None;
            } else if said.starts_with("rebase") && said.contains("(abort)") {
                own.extend(rebasing.take().unwrap_or_default());
            } else if made(said) {
                rebasing.as_mut().unwrap_or(&mut own).push(sha.to_string());
            }
        }
        own.extend(rebasing.unwrap_or_default());
        // Without a log, where HEAD stands is all there is to go by.
        let detached = self.output(top, &["symbolic-ref", "-q", "HEAD"], &[1], QUICK)?;
        if detached.code != 0 {
            own.push(self.run(top, &["rev-parse", "HEAD"])?);
        }
        let of_branches = ["log", "-g", "-z", "--format=%H", "--branches", "--"];
        let had: HashSet<String> = self.listing(top, &of_branches)?.into_iter().collect();
        own.retain(|sha| !had.contains(sha));
        let refs = [
            "for-each-ref",
            "--format=%(objectname)%00",
            "refs/worktree",
            "refs/rewritten",
        ];
        own.extend(
            self.listing(top, &refs)?
                .iter()
                .map(|sha| sha.trim().to_string())
                .filter(|sha| !sha.is_empty()),
        );
        let mut seen = HashSet::new();
        own.retain(|sha| seen.insert(sha.clone()));

        let stashed = self.commit_of(top, "refs/stash").is_some();
        let mut found = Found::default();
        for some in own.chunks(500) {
            let mut args = vec!["rev-list"];
            args.extend(some.iter().map(String::as_str));
            args.extend(["--not", "--branches", "--remotes", "--tags"]);
            if stashed {
                args.push("refs/stash");
            }
            let nowhere: HashSet<String> =
                self.run(top, &args)?.lines().map(str::to_string).collect();
            for sha in some.iter().filter(|sha| nowhere.contains(*sha)) {
                let name = self.run(top, &["log", "-1", "--format=%h %s", sha, "--"])?;
                found.add(&name, 1);
            }
        }
        Ok(found)
    }

    /// Changes to files that are marked "assume unchanged" or "skip worktree", which `git
    /// status` and `git worktree remove` pass over.
    pub fn hidden_changes(&self, top: &Path) -> Result<Found> {
        let mut found = Found::default();
        for entry in self.listing(top, &["ls-files", "-v", "-z"])? {
            let Some((mark, file)) = entry.split_once(' ') else {
                continue;
            };
            let hidden = mark == "S" || mark.chars().all(|c| c.is_ascii_lowercase());
            if !hidden {
                continue;
            }
            let meta = match std::fs::symlink_metadata(top.join(file)) {
                Ok(meta) => meta,
                // Not checked out, as in a sparse checkout: there is nothing to lose.
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e.into()),
            };
            let only = format!(":(literal){file}");
            let staged = self.listing(top, &["ls-files", "-s", "-z", "--", &only])?;
            let committed = staged.first().and_then(|l| l.split(' ').nth(1));
            let here = if meta.is_symlink() {
                let target = std::fs::read_link(top.join(file))?;
                let blob = committed.map(|sha| self.run(top, &["cat-file", "blob", sha]));
                match blob.transpose()? {
                    Some(text) if target.as_os_str() == text.as_str() => continue,
                    _ => None,
                }
            } else if meta.is_file() {
                let path = format!("--path={file}");
                let full = top.join(file).to_string_lossy().into_owned();
                Some(self.run(top, &["hash-object", &path, "--", &full])?)
            } else {
                None
            };
            if here.is_none() || here.as_deref() != committed {
                found.add(file, 1);
            }
        }
        Ok(found)
    }
}
