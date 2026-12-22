//! What has to be looked at on the computer an agent runs on: its opened folders, the files its
//! sandbox is made from, and what a tool call would touch. Core runs this in-process for its own
//! computer and through the Runner (`runner.exec`) for a host. Core decides; nothing here does.

use crate::codexlook;
use crate::programs::ProgramFinder;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use switchyard_policies::{
    about_folder, classify, claude_settings, codex_config, codex_config_read_only,
    folder_candidates, is_own_place, known_gaps, leads_to, outside_git_record,
    protected_link_targets, visible, writes_only_in_opened, Classified, CodexLaunch, Context,
    GitPlaces, OpenedFolder, SandboxPaths, SandboxPlatform,
};
use switchyard_proto::{AgentKind, HookCheck, PolicyProfile};
use switchyard_workspace::safegit::{is_strictly_inside, same_file};

const OWN_PLACE: &str = "it belongs to Switchyard itself: an agent that can write there could \
                             approve folders without you";

/// An opened folder as Core stored it: its real path when it was opened, and the git directory
/// outside it that belonged to it then (`outside_git_record`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredFolder {
    pub path: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub git: String,
}

/// The opened folders of a session as they are now, and a line for each thing the owner should
/// know about them.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsableFolders {
    pub folders: Vec<PathBuf>,
    pub gaps: Vec<String>,
}

/// Looks at opened folders again: one that became a link elsewhere or vanished is left out.
pub fn usable_folders(stored: &[StoredFolder], own: &[PathBuf]) -> UsableFolders {
    let mut out = UsableFolders::default();
    for StoredFolder { path: stored, git } in stored {
        let path = Path::new(stored);
        let verdict = match std::fs::canonicalize(path) {
            Err(_) => Err("it no longer exists".to_string()),
            Ok(real) if !leads_to(path, &real) => {
                Err(format!("it now leads to {}", real.display()))
            }
            Ok(real) if !real.is_dir() => Err("it is no longer a folder".to_string()),
            Ok(real) if is_own_place(&real, own) => Err(OWN_PLACE.to_string()),
            Ok(real) => Ok(real),
        };
        let real = match verdict {
            Ok(real) => real,
            Err(why) => {
                out.gaps.push(format!(
                    "The folder {stored} was opened for this session but is closed now: {why}."
                ));
                continue;
            }
        };
        out.gaps.push(format!(
            "The agent has full access to {}. It can also change git hooks and settings there, \
             which your own git then runs.",
            visible(stored)
        ));
        let pointer = path.join(".git").is_file();
        let now = outside_git_record(&real);
        if pointer && (now.is_empty() || *git != now) {
            out.gaps.push(format!(
                "The .git file of {stored} leads to a repository outside the folder that does not \
                 name this folder, or not the one it had when you opened it. That repository is \
                 closed to the agent, so commits there fail."
            ));
        }
        out.folders.push(real);
    }
    out
}

/// A folder the owner named or an approval offered, as it is now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckedFolder {
    /// The real path.
    pub path: PathBuf,
    /// The git directory outside it that belongs to it, to be stored with it.
    pub git: String,
    /// False when the path that was asked about leads elsewhere through a link.
    pub is_that_place: bool,
}

/// Resolves a folder. A refusal says why in words.
pub fn check_folder(raw: &str, own: &[PathBuf], home: &Path) -> Result<CheckedFolder, String> {
    let wanted = switchyard_workspace::expand_tilde(raw.trim(), home);
    if raw.trim().is_empty() || !wanted.is_absolute() {
        return Err(format!("{raw}: a folder must be given as an absolute path"));
    }
    let path = std::fs::canonicalize(&wanted)
        .map_err(|_| format!("{raw}: the folder does not exist or cannot be read"))?;
    if !path.is_dir() {
        return Err(format!("{raw}: it is not a folder"));
    }
    if is_own_place(&path, own) {
        return Err(format!("{}: {OWN_PLACE}", path.display()));
    }
    Ok(CheckedFolder {
        git: outside_git_record(&path),
        is_that_place: leads_to(&wanted, &path),
        path,
    })
}

/// The folder an approval for writing one file could open.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FolderToOffer {
    pub path: PathBuf,
    /// For the button: the folder's name, or what the owner calls it.
    pub name: String,
    pub is_repo: bool,
    /// Uncommitted changes, or it could not be told in time.
    pub dirty: bool,
    pub git: String,
    /// Switchyard's own data or sockets lie in it.
    pub holds_own: bool,
    pub about: Option<String>,
}

