//! Which folders the owner may open for a session, and which one an approval would open.
//!
//! Opening a folder widens what a sandboxed agent may write, so every question here is answered
//! the cautious way: a folder that is in doubt is not offered. The caller resolves the folder
//! (`std::fs::canonicalize`) and lists the places it knows about; this module only compares, and
//! compares like the guardrails do: ignoring letter case, and both as written and as resolved.

use std::path::{Path, PathBuf};

use crate::paths::{self, guardrail_location, secret_location};

/// What the caller knows about the computer and the session.
#[derive(Debug, Clone, Default)]
pub struct FolderLimits {
    /// The owner's home folder.
    pub home: PathBuf,
    /// The session's own workspace: a folder inside it is already open, one that holds it would
    /// open far too much.
    pub workspace: PathBuf,
    /// Places that must stay out of reach, with the reason shown to the owner: Core's data and
    /// sockets, the targets of links in `~/.claude` and `~/.codex`, other sessions' workspaces,
    /// the folders the owner's Claude settings already open, the session's repository data.
    /// A folder inside such a place, or one that holds it, is refused.
    pub protected: Vec<(PathBuf, String)>,
    /// The shared `.git` directory of the session's own repository: every other checkout of it
    /// (the main one, other worktrees) belongs to Core and to other sessions.
    pub workspace_common_dir: Option<PathBuf>,
}

/// Folders of the system that no session writes: the whole subtree.
const SYSTEM_FOLDERS: &[&str] = &[
    "/etc",
    "/usr",
    "/bin",
    "/sbin",
    "/lib",
    "/lib32",
    "/lib64",
    "/boot",
    "/dev",
    "/proc",
    "/sys",
    "/run",
    "/root",
    "/opt",
    "/System",
    "/Library",
    "/Applications",
    "/private/etc",
    "/private/var/db",
    "/var/db",
];

/// Shared temporary folders: opening one itself would open every program's files (sockets
/// included); a folder made inside one is fine.
const SHARED_TEMP_FOLDERS: &[&str] = &[
    "/tmp",
    "/var/tmp",
    "/private/tmp",
    "/private/var/tmp",
    "/var/folders",
    "/private/var/folders",
];

/// Places below the home folder that hold the owner's credentials or steer the agent tools.
const HOME_PLACES: &[&str] = &[
    ".claude",
    ".codex",
    ".agents",
    ".claude.json",
    ".ssh",
    ".aws",
    ".gnupg",
    ".kube",
    ".azure",
    ".docker",
    ".password-store",
    ".mempalace",
    ".config/op",
    ".config/gh",
    ".config/gcloud",
    ".config/Switchyard",
    ".local/share/switchyard",
    ".local/share/keyrings",
    "Library/Keychains",
    "Library/Application Support/Switchyard",
    ".netrc",
    ".git-credentials",
    ".npmrc",
    ".pypirc",
];

fn lower_segments(path: &Path) -> Vec<String> {
    path.components()
        .filter_map(|c| match c {
            std::path::Component::Normal(s) => Some(s.to_string_lossy().to_lowercase()),
            _ => None,
        })
        .collect()
}

/// `inner` is `outer` or below it, ignoring letter case.
fn inside(inner: &Path, outer: &Path) -> bool {
    lower_segments(inner).starts_with(&lower_segments(outer))
}

/// The spellings of a path worth comparing: as written, and with links followed.
fn spellings(path: &Path) -> Vec<PathBuf> {
    let real = paths::resolve(path);
    let mut out = vec![real.clone()];
    for other in [path.to_path_buf(), on_disk(path), on_disk(&real)] {
        if !out.contains(&other) {
            out.push(other);
        }
    }
    out
}

