//! Finding helper programs: next to our own executable first (the .pkg and .deb put tools like
//! `tmux` beside the binaries), then absolute entries of PATH. Never the current directory.

use std::path::{Path, PathBuf};

pub fn locate(name: &str) -> Option<PathBuf> {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    locate_in(
        name,
        exe_dir.as_deref(),
        std::env::var_os("PATH").as_deref(),
    )
}

pub fn locate_in(
    name: &str,
    exe_dir: Option<&Path>,
    path_var: Option<&std::ffi::OsStr>,
) -> Option<PathBuf> {
    let is_runnable = |p: &Path| {
        use std::os::unix::fs::PermissionsExt;
        p.metadata()
            .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
    };
    let beside = exe_dir.map(|d| d.join(name));
    let from_path = path_var
        .into_iter()
        .flat_map(std::env::split_paths)
        .filter(|d| d.is_absolute())
        .map(|d| d.join(name));
    beside.into_iter().chain(from_path).find(|p| is_runnable(p))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn tool(dir: &Path, name: &str) -> PathBuf {
        let p = dir.join(name);
        std::fs::write(&p, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p
    }

    #[test]
    fn a_sibling_of_the_executable_beats_path_and_relative_path_entries_are_ignored() {
        let beside = tempfile::tempdir().unwrap();
        let on_path = tempfile::tempdir().unwrap();
        let sibling = tool(beside.path(), "tmux");
        let other = tool(on_path.path(), "tmux");
        let path = std::env::join_paths([Path::new("relative/bin"), on_path.path()]).unwrap();
        assert_eq!(
            locate_in("tmux", Some(beside.path()), Some(&path)),
            Some(sibling)
        );
        assert_eq!(locate_in("tmux", None, Some(&path)), Some(other));
        assert_eq!(locate_in("nope", Some(beside.path()), Some(&path)), None);
    }
}