/// `yard hook check` denies after 5 s without an answer, and then no hook waits for the owner: a
/// huge repository or a slow login shell must not take that long.
const LOOK: std::time::Duration = std::time::Duration::from_secs(2);

/// `work` on a thread of its own; what it says within `LOOK` counts.
fn started<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> impl FnOnce() -> Option<T> {
    let until = std::time::Instant::now() + LOOK;
    let (done, answer) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = done.send(work());
    });
    move || {
        let left = until.saturating_duration_since(std::time::Instant::now());
        answer.recv_timeout(left).ok()
    }
}

pub fn folder_to_offer(
    path: &Path,
    own: &[PathBuf],
    home: &Path,
    programs: Option<Arc<ProgramFinder>>,
) -> Option<FolderToOffer> {
    let (folder, is_repo) = folder_candidates(path)
        .into_iter()
        .find(|(folder, _)| !is_own_place(folder, own))?;
    // Not knowing is not "clean".
    let repo = folder.clone();
    let dirty = is_repo
        .then(|| started(move || switchyard_workspace::git::is_dirty(&repo).unwrap_or(true)));
    // The owner's search path comes from their shell, which can take a while the first time: the
    // sentence about programs then uses what this process knows.
    let search_path = started(move || programs.map(|p| p.path()));
    let holds_own = own.iter().any(|place| overlap(&folder, place));
    let git = outside_git_record(&folder);
    let search_path = search_path()
        .flatten()
        .unwrap_or_else(|| std::env::var("PATH").unwrap_or_default());
    let dirs: Vec<PathBuf> = std::env::split_paths(&search_path).collect();
    // The home folder's own name is the owner's, and `/` has none.
    let real_home = std::fs::canonicalize(home).unwrap_or_else(|_| home.to_path_buf());
    let name = match folder.file_name() {
        None => "whole computer".into(),
        Some(_) if folder == real_home => "home folder".into(),
        Some(name) => visible(&name.to_string_lossy()),
    };
    Some(FolderToOffer {
        name,
        is_repo,
        dirty: dirty.is_some_and(|look| look().unwrap_or(true)),
        git,
        holds_own,
        about: about_folder(&folder, home, &dirs),
        path: folder,
    })
}

/// The two paths are the same place or one holds the other, as the disk sees it.
fn overlap(a: &Path, b: &Path) -> bool {
    same_file(a, b) || is_strictly_inside(a, b) || is_strictly_inside(b, a)
}

/// An agent of this computer and the folders it works in.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentFolders {
    pub name: String,
    pub folders: Vec<String>,
}

/// The names of the `agents` that work in one of `folders`, above or below it.
pub fn agents_in(folders: &[String], agents: Vec<AgentFolders>, home: &Path) -> Vec<String> {
    let place = |raw: &String| switchyard_workspace::expand_tilde(raw, home);
    let folders: Vec<PathBuf> = folders.iter().map(place).collect();
    let mut names: Vec<String> = Vec::new();
    for agent in agents {
        let theirs: Vec<PathBuf> = agent.folders.iter().map(place).collect();
        let shares = folders.iter().any(|f| theirs.iter().any(|t| overlap(t, f)));
        if shares && !names.contains(&agent.name) {
            names.push(agent.name);
        }
    }
    names
}

/// A tool call to classify. Only `check` comes from the agent.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CallToClassify {
    pub check: HookCheck,
    pub workspace: PathBuf,
    pub branch: Option<String>,
    pub profile: PolicyProfile,
    /// The push URL recorded when the workspace was made.
    pub origin_url: Option<String>,
    pub folders: Vec<StoredFolder>,
}

impl CallToClassify {
    /// Without the text a file tool writes: only the place matters, and the text would travel to a
    /// host and back for nothing.
    pub fn without_contents(mut self) -> Self {
        if matches!(
            self.check.tool_name.as_str(),
            "Write" | "Edit" | "MultiEdit" | "NotebookEdit"
        ) {
            if let Some(input) = self.check.tool_input.as_object_mut() {
                input.retain(|key, _| key.ends_with("path"));
            }
        }
        self
    }
}

/// What a tool call needs, as the disk of the agent's computer shows it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClassifiedCall {
    pub items: Vec<Classified>,
    /// Everything the call writes lies, at this moment, in folders the owner opened.
    pub writes_only_in_opened: bool,
}

pub fn classify_call(call: CallToClassify, base: &SandboxPaths, home: &Path) -> ClassifiedCall {
    let mut ctx = Context::new(call.workspace, call.branch, call.profile);
    ctx.origin_url = call.origin_url;
    ctx.protected_links = protected_link_targets(home);
    ctx.opened_folders = usable_folders(&call.folders, &base.own_places).folders;
    ctx.own_places = base.own_places.clone();
    ClassifiedCall {
        items: classify(&call.check, &ctx),
        writes_only_in_opened: !ctx.opened_folders.is_empty()
            && writes_only_in_opened(&call.check, &ctx),
    }
}

