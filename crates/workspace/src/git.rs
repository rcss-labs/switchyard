//! Git worktrees, scratch folders, diffs, graduate and discard.
//!
//! Git is never run against the live repository configuration, which the agent
//! can rewrite at any moment. Reads, commits and pushes run in a private
//! [`View`] (see `view.rs`); refs and worktree administration files are written by
//! this crate directly. No git subcommand loads agent-writable config.
//!
//! **Precondition:** worktree creation, removal and scratch graduation happen when
//! no agent is running in that checkout (they write the index and refs by file
//! replacement, not through git's locking).
//!
//! Every function that
//! deletes or moves a directory first calls [`contained_in`], which resolves
//! symlinks and compares by file identity, so it also holds on case-insensitive
//! filesystems.

use crate::refs;
use crate::safegit::{base_command, is_strictly_inside, same_file};
use crate::safeio::Dir;
use crate::view::{owner_identity, View};
use crate::{Result, WorkspaceError};
use chrono::NaiveDate;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;

pub use crate::safegit::{Checkout, Git, RemoteUrl};

const EXCLUDE_LINE: &str = ".switchyard/";
const MAX_EXCLUDE_BYTES: u64 = 1024 * 1024;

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
    let main = Checkout::open_main(repo)?;
    for n in 1..10_000 {
        let name = scratch_branch_name(date, n);
        if refs::resolve(&main.common_dir, &format!("refs/heads/{name}"))?.is_none() {
            return Ok(name);
        }
    }
    Err(invalid("scratch branch", "no free number"))
}

fn validate_branch(branch: &str) -> Result<()> {
    if branch.starts_with('-') {
        return Err(invalid("branch", "must not start with '-'"));
    }
    // Names git reserves or treats specially (`HEAD`, `FETCH_HEAD`, `@`, ...).
    // Compared case-insensitively because APFS maps `head` and `HEAD` together.
    if branch == "@"
        || branch.to_ascii_uppercase().ends_with("_HEAD")
        || branch.split('/').any(|c| c.eq_ignore_ascii_case("head"))
    {
        return Err(invalid("branch", format!("{branch:?} is a reserved name")));
    }
    refs::check_ref_name(&format!("refs/heads/{branch}"))
        .map_err(|_| invalid("branch", format!("{branch:?} is not a valid branch name")))?;
    // git's own rules too; needs no repository.
    let dir = tempfile::tempdir()?;
    let mut cmd = base_command(false);
    cmd.current_dir(dir.path())
        .env("GIT_CEILING_DIRECTORIES", "/")
        .args(["check-ref-format", &format!("refs/heads/{branch}")]);
    let out = crate::view::run_bounded(cmd, 4096, std::time::Duration::from_secs(10))?;
    if out.code == 0 {
        Ok(())
    } else {
        Err(invalid(
            "branch",
            format!("{branch:?} is not a valid branch name"),
        ))
    }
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
    let info = Dir::open(&checkout.common_dir)?.sub_or_create("info")?;
    let existing = info
        .read("exclude", MAX_EXCLUDE_BYTES)?
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    if existing.lines().any(|l| l.trim() == EXCLUDE_LINE) {
        return Ok(());
    }
    let mut updated = existing;
    if !updated.is_empty() && !updated.ends_with('\n') {
        updated.push('\n');
    }
    updated.push_str(EXCLUDE_LINE);
    updated.push('\n');
    info.atomic_write("exclude", updated.as_bytes())
}

// ---------------------------------------------------------------- worktrees

fn remove_if_exists(path: &Path) {
    let _ = fs::remove_dir_all(path);
}

