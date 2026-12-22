//! `tool_files.*` (docs/api.md, "Files of the AI tools").
//!
//! These files decide which hooks run and what the agents are told, and the agents run as the
//! same user, so every step is defensive:
//!
//! - an id is parsed into fixed names or a name found by listing; a path never comes from a client;
//! - a symlink the owner made is resolved **once** (`canonicalize`), the resolved location must be
//!   a regular file (or folder) of this user, and it is then opened with no symlink followed
//!   (`safeio::Dir`, `O_NOFOLLOW | O_NONBLOCK`) and compared with what the resolution saw;
//! - a save writes a new file with an unpredictable name next to the target, compares the revision
//!   one last time, and renames it into place;
//! - content is never logged and never put into an error message.

use super::*;
use crate::call::ToolFileSaveParams;
use chrono::TimeZone;
use std::fs;
use std::io::{Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::Path;
use switchyard_proto::{AgentKind, ToolFile, ToolFileContent, ToolFileKind};
use switchyard_workspace::safeio::Dir;
use switchyard_workspace::WorkspaceError;

const MAX_BYTES: u64 = 1024 * 1024;
const KEEP_BACKUPS: usize = 10;
const MAX_LISTED_PER_FOLDER: usize = 1000;
const NEW_FILE_MODE: u32 = 0o600;
const NEW_DIR_MODE: u32 = 0o700;

/// Two saves at once (also from different engines in one process) run one after the other.
static SAVE_LOCK: Mutex<()> = Mutex::new(());

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum FileError {
    NotFound,
    Invalid(String),
    Conflict(String),
    Internal(String),
}

fn invalid_text(m: impl Into<String>) -> FileError {
    FileError::Invalid(m.into())
}

pub(crate) struct ToolFiles {
    home: PathBuf,
    backup_root: PathBuf,
}

// ---- ids ----

/// What an id names, built only from checked parts.
#[derive(Debug, Clone)]
struct Target {
    agent: AgentKind,
    kind: ToolFileKind,
    /// `agents`, `commands` or `commands/<namespace>`; empty for the fixed files.
    folders: Vec<String>,
    file: String,
}

impl Target {
    fn tool_dir_name(&self) -> &'static str {
        match self.agent {
            AgentKind::Claude => ".claude",
            AgentKind::Codex => ".codex",
        }
    }
    fn tool_dir_label(&self) -> &'static str {
        match self.agent {
            AgentKind::Claude => "~/.claude",
            AgentKind::Codex => "~/.codex",
        }
    }
    fn is_fixed(&self) -> bool {
        self.folders.is_empty()
    }
    fn id(&self) -> String {
        let tool = match self.agent {
            AgentKind::Claude => "claude",
            AgentKind::Codex => "codex",
        };
        let mut id = tool.to_string();
        for part in self.folders.iter().chain(std::iter::once(&self.file)) {
            id.push('/');
            id.push_str(part);
        }
        id
    }
    fn display_name(&self) -> String {
        if self.is_fixed() {
            return self.file.clone();
        }
        let stem = self.file.strip_suffix(".md").unwrap_or(&self.file);
        match self.folders.get(1) {
            Some(namespace) => format!("{namespace}/{stem}"),
            None => stem.to_string(),
        }
    }
}

/// A single file or folder name: no separators, no dots at the start, no control characters.
fn plain_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 200
        && !name.starts_with('.')
        && !name
            .chars()
            .any(|c| c.is_control() || c == '/' || c == '\\')
}

fn markdown_name(name: &str) -> bool {
    plain_name(name) && name.len() > 3 && name.ends_with(".md")
}