/// What Core knows about an agent that is about to start.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SandboxRequest {
    pub agent: AgentKind,
    pub session_id: String,
    pub yard: String,
    pub agent_socket: PathBuf,
    pub workspace: PathBuf,
    /// The rules, with the hosts that were opened for this session.
    pub profile: PolicyProfile,
    pub folders: Vec<StoredFolder>,
    /// Folders the owner's Claude settings open for writing; closed to the agent.
    pub extra_dirs: Vec<PathBuf>,
    pub git_places: GitPlaces,
    /// The setting `sandbox_agents` (Claude).
    pub sandbox: bool,
    /// The plan is not approved yet (Codex).
    pub read_only: bool,
    /// The session names its own model (Codex).
    pub model_is_chosen: bool,
}

/// The files of the agent's sandbox, not written yet.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SandboxFiles {
    /// Claude's settings.
    pub claude: Option<Value>,
    pub codex: Option<CodexLaunch>,
    /// The opened folders that are in it.
    pub folders: Vec<PathBuf>,
    /// What the sandbox does not cover on this computer.
    pub known_gaps: Vec<String>,
    /// What there is to say about the opened folders.
    pub folder_gaps: Vec<String>,
}

/// Codex on Linux puts an empty file where a missing closed place in an opened folder would begin,
/// and that file can stay behind (seen with 0.163.0). On a computer that was never a host this is
/// where the Runner's folder would be, and an agent whose profile closes the sockets in that folder
/// was seen not to start: "Can't mkdir parents", "Not a directory". So the folder is made here, for
/// the owner alone. Where that fails, the opened folder stays closed: the agent works without it.
///
/// Only at `~/.local/state/switchyard-runner` a file is replaced, and only an empty one of this
/// user; no link is followed.
fn make_closed_places(usable: &mut UsableFolders, runner_dirs: &[PathBuf], home: &Path) {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    // SAFETY: geteuid has no preconditions.
    let user = unsafe { libc::geteuid() };
    let default_dir = home.join(".local/state/switchyard-runner");
    let UsableFolders { folders, gaps } = usable;
    for dir in runner_dirs {
        let holds = |folder: &PathBuf| is_own_place(dir, std::slice::from_ref(folder));
        let left_behind = *dir == default_dir
            && std::fs::symlink_metadata(dir)
                .is_ok_and(|m| m.is_file() && m.len() == 0 && m.uid() == user);
        if left_behind {
            let _ = std::fs::remove_file(dir);
        } else if !folders.iter().any(holds) {
            continue;
        }
        let made = std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir);
        let Err(e) = made else { continue };
        folders.retain(|folder| {
            if holds(folder) {
                gaps.push(format!(
                    "The folder {} was opened for this session but is closed now: Switchyard \
                     could not make its own folder {} in it, which has to stay closed ({e}).",
                    folder.display(),
                    dir.display()
                ));
            }
            !holds(folder)
        });
    }
}

/// `base` holds the facts of this computer: its system, sockets and Switchyard's own places.
pub fn sandbox_files(request: SandboxRequest, base: &SandboxPaths, home: &Path) -> SandboxFiles {
    let mut usable = usable_folders(&request.folders, &base.own_places);
    if request.agent == AgentKind::Codex && base.platform == SandboxPlatform::Linux {
        make_closed_places(&mut usable, &base.runner_dirs, home);
    }
    let opened = usable.folders.iter().map(|folder| {
        let recorded = request
            .folders
            .iter()
            .find(|f| Path::new(&f.path) == folder)
            .map_or("", |f| &f.git);
        OpenedFolder::new(folder.clone(), recorded)
    });
    let mut paths = base
        .clone()
        .with_opened_folders(opened.collect())
        .with_protected_links(protected_link_targets(home))
        .with_extra_dirs(request.extra_dirs)
        .with_git_places(request.git_places)
        .with_home(home.to_path_buf());
    paths.agent_socket = request.agent_socket;
    let (yard, id) = (request.yard.as_str(), request.session_id.as_str());
    let (workspace, profile) = (request.workspace.as_path(), &request.profile);
    let (mut claude, mut codex) = (None, None);
    match request.agent {
        AgentKind::Claude => {
            claude = Some(claude_settings(
                yard,
                id,
                workspace,
                profile,
                &paths,
                request.sandbox,
            ));
        }
        AgentKind::Codex => {
            let make = match request.read_only {
                true => codex_config_read_only,
                false => codex_config,
            };
            let mut files = make(yard, id, workspace, profile, home, &paths);
            files.config_toml = codexlook::with_owners_look(
                &files.config_toml,
                &home.join(".codex/config.toml"),
                request.model_is_chosen,
            );
            codex = Some(files);
        }
    }
    SandboxFiles {
        claude,
        codex,
        folders: usable.folders,
        known_gaps: known_gaps(request.agent, paths.platform),
        folder_gaps: usable.gaps,
    }
}

