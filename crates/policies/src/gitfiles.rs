//! Reads what the guardrails need from a repository's files, without running git.
//!
//! Running `git` in a workspace would execute whatever the agent planted there
//! (`core.fsmonitor`, aliases, hooks). Everything here is plain file parsing; anything the
//! parser does not fully understand (includes, continuation lines, unreadable files) yields
//! `None`, and callers treat that as "unsure".

use std::path::{Path, PathBuf};

const MAX_FILE: u64 = 1 << 20;

/// The repository directories for a working directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitDirs {
    /// `HEAD` lives here (the worktree's own directory for a linked worktree).
    pub git_dir: PathBuf,
    /// `config` lives here (the main repository for a linked worktree).
    pub common_dir: PathBuf,
}

pub(crate) fn read_small(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    if meta.len() > MAX_FILE {
        return None;
    }
    std::fs::read_to_string(path).ok()
}

/// A directory that is itself a git directory (a bare repository, or the inside of `.git`):
/// git treats any directory with `HEAD`, `objects` and `refs` as one.
pub fn is_git_directory(dir: &Path) -> bool {
    dir.join("HEAD").is_file() && dir.join("objects").is_dir() && dir.join("refs").is_dir()
}

/// Finds the repository git itself would use from `start`: going up, a directory with `.git`
/// (a directory, or a worktree's or submodule's `gitdir:` file) or one that is itself a git
/// directory, whichever comes first.
pub fn find_git_dirs(start: &Path) -> Option<GitDirs> {
    let mut dir = start.to_path_buf();
    loop {
        if std::fs::symlink_metadata(dir.join(".git")).is_err() && is_git_directory(&dir) {
            return Some(GitDirs {
                git_dir: dir.clone(),
                common_dir: dir,
            });
        }
        let dot_git = dir.join(".git");
        if let Ok(meta) = std::fs::symlink_metadata(&dot_git) {
            let git_dir = if meta.is_dir() {
                dot_git
            } else if meta.is_file() {
                let text = read_small(&dot_git)?;
                let target = text.trim().strip_prefix("gitdir:")?.trim();
                let target = PathBuf::from(target);
                if target.is_absolute() {
                    target
                } else {
                    dir.join(target)
                }
            } else {
                return None;
            };
            let common_dir = match read_small(&git_dir.join("commondir")) {
                Some(text) => {
                    let p = PathBuf::from(text.trim());
                    if p.is_absolute() {
                        p
                    } else {
                        git_dir.join(p)
                    }
                }
                None => git_dir.clone(),
            };
            return Some(GitDirs {
                git_dir,
                common_dir,
            });
        }
        if !dir.pop() {
            return None;
        }
    }
}

/// The branch `HEAD` points to; `None` for a detached HEAD or an unreadable repository.
pub fn current_branch(cwd: &Path) -> Option<String> {
    let dirs = find_git_dirs(cwd)?;
    let head = read_small(&dirs.git_dir.join("HEAD"))?;
    let name = head.trim().strip_prefix("ref:")?.trim();
    let name = name.strip_prefix("refs/heads/")?;
    (!name.is_empty()).then(|| name.to_string())
}

/// One configuration entry: `section.name` or `section.subsection.name`, with the section and
/// the name lowercased and the subsection kept as written.
pub type ConfigEntry = (String, String);

/// Where a file came from decides how much of it can be trusted: the owner's own files
/// (system, global, XDG) cannot be written by an agent, the repository's can.
#[derive(Clone, Copy)]
struct Source<'a> {
    dir: &'a Path,
    /// The owner's file: includes are followed.
    owner: bool,
    depth: u32,
}

fn parse_config(text: &str, out: &mut Vec<ConfigEntry>, src: Source) -> Option<()> {
    // a backslash at the end of a line continues it
    let text = text.replace("\\\r\n", "").replace("\\\n", "");
    let mut section = String::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some(rest) = line.strip_prefix('[') {
            let close = rest.find(']')?;
            let header = &rest[..close];
            let after = rest[close + 1..].trim();
            let (name, sub) = match header.split_once(char::is_whitespace) {
                Some((n, s)) => {
                    let s = s.trim();
                    let s = s.strip_prefix('"')?.strip_suffix('"')?;
                    (n.to_ascii_lowercase(), Some(s.replace("\\\"", "\"")))
                }
                None => match header.split_once('.') {
                    Some((n, s)) => (n.to_ascii_lowercase(), Some(s.to_string())),
                    None => (header.to_ascii_lowercase(), None),
                },
            };
            if (name == "include" || name == "includeif") && !src.owner {
                // the repository's own file must not pull in another one
                return None;
            }
            section = match sub {
                Some(s) => format!("{name}.{s}"),
                None => name,
            };
            if !after.is_empty() && !after.starts_with('#') && !after.starts_with(';') {
                parse_entry(&section, after, out, src)?;
            }
            continue;
        }
        if section.is_empty() {
            return None;
        }
        parse_entry(&section, line, out, src)?;
    }
    Some(())
}