fn parse_id(id: &str) -> Option<Target> {
    let parts: Vec<&str> = id.split('/').collect();
    let fixed = |agent, kind, file: &str| Target {
        agent,
        kind,
        folders: Vec::new(),
        file: file.into(),
    };
    match parts.as_slice() {
        ["claude", "CLAUDE.md"] => Some(fixed(
            AgentKind::Claude,
            ToolFileKind::Instructions,
            "CLAUDE.md",
        )),
        ["claude", "settings.json"] => Some(fixed(
            AgentKind::Claude,
            ToolFileKind::Settings,
            "settings.json",
        )),
        ["codex", "AGENTS.md"] => Some(fixed(
            AgentKind::Codex,
            ToolFileKind::Instructions,
            "AGENTS.md",
        )),
        ["codex", "config.toml"] => Some(fixed(
            AgentKind::Codex,
            ToolFileKind::Settings,
            "config.toml",
        )),
        ["claude", "agents", file] if markdown_name(file) => Some(Target {
            agent: AgentKind::Claude,
            kind: ToolFileKind::Agent,
            folders: vec!["agents".into()],
            file: (*file).into(),
        }),
        ["claude", "commands", file] if markdown_name(file) => Some(Target {
            agent: AgentKind::Claude,
            kind: ToolFileKind::Command,
            folders: vec!["commands".into()],
            file: (*file).into(),
        }),
        ["claude", "commands", namespace, file] if plain_name(namespace) && markdown_name(file) => {
            Some(Target {
                agent: AgentKind::Claude,
                kind: ToolFileKind::Command,
                folders: vec!["commands".into(), (*namespace).into()],
                file: (*file).into(),
            })
        }
        _ => None,
    }
}

// ---- looking at the disk ----

fn euid() -> u32 {
    unsafe { libc::geteuid() }
}

enum Place {
    Missing,
    Problem(String),
    Ready(PathBuf),
}

/// A folder this user owns, reached through a symlink only if `allow_link`.
fn resolve_dir(path: &Path, label: &str, allow_link: bool) -> Place {
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Place::Missing,
        Err(_) => return Place::Problem(format!("{label} cannot be looked at.")),
    };
    let resolved = if meta.file_type().is_symlink() {
        if !allow_link {
            return Place::Problem(format!("{label} is a link, which is not followed here."));
        }
        match fs::canonicalize(path) {
            Ok(target) => target,
            Err(_) => return Place::Problem(format!("{label} is a link that leads nowhere.")),
        }
    } else {
        path.to_path_buf()
    };
    match fs::metadata(&resolved) {
        Ok(m) if m.is_dir() && m.uid() == euid() => Place::Ready(resolved),
        Ok(m) if m.is_dir() => Place::Problem(format!("{label} belongs to another user.")),
        _ => Place::Problem(format!("{label} is not a folder.")),
    }
}

/// Where a file's directory is, and the directory handle to write through.
struct Where {
    dir: Dir,
    name: String,
}

struct Found {
    bytes: Vec<u8>,
    mode: u32,
}

enum State {
    Missing,
    Present(Found),
    Problem(String),
}

struct Inspection {
    state: State,
    /// Where the file really is (the target of a link).
    path: PathBuf,
    size: u64,
    modified: Option<DateTime<Utc>>,
    /// Absent when the directory cannot be opened safely.
    place: Option<Where>,
}

fn utc(secs: i64, nanos: i64) -> Option<DateTime<Utc>> {
    Utc.timestamp_opt(secs, nanos.clamp(0, 999_999_999) as u32)
        .single()
}

fn problem(path: PathBuf, why: impl Into<String>, place: Option<Where>) -> Inspection {
    let (size, modified) = fs::metadata(&path)
        .map(|m| {
            (
                if m.is_file() { m.len() } else { 0 },
                utc(m.mtime(), m.mtime_nsec()),
            )
        })
        .unwrap_or((0, None));
    Inspection {
        state: State::Problem(why.into()),
        path,
        size,
        modified,
        place,
    }
}

fn open_dir(path: &Path) -> Option<Dir> {
    Dir::open(path).ok()
}

