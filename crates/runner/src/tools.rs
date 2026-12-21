//! Finding helper executables (`tmux`, `yard`, `ssh`, ...). The app bundle ships some of them
//! in `Switchyard.app/Contents/Helpers` next to Core, so the directory of the running
//! executable is searched first, then `$PATH`.

use std::ffi::OsString;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

fn is_executable_file(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// Absolute path of `name`: beside `exe_dir` first, then each `$PATH` entry. Names with a
/// slash are refused so a caller cannot smuggle in a relative path.
pub fn locate_in(
    name: &str,
    exe_dir: Option<&Path>,
    path_var: Option<OsString>,
) -> Option<PathBuf> {
    if name.is_empty() || name.contains('/') {
        return None;
    }
    let mut candidates: Vec<PathBuf> = exe_dir.map(|d| d.join(name)).into_iter().collect();
    if let Some(path) = path_var {
        candidates.extend(
            std::env::split_paths(&path)
                .filter(|d| d.is_absolute())
                .map(|d| d.join(name)),
        );
    }
    candidates.into_iter().find(|c| is_executable_file(c))
}

pub fn locate(name: &str) -> Option<PathBuf> {
    let exe = std::env::current_exe()
        .ok()
        .and_then(|e| std::fs::canonicalize(e).ok());
    locate_in(
        name,
        exe.as_deref().and_then(Path::parent),
        std::env::var_os("PATH"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn tool(dir: &Path, name: &str) -> PathBuf {
        let p = dir.join(name);
        fs::write(&p, "#!/bin/sh\n").unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
        p
    }

    #[test]
    fn the_directory_beside_the_executable_wins_over_path() {
        let helpers = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let beside = tool(helpers.path(), "tmux");
        tool(other.path(), "tmux");
        let got = locate_in("tmux", Some(helpers.path()), Some(other.path().into()));
        assert_eq!(got, Some(beside));
    }

    #[test]
    fn falls_back_to_path_and_skips_non_executables() {
        let helpers = tempfile::tempdir().unwrap();
        let bin = tempfile::tempdir().unwrap();
        fs::write(helpers.path().join("tmux"), "not executable").unwrap();
        let on_path = tool(bin.path(), "tmux");
        let got = locate_in("tmux", Some(helpers.path()), Some(bin.path().into()));
        assert_eq!(got, Some(on_path));
        assert_eq!(
            locate_in("absent", Some(helpers.path()), Some(bin.path().into())),
            None
        );
    }

    #[test]
    fn path_like_names_and_relative_path_entries_are_refused() {
        let bin = tempfile::tempdir().unwrap();
        tool(bin.path(), "tmux");
        assert_eq!(locate_in("../tmux", None, Some(bin.path().into())), None);
        assert_eq!(locate_in("tmux", None, Some(".".into())), None);
    }
}
