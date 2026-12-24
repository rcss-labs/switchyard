//! Copies of the owner's files in `.switchyard/attachments/` of an agent's folder, written in
//! parts. Names are plain and nothing here follows a link out of that folder.

use crate::ops::{OpError, OpResult};
use base64::Engine as _;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Component, Path, PathBuf};

/// Makes git pass over the whole folder, in every kind of workspace.
pub const HIDE: &str = ".gitignore";
/// What a file is called while it is written. No copy is given such a name.
pub const PART: &str = ".switchyard-part-";

const ATTACHMENTS: &str = "attachments";

/// `.switchyard/NAME` of a folder.
fn folder_of(folder: &str, name: &str) -> OpResult<PathBuf> {
    let folder = Path::new(folder);
    if !folder.is_absolute() || folder.components().any(|c| c == Component::ParentDir) {
        return Err(OpError("not a folder".into()));
    }
    let state = folder.join(".switchyard");
    let dir = state.join(name);
    for link in [&state, &dir] {
        if std::fs::symlink_metadata(link).is_ok_and(|m| m.is_symlink()) {
            return Err(OpError(format!("{} is a link", link.display())));
        }
    }
    Ok(dir)
}

fn plain(name: &str) -> OpResult<&str> {
    let one = Path::new(name).file_name().and_then(|n| n.to_str()) == Some(name);
    match one && name != HIDE {
        true => Ok(name),
        false => Err(OpError("not a file name".into())),
    }
}

/// The names that are taken.
pub(crate) fn list(folder: &str) -> OpResult<Vec<String>> {
    list_in(folder, ATTACHMENTS)
}

fn list_in(folder: &str, sub: &str) -> OpResult<Vec<String>> {
    match std::fs::read_dir(folder_of(folder, sub)?) {
        Ok(entries) => entries
            .map(|e| Ok(e?.file_name().to_string_lossy().into_owned()))
            .collect(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e.into()),
    }
}

/// One part of a file. It gets its name with the last one, and never replaces another.
pub(crate) fn put(folder: &str, name: &str, offset: u64, data: &str, last: bool) -> OpResult<()> {
    put_in(folder, ATTACHMENTS, name, offset, data, last)
}

pub(crate) fn put_in(
    folder: &str,
    sub: &str,
    name: &str,
    offset: u64,
    data: &str,
    last: bool,
) -> OpResult<()> {
    let dir = folder_of(folder, sub)?;
    let name = plain(name)?;
    let data = base64::engine::general_purpose::STANDARD
        .decode(data)
        .map_err(|e| OpError(e.to_string()))?;
    if !Path::new(folder).is_dir() {
        return Err(OpError(format!("there is no folder {folder}")));
    }
    std::fs::create_dir_all(&dir)?;
    let hide = dir.join(HIDE);
    if !hide.exists() {
        std::fs::write(hide, "*\n")?;
    }
    let part = dir.join(format!("{PART}{name}"));
    let mut open = std::fs::OpenOptions::new();
    if offset == 0 {
        // What a transfer that broke off left.
        let _ = std::fs::remove_file(&part);
        open.write(true).create_new(true).mode(0o600);
    } else {
        open.append(true);
        if std::fs::symlink_metadata(&part).map(|m| (m.is_file(), m.len()))? != (true, offset) {
            return Err(OpError(format!("a part of {name} is missing")));
        }
    }
    open.open(&part)?.write_all(&data)?;
    if last {
        // Fails when the name is taken.
        let named = std::fs::hard_link(&part, dir.join(name));
        std::fs::remove_file(part)?;
        named?;
    }
    Ok(())
}

/// Removes these copies, and the folder when nothing else is in it.
pub(crate) fn remove(folder: &str, names: &[String]) -> OpResult<()> {
    remove_in(folder, ATTACHMENTS, names)
}

pub(crate) fn remove_in(folder: &str, sub: &str, names: &[String]) -> OpResult<()> {
    let dir = folder_of(folder, sub)?;
    for name in names {
        let name = plain(name)?;
        for file in [dir.join(name), dir.join(format!("{PART}{name}"))] {
            match std::fs::remove_file(file) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
                _ => {}
            }
        }
    }
    if list_in(folder, sub)?.iter().all(|n| n == HIDE) && dir.is_dir() {
        let _ = std::fs::remove_file(dir.join(HIDE));
        let _ = std::fs::remove_dir(&dir);
        // Only when empty.
        if let Some(state) = dir.parent() {
            let _ = std::fs::remove_dir(state);
        }
    }
    Ok(())
}