/// Looks at `dir_path/name`: follows a link made by the owner once, then opens the resolved
/// file with no link followed and checks the open descriptor.
fn inspect(dir_path: &Path, name: &str, label: &str) -> Inspection {
    let link_path = dir_path.join(name);
    let Some(dir) = open_dir(dir_path) else {
        return problem(link_path, format!("{label} cannot be opened safely."), None);
    };
    let meta = match fs::symlink_metadata(&link_path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Inspection {
                state: State::Missing,
                path: link_path,
                size: 0,
                modified: None,
                place: Some(Where {
                    dir,
                    name: name.into(),
                }),
            };
        }
        Err(_) => return problem(link_path, "It cannot be looked at.", None),
    };

    // (directory, name, what the resolution saw)
    let (target_dir_path, target_name, expected) = if meta.file_type().is_symlink() {
        let Ok(target) = fs::canonicalize(&link_path) else {
            return problem(link_path, "This link leads nowhere.", None);
        };
        let Ok(seen) = fs::metadata(&target) else {
            return problem(target, "This link leads nowhere.", None);
        };
        let (Some(parent), Some(file_name)) = (target.parent(), target.file_name()) else {
            return problem(target, "This link cannot be used.", None);
        };
        let Some(file_name) = file_name.to_str() else {
            return problem(target, "This link cannot be used.", None);
        };
        (
            parent.to_path_buf(),
            file_name.to_string(),
            Some((seen.dev(), seen.ino())),
        )
    } else {
        (dir_path.to_path_buf(), name.to_string(), None)
    };
    let path = target_dir_path.join(&target_name);
    let Some(target_dir) = (if target_dir_path == dir_path {
        Some(dir)
    } else {
        open_dir(&target_dir_path)
    }) else {
        return problem(
            path,
            "The folder holding this file cannot be opened safely.",
            None,
        );
    };
    let place = |dir| Where {
        dir,
        name: target_name.clone(),
    };

    let file = match target_dir.open_regular_for_read(&target_name, MAX_BYTES) {
        Ok(Some(file)) => file,
        Ok(None) => {
            // gone between looking and opening
            let why = if expected.is_some() {
                "This link leads nowhere."
            } else {
                "It changed while it was being read. Try again."
            };
            return problem(path, why, None);
        }
        Err(WorkspaceError::Refused(_, why)) if why.contains("too large") => {
            return problem(
                path,
                "It is larger than 1 MiB, so it is not opened here.",
                Some(place(target_dir)),
            );
        }
        Err(WorkspaceError::Refused(..)) => {
            return problem(
                path,
                "It is not a regular file (a pipe or a device), so it is not opened here.",
                Some(place(target_dir)),
            );
        }
        Err(_) => {
            return problem(path, "It cannot be opened.", Some(place(target_dir)));
        }
    };
    let Ok(opened) = file.metadata() else {
        return problem(path, "It cannot be looked at.", Some(place(target_dir)));
    };
    let size = opened.len();
    let modified = utc(opened.mtime(), opened.mtime_nsec());
    let with = |state| Inspection {
        state,
        path: path.clone(),
        size,
        modified,
        place: None,
    };
    let mut result = if opened.uid() != euid() {
        with(State::Problem(
            "It belongs to another user, so it is not read or changed.".into(),
        ))
    } else if expected.is_some_and(|e| e != (opened.dev(), opened.ino())) {
        with(State::Problem(
            "It changed while it was being read. Try again.".into(),
        ))
    } else {
        let mut bytes = Vec::new();
        let read = file.take(MAX_BYTES + 1).read_to_end(&mut bytes);
        if read.is_err() {
            with(State::Problem("It cannot be read.".into()))
        } else if bytes.len() as u64 > MAX_BYTES {
            with(State::Problem(
                "It is larger than 1 MiB, so it is not opened here.".into(),
            ))
        } else if std::str::from_utf8(&bytes).is_err() {
            with(State::Problem(
                "It is not UTF-8 text, so it is not opened here.".into(),
            ))
        } else {
            with(State::Present(Found {
                bytes,
                mode: opened.permissions().mode() & 0o7777,
            }))
        }
    };
    result.place = Some(place(target_dir));
    result
}