/// Creates `<worktree_root>/<branch with '/' as '-'>` on a new `branch` from `base`
/// and returns the pinned [`Checkout`]. Store it with the session.
///
/// Equivalent to `git worktree add -b <branch> <path> <base>`, but done without
/// running `worktree add` (which would load the live config): the branch ref and
/// the `.git/worktrees/<name>` administrative files are written here, and files
/// are checked out by `read-tree -u` in a private view. Consequently no clean or
/// smudge filter runs: git-lfs files are checked out as pointer files.
pub fn create_worktree_checkout(
    repo: &Path,
    worktree_root: &Path,
    branch: &str,
    base: &str,
) -> Result<Checkout> {
    let main = Checkout::open_main(repo)?;
    validate_branch(branch)?;
    if base.is_empty() || base.starts_with('-') {
        return Err(invalid("base branch", "empty or starts with '-'"));
    }
    let base_sha = refs::resolve_any(&main.common_dir, base)?
        .ok_or_else(|| invalid("base branch", format!("{base:?} does not exist")))?;
    let ref_name = format!("refs/heads/{branch}");
    if refs::resolve(&main.common_dir, &ref_name)?.is_some() {
        return Err(WorkspaceError::DestinationExists(
            main.common_dir.join(&ref_name),
        ));
    }
    // Peel tags and check it is a commit, using the view's object store.
    let commit = View::for_repo(&main.common_dir, None, false)?
        .run(&[
            "rev-parse",
            "--verify",
            "--end-of-options",
            &format!("{base_sha}^{{commit}}"),
        ])
        .map_err(|_| invalid("base branch", format!("{base:?} is not a commit")))?;

    fs::create_dir_all(worktree_root)?;
    let destination = fs::canonicalize(worktree_root)?.join(branch.replace('/', "-"));
    // By filesystem lookup, so `Feat` and `feat` collide on APFS as they should.
    if fs::symlink_metadata(&destination).is_ok() {
        return Err(WorkspaceError::DestinationExists(destination));
    }
    let admin_root = Dir::open(&main.common_dir)?.sub_or_create("worktrees")?;
    let base_name = slugify(branch.rsplit('/').next().unwrap_or(branch));
    let base_name = if base_name.is_empty() {
        "wt".to_string()
    } else {
        base_name
    };
    let mut admin_name = None;
    for n in 0..100 {
        let candidate = if n == 0 {
            base_name.clone()
        } else {
            format!("{base_name}{n}")
        };
        if admin_root.mkdir(&candidate).is_ok() {
            admin_name = Some(candidate);
            break;
        }
    }
    let admin_name =
        admin_name.ok_or_else(|| invalid("worktree name", "no free administrative name"))?;
    let admin_path = main.common_dir.join("worktrees").join(&admin_name);

    let built = (|| -> Result<()> {
        fs::create_dir(&destination)?;
        let work = Dir::open(&destination)?;
        let admin = admin_root.sub(&admin_name)?;
        work.write_new(
            ".git",
            format!("gitdir: {}\n", admin_path.display()).as_bytes(),
        )?;
        admin.write_new("HEAD", format!("ref: {ref_name}\n").as_bytes())?;
        admin.write_new("commondir", b"../..\n")?;
        admin.write_new(
            "gitdir",
            format!("{}\n", destination.join(".git").display()).as_bytes(),
        )?;
        refs::write_ref(&main.common_dir, &ref_name, &commit, Some(None))?;
        let view = View::for_new_tree(&main.common_dir, &destination, &commit)?;
        view.run(&["read-tree", "--reset", "-u", &commit])?;
        view.install_index(&admin_path.join("index"))?;
        Ok(())
    })();
    if let Err(e) = built {
        let _ = refs::delete_loose_ref(&main.common_dir, &ref_name);
        remove_if_exists(&destination);
        remove_if_exists(&admin_path);
        return Err(e);
    }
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

/// Whether the work tree differs from HEAD, including untracked files. Submodules
/// are not entered. Output is capped, so a huge change set still answers.
pub fn is_dirty_checkout(checkout: &Checkout) -> Result<bool> {
    is_dirty_with_limits(
        checkout,
        crate::view::DEFAULT_MAX_OUTPUT,
        crate::view::DEFAULT_TIMEOUT,
    )
}

pub(crate) fn is_dirty_with_limits(
    checkout: &Checkout,
    max_output: usize,
    timeout: std::time::Duration,
) -> Result<bool> {
    let view = View::for_checkout(checkout, false)?;
    let out = view.output_with(
        &[
            "status",
            "--porcelain",
            "--untracked-files=all",
            "--ignore-submodules=all",
        ],
        &[],
        max_output,
        timeout,
        true,
    )?;
    // Output past the cap is non-empty by definition: dirty. A timeout is an
    // error (unknown), never "clean".
    Ok(out.over_cap || !out.stdout.is_empty())
}

/// Path-only form; see [`Checkout::open_standalone`] for what it can verify.
pub fn is_dirty(path: &Path) -> Result<bool> {
    is_dirty_checkout(&Checkout::open_standalone(path)?)
}

/// Removes a linked worktree. Refuses anything outside `worktree_root`, symlinks,
/// the main checkout, unregistered directories, and (unless `force`) dirty trees.
/// Deletion is done here (`remove_dir_all` on the verified canonical path and on
/// its `.git/worktrees/<name>` directory), not by `git worktree remove`, which
/// would load the live config. The branch is kept. Call only when no agent runs.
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
    let admin = worktree.git_dir.clone();
    fs::remove_dir_all(&canonical)?;
    // `verify` established that `admin` is a direct child of <common>/worktrees.
    fs::remove_dir_all(&admin)?;
    Ok(())
}

