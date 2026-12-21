//! Git worktrees, scratch folders, diffs, graduate and discard.
//!
//! All git invocations go through [`crate::safegit`] (pinned repository, config
//! allowlist, clean environment, command-line overrides). Every function that
//! deletes or moves a directory first calls [`contained_in`], which resolves
//! symlinks and compares by file identity, so it also holds on case-insensitive
//! filesystems.

use crate::safegit::{base_command, is_strictly_inside, same_file};
use crate::{Result, WorkspaceError};
use chrono::NaiveDate;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;

pub use crate::safegit::{Checkout, Git, RemoteUrl};

const EXCLUDE_LINE: &str = ".switchyard/";

fn invalid(what: &'static str, reason: impl Into<String>) -> WorkspaceError {
    WorkspaceError::Invalid {
        what,
        reason: reason.into(),
    }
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

/// First `scratch/<date>-<n>` that does not exist as a local branch of `repo`.
pub fn next_scratch_branch(repo: &Path, date: NaiveDate) -> Result<String> {
    let git = Checkout::open_main(repo)?.git()?;
    for n in 1..10_000 {
        let name = scratch_branch_name(date, n);
        let reference = format!("refs/heads/{name}");
        let out = git.output(&["show-ref", "--verify", "--quiet", &reference], &[1])?;
        if !out.status.success() {
            return Ok(name);
        }
    }
    Err(invalid("scratch branch", "no free number"))
}

fn validate_branch(git: &Git, branch: &str) -> Result<()> {
    if branch.starts_with('-') {
        return Err(invalid("branch", "must not start with '-'"));
    }
    git.run(&["check-ref-format", "--branch", branch])
        .map(|_| ())
        .map_err(|_| invalid("branch", format!("{branch:?} is not a valid branch name")))
}

fn validate_id(what: &'static str, id: &str) -> Result<()> {
    let ok = !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if ok {
        Ok(())
    } else {
        Err(invalid(what, "must match [A-Za-z0-9_-]{1,64}"))
    }
}

// ---------------------------------------------------------------- containment

/// Returns the canonical form of `path` if it exists, is not itself a symlink and
/// lies strictly inside `root` once every symlink on both sides is resolved.
/// Containment is decided by file identity (device and inode of the ancestors), not
/// by comparing path strings, so `/x/WT` and `/x/wt` are the same on APFS.
pub fn contained_in(root: &Path, path: &Path) -> Result<PathBuf> {
    let root_canon = fs::canonicalize(root)?;
    let meta = fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() {
        return Err(WorkspaceError::Refused(
            path.to_path_buf(),
            "path is a symlink".into(),
        ));
    }
    let canon = fs::canonicalize(path)?;
    if !is_strictly_inside(&root_canon, &canon) {
        return Err(WorkspaceError::OutsideRoot {
            path: canon,
            root: root_canon,
        });
    }
    Ok(canon)
}

// ---------------------------------------------------------------- excludes

/// Adds `.switchyard/` to the repository's `info/exclude` in the common git
/// directory (where git resolves `--git-path info/exclude`, also for linked
/// worktrees). Refuses if `info` or `exclude` is a symlink.
pub fn ensure_switchyard_ignored(checkout: &Checkout) -> Result<()> {
    checkout.verify()?;
    let info = checkout.common_dir.join("info");
    match fs::symlink_metadata(&info) {
        Ok(m) if !m.file_type().is_dir() => {
            return Err(WorkspaceError::Refused(info, "not a real directory".into()))
        }
        Ok(_) => {}
        Err(_) => fs::create_dir(&info)?,
    }
    let path = info.join("exclude");
    if let Ok(m) = fs::symlink_metadata(&path) {
        if !m.file_type().is_file() {
            return Err(WorkspaceError::Refused(path, "not a regular file".into()));
        }
    }
    let existing = fs::read_to_string(&path).unwrap_or_default();
    if existing.lines().any(|l| l.trim() == EXCLUDE_LINE) {
        return Ok(());
    }
    let mut updated = existing;
    if !updated.is_empty() && !updated.ends_with('\n') {
        updated.push('\n');
    }
    updated.push_str(EXCLUDE_LINE);
    updated.push('\n');
    fs::write(&path, updated)?;
    Ok(())
}

// ---------------------------------------------------------------- worktrees

/// Creates `<worktree_root>/<branch with '/' as '-'>` on a new `branch` from `base`
/// and returns the pinned [`Checkout`]. Store it with the session.
pub fn create_worktree_checkout(
    repo: &Path,
    worktree_root: &Path,
    branch: &str,
    base: &str,
) -> Result<Checkout> {
    let main = Checkout::open_main(repo)?;
    let git = main.git()?;
    validate_branch(&git, branch)?;
    if base.is_empty() || base.starts_with('-') {
        return Err(invalid("base branch", "empty or starts with '-'"));
    }
    fs::create_dir_all(worktree_root)?;
    let destination = fs::canonicalize(worktree_root)?.join(branch.replace('/', "-"));
    // By filesystem lookup, so `Feat` and `feat` collide on APFS as they should.
    if fs::symlink_metadata(&destination).is_ok() {
        return Err(WorkspaceError::DestinationExists(destination));
    }
    let dest_str = destination.to_string_lossy().into_owned();
    git.run(&["worktree", "add", "-b", branch, "--", &dest_str, base])?;
    let checkout = Checkout::open_worktree(repo, &destination, None)?;
    ensure_switchyard_ignored(&checkout)?;
    Ok(checkout)
}

/// Path-only form of [`create_worktree_checkout`].
pub fn create_worktree(
    repo: &Path,
    worktree_root: &Path,
    branch: &str,
    base: &str,
) -> Result<PathBuf> {
    Ok(create_worktree_checkout(repo, worktree_root, branch, base)?.path)
}

pub fn is_dirty_checkout(checkout: &Checkout) -> Result<bool> {
    let git = checkout.git()?;
    Ok(!git
        .run(&["status", "--porcelain", "--untracked-files=all"])?
        .is_empty())
}

/// Path-only form; see [`Checkout::open_standalone`] for what it can verify.
pub fn is_dirty(path: &Path) -> Result<bool> {
    is_dirty_checkout(&Checkout::open_standalone(path)?)
}

/// Removes a linked worktree. Refuses anything outside `worktree_root`, symlinks,
/// the main checkout, unregistered directories, and (unless `force`) dirty trees.
/// The directory itself is deleted by `git worktree remove`, never by us.
pub fn remove_worktree_checkout(
    main: &Checkout,
    worktree: &Checkout,
    worktree_root: &Path,
    force: bool,
) -> Result<()> {
    let canonical = contained_in(worktree_root, &worktree.path)?;
    if !same_file(&canonical, &worktree.path) {
        return Err(WorkspaceError::Refused(canonical, "path changed".into()));
    }
    if worktree.git_dir == worktree.common_dir || same_file(&worktree.git_dir, &main.git_dir) {
        return Err(WorkspaceError::Refused(canonical, "main checkout".into()));
    }
    if !same_file(&worktree.common_dir, &main.common_dir) {
        return Err(WorkspaceError::Refused(
            canonical,
            "not a worktree of this repository".into(),
        ));
    }
    worktree.verify()?;
    if !force && is_dirty_checkout(worktree)? {
        return Err(WorkspaceError::Dirty(canonical));
    }
    let path_str = canonical.to_string_lossy().into_owned();
    let mut args = vec!["worktree", "remove"];
    if force {
        args.push("--force");
    }
    args.push("--");
    args.push(&path_str);
    main.git()?.run(&args)?;
    Ok(())
}

/// Path-only form of [`remove_worktree_checkout`], anchored on `repo`.
pub fn remove_worktree(repo: &Path, worktree_root: &Path, path: &Path, force: bool) -> Result<()> {
    let main = Checkout::open_main(repo)?;
    let canonical = contained_in(worktree_root, path)?;
    let worktree = Checkout::open_worktree(repo, &canonical, None)?;
    remove_worktree_checkout(&main, &worktree, worktree_root, force)
}

// ---------------------------------------------------------------- diff

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diff {
    /// Merge base commit the patch is relative to.
    pub base: String,
    pub patch: String,
}

/// Patch of the working tree against the merge base with `base_branch`, including
/// untracked (not ignored) regular files and symlinks. Does not modify the index.
pub fn diff_checkout_vs_base(checkout: &Checkout, base_branch: &str) -> Result<Diff> {
    if base_branch.is_empty() || base_branch.starts_with('-') {
        return Err(invalid("base branch", "empty or starts with '-'"));
    }
    let git = checkout.git()?;
    let merge_base = git.run(&["merge-base", base_branch, "HEAD"])?;
    let mut patch = String::from_utf8_lossy(
        &git.output(
            &[
                "diff",
                "--no-color",
                "--no-ext-diff",
                "--no-textconv",
                &merge_base,
            ],
            &[],
        )?
        .stdout,
    )
    .into_owned();

    let untracked = git.output(&["ls-files", "--others", "--exclude-standard", "-z"], &[])?;
    for name in untracked
        .stdout
        .split(|b| *b == 0)
        .filter(|n| !n.is_empty())
    {
        let name = String::from_utf8_lossy(name).into_owned();
        // Skip FIFOs, sockets and devices: reading them could block forever.
        match fs::symlink_metadata(checkout.path.join(&name)) {
            Ok(m) if m.file_type().is_file() || m.file_type().is_symlink() => {}
            _ => continue,
        }
        // `--no-index` exits with 1 when the files differ.
        let out = git.output(
            &[
                "diff",
                "--no-color",
                "--no-ext-diff",
                "--no-textconv",
                "--no-index",
                "--",
                "/dev/null",
                &name,
            ],
            &[1],
        )?;
        patch.push_str(&String::from_utf8_lossy(&out.stdout));
    }
    Ok(Diff {
        base: merge_base,
        patch,
    })
}

/// Path-only form of [`diff_checkout_vs_base`].
pub fn diff_vs_base(path: &Path, base_branch: &str) -> Result<Diff> {
    diff_checkout_vs_base(&Checkout::open_standalone(path)?, base_branch)
}

// ---------------------------------------------------------------- scratch

/// Creates `<scratch_root>/<id>` with `git init` and `.switchyard/` ignored.
pub fn init_scratch_checkout(scratch_root: &Path, id: &str) -> Result<Checkout> {
    validate_id("scratch id", id)?;
    fs::create_dir_all(scratch_root)?;
    let dir = fs::canonicalize(scratch_root)?.join(id);
    fs::create_dir(&dir).map_err(|e| {
        if e.kind() == std::io::ErrorKind::AlreadyExists {
            WorkspaceError::DestinationExists(dir.clone())
        } else {
            e.into()
        }
    })?;
    // `--template=` so no hooks are copied in from the system or user templates.
    let out = base_command(false)
        .current_dir(&dir)
        .args(["init", "--quiet", "--initial-branch=main", "--template="])
        .stdout(Stdio::null())
        .output()?;
    if !out.status.success() {
        return Err(WorkspaceError::Command {
            program: "git init".into(),
            message: String::from_utf8_lossy(&out.stderr).trim().to_string(),
        });
    }
    let checkout = Checkout::open_main(&dir)?;
    ensure_switchyard_ignored(&checkout)?;
    Ok(checkout)
}

/// Path-only form of [`init_scratch_checkout`].
pub fn init_scratch(scratch_root: &Path, id: &str) -> Result<PathBuf> {
    Ok(init_scratch_checkout(scratch_root, id)?.path)
}

fn scratch_dir_checked(scratch_root: &Path, path: &Path) -> Result<PathBuf> {
    let canonical = contained_in(scratch_root, path)?;
    let root = fs::canonicalize(scratch_root)?;
    if !canonical.parent().is_some_and(|p| same_file(p, &root)) {
        return Err(WorkspaceError::Refused(
            canonical,
            "not a direct child of the scratch root".into(),
        ));
    }
    let dot_git = canonical.join(".git");
    if !fs::symlink_metadata(&dot_git).is_ok_and(|m| m.file_type().is_dir()) {
        return Err(WorkspaceError::Refused(
            canonical,
            "not a scratch git repository".into(),
        ));
    }
    Ok(canonical)
}

/// Deletes a scratch folder. Only direct children of `scratch_root` that are git
/// repositories qualify.
pub fn discard_scratch(scratch_root: &Path, path: &Path) -> Result<()> {
    let canonical = scratch_dir_checked(scratch_root, path)?;
    fs::remove_dir_all(canonical)?;
    Ok(())
}

/// Moves a scratch folder to `<graduate_root>/<slug(name)>`, keeping its history,
/// and records an import commit. Returns the new path.
pub fn graduate(
    scratch_root: &Path,
    scratch_path: &Path,
    graduate_root: &Path,
    name: &str,
) -> Result<PathBuf> {
    let source = scratch_dir_checked(scratch_root, scratch_path)?;
    let slug = slugify(name);
    if slug.is_empty() {
        return Err(invalid("name", "no usable characters"));
    }
    fs::create_dir_all(graduate_root)?;
    let graduate_root = fs::canonicalize(graduate_root)?;
    let scratch_root = fs::canonicalize(scratch_root)?;
    if same_file(&graduate_root, &scratch_root) || is_strictly_inside(&scratch_root, &graduate_root)
    {
        return Err(WorkspaceError::Refused(
            graduate_root,
            "graduate root is inside the scratch root".into(),
        ));
    }
    // Refuse a scratch repository with unsafe config before moving anything.
    Checkout::open_main(&source)?.git()?;
    let destination = graduate_root.join(slug);
    if fs::symlink_metadata(&destination).is_ok() {
        return Err(WorkspaceError::DestinationExists(destination));
    }
    move_dir(&source, &destination)?;

    let git = Checkout::open_main(&destination)?.git()?;
    git.run(&["add", "-A"])?;
    let has_identity = !git
        .output(&["config", "user.email"], &[1])?
        .stdout
        .is_empty();
    let mut args: Vec<&str> = Vec::new();
    if !has_identity {
        args.extend([
            "-c",
            "user.name=Switchyard",
            "-c",
            "user.email=switchyard@localhost",
        ]);
    }
    args.extend([
        "commit",
        "--allow-empty",
        "--no-verify",
        "--no-gpg-sign",
        "-m",
        "chore: import scratch folder into a repository",
    ]);
    git.run(&args)?;
    Ok(destination)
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
pub(crate) fn copy_dir(source: &Path, destination: &Path) -> std::io::Result<()> {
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;
    use tempfile::TempDir;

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

    #[test]
    fn next_scratch_branch_skips_existing_numbers() {
        let tmp = TempDir::new().unwrap();
        let repo = repo(tmp.path());
        let date = NaiveDate::from_ymd_opt(2026, 12, 21).unwrap();
        run(&repo, &["branch", "scratch/2026-12-21-1"]);
        assert_eq!(
            next_scratch_branch(&repo, date).unwrap(),
            "scratch/2026-12-21-2"
        );
    }

    #[test]
    fn worktree_is_created_on_a_new_branch_and_ignores_switchyard_dir() {
        let tmp = TempDir::new().unwrap();
        let repo = repo(tmp.path());
        let root = tmp.path().join("wt");
        let wt = create_worktree(&repo, &root, "feat/x", "main").unwrap();
        assert_eq!(wt.file_name().unwrap(), "feat-x");
        assert_eq!(run(&wt, &["branch", "--show-current"]), "feat/x");
        fs::create_dir(wt.join(".switchyard")).unwrap();
        fs::write(wt.join(".switchyard/brief.md"), "brief").unwrap();
        assert!(!is_dirty(&wt).unwrap(), ".switchyard must be git-ignored");
        // idempotent
        ensure_switchyard_ignored(&Checkout::open_standalone(&wt).unwrap()).unwrap();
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
    fn worktree_creation_rejects_bad_branch_and_existing_destination() {
        let tmp = TempDir::new().unwrap();
        let repo = repo(tmp.path());
        let root = tmp.path().join("wt");
        assert!(create_worktree(&repo, &root, "-evil", "main").is_err());
        assert!(create_worktree(&repo, &root, "bad name", "main").is_err());
        assert!(create_worktree(&repo, &root, "ok", "--upload-pack=x").is_err());
        create_worktree(&repo, &root, "ok", "main").unwrap();
        // Same directory name again (the branch differs only by '/' vs '-').
        assert!(create_worktree(&repo, &root, "ok", "main").is_err());
    }

    #[test]
    fn clean_worktree_is_removed_and_dirty_needs_force() {
        let tmp = TempDir::new().unwrap();
        let repo = repo(tmp.path());
        let root = tmp.path().join("wt");
        let clean = create_worktree(&repo, &root, "clean", "main").unwrap();
        remove_worktree(&repo, &root, &clean, false).unwrap();
        assert!(!clean.exists());

        let dirty = create_worktree(&repo, &root, "dirty", "main").unwrap();
        fs::write(dirty.join("new.txt"), "x").unwrap();
        assert!(matches!(
            remove_worktree(&repo, &root, &dirty, false),
            Err(WorkspaceError::Dirty(_))
        ));
        assert!(dirty.exists());
        remove_worktree(&repo, &root, &dirty, true).unwrap();
        assert!(!dirty.exists());
    }

    #[test]
    fn removal_refuses_paths_outside_the_root() {
        let tmp = TempDir::new().unwrap();
        let repo = repo(tmp.path());
        let root = tmp.path().join("wt");
        fs::create_dir(&root).unwrap();
        // The main checkout, the root itself and an unrelated directory.
        let other = tmp.path().join("other");
        fs::create_dir(&other).unwrap();
        fs::write(other.join("keep"), "x").unwrap();
        for target in [&repo, &root, &other] {
            assert!(remove_worktree(&repo, &root, target, true).is_err());
        }
        assert!(repo.join("a.txt").exists() && other.join("keep").exists());
        // `..` traversal resolves outside the root.
        assert!(remove_worktree(&repo, &root, &root.join("../other"), true).is_err());
        assert!(other.join("keep").exists());
    }

    #[test]
    fn removal_refuses_symlinks_that_point_outside_the_root() {
        let tmp = TempDir::new().unwrap();
        let repo = repo(tmp.path());
        let root = tmp.path().join("wt");
        let outside =
            create_worktree(&repo, &tmp.path().join("elsewhere"), "outside", "main").unwrap();
        fs::create_dir(&root).unwrap();
        // A link inside the root to a real worktree outside it.
        let link = root.join("link");
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        assert!(remove_worktree(&repo, &root, &link, true).is_err());
        // A real directory reached through a symlinked parent.
        let parent_link = root.join("parent");
        std::os::unix::fs::symlink(outside.parent().unwrap(), &parent_link).unwrap();
        assert!(remove_worktree(&repo, &root, &parent_link.join("outside"), true).is_err());
        assert!(outside.join("a.txt").exists());
    }

    #[test]
    fn removal_refuses_an_unregistered_directory_inside_the_root() {
        let tmp = TempDir::new().unwrap();
        let repo = repo(tmp.path());
        let root = tmp.path().join("wt");
        let stray = root.join("stray");
        fs::create_dir_all(&stray).unwrap();
        fs::write(stray.join("keep"), "x").unwrap();
        assert!(remove_worktree(&repo, &root, &stray, true).is_err());
        assert!(stray.join("keep").exists());
    }

    #[test]
    fn diff_includes_committed_modified_and_untracked_files() {
        let tmp = TempDir::new().unwrap();
        let repo = repo(tmp.path());
        let wt = create_worktree(&repo, &tmp.path().join("wt"), "work", "main").unwrap();
        fs::write(wt.join("b.txt"), "committed\n").unwrap();
        run(&wt, &["add", "b.txt"]);
        run(&wt, &["commit", "-q", "-m", "b"]);
        fs::write(wt.join("a.txt"), "one\ntwo\n").unwrap();
        fs::write(wt.join("untracked.txt"), "fresh\n").unwrap();
        fs::create_dir(wt.join(".switchyard")).unwrap();
        fs::write(wt.join(".switchyard/brief.md"), "secret brief").unwrap();

        let diff = diff_vs_base(&wt, "main").unwrap();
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
        let dir = init_scratch(&root, "abc-1").unwrap();
        assert!(dir.join(".git").is_dir());
        fs::write(dir.join("f"), "x").unwrap();
        assert!(matches!(
            init_scratch(&root, "abc-1"),
            Err(WorkspaceError::DestinationExists(_))
        ));
        assert!(init_scratch(&root, "../x").is_err());
        discard_scratch(&root, &dir).unwrap();
        assert!(!dir.exists());
        assert!(root.exists());
    }

    #[test]
    fn discard_refuses_everything_but_scratch_repos_directly_under_the_root() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().join("scratch");
        let dir = init_scratch(&root, "one").unwrap();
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
        let dir = init_scratch(&root, "one").unwrap();
        fs::write(dir.join("main.rs"), "fn main(){}\n").unwrap();
        run(&dir, &["add", "."]);
        run(&dir, &["commit", "-q", "-m", "early work"]);
        fs::write(dir.join("later.txt"), "uncommitted\n").unwrap();

        let groot = tmp.path().join("projects");
        let dest = graduate(&root, &dir, &groot, "My Cool Tool").unwrap();
        assert_eq!(dest.file_name().unwrap(), "my-cool-tool");
        assert!(!dir.exists());
        let log = run(&dest, &["log", "--format=%s"]);
        assert!(
            log.contains("early work") && log.starts_with("chore: import"),
            "{log}"
        );
        assert_eq!(run(&dest, &["status", "--porcelain"]), "");
        assert!(matches!(
            graduate(
                &root,
                &init_scratch(&root, "two").unwrap(),
                &groot,
                "My Cool Tool"
            ),
            Err(WorkspaceError::DestinationExists(_))
        ));
    }

    #[test]
    fn graduate_refuses_a_destination_inside_the_scratch_root() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().join("scratch");
        let dir = init_scratch(&root, "one").unwrap();
        assert!(graduate(&root, &dir, &root.join("nested"), "x").is_err());
        assert!(dir.exists());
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
}