fn revision_of(bytes: &[u8]) -> String {
    let digest = ring::digest::digest(&ring::digest::SHA256, bytes);
    digest.as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

// ---- the set of files ----

impl ToolFiles {
    pub(crate) fn new(home: PathBuf, backup_root: PathBuf) -> Self {
        ToolFiles { home, backup_root }
    }

    fn canonical_home(&self) -> Result<PathBuf, String> {
        fs::canonicalize(&self.home).map_err(|_| "The home folder cannot be found.".to_string())
    }

    /// The folder a target's file lives in.
    fn folder_of(&self, target: &Target) -> Place {
        let home = match self.canonical_home() {
            Ok(h) => h,
            Err(e) => return Place::Problem(e),
        };
        let label = target.tool_dir_label();
        let mut current = match resolve_dir(&home.join(target.tool_dir_name()), label, true) {
            Place::Ready(p) => p,
            other => return other,
        };
        for (depth, folder) in target.folders.iter().enumerate() {
            // `agents` and `commands` may be links; a namespace folder must be a real folder.
            let shown = format!("{label}/{}", target.folders[..=depth].join("/"));
            current = match resolve_dir(&current.join(folder), &shown, depth == 0) {
                Place::Ready(p) => p,
                other => return other,
            };
        }
        Place::Ready(current)
    }

    fn describe(&self, target: &Target) -> (ToolFile, Option<Found>, Option<Where>) {
        let label = target.tool_dir_label();
        let make =
            |path: PathBuf, exists: bool, modified, size, problem: Option<String>| ToolFile {
                id: target.id(),
                agent: target.agent,
                kind: target.kind,
                name: target.display_name(),
                path: path.display().to_string(),
                exists,
                modified_at: modified,
                size,
                problem,
            };
        let unresolved_path = || {
            let base = self
                .canonical_home()
                .unwrap_or_else(|_| self.home.clone())
                .join(target.tool_dir_name());
            let mut p = base;
            for part in target.folders.iter().chain(std::iter::once(&target.file)) {
                p.push(part);
            }
            p
        };
        match self.folder_of(target) {
            Place::Missing => (make(unresolved_path(), false, None, 0, None), None, None),
            Place::Problem(why) => (
                make(unresolved_path(), false, None, 0, Some(why)),
                None,
                None,
            ),
            Place::Ready(dir_path) => {
                let seen = inspect(&dir_path, &target.file, &format!("{label}/{}", target.file));
                match seen.state {
                    State::Missing => (make(seen.path, false, None, 0, None), None, seen.place),
                    State::Present(found) => (
                        make(seen.path, true, seen.modified, seen.size, None),
                        Some(found),
                        seen.place,
                    ),
                    State::Problem(why) => (
                        make(seen.path, true, seen.modified, seen.size, Some(why)),
                        None,
                        seen.place,
                    ),
                }
            }
        }
    }

    /// Names (never paths) of the `.md` files directly inside a folder, sorted.
    fn md_names(dir: &Path, want_dirs: bool) -> Vec<String> {
        let Ok(entries) = fs::read_dir(dir) else {
            return Vec::new();
        };
        let mut names: Vec<String> = entries
            .filter_map(Result::ok)
            .take(MAX_LISTED_PER_FOLDER)
            .filter_map(|e| {
                let name = e.file_name().into_string().ok()?;
                let kind = e.file_type().ok()?;
                let wanted = if want_dirs {
                    kind.is_dir() && plain_name(&name)
                } else {
                    !kind.is_dir() && markdown_name(&name)
                };
                wanted.then_some(name)
            })
            .collect();
        names.sort();
        names
    }

    pub(crate) fn list(&self) -> Vec<ToolFile> {
        let fixed = |agent, kind, file: &str| Target {
            agent,
            kind,
            folders: Vec::new(),
            file: file.into(),
        };
        let mut targets = vec![
            fixed(AgentKind::Claude, ToolFileKind::Instructions, "CLAUDE.md"),
            fixed(AgentKind::Claude, ToolFileKind::Settings, "settings.json"),
        ];
        let folder_target = |kind, folders: Vec<String>, file: String| Target {
            agent: AgentKind::Claude,
            kind,
            folders,
            file,
        };
        let root = Target {
            agent: AgentKind::Claude,
            kind: ToolFileKind::Agent,
            folders: vec!["agents".into()],
            file: String::new(),
        };
        if let Place::Ready(dir) = self.folder_of(&root) {
            for name in Self::md_names(&dir, false) {
                targets.push(folder_target(
                    ToolFileKind::Agent,
                    vec!["agents".into()],
                    name,
                ));
            }
        }
        let root = Target {
            folders: vec!["commands".into()],
            kind: ToolFileKind::Command,
            ..root
        };
        if let Place::Ready(dir) = self.folder_of(&root) {
            for name in Self::md_names(&dir, false) {
                targets.push(folder_target(
                    ToolFileKind::Command,
                    vec!["commands".into()],
                    name,
                ));
            }
            for namespace in Self::md_names(&dir, true) {
                let folders = vec!["commands".to_string(), namespace.clone()];
                let nested = Target {
                    folders: folders.clone(),
                    ..root.clone()
                };
                if let Place::Ready(sub) = self.folder_of(&nested) {
                    for name in Self::md_names(&sub, false) {
                        targets.push(folder_target(ToolFileKind::Command, folders.clone(), name));
                    }
                }
            }
        }
        targets.push(fixed(
            AgentKind::Codex,
            ToolFileKind::Instructions,
            "AGENTS.md",
        ));
        targets.push(fixed(
            AgentKind::Codex,
            ToolFileKind::Settings,
            "config.toml",
        ));
        targets.iter().map(|t| self.describe(t).0).collect()
    }

    fn content_of(file: ToolFile, found: Option<Found>) -> ToolFileContent {
        match found {
            Some(found) => ToolFileContent {
                revision: Some(revision_of(&found.bytes)),
                // validated as UTF-8 when it was read
                content: String::from_utf8(found.bytes).unwrap_or_default(),
                file,
            },
            None => ToolFileContent {
                file,
                content: String::new(),
                revision: None,
            },
        }
    }

    pub(crate) fn read(&self, id: &str) -> Result<ToolFileContent, FileError> {
        let target = parse_id(id).ok_or(FileError::NotFound)?;
        let (file, found, _) = self.describe(&target);
        if let Some(why) = &file.problem {
            return Err(invalid_text(why.clone()));
        }
        if !target.is_fixed() && !file.exists {
            return Err(FileError::NotFound);
        }
        Ok(Self::content_of(file, found))
    }

    // ---- saving ----

    pub(crate) fn save(
        &self,
        id: &str,
        content: &str,
        revision: Option<&str>,
    ) -> Result<ToolFileContent, FileError> {
        let target = parse_id(id).ok_or(FileError::NotFound)?;
        if content.len() as u64 > MAX_BYTES {
            return Err(invalid_text(
                "The text is larger than 1 MiB, so it is not saved.",
            ));
        }
        validate_syntax(&target, content)?;

        let _one_at_a_time = SAVE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let (mut file, mut found, mut place) = self.describe(&target);
        if let Some(why) = &file.problem {
            return Err(invalid_text(why.clone()));
        }
        if !target.is_fixed() && !file.exists {
            return Err(FileError::NotFound);
        }
        let current = found.as_ref().map(|f| revision_of(&f.bytes));
        if current.as_deref() != revision {
            return Err(changed_elsewhere());
        }
        // The tool directory is made only now that nothing else refuses the save, and taken
        // away again if the write fails, so a refused save leaves no empty `~/.claude` behind.
        let made = self.make_tool_dir(&target)?;
        if made {
            (file, found, place) = self.describe(&target);
            if let Some(why) = &file.problem {
                self.remove_made_dir(&target);
                return Err(invalid_text(why.clone()));
            }
        }
        let written = place
            .ok_or_else(|| FileError::Internal("The folder cannot be opened safely.".into()))
            .and_then(|place| {
                if let Some(found) = &found {
                    self.back_up(&target.id(), &found.bytes)?;
                }
                write_in_place(&place, content, found.as_ref().map(|f| f.mode), revision)
            });
        if let Err(e) = written {
            if made {
                self.remove_made_dir(&target);
            }
            return Err(e);
        }
        self.read(id)
    }

    /// `~/.claude` or `~/.codex` themselves are the only folders ever created. True when this
    /// call made it.
    fn make_tool_dir(&self, target: &Target) -> Result<bool, FileError> {
        if !target.is_fixed() {
            return Ok(false);
        }
        let home = self.canonical_home().map_err(FileError::Internal)?;
        let dir = home.join(target.tool_dir_name());
        match fs::symlink_metadata(&dir) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => fs::DirBuilder::new()
                .mode(NEW_DIR_MODE)
                .create(&dir)
                .map(|_| true)
                .map_err(|_| {
                    FileError::Internal(format!(
                        "{} could not be created.",
                        target.tool_dir_label()
                    ))
                }),
            _ => Ok(false),
        }
    }

    /// Takes back a tool directory `make_tool_dir` made; `remove_dir` refuses one with anything in it.
    fn remove_made_dir(&self, target: &Target) {
        if let Ok(home) = self.canonical_home() {
            let _ = fs::remove_dir(home.join(target.tool_dir_name()));
        }
    }

    fn back_up(&self, id: &str, previous: &[u8]) -> Result<(), FileError> {
        let fail = |what: &str| FileError::Internal(format!("{what} The file was not saved."));
        let root = &self.backup_root;
        match fs::symlink_metadata(root) {
            Ok(m) if m.is_dir() && m.uid() == euid() => {}
            Ok(_) => return Err(fail("The backup folder cannot be used.")),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if let Some(parent) = root.parent() {
                    let _ = fs::create_dir_all(parent);
                }
                fs::DirBuilder::new()
                    .mode(NEW_DIR_MODE)
                    .create(root)
                    .map_err(|_| fail("The backup folder could not be created."))?;
            }
            Err(_) => return Err(fail("The backup folder cannot be used.")),
        }
        fs::set_permissions(root, fs::Permissions::from_mode(NEW_DIR_MODE))
            .map_err(|_| fail("The backup folder could not be made private."))?;

        let prefix = backup_prefix(id);
        let nanos = Utc::now().timestamp_nanos_opt().unwrap_or(0).max(0);
        let name = format!(
            "{prefix}.{nanos:020}-{}",
            &uuid::Uuid::new_v4().simple().to_string()[..4]
        );
        let path = root.join(&name);
        let written = (|| -> std::io::Result<()> {
            let mut out = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode_0600()
                .open(&path)?;
            out.write_all(previous)?;
            out.sync_all()
        })();
        if written.is_err() {
            let _ = fs::remove_file(&path);
            return Err(fail("The previous content could not be backed up."));
        }

        let mut mine: Vec<String> = fs::read_dir(root)
            .map(|entries| {
                entries
                    .filter_map(Result::ok)
                    .filter_map(|e| e.file_name().into_string().ok())
                    .filter(|n| is_backup_of(n, &prefix))
                    .collect()
            })
            .unwrap_or_default();
        mine.sort();
        let excess = mine.len().saturating_sub(KEEP_BACKUPS);
        for old in mine.into_iter().take(excess) {
            let _ = fs::remove_file(root.join(old));
        }
        Ok(())
    }
}

