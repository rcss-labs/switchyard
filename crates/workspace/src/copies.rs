//! Old copies of the code: what in a worktree or scratch folder exists only there, whether its
//! branch is merged, removing one that holds nothing of its own, and bringing it back. Looking
//! changes nothing, not even an index. What cannot be told counts as a reason to keep.

use crate::git::ignored::NAMES;
use crate::git::{discard_scratch, Git, LONG, QUICK};
use crate::Result;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use switchyard_proto::{CopyKind, MergedState, Reason, ReasonKind};

/// The longest name that is said.
const TEXT: usize = 200;

/// One copy, and what Core knows about it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CopyAsk {
    pub kind: CopyKind,
    /// The repository the worktree belongs to; for a scratch folder, the folder itself.
    pub repo: String,
    pub path: String,
    /// The worktree root or scratch root that Switchyard made it in.
    pub root: String,
    #[serde(default)]
    pub base: Option<String>,
    /// The head of the merged pull request of its branch, when Core follows one.
    #[serde(default)]
    pub pr_head: Option<String>,
    /// Names the owner counts as build output in this project.
    #[serde(default)]
    pub build_names: Vec<String>,
    /// Every agent of this computer that has a folder: which of them are in the copy is told
    /// here, where the folders are.
    #[serde(default)]
    pub agents: Vec<CopyAgent>,
    /// Which list this is asked for: the processes are looked at once for all its copies.
    /// `None` looks again, as before a removal.
    #[serde(default)]
    pub scan: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CopyAgent {
    pub id: String,
    pub path: String,
    /// Not over, or its program may still run.
    pub live: bool,
}

/// An agent whose folder is the copy, or below it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Inside {
    pub id: String,
    /// Its folder is the copy itself.
    pub at_top: bool,
}

/// The size of a folder as far as it was counted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FolderSize {
    pub bytes: u64,
    /// False when the time ran out: it is more than `bytes`.
    pub complete: bool,
}

/// What is allocated on disk below `root`: links are not followed, a file with several names
/// counts once. `None` when it is no folder.
pub fn folder_size(root: &Path, limit: Duration) -> Option<FolderSize> {
    measure(root, limit, device)
}

/// The device something is on; another one in tests.
type Device = fn(&fs::Metadata, &Path) -> u64;

fn device(meta: &fs::Metadata, _path: &Path) -> u64 {
    meta.dev()
}

/// What is mounted there is another disk: it is not counted.
fn measure(root: &Path, limit: Duration, device: Device) -> Option<FolderSize> {
    let deadline = Instant::now() + limit;
    let top = fs::symlink_metadata(root).ok()?;
    if !top.is_dir() {
        return None;
    }
    let mut bytes = top.blocks() * 512;
    let mut linked: HashSet<(u64, u64)> = HashSet::new();
    let mut stack = vec![root.to_path_buf()];
    let mut seen = 0u32;
    while let Some(dir) = stack.pop() {
        if Instant::now() > deadline {
            return Some(FolderSize {
                bytes,
                complete: false,
            });
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            seen += 1;
            if seen & 255 == 0 && Instant::now() > deadline {
                return Some(FolderSize {
                    bytes,
                    complete: false,
                });
            }
            let Ok(meta) = fs::symlink_metadata(entry.path()) else {
                continue;
            };
            if device(&meta, &entry.path()) != device(&top, root) {
                continue;
            }
            if meta.nlink() > 1 && !meta.is_dir() && !linked.insert((meta.dev(), meta.ino())) {
                continue;
            }
            bytes += meta.blocks() * 512;
            if meta.is_dir() {
                stack.push(entry.path());
            }
        }
    }
    Some(FolderSize {
        bytes,
        complete: Instant::now() <= deadline,
    })
}

/// The first folder below `root` on which another disk is mounted; removing `root` would go
/// into it. Links are not followed.
fn mounted_below(root: &Path, device: Device) -> std::io::Result<Option<PathBuf>> {
    let own = device(&fs::symlink_metadata(root)?, root);
    let mut stack = vec![root.to_path_buf()];
    while let Some(folder) = stack.pop() {
        for entry in fs::read_dir(folder)? {
            let path = entry?.path();
            let meta = fs::symlink_metadata(&path)?;
            if device(&meta, &path) != own {
                return Ok(Some(path));
            }
            if meta.is_dir() {
                stack.push(path);
            }
        }
    }
    Ok(None)
}

/// An error when removing `root` would delete what is on another disk.
pub(crate) fn only_one_disk(root: &Path) -> Result<()> {
    match mounted_below(root, device)? {
        None => Ok(()),
        Some(at) => Err(crate::WorkspaceError::Keeps(format!(
            "another disk is mounted in it, at {}",
            at.display()
        ))),
    }
}

/// Runs `work` with the lowest disk priority for this thread.
pub fn with_low_disk_priority<T>(work: impl FnOnce() -> T) -> T {
    disk_priority(true);
    let result = work();
    disk_priority(false);
    result
}

#[cfg(target_os = "macos")]
fn disk_priority(low: bool) {
    extern "C" {
        fn setiopolicy_np(iotype: i32, scope: i32, policy: i32) -> i32;
    }
    // IOPOL_TYPE_DISK, IOPOL_SCOPE_THREAD; IOPOL_THROTTLE or IOPOL_DEFAULT.
    // SAFETY: sets how the system treats this thread's own disk requests.
    unsafe { setiopolicy_np(0, 1, if low { 3 } else { 0 }) };
}

#[cfg(target_os = "linux")]
fn disk_priority(low: bool) {
    // IOPRIO_WHO_PROCESS, this thread; the idle class, or none.
    let class: libc::c_int = if low { 3 << 13 } else { 0 };
    // SAFETY: sets the disk priority of this thread alone.
    unsafe { libc::syscall(libc::SYS_ioprio_set, 1, 0, class) };
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn disk_priority(_low: bool) {}

/// What of one process can keep a copy.
struct Process {
    /// The agents it was started for: each process of one carries the agent's id in its
    /// environment, also one it left behind.
    agents: Vec<String>,
    /// The folder it stands in.
    folder: Option<PathBuf>,
    /// This process, or one that it started (its own git).
    ours: bool,
}

/// The processes of this computer now.
fn processes() -> Vec<Process> {
    let pids = all_processes();
    let parents: HashMap<i32, i32> = pids
        .iter()
        .filter_map(|pid| Some((*pid, parent_of(*pid)?)))
        .collect();
    let own = i32::try_from(std::process::id()).unwrap_or(0);
    let started_here = |mut pid: i32| {
        for _ in 0..64 {
            if pid == own {
                return true;
            }
            match parents.get(&pid) {
                Some(parent) if *parent > 1 => pid = *parent,
                _ => break,
            }
        }
        false
    };
    let mut buffer = vec![0u8; 1024 * 1024];
    pids.iter()
        .map(|&pid| {
            let environment = match pid == own {
                true => &[][..],
                false => environment_of(pid, &mut buffer),
            };
            Process {
                agents: environment
                    .split(|b| *b == 0)
                    .filter_map(|entry| entry.strip_prefix(b"SWITCHYARD_SESSION_ID="))
                    .map(|id| String::from_utf8_lossy(id).into_owned())
                    .collect(),
                folder: folder_of(pid),
                ours: started_here(pid),
            }
        })
        .collect()
}

/// The processes as they were for the list `scan`, looked at once; `None` looks now.
fn scanned(scan: Option<&str>) -> Arc<Vec<Process>> {
    static LAST: Mutex<Option<(String, Arc<Vec<Process>>)>> = Mutex::new(None);
    let Some(scan) = scan else {
        return Arc::new(processes());
    };
    // Held while looking, so that copies asked about together wait for one look.
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    match last.as_ref() {
        Some((of, found)) if of == scan => found.clone(),
        _ => {
            let found = Arc::new(processes());
            *last = Some((scan.to_string(), found.clone()));
            found
        }
    }
}

#[cfg(target_os = "linux")]
fn all_processes() -> Vec<i32> {
    let Ok(entries) = fs::read_dir("/proc") else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|e| e.file_name().to_string_lossy().parse().ok())
        .collect()
}

