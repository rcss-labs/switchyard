//! Core's own small files: written whole, for the owner alone, and never lost to a bad read.

use std::io::{ErrorKind, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

fn beside(file: &Path, ending: &str) -> PathBuf {
    let mut name = file.as_os_str().to_owned();
    name.push(ending);
    name.into()
}

/// What the file says. One that cannot be understood is moved aside, so that the next write does
/// not go over what it held.
pub(super) fn read<T: Default + serde::de::DeserializeOwned>(file: &Path) -> T {
    read_or_say(file).0
}

/// [`read`], and why a file that was there is not what it gives.
pub(super) fn read_or_say<T: Default + serde::de::DeserializeOwned>(
    file: &Path,
) -> (T, Option<String>) {
    let problem = match std::fs::read(file) {
        Ok(text) => match serde_json::from_slice(&text) {
            Ok(kept) => return (kept, None),
            Err(e) => e.to_string(),
        },
        Err(e) if e.kind() == ErrorKind::NotFound => return (T::default(), None),
        Err(e) => e.to_string(),
    };
    move_aside(file, &problem);
    (T::default(), Some(problem))
}

/// [`read`] for a file that must not count as empty, or be moved, because it could not be read
/// this once: that is an error, and the file stays where it is.
pub(super) fn try_read<T: Default + serde::de::DeserializeOwned>(
    file: &Path,
) -> std::io::Result<T> {
    let text = match std::fs::read(file) {
        Ok(text) => text,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(T::default()),
        Err(e) => return Err(e),
    };
    Ok(serde_json::from_slice(&text).unwrap_or_else(|e| {
        move_aside(file, &e.to_string());
        T::default()
    }))
}

fn move_aside(file: &Path, problem: &str) {
    // An earlier copy stays as it is.
    let mut aside = beside(file, ".broken");
    let mut n = 1;
    while aside.exists() {
        n += 1;
        aside = beside(file, &format!(".broken.{n}"));
    }
    tracing::warn!("{} is moved aside: {problem}", file.display());
    if let Err(e) = std::fs::rename(file, &aside) {
        tracing::warn!("{} is not moved: {e}", file.display());
    }
}

/// The whole file or none of it: a temporary name, then a rename.
pub(super) fn write(file: &Path, text: &[u8]) -> std::io::Result<()> {
    let new = beside(file, ".new");
    let _ = std::fs::remove_file(&new);
    let mut out = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&new)?;
    out.write_all(text)?;
    out.sync_all()?;
    std::fs::rename(&new, file)?;
    // The rename too is on the disk only once its folder is. Not every filesystem can do that, and
    // the new file is in place either way.
    if let Some(folder) = file.parent() {
        let _ = std::fs::File::open(folder).and_then(|folder| folder.sync_all());
    }
    Ok(())
}