trait Mode0600 {
    fn mode_0600(&mut self) -> &mut Self;
}
impl Mode0600 for fs::OpenOptions {
    fn mode_0600(&mut self) -> &mut Self {
        std::os::unix::fs::OpenOptionsExt::mode(self, NEW_FILE_MODE)
    }
}

fn changed_elsewhere() -> FileError {
    FileError::Conflict(
        "The file changed since you opened it. Reload it to see the new version; your edit was not saved."
            .into(),
    )
}

/// Backup names hold the id with `/` and `%` escaped, so two ids never share a prefix.
fn backup_prefix(id: &str) -> String {
    id.replace('%', "%25").replace('/', "%2F")
}

fn is_backup_of(name: &str, prefix: &str) -> bool {
    let Some(rest) = name.strip_prefix(prefix).and_then(|r| r.strip_prefix('.')) else {
        return false;
    };
    rest.len() == 25
        && rest.as_bytes()[20] == b'-'
        && rest[..20].bytes().all(|b| b.is_ascii_digit())
}

/// Checks JSON and TOML before anything is written. The message names the line and never
/// quotes the text (it can hold secrets).
fn validate_syntax(target: &Target, content: &str) -> Result<(), FileError> {
    if target.kind != ToolFileKind::Settings {
        return Ok(());
    }
    let (what, line) = if target.file.ends_with(".json") {
        match serde_json::from_str::<serde_json::Value>(content) {
            Ok(value) if value.is_object() => return Ok(()),
            Ok(_) => {
                return Err(invalid_text(format!(
                    "{} must hold a JSON object ({{ ... }}), not another kind of value. Nothing was saved.",
                    target.file
                )))
            }
            Err(e) => ("JSON", e.line().max(1)),
        }
    } else {
        match toml::from_str::<toml::Table>(content) {
            Ok(_) => return Ok(()),
            Err(e) => {
                let offset = e.span().map(|s| s.start).unwrap_or(0).min(content.len());
                let line = content.as_bytes()[..offset]
                    .iter()
                    .filter(|b| **b == b'\n')
                    .count()
                    + 1;
                ("TOML", line)
            }
        }
    };
    Err(invalid_text(format!(
        "{} is not valid {what}: it fails at line {line}. Nothing was saved.",
        target.file
    )))
}