/// Follows an include of the owner's file. A condition (`includeIf`) is not evaluated: the
/// file counts as included, which can only add rules, never hide one.
fn follow_include(path_value: &str, out: &mut Vec<ConfigEntry>, src: Source) -> Option<()> {
    if src.depth >= 10 {
        return None;
    }
    let path = match path_value.strip_prefix("~/") {
        Some(rest) => PathBuf::from(std::env::var_os("HOME")?).join(rest),
        None => {
            let p = PathBuf::from(path_value);
            if p.is_absolute() {
                p
            } else {
                src.dir.join(p)
            }
        }
    };
    match std::fs::metadata(&path) {
        Ok(_) => {
            let text = read_small(&path)?;
            let dir = path.parent().unwrap_or(Path::new("/")).to_path_buf();
            parse_config(
                &text,
                out,
                Source {
                    dir: &dir,
                    owner: true,
                    depth: src.depth + 1,
                },
            )
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(()),
        Err(_) => None,
    }
}

fn parse_entry(section: &str, line: &str, out: &mut Vec<ConfigEntry>, src: Source) -> Option<()> {
    let (key, value) = match line.split_once('=') {
        Some((k, v)) => (k.trim(), unquote(v.trim())?),
        None => (line.trim(), String::new()),
    };
    if key.is_empty() || !key.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return None;
    }
    let key = key.to_ascii_lowercase();
    if src.owner && key == "path" && (section == "include" || section.starts_with("includeif.")) {
        return follow_include(&value, out, src);
    }
    out.push((format!("{section}.{key}"), value));
    Some(())
}

/// Removes quotes and an unquoted trailing comment.
fn unquote(value: &str) -> Option<String> {
    let mut out = String::new();
    let mut quoted = false;
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => quoted = !quoted,
            '\\' => match chars.next()? {
                'n' => out.push('\n'),
                't' => out.push('\t'),
                'b' => out.push('\u{8}'),
                '\\' => out.push('\\'),
                '"' => out.push('"'),
                _ => return None,
            },
            '#' | ';' if !quoted => break,
            c => out.push(c),
        }
    }
    if quoted {
        return None;
    }
    Some(out.trim_end().to_string())
}

/// The effective configuration in order (the last value of a key wins), with a marker for
/// where the repository's own, agent-writable files begin.
pub struct GitConfig {
    entries: Vec<ConfigEntry>,
    local_from: usize,
}

impl std::ops::Deref for GitConfig {
    type Target = [ConfigEntry];
    fn deref(&self) -> &[ConfigEntry] {
        &self.entries
    }
}

impl GitConfig {
    /// Entries from the repository's config files only. These can redirect pushes and an
    /// agent could have written them; the owner's files cannot be.
    pub fn local(&self) -> &[ConfigEntry] {
        &self.entries[self.local_from..]
    }
}

/// `None` when anything cannot be read with certainty.
pub fn git_config(cwd: &Path) -> Option<GitConfig> {
    let dirs = find_git_dirs(cwd)?;
    // the same environment switches git itself honours (set by Core, never by the agent)
    let mut owner_files: Vec<PathBuf> = Vec::new();
    if std::env::var_os("GIT_CONFIG_NOSYSTEM").is_none() {
        owner_files.push(PathBuf::from("/etc/gitconfig"));
    }
    if let Some(global) = std::env::var_os("GIT_CONFIG_GLOBAL") {
        owner_files.push(PathBuf::from(global));
    } else if let Some(home) = std::env::var_os("HOME") {
        let home = PathBuf::from(home);
        owner_files.push(home.join(".gitconfig"));
        match std::env::var_os("XDG_CONFIG_HOME") {
            Some(x) if !x.is_empty() => owner_files.push(PathBuf::from(x).join("git/config")),
            _ => owner_files.push(home.join(".config/git/config")),
        }
    }
    let local_files = [
        dirs.common_dir.join("config"),
        dirs.git_dir.join("config.worktree"),
    ];
    let mut entries = Vec::new();
    let mut local_from = 0;
    for (owner, files) in [(true, &owner_files[..]), (false, &local_files[..])] {
        if !owner {
            local_from = entries.len();
        }
        for file in files {
            match std::fs::metadata(file) {
                Ok(_) => {
                    let dir = file.parent().unwrap_or(Path::new("/"));
                    let src = Source {
                        dir,
                        owner,
                        depth: 0,
                    };
                    parse_config(&read_small(file)?, &mut entries, src)?;
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(_) => return None,
            }
        }
    }
    Some(GitConfig {
        entries,
        local_from,
    })
}

/// `core.worktree` of a git directory: how a submodule's names the folder it belongs to.
pub(crate) fn configured_work_tree(git_dir: &Path) -> Option<PathBuf> {
    let mut entries = Vec::new();
    let src = Source {
        dir: git_dir,
        owner: false,
        depth: 0,
    };
    parse_config(&read_small(&git_dir.join("config"))?, &mut entries, src)?;
    config_value(&entries, "core.worktree").map(|w| git_dir.join(w))
}

/// The last value of a key.
pub fn config_value<'a>(config: &'a [ConfigEntry], key: &str) -> Option<&'a str> {
    config
        .iter()
        .rev()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, v)| v.as_str())
}

/// The shared `.git` directory of the repository around `workspace`.
pub fn common_dir(workspace: &Path) -> Option<PathBuf> {
    let dirs = find_git_dirs(workspace)?;
    let dir = std::fs::canonicalize(&dirs.common_dir).unwrap_or(dirs.common_dir);
    dir.is_absolute().then_some(dir)
}