#[cfg(target_os = "linux")]
fn parent_of(pid: i32) -> Option<i32> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let after = &stat[stat.rfind(')')? + 1..];
    after.split_whitespace().nth(1)?.parse().ok()
}

#[cfg(target_os = "macos")]
fn all_processes() -> Vec<i32> {
    let mut pids = vec![0 as libc::pid_t; 16 * 1024];
    let size = std::mem::size_of_val(&pids[..]) as libc::c_int;
    // SAFETY: the buffer is as long as it is said to be.
    let count = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), size) };
    pids.truncate(usize::try_from(count).unwrap_or(0));
    pids
}

#[cfg(target_os = "macos")]
fn parent_of(pid: i32) -> Option<i32> {
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
    // SAFETY: plain data, filled by the system as far as `size`.
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let answer = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTBSDINFO,
            0,
            std::ptr::addr_of_mut!(info).cast(),
            size,
        )
    };
    (answer == size).then_some(info.pbi_ppid as i32)
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn all_processes() -> Vec<i32> {
    Vec::new()
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn parent_of(_pid: i32) -> Option<i32> {
    None
}

/// The folder a process stands in.
#[cfg(target_os = "linux")]
pub(crate) fn folder_of(pid: i32) -> Option<PathBuf> {
    fs::read_link(format!("/proc/{pid}/cwd")).ok()
}

#[cfg(target_os = "macos")]
pub(crate) fn folder_of(pid: i32) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    let size = std::mem::size_of::<libc::proc_vnodepathinfo>() as libc::c_int;
    // SAFETY: plain data, filled by the system as far as `size`.
    let mut info: libc::proc_vnodepathinfo = unsafe { std::mem::zeroed() };
    let answer = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDVNODEPATHINFO,
            0,
            std::ptr::addr_of_mut!(info).cast(),
            size,
        )
    };
    if answer != size {
        return None;
    }
    let path: Vec<u8> = info
        .pvi_cdir
        .vip_path
        .iter()
        .flatten()
        .map(|c| *c as u8)
        .take_while(|c| *c != 0)
        .collect();
    Some(PathBuf::from(std::ffi::OsStr::from_bytes(&path)))
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(crate) fn folder_of(_pid: i32) -> Option<PathBuf> {
    None
}

/// The environment of a process, empty when the system hides it.
#[cfg(target_os = "linux")]
pub(crate) fn environment_of(pid: i32, buffer: &mut Vec<u8>) -> &[u8] {
    *buffer = fs::read(format!("/proc/{pid}/environ")).unwrap_or_default();
    buffer
}