/// Writes a new file next to the target, checks the revision one last time and renames it into
/// place. A file that did not exist is linked in, which never replaces one that appeared meanwhile.
fn write_in_place(
    place: &Where,
    content: &str,
    mode: Option<u32>,
    revision: Option<&str>,
) -> Result<(), FileError> {
    let unwritable =
        || FileError::Internal("The file could not be written. Nothing was changed.".into());
    let temporary = format!(".switchyard-{}.tmp", uuid::Uuid::new_v4().simple());
    let outcome = (|| -> Result<(), FileError> {
        let mut file = place.dir.create_new(&temporary).map_err(|_| unwritable())?;
        file.set_permissions(fs::Permissions::from_mode(mode.unwrap_or(NEW_FILE_MODE)))
            .map_err(|_| unwritable())?;
        file.write_all(content.as_bytes())
            .map_err(|_| unwritable())?;
        file.sync_all().map_err(|_| unwritable())?;
        drop(file);

        // The last look before the swap.
        let now = match place.dir.read(&place.name, MAX_BYTES) {
            Ok(now) => now,
            Err(_) => return Err(changed_elsewhere()),
        };
        if now.as_deref().map(revision_of).as_deref() != revision {
            return Err(changed_elsewhere());
        }
        match now {
            Some(_) => place
                .dir
                .rename(&temporary, &place.name)
                .map_err(|_| unwritable())?,
            None => place
                .dir
                .link(&temporary, &place.name)
                .map_err(|e| match e {
                    WorkspaceError::DestinationExists(_) => changed_elsewhere(),
                    _ => unwritable(),
                })?,
        }
        // the new name must survive a power cut as well as the content does
        let _ = place.dir.sync();
        Ok(())
    })();
    // after a rename the temporary name is gone; after a link or a failure it must go
    let _ = place.dir.unlink(&temporary);
    outcome
}