/// The path with the names the disk keeps for the part that exists (letter case and Unicode
/// form as stored, links followed), and the rest as written.
fn on_disk(path: &Path) -> PathBuf {
    let mut rest: Vec<std::ffi::OsString> = Vec::new();
    let mut head = path.to_path_buf();
    loop {
        if let Ok(real) = std::fs::canonicalize(&head) {
            let mut out = real;
            out.extend(rest.iter().rev());
            return out;
        }
        match head.file_name().map(|n| n.to_os_string()) {
            Some(name) if head.pop() => rest.push(name),
            _ => return path.to_path_buf(),
        }
    }
}

/// One of the folder's spellings is `place`, below it, or holds it.
fn related(folder: &[PathBuf], place: &Path) -> bool {
    spellings(place)
        .iter()
        .any(|p| folder.iter().any(|f| inside(f, p) || inside(p, f)))
}

/// Why `folder` (an absolute, resolved path) may never be opened, in words for the owner. `None`
/// when nothing speaks against it. Never touches the disk beyond resolving the listed places.
pub fn why_not_openable(folder: &Path, limits: &FolderLimits) -> Option<String> {
    if !folder.is_absolute() {
        return Some("it is not an absolute path".into());
    }
    let spelled = spellings(folder);
    if folder.components().count() <= 1 {
        return Some("it is the root folder".into());
    }
    if !limits.home.as_os_str().is_empty() && related_to_home(&spelled, &limits.home) {
        return Some("it is your home folder or a folder above it".into());
    }
    for system in SYSTEM_FOLDERS {
        if spelled.iter().any(|f| inside(f, Path::new(system))) {
            return Some("it is a system folder".into());
        }
    }
    for temp in SHARED_TEMP_FOLDERS {
        if spelled
            .iter()
            .any(|f| lower_segments(f) == lower_segments(Path::new(temp)))
        {
            return Some("it is a shared temporary folder".into());
        }
    }
    for f in &spelled {
        if let Some(why) = secret_location(f) {
            return Some(format!("it holds {why}"));
        }
        if let Some(why) = guardrail_location(f) {
            return Some(format!("it is inside {why}"));
        }
    }
    if !limits.home.as_os_str().is_empty() {
        if let Some(why) = in_home_where_code_runs(&spelled, &limits.home) {
            return Some(why);
        }
        for place in HOME_PLACES {
            if related(&spelled, &limits.home.join(place)) {
                return Some(format!("it is, or holds, ~/{place}"));
            }
        }
    }
    if !limits.workspace.as_os_str().is_empty() {
        let workspace = spellings(&limits.workspace);
        if workspace
            .iter()
            .any(|w| spelled.iter().any(|f| inside(f, w)))
        {
            return Some("it is already inside the session's workspace".into());
        }
        if workspace
            .iter()
            .any(|w| spelled.iter().any(|f| inside(w, f)))
        {
            return Some("it holds the session's workspace".into());
        }
    }
    for (place, why) in &limits.protected {
        if related(&spelled, place) {
            return Some(why.clone());
        }
    }
    if let Some(common) = &limits.workspace_common_dir {
        // every checkout that shares the session's repository data: the main one and the other
        // worktrees (git's own bookkeeping names them)
        let mine = std::fs::canonicalize(common).unwrap_or_else(|_| common.clone());
        for f in &spelled {
            if let Some(dirs) = crate::gitfiles::find_git_dirs(f) {
                let theirs = std::fs::canonicalize(&dirs.common_dir)
                    .unwrap_or_else(|_| dirs.common_dir.clone());
                if lower_segments(&theirs) == lower_segments(&mine) {
                    return Some("it is another checkout of the session's own repository".into());
                }
            }
        }
        // a folder above the main checkout holds it
        if let Some(main) = mine
            .parent()
            .filter(|_| mine.file_name().is_some_and(|n| n == ".git"))
        {
            if spelled.iter().any(|f| inside(main, f)) {
                return Some("it holds the session's own repository".into());
            }
        }
    }
    None
}

