use std::ffi::OsString;
use std::path::PathBuf;

/// Same rule as Core: `$SWITCHYARD_SOCKET`, else the platform default.
pub fn socket_path(explicit: Option<PathBuf>) -> Option<PathBuf> {
    socket_path_from(explicit, |k| std::env::var_os(k))
}

pub fn socket_path_from(
    explicit: Option<PathBuf>,
    env: impl Fn(&str) -> Option<OsString>,
) -> Option<PathBuf> {
    if let Some(p) = explicit {
        return Some(p);
    }
    if let Some(p) = env("SWITCHYARD_SOCKET").filter(|p| !p.is_empty()) {
        return Some(p.into());
    }
    if cfg!(target_os = "macos") {
        Some(PathBuf::from(env("HOME")?).join("Library/Application Support/Switchyard/core.sock"))
    } else {
        Some(PathBuf::from(env("XDG_RUNTIME_DIR")?).join("switchyard.sock"))
    }
}

/// `--session` wins over `$SWITCHYARD_SESSION_ID`; empty values count as absent.
pub fn session_id(flag: Option<String>) -> Option<String> {
    session_id_from(flag, |k| std::env::var(k).ok())
}

pub fn session_id_from(
    flag: Option<String>,
    env: impl Fn(&str) -> Option<String>,
) -> Option<String> {
    flag.filter(|s| !s.is_empty())
        .or_else(|| env("SWITCHYARD_SESSION_ID").filter(|s| !s.is_empty()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flag_beats_environment() {
        let env = |k: &str| (k == "SWITCHYARD_SESSION_ID").then(|| "from-env".to_string());
        assert_eq!(
            session_id_from(Some("flag".into()), env).as_deref(),
            Some("flag")
        );
        assert_eq!(session_id_from(None, env).as_deref(), Some("from-env"));
        assert_eq!(
            session_id_from(Some(String::new()), env).as_deref(),
            Some("from-env")
        );
        assert_eq!(session_id_from(None, |_| None), None);
    }

    #[test]
    fn explicit_socket_wins() {
        let got = socket_path_from(Some("/a".into()), |_| Some("/b".into()));
        assert_eq!(got, Some(PathBuf::from("/a")));
        let got = socket_path_from(None, |k| (k == "SWITCHYARD_SOCKET").then(|| "/b".into()));
        assert_eq!(got, Some(PathBuf::from("/b")));
    }
}