#[cfg(target_os = "macos")]
pub(crate) fn environment_of(pid: i32, buffer: &mut Vec<u8>) -> &[u8] {
    let mut name = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
    let mut length = buffer.len();
    // SAFETY: `length` says how much of the buffer may be written, and nothing is set.
    let answer = unsafe {
        libc::sysctl(
            name.as_mut_ptr(),
            name.len() as libc::c_uint,
            buffer.as_mut_ptr().cast(),
            &mut length,
            std::ptr::null_mut(),
            0,
        )
    };
    match answer {
        0 => &buffer[..length.min(buffer.len())],
        _ => &[],
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(crate) fn environment_of(_pid: i32, _buffer: &mut Vec<u8>) -> &[u8] {
    &[]
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CopyFacts {
    pub branch: Option<String>,
    pub head: Option<String>,
    pub merged: MergedState,
    pub merged_at: Option<chrono::DateTime<chrono::Utc>>,
    /// Why it is kept; empty when nothing exists only here.
    pub only_here: Vec<Reason>,
    #[serde(default)]
    pub inside: Vec<Inside>,
}

impl CopyFacts {
    /// Merged or empty, with nothing that exists only here.
    pub fn removable(&self) -> bool {
        self.only_here.is_empty() && matches!(self.merged, MergedState::Merged | MergedState::Empty)
    }
}

/// What was removed, for "Bring back".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Removed {
    pub branch: Option<String>,
    pub head: Option<String>,
}

/// A reason in words.
pub fn reason_words(reason: &Reason) -> String {
    let count = reason.count.unwrap_or(0);
    let many = |one: &str, more: &str| match count {
        1 => format!("1 {one}"),
        n => format!("{n} {more}"),
    };
    match reason.kind {
        ReasonKind::Agent => match reason.count {
            Some(_) => "a program is working in this folder".into(),
            None => "an agent is working here".into(),
        },
        ReasonKind::Changed => many("file changed", "files changed"),
        ReasonKind::Untracked => many("new file", "new files"),
        ReasonKind::Ignored => format!(
            "{}: {}",
            many("file git ignores", "files git ignores"),
            reason.names.join(", ")
        ),
        ReasonKind::Commits => many("commit only here", "commits only here"),
        ReasonKind::NoBranch => "commits on no branch".into(),
        ReasonKind::InProgress => {
            let what = reason.names.first().map_or("rebase", String::as_str);
            format!("a {what} is not finished")
        }
        ReasonKind::Locked => "locked by you".into(),
        ReasonKind::Submodules => "has submodules".into(),
        ReasonKind::Scratch => "everything here exists only here".into(),
        ReasonKind::Unreadable => "could not be checked".into(),
    }
}

fn reason(kind: ReasonKind) -> Reason {
    Reason {
        kind,
        count: None,
        names: Vec::new(),
    }
}

fn counted(kind: ReasonKind, count: u32, names: &[String]) -> Reason {
    let cut = |name: &String| name.chars().take(TEXT).collect();
    Reason {
        kind,
        count: Some(count),
        names: names.iter().take(NAMES).map(cut).collect(),
    }
}

fn unreadable() -> CopyFacts {
    CopyFacts {
        branch: None,
        head: None,
        merged: MergedState::Unknown,
        merged_at: None,
        only_here: vec![reason(ReasonKind::Unreadable)],
        inside: Vec::new(),
    }
}

/// The folder an agent has, links followed also when it is gone or not yet made. `None`: it
/// cannot be told.
fn resolved(path: &Path) -> Option<PathBuf> {
    let mut rest = Vec::new();
    let mut at = path;
    loop {
        match fs::canonicalize(at) {
            Ok(mut real) => {
                real.extend(rest.iter().rev());
                return Some(real);
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                rest.push(at.file_name()?);
                at = at.parent()?;
            }
            Err(_) => return None,
        }
    }
}

/// Which agents have their folder in the copy, told by the folder itself and not by how it is
/// written; and whether that could not be told of a live one.
fn inside(copy: &Path, agents: &[CopyAgent]) -> (Vec<Inside>, bool) {
    let Ok(top) = fs::metadata(copy) else {
        return (Vec::new(), agents.iter().any(|a| a.live));
    };
    let (mut found, mut unknown) = (Vec::new(), false);
    for agent in agents.iter().filter(|a| !a.path.is_empty()) {
        let Some(real) = resolved(Path::new(&agent.path)) else {
            unknown |= agent.live;
            continue;
        };
        let at = real.ancestors().position(|at| {
            fs::metadata(at).is_ok_and(|m| (m.dev(), m.ino()) == (top.dev(), top.ino()))
        });
        if let Some(at) = at {
            found.push(Inside {
                id: agent.id.clone(),
                at_top: at == 0,
            });
        }
    }
    (found, unknown)
}

/// Whether `path` is a folder below `root`, reached without a link below the root.
fn own_place(root: &Path, path: &Path) -> bool {
    let (Ok(top), Ok(real)) = (fs::canonicalize(root), fs::canonicalize(path)) else {
        return false;
    };
    if real == top || !real.starts_with(&top) {
        return false;
    }
    for at in path.ancestors() {
        if fs::canonicalize(at).is_ok_and(|at| at == top) {
            return true;
        }
        if !fs::symlink_metadata(at).is_ok_and(|m| m.is_dir()) {
            return false;
        }
    }
    false
}

/// A worktree as `git worktree list` names it.
struct Listed {
    path: PathBuf,
    branch: Option<String>,
    locked: bool,
}

impl Git {
    /// The linked worktrees of a repository; the checkout itself is not one.
    fn linked(&self, repo: &Path) -> Result<Vec<Listed>> {
        let args = ["worktree", "list", "--porcelain"];
        let mut zero = args.to_vec();
        zero.push("-z");
        // Git before 2.36 has no `-z`; a path with a line break is then not found, and stays.
        let (text, between) = match self.listing(repo, &zero) {
            Ok(fields) => (fields.join("\0"), '\0'),
            Err(_) => (self.listing(repo, &args)?.concat(), '\n'),
        };
        let mut all: Vec<Listed> = Vec::new();
        for field in text.split(between) {
            if let Some(path) = field.strip_prefix("worktree ") {
                all.push(Listed {
                    path: path.into(),
                    branch: None,
                    locked: false,
                });
            } else if let Some(last) = all.last_mut() {
                if let Some(branch) = field.strip_prefix("branch refs/heads/") {
                    last.branch = Some(branch.to_string());
                } else if field == "locked" || field.starts_with("locked ") {
                    last.locked = true;
                }
            }
        }
        if !all.is_empty() {
            all.remove(0);
        }
        Ok(all)
    }

    /// The worktrees of `repo` that stand directly under `root`.
    pub fn copies_under(&self, repo: &Path, root: &Path) -> Vec<String> {
        let top = fs::canonicalize(root).ok();
        self.linked(repo)
            .unwrap_or_default()
            .into_iter()
            .filter(|w| {
                let parent = w.path.parent().and_then(|p| fs::canonicalize(p).ok());
                parent.is_some() && parent == top && own_place(root, &w.path)
            })
            .map(|w| w.path.to_string_lossy().into_owned())
            .collect()
    }

    /// `None` when this is not a copy: nothing there, outside the root or reached through a
    /// link, or a folder that git does not name as a worktree.
    pub fn copy_facts(&self, ask: &CopyAsk) -> Option<CopyFacts> {
        let path = Path::new(&ask.path);
        match fs::symlink_metadata(path) {
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => return None,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
            Err(_) => return Some(unreadable()),
        }
        if !own_place(Path::new(&ask.root), path) {
            return None;
        }
        let mut facts = match ask.kind {
            CopyKind::Scratch => self.scratch_facts(path),
            CopyKind::Worktree => self.worktree_facts(ask, path),
        }?;
        let (inside, unknown) = inside(path, &ask.agents);
        let in_folder: Vec<String> = inside.iter().map(|i| i.id.clone()).collect();
        let live: HashSet<&str> = ask
            .agents
            .iter()
            .filter(|a| a.live)
            .map(|a| a.id.as_str())
            .collect();
        let running = scanned(ask.scan.as_deref());
        let top = fs::canonicalize(path).ok();
        let below = |p: &Process| {
            let folder = p.folder.as_ref();
            top.as_ref()
                .is_some_and(|top| folder.is_some_and(|at| at.starts_with(top)))
        };
        // A live agent elsewhere may have gone into the copy, or left a process in it.
        let of_agent = running.iter().any(|p| {
            p.agents
                .iter()
                .any(|id| in_folder.contains(id) || live.contains(id.as_str()) && below(p))
        });
        if of_agent {
            facts.only_here.insert(0, reason(ReasonKind::Agent));
        } else if running.iter().any(|p| !p.ours && below(p)) {
            // Also one that hides which agent it is of, as the programs of macOS do.
            let mut found = reason(ReasonKind::Agent);
            found.count = Some(1);
            facts.only_here.insert(0, found);
        }
        if unknown {
            facts.only_here.push(reason(ReasonKind::Unreadable));
        }
        facts.inside = inside;
        Some(facts)
    }

    fn scratch_facts(&self, path: &Path) -> Option<CopyFacts> {
        if !fs::symlink_metadata(path.join(".git")).is_ok_and(|m| m.is_dir()) {
            return None;
        }
        let looked = || -> Result<bool> {
            // Commits of any branch, of the stash, and those only the reflog still has.
            let commits = self.run(path, &["rev-list", "--all", "--reflog", "--max-count=1"])?;
            let staged = self.listing(path, &["ls-files", "-s", "-z"])?;
            let mut files = false;
            for entry in fs::read_dir(path)? {
                let name = entry?.file_name();
                files |= name != ".git" && name != ".switchyard";
            }
            Ok(!commits.is_empty() || !staged.is_empty() || files)
        };
        Some(match looked() {
            Err(_) => unreadable(),
            Ok(anything) => CopyFacts {
                branch: None,
                head: None,
                merged: match anything {
                    true => MergedState::Unknown,
                    false => MergedState::Empty,
                },
                merged_at: None,
                inside: Vec::new(),
                only_here: anything
                    .then(|| reason(ReasonKind::Scratch))
                    .into_iter()
                    .collect(),
            },
        })
    }

    fn worktree_facts(&self, ask: &CopyAsk, path: &Path) -> Option<CopyFacts> {
        let repo = Path::new(&ask.repo);
        // Without its repository nothing can be said; only a worktree has a `.git` file.
        let lost = || path.join(".git").is_file().then(unreadable);
        if !repo.is_dir() {
            return lost();
        }
        let real = fs::canonicalize(path).ok()?;
        let Ok(linked) = self.linked(repo) else {
            return lost();
        };
        let listed = linked
            .into_iter()
            .find(|w| fs::canonicalize(&w.path).is_ok_and(|p| p == real))?;
        Some(
            self.look_at(ask, path, &listed)
                .unwrap_or_else(|_| unreadable()),
        )
    }

    fn look_at(&self, ask: &CopyAsk, path: &Path, listed: &Listed) -> Result<CopyFacts> {
        let head = self.run(path, &["rev-parse", "--verify", "HEAD"])?;
        let mut only_here = self.changes(path)?;
        let ignored = self.ignored_work(path, &ask.build_names)?;
        if ignored.files > 0 {
            only_here.push(counted(ReasonKind::Ignored, ignored.files, &ignored.names));
        }

        let repo = Path::new(&ask.repo);
        let pr_head = ask
            .pr_head
            .as_deref()
            .filter(|sha| self.commit_of(path, sha).is_some());
        let base = ask
            .base
            .as_deref()
            .map(|base| crate::branch::plain_base(base).to_string())
            .or_else(|| self.base_of(repo).map(|b| b.name));
        let local = base
            .as_ref()
            .map(|b| format!("refs/heads/{b}"))
            .filter(|rev| self.commit_of(path, rev).is_some());
        let remote = base
            .as_ref()
            .map(|b| format!("refs/remotes/origin/{b}"))
            .filter(|rev| self.commit_of(path, rev).is_some());

        let mut count = vec!["rev-list", "--count", "HEAD", "--not"];
        if !self.run(path, &["remote"])?.is_empty() {
            count.push("--remotes");
        } else {
            // With no remote there is nowhere else: what the base branch has stays in the
            // repository.
            count.extend(local.as_deref());
        }
        count.extend(pr_head);
        let commits: u32 = self.run(path, &count)?.parse().unwrap_or(u32::MAX);
        if commits > 0 {
            only_here.push(counted(ReasonKind::Commits, commits, &[]));
        }

        let stray = self.stray_commits(path)?;
        if stray.files > 0 {
            only_here.push(counted(ReasonKind::NoBranch, stray.files, &stray.names));
        }

        let git_dir = PathBuf::from(self.run(path, &["rev-parse", "--absolute-git-dir"])?);
        let open = [
            ("rebase-merge", "rebase"),
            ("rebase-apply", "rebase"),
            ("MERGE_HEAD", "merge"),
            ("CHERRY_PICK_HEAD", "cherry-pick"),
            ("REVERT_HEAD", "revert"),
            ("BISECT_LOG", "bisect"),
        ];
        for (file, what) in open {
            if git_dir.join(file).try_exists()? {
                let mut found = reason(ReasonKind::InProgress);
                found.names = vec![what.to_string()];
                only_here.push(found);
                break;
            }
        }
        if listed.locked {
            only_here.push(reason(ReasonKind::Locked));
        }
        let gitlinks = self.listing(path, &["ls-files", "-s", "-z"])?;
        if path.join(".gitmodules").try_exists()?
            || gitlinks.iter().any(|l| l.starts_with("160000 "))
        {
            only_here.push(reason(ReasonKind::Submodules));
        }

        let contained = |rev: &str| -> Result<bool> {
            let args = ["merge-base", "--is-ancestor", "HEAD", rev];
            Ok(self.output(path, &args, &[1], QUICK)?.code == 0)
        };
        // Whether the branch ever got a commit of its own, as its log tells it.
        let untouched = match &listed.branch {
            Some(branch) => {
                let of = format!("refs/heads/{branch}");
                let log = self.run(path, &["log", "-g", "--format=%gs", &of, "--"])?;
                !log.is_empty() && log.lines().all(|l| l.starts_with("branch: "))
            }
            None => false,
        };
        let by_request = ask.pr_head.as_deref() == Some(head.as_str());
        let on_remote_base = match &remote {
            Some(rev) => contained(rev)?,
            None => false,
        };
        let merged = if by_request {
            MergedState::Merged
        } else if untouched
            && (on_remote_base || local.as_deref().map(contained).transpose()? == Some(true))
        {
            MergedState::Empty
        } else if on_remote_base {
            MergedState::Merged
        } else if base.is_some() {
            MergedState::NotMerged
        } else {
            MergedState::Unknown
        };
        let merged_at = match &remote {
            Some(rev) if merged == MergedState::Merged && on_remote_base => {
                let range = format!("HEAD..{rev}");
                let args = [
                    "log",
                    "--ancestry-path",
                    "--reverse",
                    "--format=%cI",
                    &range,
                ];
                let mut when = self.run(path, &args)?;
                if when.is_empty() {
                    when = self.run(path, &["log", "-1", "--format=%cI", "HEAD"])?;
                }
                when.lines().next().and_then(|line| line.parse().ok())
            }
            _ => None,
        };
        Ok(CopyFacts {
            branch: listed.branch.clone(),
            head: Some(head),
            merged,
            merged_at,
            only_here,
            inside: Vec::new(),
        })
    }

    /// How many files are changed and how many are new, as [`Self::changes`] finds them.
    pub(crate) fn change_counts(&self, path: &Path) -> Result<(u32, u32)> {
        let found = self.changes(path)?;
        let of = |kind| {
            let reason = found.iter().find(|r| r.kind == kind);
            reason.and_then(|r| r.count).unwrap_or(0)
        };
        Ok((of(ReasonKind::Changed), of(ReasonKind::Untracked)))
    }

    /// Changed and new files, those that `git status` was told to pass over included. No index
    /// is written.
    fn changes(&self, path: &Path) -> Result<Vec<Reason>> {
        let args = [
            "--no-optional-locks",
            "status",
            "--porcelain=v2",
            "-z",
            "--untracked-files=all",
            "--ignore-submodules=none",
        ];
        let (mut changed, mut new) = (Vec::new(), Vec::new());
        let mut entries = self.listing(path, &args)?.into_iter();
        while let Some(entry) = entries.next() {
            // Where the name starts differs with the kind of the entry.
            let fields = match entry.chars().next() {
                Some('?') => {
                    new.extend(entry.get(2..).map(str::to_string));
                    continue;
                }
                Some('1') => 9,
                Some('2') => {
                    // The name it had follows.
                    entries.next();
                    10
                }
                Some('u') => 11,
                _ => continue,
            };
            changed.extend(entry.splitn(fields, ' ').last().map(str::to_string));
        }
        changed.extend(self.hidden_changes(path)?.names);
        let found = |kind, names: Vec<String>| {
            let count = u32::try_from(names.len()).unwrap_or(u32::MAX);
            (count > 0).then(|| counted(kind, count, &names))
        };
        Ok(found(ReasonKind::Changed, changed)
            .into_iter()
            .chain(found(ReasonKind::Untracked, new))
            .collect())
    }

    /// Removes the copy if it still is removable; else says why it stays. Nothing is forced
    /// and the branch stays.
    pub fn remove_copy(&self, ask: &CopyAsk) -> std::result::Result<Removed, String> {
        // Looked at again now: a list's look at the processes may be old.
        let now = CopyAsk {
            scan: None,
            ..ask.clone()
        };
        let facts = self
            .copy_facts(&now)
            .ok_or("there is no copy of Switchyard's there")?;
        if !facts.removable() {
            let why: Vec<String> = facts.only_here.iter().map(reason_words).collect();
            return Err(match why.is_empty() {
                true => "not known to be merged".into(),
                false => why.join(", "),
            });
        }
        let path = Path::new(&ask.path);
        only_one_disk(path).map_err(|e| e.to_string())?;
        match ask.kind {
            CopyKind::Scratch => {
                discard_scratch(Path::new(&ask.root), path).map_err(|e| e.to_string())?
            }
            CopyKind::Worktree => {
                // The build output first: cut off, the copy is still a whole worktree.
                self.delete_build_output(path, &ask.build_names)
                    .and_then(|()| {
                        self.remove_clean_worktree(Path::new(&ask.repo), path, &ask.build_names)
                    })
                    .map_err(|e| e.to_string())?;
            }
        }
        Ok(Removed {
            branch: facts.branch,
            head: facts.head,
        })
    }

    /// Makes a removed worktree again at its path, on its branch.
    pub fn restore_copy(
        &self,
        ask: &CopyAsk,
        branch: Option<&str>,
        head: &str,
    ) -> std::result::Result<(), String> {
        let (repo, root, path) = (
            Path::new(&ask.repo),
            Path::new(&ask.root),
            Path::new(&ask.path),
        );
        if fs::symlink_metadata(path).is_ok() {
            return Err(format!("its place is taken: {}", ask.path));
        }
        match branch {
            Some(branch) if self.branch_tip(repo, branch).is_none() => {
                return Err(format!("the branch {branch} is gone"));
            }
            None if self.commit_of(repo, head).is_none() => {
                return Err("its commit is gone".into());
            }
            _ => {}
        }
        let parent = path.parent().ok_or("it has no folder to stand in")?;
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        let inside = fs::canonicalize(root)
            .and_then(|top| fs::canonicalize(parent).map(|parent| parent.starts_with(&top)));
        if !inside.is_ok_and(|inside| inside) {
            return Err("its place is not under the worktree root".into());
        }
        let mut args = vec!["worktree", "add", "--quiet"];
        match branch {
            Some(branch) => args.extend(["--", &ask.path, branch]),
            None => args.extend(["--detach", "--", &ask.path, head]),
        }
        self.output(repo, &args, &[], LONG)
            .map_err(|e| e.to_string())?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;
    use tempfile::TempDir;

    fn run(dir: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(["-c", "protocol.file.allow=always"])
            .args(args)
            .current_dir(dir)
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{args:?}: {said}");
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    fn put(dir: &Path, file: &str, text: &str) {
        let path = dir.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn commit(dir: &Path, file: &str, text: &str) {
        put(dir, file, text);
        run(dir, &["add", "--force", "--", file]);
        run(dir, &["commit", "-q", "-m", file]);
    }

    /// A repository with a remote, and a root for worktrees.
    struct World {
        _tmp: TempDir,
        dir: PathBuf,
        repo: PathBuf,
        root: PathBuf,
    }

    fn world() -> World {
        let tmp = TempDir::new().unwrap();
        let dir = fs::canonicalize(tmp.path()).unwrap();
        run(&dir, &["init", "-q", "--bare", "-b", "main", "remote.git"]);
        let repo = dir.join("repo");
        fs::create_dir(&repo).unwrap();
        run(&repo, &["init", "-q", "-b", "main"]);
        commit(
            &repo,
            ".gitignore",
            ".env\n*.sqlite\ntarget/\nnode_modules/\n.idea/\n",
        );
        commit(&repo, "a.txt", "one\n");
        let remote = dir.join("remote.git");
        run(
            &repo,
            &["remote", "add", "origin", remote.to_str().unwrap()],
        );
        run(&repo, &["push", "-q", "origin", "main"]);
        let root = dir.join("worktrees");
        World {
            _tmp: tmp,
            dir,
            repo,
            root,
        }
    }

    impl World {
        fn copy(&self, branch: &str) -> (PathBuf, CopyAsk) {
            let path = self.root.join(branch);
            fs::create_dir_all(&self.root).unwrap();
            let shown = path.to_str().unwrap();
            run(
                &self.repo,
                &["worktree", "add", "-q", "-b", branch, shown, "main"],
            );
            (path.clone(), self.ask(&path))
        }

        fn ask(&self, path: &Path) -> CopyAsk {
            CopyAsk {
                kind: CopyKind::Worktree,
                repo: self.repo.to_string_lossy().into_owned(),
                path: path.to_string_lossy().into_owned(),
                root: self.root.to_string_lossy().into_owned(),
                base: Some("main".into()),
                pr_head: None,
                build_names: Vec::new(),
                agents: Vec::new(),
                scan: None,
            }
        }

        /// A commit on the copy's branch that is then merged into `main` on the remote.
        fn merged(&self, path: &Path, branch: &str) {
            commit(path, "b.txt", branch);
            run(
                &self.repo,
                &["merge", "-q", "--no-ff", "-m", "merge", branch],
            );
            run(&self.repo, &["push", "-q", "origin", "main"]);
        }
    }

    fn facts(ask: &CopyAsk) -> CopyFacts {
        Git::default().copy_facts(ask).expect("a copy")
    }

    fn reasons(ask: &CopyAsk) -> Vec<(ReasonKind, Option<u32>, Vec<String>)> {
        let found = facts(ask).only_here;
        found
            .into_iter()
            .map(|r| (r.kind, r.count, r.names))
            .collect()
    }

    fn kinds(ask: &CopyAsk) -> Vec<ReasonKind> {
        facts(ask).only_here.iter().map(|r| r.kind).collect()
    }

    fn said(kind: ReasonKind, names: &[&str]) -> (ReasonKind, Option<u32>, Vec<String>) {
        let names: Vec<String> = names.iter().map(|n| n.to_string()).collect();
        (kind, Some(names.len() as u32), names)
    }

    fn remove(ask: &CopyAsk) -> std::result::Result<Removed, String> {
        Git::default().remove_copy(ask)
    }

    #[test]
    fn an_ignored_env_file_keeps_the_copy() {
        let w = world();
        let (path, ask) = w.copy("feat");
        put(&path, ".env", "SECRET=1");
        put(&path, "local.sqlite", "rows");
        assert_eq!(
            reasons(&ask),
            [said(ReasonKind::Ignored, &[".env", "local.sqlite"])]
        );
        let why = remove(&ask).unwrap_err();
        assert!(why.contains(".env"), "{why}");
        assert!(path.join(".env").exists() && path.join("a.txt").exists());
    }

    #[test]
    fn ignored_build_folders_do_not() {
        let w = world();
        let (path, mut ask) = w.copy("feat");
        put(&path, "target/debug/x", "built");
        put(&path, "web/node_modules/p/index.js", "x");
        put(&path, ".idea/workspace.xml", "x");
        assert_eq!(kinds(&ask), [ReasonKind::Ignored]);
        // The owner counts it as build output for this project.
        ask.build_names = vec![".idea".into()];
        assert_eq!(kinds(&ask), []);
        assert_eq!(facts(&ask).merged, MergedState::Empty);
        let gone = remove(&ask).unwrap();
        assert_eq!(gone.branch.as_deref(), Some("feat"));
        assert!(!path.exists());
        // The branch stays, and nothing is left registered.
        assert!(!run(&w.repo, &["branch", "--list", "feat"]).is_empty());
        assert!(!run(&w.repo, &["worktree", "list"]).contains("feat"));
    }

    #[test]
    fn a_tracked_build_folder_is_work() {
        let w = world();
        let (path, ask) = w.copy("feat");
        commit(&path, "build/script.sh", "one");
        run(&path, &["push", "-q", "origin", "feat"]);
        assert_eq!(kinds(&ask), []);
        put(&path, "build/script.sh", "two");
        put(&path, "build/new.sh", "new");
        assert_eq!(
            reasons(&ask),
            [
                said(ReasonKind::Changed, &["build/script.sh"]),
                said(ReasonKind::Untracked, &["build/new.sh"])
            ]
        );
        assert!(remove(&ask).is_err());
        assert_eq!(
            fs::read_to_string(path.join("build/script.sh")).unwrap(),
            "two"
        );
    }

    #[test]
    fn commits_on_no_remote_are_counted() {
        let w = world();
        let (path, ask) = w.copy("feat");
        commit(&path, "b.txt", "1");
        commit(&path, "c.txt", "2");
        assert_eq!(reasons(&ask), [(ReasonKind::Commits, Some(2), Vec::new())]);
        assert_eq!(facts(&ask).merged, MergedState::NotMerged);
        run(&path, &["push", "-q", "origin", "feat"]);
        // On a remote, but not merged: nothing exists only here, and it still stays.
        assert_eq!(kinds(&ask), []);
        assert!(!facts(&ask).removable());
        let why = remove(&ask).unwrap_err();
        assert!(why.contains("not known to be merged"), "{why}");
        run(&w.repo, &["merge", "-q", "--no-ff", "-m", "merge", "feat"]);
        run(&w.repo, &["push", "-q", "origin", "main"]);
        let now = facts(&ask);
        assert_eq!(now.merged, MergedState::Merged);
        assert!(now.merged_at.is_some() && now.removable());
        // An agent may have started from the branch as the remote has it.
        let mut from_remote = w.ask(&path);
        from_remote.base = Some("origin/main".into());
        assert_eq!(facts(&from_remote).merged, MergedState::Merged);
    }

    #[test]
    fn a_squash_merge_is_merged_only_at_its_head_commit() {
        let w = world();
        let (path, mut ask) = w.copy("feat");
        commit(&path, "b.txt", "1");
        ask.pr_head = Some(run(&path, &["rev-parse", "HEAD"]));
        // Squashed on the remote: its own commit is on no remote, and yet it is merged.
        let now = facts(&ask);
        assert_eq!(
            (now.merged, now.only_here.len()),
            (MergedState::Merged, 0),
            "{now:?}"
        );
        commit(&path, "c.txt", "made here afterwards");
        let now = facts(&ask);
        assert_eq!(now.merged, MergedState::NotMerged);
        assert_eq!(reasons(&ask), [(ReasonKind::Commits, Some(1), Vec::new())]);
        assert!(remove(&ask).is_err() && path.exists());
    }

    #[test]
    fn a_detached_head_with_own_commits_is_kept() {
        let w = world();
        let (path, ask) = w.copy("feat");
        run(&path, &["checkout", "-q", "--detach"]);
        commit(&path, "b.txt", "1");
        assert_eq!(kinds(&ask), [ReasonKind::Commits, ReasonKind::NoBranch]);
        assert!(remove(&ask).is_err() && path.exists());
        // Gone elsewhere, only the log still names it, until a branch has it.
        run(&path, &["checkout", "-q", "--detach", "main"]);
        assert_eq!(kinds(&ask), [ReasonKind::NoBranch]);
        run(&path, &["branch", "-q", "saved", "HEAD@{1}"]);
        assert_eq!(kinds(&ask), []);
    }

    #[test]
    fn an_open_rebase_is_kept() {
        let w = world();
        let (path, ask) = w.copy("feat");
        commit(&path, "a.txt", "mine\n");
        commit(&w.repo, "a.txt", "theirs\n");
        run(&w.repo, &["push", "-q", "origin", "main"]);
        let stopped = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(["rebase", "main"])
            .current_dir(&path)
            .output()
            .unwrap();
        assert!(!stopped.status.success());
        assert!(
            kinds(&ask).contains(&ReasonKind::InProgress),
            "{:?}",
            kinds(&ask)
        );
        assert!(remove(&ask).is_err() && path.exists());
        // A bisect leaves a clean tree and is unfinished all the same.
        let (path, ask) = w.copy("other");
        run(&path, &["bisect", "start"]);
        assert_eq!(kinds(&ask), [ReasonKind::InProgress]);
    }

    #[test]
    fn a_folder_that_git_does_not_name_is_not_a_copy() {
        let w = world();
        let (path, ask) = w.copy("feat");
        let plain = w.root.join("notes");
        fs::create_dir_all(&plain).unwrap();
        assert_eq!(Git::default().copy_facts(&w.ask(&plain)), None);
        // Nor the checkout itself, nor anything outside the root.
        let mut own = w.ask(&w.repo);
        own.root = w.dir.to_string_lossy().into_owned();
        assert_eq!(Git::default().copy_facts(&own), None);
        let mut outside = ask.clone();
        outside.root = w.dir.join("elsewhere").to_string_lossy().into_owned();
        assert_eq!(Git::default().copy_facts(&outside), None);
        assert!(remove(&w.ask(&plain)).is_err() && plain.exists());
        assert_eq!(
            Git::default().copies_under(&w.repo, &w.root),
            [path.to_string_lossy().into_owned()]
        );
    }

    #[test]
    fn a_link_out_of_the_root_is_not_followed() {
        let w = world();
        let (path, _) = w.copy("feat");
        // The worktree is moved away and a link stands in its place.
        let away = w.dir.join("away");
        fs::rename(&path, &away).unwrap();
        std::os::unix::fs::symlink(&away, &path).unwrap();
        assert_eq!(Git::default().copy_facts(&w.ask(&path)), None);
        assert!(remove(&w.ask(&path)).is_err());
        assert!(away.join("a.txt").exists());
        // A link inside a copy is removed as a link; what it points to stays.
        let (path, ask) = w.copy("linked");
        let home = w.dir.join("home");
        put(&home, "keep.txt", "mine");
        std::os::unix::fs::symlink(&home, path.join("node_modules")).unwrap();
        fs::write(w.repo.join(".git/info/exclude"), "node_modules\n").unwrap();
        remove(&ask).unwrap();
        assert!(home.join("keep.txt").exists() && !path.exists());
    }

    #[test]
    fn odd_paths_are_taken_as_they_are() {
        let w = world();
        for branch in ["with space", "עברית", "two\nlines"] {
            let path = w.root.join(branch);
            fs::create_dir_all(&w.root).unwrap();
            let shown = path.to_str().unwrap();
            run(
                &w.repo,
                &["worktree", "add", "-q", "--detach", shown, "main"],
            );
            assert_eq!(kinds(&w.ask(&path)), [], "{branch:?}");
            remove(&w.ask(&path)).unwrap();
            assert!(!path.exists(), "{branch:?}");
        }
    }

    #[test]
    fn a_locked_worktree_and_one_with_submodules_are_kept() {
        let w = world();
        let (path, ask) = w.copy("feat");
        run(&w.repo, &["worktree", "lock", path.to_str().unwrap()]);
        assert_eq!(kinds(&ask), [ReasonKind::Locked]);
        let (path, ask) = w.copy("sub");
        let remote = w.dir.join("remote.git");
        run(
            &path,
            &["submodule", "add", "-q", remote.to_str().unwrap(), "lib"],
        );
        run(&path, &["commit", "-q", "-m", "sub"]);
        run(&path, &["push", "-q", "origin", "sub"]);
        assert_eq!(kinds(&ask), [ReasonKind::Submodules]);
        assert!(remove(&ask).is_err() && path.exists());
    }

    #[test]
    fn what_cannot_be_read_stays() {
        let w = world();
        let (path, ask) = w.copy("feat");
        fs::rename(&w.repo, w.dir.join("moved")).unwrap();
        assert_eq!(kinds(&ask), [ReasonKind::Unreadable]);
        assert!(remove(&ask).is_err() && path.join("a.txt").exists());
    }

    /// Every index of the repository and of its worktrees.
    fn indexes(repo: &Path) -> Vec<Vec<u8>> {
        let mut found = vec![fs::read(repo.join(".git/index")).unwrap()];
        if let Ok(entries) = fs::read_dir(repo.join(".git/worktrees")) {
            let mut paths: Vec<PathBuf> = entries.map(|e| e.unwrap().path()).collect();
            paths.sort();
            found.extend(paths.iter().map(|p| fs::read(p.join("index")).unwrap()));
        }
        found
    }

    #[test]
    fn facts_leave_every_index_byte_for_byte() {
        let w = world();
        let (path, ask) = w.copy("feat");
        // Touched files make git want to write the index anew.
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
        for dir in [&path, &w.repo] {
            let file = fs::File::options()
                .write(true)
                .open(dir.join("a.txt"))
                .unwrap();
            file.set_modified(later).unwrap();
        }
        put(&path, "new.txt", "new");
        let before = indexes(&w.repo);
        assert_eq!(kinds(&ask), [ReasonKind::Untracked]);
        Git::default().copies_under(&w.repo, &w.root);
        assert_eq!(indexes(&w.repo), before);
    }

    #[test]
    fn a_scratch_folder_is_empty_or_kept() {
        let tmp = TempDir::new().unwrap();
        let root = fs::canonicalize(tmp.path()).unwrap().join("scratch");
        let git = Git::default();
        let ask = |path: &Path| CopyAsk {
            kind: CopyKind::Scratch,
            repo: path.to_string_lossy().into_owned(),
            path: path.to_string_lossy().into_owned(),
            root: root.to_string_lossy().into_owned(),
            base: None,
            pr_head: None,
            build_names: Vec::new(),
            agents: Vec::new(),
            scan: None,
        };
        let empty = git.init_scratch(&root, "empty").unwrap();
        put(&empty, ".switchyard/brief.md", "x");
        assert_eq!(facts(&ask(&empty)).merged, MergedState::Empty);
        remove(&ask(&empty)).unwrap();
        assert!(!empty.exists());
        // One stash and no files.
        let stashed = git.init_scratch(&root, "stashed").unwrap();
        commit(&stashed, "a", "1");
        put(&stashed, "a", "2");
        run(&stashed, &["stash", "-q"]);
        run(&stashed, &["rm", "-q", "a"]);
        run(&stashed, &["commit", "-q", "-m", "gone"]);
        assert_eq!(kinds(&ask(&stashed)), [ReasonKind::Scratch]);
        let file = git.init_scratch(&root, "file").unwrap();
        put(&file, "notes.txt", "x");
        assert_eq!(kinds(&ask(&file)), [ReasonKind::Scratch]);
        assert!(remove(&ask(&file)).is_err() && file.join("notes.txt").exists());
        // A folder under the root that is no repository of its own is none of ours.
        fs::create_dir_all(root.join("plain")).unwrap();
        assert_eq!(git.copy_facts(&ask(&root.join("plain"))), None);
    }

    #[test]
    fn a_removed_worktree_is_brought_back() {
        let w = world();
        let (path, ask) = w.copy("feat");
        w.merged(&path, "feat");
        let gone = remove(&ask).unwrap();
        let head = gone.head.unwrap();
        let back = |ask: &CopyAsk| Git::default().restore_copy(ask, Some("feat"), &head);
        // Something else stands there now.
        put(&path, "mine.txt", "x");
        let why = back(&ask).unwrap_err();
        assert!(why.contains("taken"), "{why}");
        fs::remove_dir_all(&path).unwrap();
        back(&ask).unwrap();
        assert_eq!(fs::read_to_string(path.join("b.txt")).unwrap(), "feat");
        assert_eq!(run(&path, &["branch", "--show-current"]), "feat");
        remove(&ask).unwrap();
        run(&w.repo, &["branch", "-q", "-D", "feat"]);
        let why = back(&ask).unwrap_err();
        assert!(why.contains("branch feat is gone"), "{why}");
        assert!(!path.exists());
    }

    /// Stands for an agent's process: it only waits.
    #[test]
    #[ignore = "started by the test below"]
    fn helper_waits() {
        std::thread::sleep(std::time::Duration::from_secs(60));
    }

    #[test]
    fn an_agent_process_that_still_runs_keeps_the_copy() {
        let w = world();
        let (path, mut ask) = w.copy("feat");
        let id = format!("copy-test-{}", std::process::id());
        ask.agents = vec![CopyAgent {
            id: id.clone(),
            path: path.to_string_lossy().into_owned(),
            live: true,
        }];
        assert_eq!(kinds(&ask), []);
        let mut agent = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "copies::tests::helper_waits", "--ignored"])
            .env("SWITCHYARD_SESSION_ID", &id)
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(500));
        let seen = kinds(&ask);
        let removed = remove(&ask);
        agent.kill().unwrap();
        agent.wait().unwrap();
        assert_eq!(seen, [ReasonKind::Agent]);
        assert!(removed.is_err() && path.exists());
        assert_eq!(kinds(&ask), []);
    }

    #[test]
    fn a_size_is_what_is_on_disk_and_stops_at_its_time() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path().join("copy");
        put(&dir, "a/big", &"x".repeat(300_000));
        let outside = tmp.path().join("outside");
        put(&outside, "huge", &"x".repeat(2_000_000));
        std::os::unix::fs::symlink(&outside, dir.join("link")).unwrap();
        let limit = std::time::Duration::from_secs(30);
        let size = with_low_disk_priority(|| folder_size(&dir, limit)).unwrap();
        assert!(
            size.complete && (300_000..1_000_000).contains(&size.bytes),
            "{size:?}"
        );
        let cut = folder_size(&dir, std::time::Duration::ZERO).unwrap();
        assert!(!cut.complete && cut.bytes < size.bytes, "{cut:?}");
        assert_eq!(folder_size(&dir.join("link"), limit), None);
    }

    #[test]
    fn a_commit_that_only_the_log_of_the_copy_holds_keeps_it() {
        let w = world();
        let (path, ask) = w.copy("feat");
        run(&path, &["checkout", "-q", "--detach"]);
        commit(&path, "lost.txt", "work");
        run(&path, &["checkout", "-q", "feat"]);
        assert_eq!(kinds(&ask), [ReasonKind::NoBranch]);
        assert!(facts(&ask).only_here[0].names[0].contains("lost.txt"));
        assert!(remove(&ask).is_err() && path.exists());
    }

    /// Also one whose environment the system hides, as a shell of macOS.
    #[test]
    fn any_process_that_stands_in_a_copy_keeps_it() {
        let w = world();
        let (path, ask) = w.copy("feat");
        // Left behind by its parent, as a server that an agent started.
        let out = Command::new("/bin/sh")
            .args(["-c", "sleep 60 >/dev/null 2>&1 & echo $!"])
            .current_dir(&path)
            .output()
            .unwrap();
        let pid: i32 = String::from_utf8_lossy(&out.stdout).trim().parse().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(200));
        let found = facts(&ask).only_here;
        let removed = remove(&ask);
        // SAFETY: the process that was started above.
        unsafe { libc::kill(pid, libc::SIGKILL) };
        let why: Vec<String> = found.iter().map(reason_words).collect();
        assert_eq!(why, ["a program is working in this folder"]);
        assert!(removed.is_err() && path.exists());
    }

    /// Git before 2.36 knows no `worktree list -z`.
    #[test]
    fn an_older_git_lists_the_worktrees_too() {
        use std::os::unix::fs::PermissionsExt;
        let w = world();
        let (path, ask) = w.copy("feat");
        run(
            &w.repo,
            &[
                "worktree",
                "lock",
                "--reason",
                "mine",
                path.to_str().unwrap(),
            ],
        );
        let real = Command::new("/bin/sh")
            .args(["-c", "command -v git"])
            .output()
            .unwrap();
        let real = String::from_utf8_lossy(&real.stdout).trim().to_string();
        let old = w.dir.join("old");
        put(
            &old,
            "git",
            &format!(
                "#!/bin/sh\ncase \"$*\" in *'worktree list'*' -z'*) \
                 echo \"error: unknown switch 'z'\" >&2; exit 129;; esac\nexec {real} \"$@\"\n"
            ),
        );
        fs::set_permissions(old.join("git"), fs::Permissions::from_mode(0o755)).unwrap();
        let path_var = format!("{}:{}", old.display(), std::env::var("PATH").unwrap());
        let git = Git::new([("PATH".to_string(), path_var)].into());
        let found = git.copy_facts(&ask).expect("a copy");
        assert_eq!(found.branch.as_deref(), Some("feat"));
        assert_eq!(found.only_here[0].kind, ReasonKind::Locked);
        assert_eq!(
            git.copies_under(&w.repo, &w.root),
            [path.to_string_lossy().into_owned()]
        );
    }

    /// A folder on another disk, as far as the walk is told.
    fn on_another_disk(meta: &fs::Metadata, path: &Path) -> u64 {
        match path.file_name().is_some_and(|n| n == "mounted") {
            true => meta.dev() + 1,
            false => meta.dev(),
        }
    }

    #[test]
    fn another_mounted_disk_is_neither_measured_nor_removed() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path().join("copy");
        put(&dir, "a", "x");
        put(&dir, "target/mounted/huge", &"x".repeat(2_000_000));
        let size = measure(&dir, Duration::from_secs(30), on_another_disk).unwrap();
        assert!(size.complete && size.bytes < 1_000_000, "{size:?}");
        let at = mounted_below(&dir, on_another_disk).unwrap();
        assert_eq!(at, Some(dir.join("target/mounted")));
        assert_eq!(mounted_below(&dir, |m, _| m.dev()).unwrap(), None);
    }

    #[test]
    fn a_list_looks_at_the_processes_once_and_a_removal_again() {
        let w = world();
        let (path, mut ask) = w.copy("feat");
        ask.scan = Some(format!("list-{}", std::process::id()));
        assert_eq!(kinds(&ask), []);
        let out = Command::new("/bin/sh")
            .args(["-c", "sleep 60 >/dev/null 2>&1 & echo $!"])
            .current_dir(&path)
            .output()
            .unwrap();
        let pid: i32 = String::from_utf8_lossy(&out.stdout).trim().parse().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(200));
        let same_list = kinds(&ask);
        let removed = remove(&ask);
        let next_list = kinds(&CopyAsk {
            scan: Some("another".into()),
            ..ask.clone()
        });
        // SAFETY: the process that was started above.
        unsafe { libc::kill(pid, libc::SIGKILL) };
        assert_eq!(same_list, []);
        assert!(removed.is_err() && path.exists(), "{removed:?}");
        assert_eq!(next_list, [ReasonKind::Agent]);
    }
}