/// Hidden folders directly in the home folder (settings, tools, shell and login files live
/// there), `~/Library`, and the places on the search path: nothing in them is ever opened. A
/// repository in such a place is the price of a rule instead of a list.
fn in_home_where_code_runs(folder: &[PathBuf], home: &Path) -> Option<String> {
    let homes = spellings(home);
    for f in folder {
        for h in &homes {
            let (inner, outer) = (lower_segments(f), lower_segments(h));
            let Some(below) = inner.strip_prefix(outer.as_slice()) else {
                continue;
            };
            let Some(first) = below.first() else {
                continue;
            };
            if first.starts_with('.') {
                return Some(format!(
                    "it is inside ~/{first}, a hidden folder of your home folder where programs \
                     keep settings and what they run"
                ));
            }
            if matches!(first.as_str(), "library" | "bin" | "applications") {
                return Some(format!(
                    "it is inside ~/{first}, where programs are kept or run at login"
                ));
            }
            if below.len() >= 2 && first == "go" && below[1] == "bin" {
                return Some("it is inside ~/go/bin, which is on the search path".into());
            }
        }
    }
    None
}

fn related_to_home(folder: &[PathBuf], home: &Path) -> bool {
    spellings(home)
        .iter()
        .any(|h| folder.iter().any(|f| inside(h, f)))
}

/// The folders an approval for writing `path` could open, best first: the git repository that
/// contains it, then the nearest folder that exists. The second item of each pair says whether it
/// is a repository. The caller checks each with [`why_not_openable`] and takes the first that
/// passes. Empty when nothing is known about the path.
pub fn folder_candidates(path: &Path) -> Vec<(PathBuf, bool)> {
    let real = paths::resolve(path);
    let mut existing = real.clone();
    while !existing.is_dir() {
        if !existing.pop() {
            return Vec::new();
        }
    }
    let mut out = Vec::new();
    let mut dir = existing.clone();
    loop {
        if std::fs::symlink_metadata(dir.join(".git")).is_ok() {
            out.push((dir.clone(), true));
            break;
        }
        if !dir.pop() {
            break;
        }
    }
    if !out.iter().any(|(d, _)| *d == existing) {
        out.push((existing, false));
    }
    out
}

/// Directories looked through, and how deep, before the search gives up.
const SEARCH_DIRS: usize = 2000;
const SEARCH_DEPTH: usize = 8;

/// Why a folder may not be opened although it is no checkout itself: a repository lies below it,
/// and the hooks of that repository would become writable. A folder that has a `.git` of its own
/// is judged by [`crate::own_git_dirs`] instead and gets `None` here. A search that reaches its
/// limit or cannot read something answers "yes, there may be one": when in doubt, not opened.
/// Reads the disk; for the moment a folder is opened, not for every tool call.
pub fn holds_repository(folder: &Path) -> Option<String> {
    if std::fs::symlink_metadata(folder.join(".git")).is_ok() {
        return None;
    }
    let mut queue = std::collections::VecDeque::from([(folder.to_path_buf(), 0usize)]);
    let mut visited = 0usize;
    while let Some((dir, depth)) = queue.pop_front() {
        visited += 1;
        if visited > SEARCH_DIRS {
            return Some(
                "it holds too many folders to be sure that no repository is among them".into(),
            );
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            return Some(format!(
                "{} could not be searched for repositories",
                dir.display()
            ));
        };
        for entry in entries {
            let Ok(entry) = entry else {
                return Some(format!(
                    "{} could not be searched for repositories",
                    dir.display()
                ));
            };
            if entry.file_name() == ".git" {
                return Some(format!("a repository lies below it: {}", dir.display()));
            }
            match entry.file_type() {
                Ok(t) if t.is_dir() => {
                    if depth + 1 > SEARCH_DEPTH {
                        return Some("it holds folders nested too deeply to be searched".into());
                    }
                    queue.push_back((entry.path(), depth + 1));
                }
                Ok(_) => {}
                Err(_) => return Some("something in it could not be examined".into()),
            }
        }
    }
    None
}
