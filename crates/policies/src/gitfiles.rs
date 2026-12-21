//! Reads what the guardrails need from a repository's files, without running git.
//!
//! Running `git` in a workspace would execute whatever the agent planted there
//! (`core.fsmonitor`, aliases, hooks). Everything here is plain file parsing; anything the
//! parser does not fully understand (includes, continuation lines, unreadable files) yields
//! `None`, and callers treat that as "unsure".

use std::path::{Path, PathBuf};

const MAX_FILE: u64 = 1 << 20;

/// The repository directories for a working directory.
#[derive(Debug, Clone)]
pub struct GitDirs {
    /// `HEAD` lives here (the worktree's own directory for a linked worktree).
    pub git_dir: PathBuf,
    /// `config` lives here (the main repository for a linked worktree).
    pub common_dir: PathBuf,
}

fn read_small(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    if meta.len() > MAX_FILE {
        return None;
    }
    std::fs::read_to_string(path).ok()
}

/// Finds `.git` upwards from `start` and follows a worktree's `gitdir:` file.
pub fn find_git_dirs(start: &Path) -> Option<GitDirs> {
    let mut dir = start.to_path_buf();
    loop {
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

fn parse_config(text: &str, out: &mut Vec<ConfigEntry>) -> Option<()> {
    let mut section = String::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if line.ends_with('\\') {
            return None;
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
            if name == "include" || name == "includeif" {
                return None;
            }
            section = match sub {
                Some(s) => format!("{name}.{s}"),
                None => name,
            };
            if !after.is_empty() && !after.starts_with('#') && !after.starts_with(';') {
                // an entry on the header line
                parse_entry(&section, after, out)?;
            }
            continue;
        }
        if section.is_empty() {
            return None;
        }
        parse_entry(&section, line, out)?;
    }
    Some(())
}

fn parse_entry(section: &str, line: &str, out: &mut Vec<ConfigEntry>) -> Option<()> {
    let (key, value) = match line.split_once('=') {
        Some((k, v)) => (k.trim(), unquote(v.trim())?),
        None => (line.trim(), String::new()),
    };
    if key.is_empty() || !key.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return None;
    }
    out.push((format!("{section}.{}", key.to_ascii_lowercase()), value));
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

/// The effective configuration (system, global, repository, worktree), in order, so the last
/// value of a key wins. `None` when anything cannot be read with certainty.
pub fn git_config(cwd: &Path) -> Option<Vec<ConfigEntry>> {
    let dirs = find_git_dirs(cwd)?;
    // the same environment switches git itself honours (set by Core, never by the agent)
    let mut files: Vec<PathBuf> = Vec::new();
    if std::env::var_os("GIT_CONFIG_NOSYSTEM").is_none() {
        files.push(PathBuf::from("/etc/gitconfig"));
    }
    if let Some(global) = std::env::var_os("GIT_CONFIG_GLOBAL") {
        files.push(PathBuf::from(global));
    } else if let Some(home) = std::env::var_os("HOME") {
        let home = PathBuf::from(home);
        files.push(home.join(".gitconfig"));
        match std::env::var_os("XDG_CONFIG_HOME") {
            Some(x) if !x.is_empty() => files.push(PathBuf::from(x).join("git/config")),
            _ => files.push(home.join(".config/git/config")),
        }
    }
    files.push(dirs.common_dir.join("config"));
    files.push(dirs.git_dir.join("config.worktree"));
    let mut entries = Vec::new();
    for file in files {
        match std::fs::metadata(&file) {
            Ok(_) => parse_config(&read_small(&file)?, &mut entries)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return None,
        }
    }
    Some(entries)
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