// ---- the API ----

fn rpc_error(e: FileError) -> RpcError {
    match e {
        FileError::NotFound => not_found("file"),
        FileError::Invalid(m) => invalid(m),
        FileError::Conflict(m) => conflict(m),
        FileError::Internal(m) => internal(m),
    }
}

impl Engine {
    fn tool_files_store(&self) -> ToolFiles {
        ToolFiles::new(
            self.cfg.home.clone(),
            self.cfg.data_dir.join("tool-files-backup"),
        )
    }

    pub(crate) async fn tool_files_list(&self) -> ApiResult {
        let files = self.tool_files_store();
        let listed = tokio::task::spawn_blocking(move || files.list())
            .await
            .map_err(internal)?;
        to_value(&listed)
    }

    pub(crate) async fn tool_files_read(&self, id: String) -> ApiResult {
        let files = self.tool_files_store();
        let read = tokio::task::spawn_blocking(move || files.read(&id))
            .await
            .map_err(internal)?
            .map_err(rpc_error)?;
        to_value(&read)
    }

    pub(crate) async fn tool_files_save(&self, p: ToolFileSaveParams) -> ApiResult {
        let files = self.tool_files_store();
        let saved = tokio::task::spawn_blocking(move || {
            files.save(&p.id, &p.content, p.revision.as_deref())
        })
        .await
        .map_err(internal)?
        .map_err(rpc_error)?;
        to_value(&saved)
    }
}

#[cfg(test)]
mod tests;