/// Deletes `branch` only when it holds nothing of its own: every commit on it is already in
/// `base`. Used to undo a worktree that never ran an agent. Returns whether it was deleted.
pub fn delete_branch_without_commits(repo: &Path, branch: &str, base: &str) -> Result<bool> {
    let main = Checkout::open_main(repo)?;
    validate_branch(branch)?;
    let ref_name = format!("refs/heads/{branch}");
    let Some(tip) = refs::resolve(&main.common_dir, &ref_name)? else {
        return Ok(false);
    };
    let Some(base_sha) = refs::resolve_any(&main.common_dir, base)? else {
        return Ok(false);
    };
    let view = View::for_repo(&main.common_dir, None, false)?;
    let range = format!("{base_sha}..{tip}");
    let own = view.run(&["rev-list", "--count", "--end-of-options", &range])?;
    if own.trim() != "0" {
        return Ok(false);
    }
    refs::delete_loose_ref(&main.common_dir, &ref_name)?;
    Ok(true)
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

/// Untracked files larger than this are listed, not diffed.
const MAX_UNTRACKED_FILE: u64 = 1024 * 1024;
const MAX_UNTRACKED_FILES: usize = 500;
const MAX_PATCH_BYTES: usize = 16 * 1024 * 1024;

/// Patch of the working tree against the merge base with `base_branch`, including
/// untracked regular files and symlinks. Nothing in the repository is modified.
///
/// No filter or diff driver can run (none is defined in the private view).
/// Submodules are not entered. Files marked `filter=lfs` are not diffed (their
/// content would be compared against a pointer): they are listed as
/// "LFS object changed". FIFOs and devices are skipped, large files are listed
/// rather than diffed, and total output is capped.
pub fn diff_checkout_vs_base(checkout: &Checkout, base_branch: &str) -> Result<Diff> {
    if base_branch.is_empty() || base_branch.starts_with('-') {
        return Err(invalid("base branch", "empty or starts with '-'"));
    }
    let view = View::for_checkout(checkout, false)?;
    // The comparison point: merge base with `base_branch`. If the base branch or
    // HEAD does not exist (a scratch repository with no `main`, or no commits yet)
    // compare against the empty tree, so everything shows as added.
    let base_sha = refs::resolve_any(&checkout.common_dir, base_branch)?;
    let head = refs::head_commit(&checkout.git_dir, &checkout.common_dir)?;
    let merge_base = match (&base_sha, &head) {
        (Some(base), Some(head)) => view.run(&["merge-base", base, head])?,
        _ => view.run(&["hash-object", "-t", "tree", "/dev/null"])?,
    };
    let base_is_commit = base_sha.is_some() && head.is_some();

    // Changed paths whose *base* version really is a git-lfs pointer. The
    // attribute alone is not enough: an in-tree .gitattributes could claim any
    // file is LFS to hide its changes.
    let mut lfs_paths: Vec<String> = Vec::new();
    if base_is_commit {
        let names = view.output(
            &[
                "diff",
                "--name-only",
                "-z",
                "--ignore-submodules=all",
                &merge_base,
            ],
            &[],
        )?;
        let changed: Vec<String> = names
            .stdout
            .split(|b| *b == 0)
            .filter(|n| !n.is_empty())
            .take(1000)
            .map(|n| String::from_utf8_lossy(n).into_owned())
            .collect();
        if !changed.is_empty() {
            let mut args: Vec<&str> = vec!["check-attr", "-z", "filter", "--"];
            args.extend(changed.iter().map(String::as_str));
            let attrs = view.output(&args, &[])?;
            let fields: Vec<String> = attrs
                .stdout
                .split(|b| *b == 0)
                .map(|f| String::from_utf8_lossy(f).into_owned())
                .collect();
            for triple in fields.chunks(3) {
                if let [path, _, value] = triple {
                    if value == "lfs"
                        && (base_blob_is_lfs_pointer(&view, &merge_base, path)?
                            || head.as_deref().is_some_and(|h| {
                                base_blob_is_lfs_pointer(&view, h, path).unwrap_or(false)
                            }))
                    {
                        lfs_paths.push(path.clone());
                    }
                }
            }
        }
    }

    let excludes: Vec<String> = lfs_paths
        .iter()
        .map(|p| format!(":(exclude,literal){p}"))
        .collect();
    let mut args: Vec<&str> = vec![
        "diff",
        "--no-color",
        "--no-ext-diff",
        "--no-textconv",
        "--ignore-submodules=all",
        &merge_base,
        "--",
        ".",
    ];
    args.extend(excludes.iter().map(String::as_str));
    let tracked = view.output_with(
        &args,
        &[],
        MAX_PATCH_BYTES,
        crate::view::DEFAULT_TIMEOUT,
        true,
    )?;
    let mut patch = String::from_utf8_lossy(&tracked.stdout).into_owned();
    if tracked.over_cap {
        patch.push_str("\n[diff truncated]\n");
    }
    for path in &lfs_paths {
        patch.push_str(&format!("LFS object changed (content not shown): {path}\n"));
    }

    let untracked = view.output_with(
        &["ls-files", "--others", "--exclude-standard", "-z"],
        &[],
        MAX_PATCH_BYTES,
        crate::view::DEFAULT_TIMEOUT,
        true,
    )?;
    if untracked.over_cap {
        patch.push_str("[untracked file list truncated]\n");
    }
    for (count, name) in untracked
        .stdout
        .split(|b| *b == 0)
        .filter(|n| !n.is_empty())
        .enumerate()
    {
        let name = String::from_utf8_lossy(name).into_owned();
        if count >= MAX_UNTRACKED_FILES {
            patch.push_str("[more untracked files not shown]\n");
            break;
        }
        // Skip FIFOs, sockets and devices (reading could block) and nested repos.
        match fs::symlink_metadata(checkout.path.join(&name)) {
            Ok(m) if m.file_type().is_symlink() => {}
            Ok(m) if m.file_type().is_file() => {
                if m.len() > MAX_UNTRACKED_FILE {
                    patch.push_str(&format!("[untracked file too large to show: {name}]\n"));
                    continue;
                }
            }
            _ => continue,
        }
        // `--no-index` exits with 1 when the files differ.
        let out = view.output(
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
        if patch.len() > MAX_PATCH_BYTES {
            patch.push_str("\n[diff truncated]\n");
            break;
        }
    }
    Ok(Diff {
        base: merge_base,
        patch,
    })
}

const LFS_POINTER_PREFIX: &[u8] = b"version https://git-lfs.github.com/spec/v1";

/// Whether the blob at `path` in `commit` is a git-lfs pointer file (checked for
/// the merge base and for HEAD).
fn base_blob_is_lfs_pointer(view: &View, commit: &str, path: &str) -> Result<bool> {
    let spec = format!("{commit}:{path}");
    let out = view.output_with(
        &["cat-file", "blob", &spec],
        &[128],
        LFS_POINTER_PREFIX.len() + 512,
        crate::view::DEFAULT_TIMEOUT,
        true,
    )?;
    Ok(out.stdout.starts_with(LFS_POINTER_PREFIX))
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
        .env("GIT_CEILING_DIRECTORIES", "/")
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
///
/// The commit is made in a private view: `add -A`, `write-tree`, `commit-tree`
/// (no hooks, no signing, no filters), then the branch ref and the index are
/// replaced by file writes. Call only when no agent runs in the folder.
pub fn graduate(
    scratch_root: &Path,
    scratch_path: &Path,
    graduate_root: &Path,
    name: &str,
) -> Result<PathBuf> {
    let slug = slugify(name);
    if slug.is_empty() {
        return Err(invalid("name", "no usable characters"));
    }
    graduate_as(scratch_root, scratch_path, graduate_root, &slug)
}

/// The same, to the folder `<graduate_root>/<folder>` with exactly that name.
pub fn graduate_as(
    scratch_root: &Path,
    scratch_path: &Path,
    graduate_root: &Path,
    folder: &str,
) -> Result<PathBuf> {
    if folder.is_empty()
        || matches!(folder, "." | "..")
        || folder.chars().any(|c| c == '/' || c.is_control())
    {
        return Err(invalid("name", "not a folder name"));
    }
    let source = scratch_dir_checked(scratch_root, scratch_path)?;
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
    let destination = graduate_root.join(folder);
    if fs::symlink_metadata(&destination).is_ok() {
        return Err(WorkspaceError::DestinationExists(destination));
    }
    move_dir(&source, &destination)?;

    let checkout = Checkout::open_main(&destination)?;
    checkout.settle_pointers(false, true)?;
    checkout.release_pointers()?;
    let view = View::for_checkout(&checkout, false)?;
    let long = std::time::Duration::from_secs(600);
    view.output_with(&["add", "-A"], &[], 1024 * 1024, long, false)?;
    let tree = view.run(&["write-tree"])?;
    let parent = refs::head_commit(&checkout.git_dir, &checkout.common_dir)?;
    let (author, email) = owner_identity();
    let message = "chore: import scratch folder into a repository";
    let mut args: Vec<&str> = vec!["commit-tree"];
    if let Some(parent) = &parent {
        args.extend(["-p", parent]);
    }
    args.extend(["-m", message, &tree]);
    let mut cmd = view.command();
    cmd.args(&args)
        .env("GIT_AUTHOR_NAME", &author)
        .env("GIT_AUTHOR_EMAIL", &email)
        .env("GIT_COMMITTER_NAME", &author)
        .env("GIT_COMMITTER_EMAIL", &email);
    let out = crate::view::run_bounded(cmd, 4096, crate::view::DEFAULT_TIMEOUT)?;
    if out.code != 0 {
        return Err(WorkspaceError::Command {
            program: "git commit-tree".into(),
            message: String::from_utf8_lossy(&out.stderr).trim().to_string(),
        });
    }
    let commit = out.text();
    match refs::read_head(&checkout.git_dir)? {
        refs::Head::Branch(name) => refs::write_ref(
            &checkout.common_dir,
            &name,
            &commit,
            Some(parent.as_deref()),
        )?,
        refs::Head::Detached(_) => {
            return Err(WorkspaceError::Refused(destination, "detached HEAD".into()))
        }
    }
    view.install_index(&checkout.git_dir.join("index"))?;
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
        fs::write(dir.join(".git/commondir"), "./\n").unwrap();

        let groot = tmp.path().join("projects");
        let dest = graduate(&root, &dir, &groot, "My Cool Tool").unwrap();
        assert_eq!(dest.file_name().unwrap(), "my-cool-tool");
        assert!(!dir.exists());
        assert!(!dest.join(".git/commondir").exists(), "a normal repository");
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
