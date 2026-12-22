//! Which places of a checkout's git repository a sandboxed command may write, and which stay
//! read-only. One list for every folder an agent works in and for both generated sandboxes.
//!
//! Git reads its configuration and hooks through a few pointer files. A pointer decides which
//! repository the owner's own git uses later, outside the sandbox, so pointers are protected like
//! the hooks and the configuration themselves. Runs no git; reads only the layout.

use std::path::{Path, PathBuf};

use crate::agents::SandboxPlatform;
use crate::gitfiles::{is_git_directory, read_small, GitDirs};

/// What a commit needs of a repository's shared directory.
const NEEDED: &[&str] = &["objects", "refs", "logs"];
/// What decides which code git runs and where a submodule's repository is.
const GUARDED: &[&str] = &["hooks", "config", "config.worktree", "modules"];

/// Absolute paths for the generated sandboxes. A read-only place wins over a writable one that
/// holds it.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct GitPlaces {
    pub writable: Vec<PathBuf>,
    pub read_only: Vec<PathBuf>,
}

/// The repository of `checkout`, only when the layout is consistent: `.git` is a real directory,
/// or a linked worktree's file whose administrative directory lies in `<common>/worktrees` and
/// names this very checkout in its `gitdir`. `None` for everything else (no `.git`, a link, a
/// submodule, a pointer to a repository that does not know this checkout, a folder inside a
/// repository). The caller still compares the answer with what it recorded.
pub fn own_git_dirs(checkout: &Path) -> Option<GitDirs> {
    let work = std::fs::canonicalize(checkout).ok()?;
    let dot_git = work.join(".git");
    let meta = std::fs::symlink_metadata(&dot_git).ok()?;
    if meta.is_dir() {
        return Some(GitDirs {
            git_dir: dot_git.clone(),
            common_dir: dot_git,
        });
    }
    if !meta.is_file() {
        return None;
    }
    let pointed = |file: &Path, base: &Path, prefix: &str| -> Option<PathBuf> {
        let text = read_small(file)?;
        let target = text.trim().strip_prefix(prefix)?.trim();
        if target.is_empty() || target.contains('\n') {
            return None;
        }
        std::fs::canonicalize(base.join(target)).ok()
    };
    let git_dir = pointed(&dot_git, &work, "gitdir:")?;
    let common_dir = pointed(&git_dir.join("commondir"), &git_dir, "")?;
    let knows_this_checkout = pointed(&git_dir.join("gitdir"), &git_dir, "")? == dot_git;
    let registered = git_dir.parent() == Some(common_dir.join("worktrees").as_path());
    (knows_this_checkout && registered && is_git_directory(&common_dir)).then_some(GitDirs {
        git_dir,
        common_dir,
    })
}

/// The git directory outside `folder` that the folder's `.git` file leads to, and that knows this
/// folder in turn: a linked worktree's, or a submodule's. A pointer the other side does not confirm
/// could name any repository of the owner and counts for nothing.
fn outside_git(folder: &Path) -> Option<GitDirs> {
    if let Some(dirs) = own_git_dirs(folder) {
        return (dirs.git_dir != dirs.common_dir).then_some(dirs);
    }
    let work = std::fs::canonicalize(folder).ok()?;
    let text = read_small(&work.join(".git"))?;
    let target = text.trim().strip_prefix("gitdir:")?.trim();
    let git_dir = std::fs::canonicalize(work.join(target)).ok()?;
    let named = crate::gitfiles::configured_work_tree(&git_dir)?;
    (is_git_directory(&git_dir) && std::fs::canonicalize(named).ok()? == work).then(|| GitDirs {
        common_dir: git_dir.clone(),
        git_dir,
    })
}

/// What is recorded when a folder is opened: the git directory outside it that belongs to it, or
/// empty text.
pub fn outside_git_record(folder: &Path) -> String {
    outside_git(folder)
        .map(|dirs| dirs.git_dir.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// What an opened folder needs of the repository it belongs to, when that lies outside: a commit's
/// places and the worktree's own directory, or the whole git directory of a submodule. Only while
/// it is the one `recorded` when the folder was opened.
pub(crate) fn outside_places(folder: &Path, recorded: &str) -> Vec<PathBuf> {
    match outside_git(folder) {
        Some(dirs) if dirs.git_dir == Path::new(recorded) => {
            if dirs.git_dir == dirs.common_dir {
                return vec![dirs.git_dir];
            }
            let platform = SandboxPlatform::host();
            git_places(folder, Some(&dirs), platform).writable
        }
        _ => Vec::new(),
    }
}

/// The git places of `checkout`. `git` is its confirmed repository ([`own_git_dirs`], compared
/// with the caller's record); without one nothing outside the checkout is opened and `.git` itself
/// is read-only, so it can be neither made nor changed.
pub fn git_places(checkout: &Path, git: Option<&GitDirs>, platform: SandboxPlatform) -> GitPlaces {
    let mut places = GitPlaces::default();
    // A link in the place of one of these would open wherever it leads.
    let writable = |path: PathBuf| {
        let is_link = std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_symlink());
        (!is_link).then_some(path)
    };
    match git {
        Some(git) if git.git_dir == git.common_dir => {
            places.writable.extend(
                NEEDED
                    .iter()
                    .filter_map(|n| writable(git.common_dir.join(n))),
            );
            places.guard_main(&git.common_dir, platform);
        }
        Some(git) => {
            places.writable.extend(
                NEEDED
                    .iter()
                    .filter_map(|n| writable(git.common_dir.join(n))),
            );
            // only this worktree's own directory: the others belong to other sessions
            places.writable.extend(writable(git.git_dir.clone()));
            for name in GUARDED {
                places.read_only.push(git.common_dir.join(name));
            }
            for pointer in ["commondir", "gitdir", "config.worktree"] {
                places.read_only.push(git.git_dir.join(pointer));
            }
            places.guard_dot_git(checkout);
        }
        None => {
            places.guard_dot_git(checkout);
            if is_git_directory(checkout) {
                places.guard_main(checkout, platform);
            }
        }
    }
    places
}

impl GitPlaces {
    fn guard_main(&mut self, dir: &Path, platform: SandboxPlatform) {
        for name in GUARDED {
            self.read_only.push(dir.join(name));
        }
        // `commondir` is normally absent here. The Linux sandboxes protect an absent file by
        // mounting an unreadable one, with which no git command works, and an absent directory
        // by a file that keeps Core from making a worktree meanwhile: there only what exists is
        // listed.
        for name in ["commondir", "worktrees"] {
            let path = dir.join(name);
            if platform == SandboxPlatform::MacOs || std::fs::symlink_metadata(&path).is_ok() {
                self.read_only.push(path);
            }
        }
    }

    fn guard_dot_git(&mut self, checkout: &Path) {
        let dot_git = checkout.join(".git");
        // a sandbox compares real paths, and cannot resolve a `.git` that does not exist
        if let Ok(real) = std::fs::canonicalize(checkout) {
            let real = real.join(".git");
            if real != dot_git {
                self.read_only.push(real);
            }
        }
        self.read_only.push(dot_git);
    }
}
