//! Reading and writing git references without running git.
//!
//! Core must never let git load a repository's configuration (the agent can
//! write it), so refs are resolved and updated here, from the files, by us.
//! Only the files-based ref backend is supported; reftable is refused.

use crate::safeio::Dir;
use crate::{Result, WorkspaceError};
use std::io::Write;
use std::path::Path;

fn refused(path: &Path, why: &str) -> WorkspaceError {
    WorkspaceError::Refused(path.to_path_buf(), why.to_string())
}

pub fn is_object_id(text: &str) -> bool {
    matches!(text.len(), 40 | 64) && text.bytes().all(|b| b.is_ascii_hexdigit())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Head {
    /// `ref: refs/heads/x`, possibly not born yet.
    Branch(String),
    Detached(String),
}

fn read_small(path: &Path) -> Result<Option<String>> {
    Ok(crate::safeio::read_file(path, 4096)?.map(|b| String::from_utf8_lossy(&b).into_owned()))
}

pub fn read_head(git_dir: &Path) -> Result<Head> {
    let text = read_small(&git_dir.join("HEAD"))?.ok_or_else(|| refused(git_dir, "no HEAD"))?;
    let text = text.trim();
    if let Some(target) = text.strip_prefix("ref:") {
        let target = target.trim();
        check_ref_name(target)?;
        Ok(Head::Branch(target.to_string()))
    } else if is_object_id(text) {
        Ok(Head::Detached(text.to_string()))
    } else {
        Err(refused(git_dir, "unreadable HEAD"))
    }
}

/// Refuses reftable repositories and names that could escape the refs directory.
pub fn check_ref_name(name: &str) -> Result<()> {
    let ok = name.starts_with("refs/")
        && !name.ends_with('/')
        && !name.ends_with(".lock")
        && !name.contains("..")
        && !name.contains("//")
        && name
            .split('/')
            .all(|c| !c.is_empty() && c != "." && !c.starts_with('.'))
        && name
            .chars()
            .all(|c| !c.is_control() && !" ~^:?*[\\".contains(c));
    if ok {
        Ok(())
    } else {
        Err(WorkspaceError::Invalid {
            what: "ref name",
            reason: name.to_string(),
        })
    }
}

fn reject_reftable(common_dir: &Path) -> Result<()> {
    if common_dir.join("reftable").exists() {
        return Err(refused(common_dir, "reftable ref storage is not supported"));
    }
    Ok(())
}

fn packed(common_dir: &Path, name: &str) -> Result<Option<String>> {
    let path = common_dir.join("packed-refs");
    let Some(bytes) = crate::safeio::read_file(&path, 64 * 1024 * 1024)? else {
        return Ok(None);
    };
    for line in String::from_utf8_lossy(&bytes).lines() {
        if let Some((sha, refname)) = line.split_once(' ') {
            if refname == name && is_object_id(sha) {
                return Ok(Some(sha.to_string()));
            }
        }
    }
    Ok(None)
}

/// Value of a fully qualified ref, following symbolic refs.
pub fn resolve(common_dir: &Path, name: &str) -> Result<Option<String>> {
    reject_reftable(common_dir)?;
    let mut name = name.to_string();
    for _ in 0..5 {
        check_ref_name(&name)?;
        match read_small(&common_dir.join(&name))? {
            Some(text) => {
                let text = text.trim();
                if let Some(target) = text.strip_prefix("ref:") {
                    name = target.trim().to_string();
                } else if is_object_id(text) {
                    return Ok(Some(text.to_string()));
                } else {
                    return Err(refused(&common_dir.join(&name), "unreadable ref"));
                }
            }
            None => return packed(common_dir, &name),
        }
    }
    Err(refused(common_dir, "symbolic ref loop"))
}

/// Resolves a branch, remote branch, tag, full ref name or full object id.
pub fn resolve_any(common_dir: &Path, name: &str) -> Result<Option<String>> {
    if is_object_id(name) {
        return Ok(Some(name.to_string()));
    }
    let mut candidates = Vec::new();
    if name.starts_with("refs/") {
        candidates.push(name.to_string());
    }
    for prefix in ["refs/heads/", "refs/remotes/", "refs/tags/"] {
        candidates.push(format!("{prefix}{name}"));
    }
    for candidate in candidates {
        if check_ref_name(&candidate).is_err() {
            continue;
        }
        if let Some(sha) = resolve(common_dir, &candidate)? {
            return Ok(Some(sha));
        }
    }
    Ok(None)
}

/// Commit the HEAD of the checkout points at, or `None` for an unborn branch.
pub fn head_commit(git_dir: &Path, common_dir: &Path) -> Result<Option<String>> {
    match read_head(git_dir)? {
        Head::Detached(sha) => Ok(Some(sha)),
        Head::Branch(name) => resolve(common_dir, &name),
    }
}

/// Opens the directory that holds `name`, creating missing directories, never
/// through a symlink.
fn parent_dir(common_dir: &Path, name: &str) -> Result<(Dir, String)> {
    let mut dir = Dir::open(common_dir)?;
    let mut parts: Vec<&str> = name.split('/').collect();
    let leaf = parts.pop().unwrap_or_default().to_string();
    for part in parts {
        dir = dir.sub_or_create(part)?;
    }
    Ok((dir, leaf))
}

/// Creates or updates `name` to `new`. With `expected_old = Some(None)` the ref
/// must not exist; `Some(Some(sha))` must match; `None` skips the check.
/// Uses git's lock-file protocol (`<ref>.lock`, `O_EXCL | O_NOFOLLOW`, rename)
/// through a directory handle, so planted symlinks are never followed.
pub fn write_ref(
    common_dir: &Path,
    name: &str,
    new: &str,
    expected_old: Option<Option<&str>>,
) -> Result<()> {
    reject_reftable(common_dir)?;
    check_ref_name(name)?;
    if !is_object_id(new) {
        return Err(WorkspaceError::Invalid {
            what: "object id",
            reason: new.to_string(),
        });
    }
    let (dir, leaf) = parent_dir(common_dir, name)?;
    let lock = format!("{leaf}.lock");
    let mut file = dir.create_new(&lock)?;
    let outcome = (|| -> Result<()> {
        if let Some(expected) = expected_old {
            let current = resolve(common_dir, name)?;
            if current.as_deref() != expected {
                return Err(refused(
                    &common_dir.join(name),
                    "ref changed concurrently or already exists",
                ));
            }
        }
        writeln!(file, "{new}")?;
        file.sync_all()?;
        dir.rename(&lock, &leaf)
    })();
    if outcome.is_err() {
        let _ = dir.unlink(&lock);
    }
    outcome
}

pub fn delete_loose_ref(common_dir: &Path, name: &str) -> Result<()> {
    check_ref_name(name)?;
    let (dir, leaf) = parent_dir(common_dir, name)?;
    let _ = dir.unlink(&leaf);
    Ok(())
}