/// The facts of the computer a Runner serves. `run_dir` holds its sockets.
pub fn runner_facts(home: &Path, run_dir: &Path) -> SandboxPaths {
    // Where Core and the Runner keep the private files of the sessions.
    let data = home.join(".local/share/switchyard");
    let mut runner_dirs = vec![run_dir.to_path_buf()];
    runner_dirs.extend(switchyard_policies::runner_dirs());
    runner_dirs.dedup();
    let mut own = vec![data.clone()];
    own.extend(runner_dirs.iter().cloned());
    SandboxPaths::new(data, run_dir.join("control.sock"), PathBuf::new())
        .with_runner_dirs(runner_dirs)
        .with_own_places(own)
        .with_home(home.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn opened(home: &Path) -> UsableFolders {
        UsableFolders {
            folders: vec![home.to_path_buf()],
            gaps: vec![],
        }
    }

    #[test]
    fn the_runners_folder_is_made_in_an_opened_folder_and_nowhere_else() {
        let dir = tempfile::tempdir().unwrap();
        let home = std::fs::canonicalize(dir.path()).unwrap().join("home");
        std::fs::create_dir(&home).unwrap();
        let (inside, outside) = (home.join(".local/state/r"), dir.path().join("elsewhere/r"));
        let mut usable = opened(&home);
        make_closed_places(&mut usable, &[inside.clone(), outside.clone()], &home);
        assert_eq!(usable.folders, [home]);
        assert!(usable.gaps.is_empty());
        let mode = std::fs::metadata(&inside).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
        assert!(!outside.exists());
    }

    #[test]
    fn only_an_empty_file_in_place_of_the_runners_own_folder_is_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let place = home.join(".local/state/switchyard-runner");
        std::fs::create_dir_all(place.parent().unwrap()).unwrap();
        // without an opened folder: also such an agent did not start
        let make = |dir: &PathBuf| {
            let mut none = UsableFolders::default();
            make_closed_places(&mut none, std::slice::from_ref(dir), home);
        };
        make(&place);
        assert!(!place.exists(), "nothing is made without a reason");

        std::fs::write(&place, "not ours").unwrap();
        make(&place);
        assert_eq!(std::fs::read_to_string(&place).unwrap(), "not ours");
        std::fs::remove_file(&place).unwrap();

        let elsewhere = home.join("empty");
        std::fs::write(&elsewhere, "").unwrap();
        make(&elsewhere);
        std::os::unix::fs::symlink(&elsewhere, &place).unwrap();
        make(&place);
        assert!(elsewhere.is_file());
        assert!(std::fs::symlink_metadata(&place).unwrap().is_symlink());
        std::fs::remove_file(&place).unwrap();

        std::fs::write(&place, "").unwrap();
        make(&place);
        let mode = std::fs::metadata(&place).unwrap().permissions().mode();
        assert!(place.is_dir());
        assert_eq!(mode & 0o777, 0o700);
    }

    #[test]
    fn a_folder_stays_closed_and_the_owner_is_told_when_that_is_impossible() {
        let dir = tempfile::tempdir().unwrap();
        let home = std::fs::canonicalize(dir.path()).unwrap();
        std::fs::write(home.join(".local"), "a file").unwrap();
        let mut usable = opened(&home);
        make_closed_places(&mut usable, &[home.join(".local/state/r")], &home);
        assert!(usable.folders.is_empty());
        assert!(
            usable.gaps[0].contains("is closed now"),
            "{:?}",
            usable.gaps
        );
    }

    /// Core gives an immediate yes for this field, so nothing may stand in for it.
    #[test]
    fn an_answer_that_does_not_say_where_a_call_writes_is_no_answer() {
        let whole = serde_json::json!({"items": [], "writes_only_in_opened": true});
        assert!(serde_json::from_value::<ClassifiedCall>(whole).is_ok());
        let without = serde_json::json!({"items": []});
        assert!(serde_json::from_value::<ClassifiedCall>(without).is_err());
    }
}
