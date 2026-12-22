use std::path::PathBuf;

/// `$SWITCHYARD_SOCKET`, else the platform default from `docs/api.md`.
pub fn socket_path() -> Option<PathBuf> {
    socket_path_from(|k| std::env::var_os(k))
}

pub fn socket_path_from(env: impl Fn(&str) -> Option<std::ffi::OsString>) -> Option<PathBuf> {
    if let Some(p) = env("SWITCHYARD_SOCKET").filter(|p| !p.is_empty()) {
        return Some(p.into());
    }
    if cfg!(target_os = "macos") {
        let home = PathBuf::from(env("HOME")?);
        Some(home.join("Library/Application Support/Switchyard/core.sock"))
    } else {
        Some(PathBuf::from(env("XDG_RUNTIME_DIR")?).join("switchyard.sock"))
    }
}

/// The path with its links resolved, or as it is when that is not possible.
pub fn real(path: &std::path::Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;

    #[test]
    fn env_override_wins() {
        let got =
            socket_path_from(|k| (k == "SWITCHYARD_SOCKET").then(|| OsString::from("/tmp/x.sock")));
        assert_eq!(got, Some(PathBuf::from("/tmp/x.sock")));
    }

    #[test]
    fn platform_default_needs_its_base_directory() {
        assert_eq!(socket_path_from(|_| None), None);
    }
}
