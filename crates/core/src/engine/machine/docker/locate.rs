//! Where Docker's socket is. Only unix sockets on this computer: never tcp, never ssh.
//!
//! Core is started by launchd or systemd, so its environment is small: besides `DOCKER_HOST`
//! the Docker context of the owner's own files is followed, then the usual places.

use serde::Deserialize;
use std::os::unix::fs::FileTypeExt;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default)]
pub struct Env {
    pub docker_host: Option<String>,
    pub docker_context: Option<String>,
    pub docker_config: Option<PathBuf>,
    pub xdg_runtime_dir: Option<PathBuf>,
    pub home: PathBuf,
    pub uid: u32,
    /// The places every Docker install uses, after the owner's own.
    pub system_sockets: Vec<PathBuf>,
}

impl Env {
    pub fn from_process(home: &Path) -> Self {
        let var = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
        Self {
            docker_host: var("DOCKER_HOST"),
            docker_context: var("DOCKER_CONTEXT"),
            docker_config: var("DOCKER_CONFIG").map(PathBuf::from),
            xdg_runtime_dir: var("XDG_RUNTIME_DIR").map(PathBuf::from),
            home: home.to_path_buf(),
            // SAFETY: getuid has no preconditions.
            uid: unsafe { libc::getuid() },
            system_sockets: vec![PathBuf::from("/var/run/docker.sock")],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Located {
    Socket(PathBuf),
    /// There is a socket, but this account may not reach it.
    NoAccess,
    NotInstalled,
}

/// `unix:///path` is a path; anything else (tcp, ssh, npipe, a relative path) is not ours.
pub fn unix_path(host: &str) -> Option<PathBuf> {
    let path = host.trim().strip_prefix("unix://")?;
    path.starts_with('/').then(|| PathBuf::from(path))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DockerConfig {
    current_context: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ContextMeta {
    #[serde(default)]
    endpoints: ContextEndpoints,
}

#[derive(Deserialize, Default)]
struct ContextEndpoints {
    docker: Option<ContextDocker>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ContextDocker {
    host: Option<String>,
}

fn context_socket(env: &Env) -> Option<PathBuf> {
    let config = env
        .docker_config
        .clone()
        .unwrap_or_else(|| env.home.join(".docker"));
    let name = env.docker_context.clone().or_else(|| {
        let text = std::fs::read_to_string(config.join("config.json")).ok()?;
        serde_json::from_str::<DockerConfig>(&text)
            .ok()?
            .current_context
    })?;
    if name.is_empty() || name == "default" {
        return None;
    }
    // the folder of a context is named after the hash of its name
    let digest = ring::digest::digest(&ring::digest::SHA256, name.as_bytes());
    let hex: String = digest.as_ref().iter().map(|b| format!("{b:02x}")).collect();
    let text =
        std::fs::read_to_string(config.join("contexts/meta").join(hex).join("meta.json")).ok()?;
    let meta: ContextMeta = serde_json::from_str(&text).ok()?;
    unix_path(&meta.endpoints.docker?.host?)
}

/// In the order they are tried.
pub fn candidates(env: &Env) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = Vec::new();
    let mut add = |p: Option<PathBuf>| {
        if let Some(p) = p.filter(|p| !found.contains(p)) {
            found.push(p);
        }
    };
    add(env.docker_host.as_deref().and_then(unix_path));
    add(context_socket(env));
    add(Some(env.home.join(".docker/run/docker.sock")));
    for path in &env.system_sockets {
        add(Some(path.clone()));
    }
    // rootless Docker on Linux
    add(env
        .xdg_runtime_dir
        .as_ref()
        .map(|d| d.join("docker.sock"))
        .or_else(|| Some(PathBuf::from(format!("/run/user/{}/docker.sock", env.uid)))));
    found
}

enum Seen {
    Socket,
    Denied,
    Absent,
}

fn look(path: &Path) -> Seen {
    match std::fs::metadata(path) {
        Ok(m) if m.file_type().is_socket() => Seen::Socket,
        Ok(_) => Seen::Absent,
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => Seen::Denied,
        // a link to a socket that is gone: the engine is installed, but not running
        Err(_) if std::fs::symlink_metadata(path).is_ok() => Seen::Socket,
        Err(_) => Seen::Absent,
    }
}

pub fn locate(env: &Env) -> Located {
    let mut denied = false;
    for path in candidates(env) {
        match look(&path) {
            Seen::Socket => return Located::Socket(path),
            Seen::Denied => denied = true,
            Seen::Absent => {}
        }
    }
    if denied {
        Located::NoAccess
    } else {
        Located::NotInstalled
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;

    struct Rig {
        dir: tempfile::TempDir,
        env: Env,
    }

    fn rig() -> Rig {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        std::fs::create_dir_all(home.join(".docker")).unwrap();
        let env = Env {
            home,
            uid: 4242,
            system_sockets: vec![dir.path().join("var-run-docker.sock")],
            xdg_runtime_dir: Some(dir.path().join("xdg")),
            ..Env::default()
        };
        Rig { dir, env }
    }

    fn socket(path: &Path) -> UnixListener {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        UnixListener::bind(path).unwrap()
    }

    fn context(r: &Rig, name: &str, host: &str) {
        let digest = ring::digest::digest(&ring::digest::SHA256, name.as_bytes());
        let hex: String = digest.as_ref().iter().map(|b| format!("{b:02x}")).collect();
        let meta = r.env.home.join(".docker/contexts/meta").join(hex);
        std::fs::create_dir_all(&meta).unwrap();
        let text = serde_json::json!({"Name": name, "Endpoints": {"docker": {"Host": host}}});
        std::fs::write(meta.join("meta.json"), text.to_string()).unwrap();
        let config =
            serde_json::json!({"currentContext": name, "auths": {"x": {"auth": "c2VjcmV0"}}});
        std::fs::write(r.env.home.join(".docker/config.json"), config.to_string()).unwrap();
    }

    #[test]
    fn only_unix_sockets_are_followed() {
        assert_eq!(unix_path("unix:///a/b.sock"), Some("/a/b.sock".into()));
        for other in [
            "tcp://127.0.0.1:2375",
            "ssh://me@box",
            "npipe:////./pipe/docker",
            "unix://rel.sock",
            "",
        ] {
            assert_eq!(unix_path(other), None, "{other}");
        }
    }

    #[test]
    fn the_owners_own_choice_comes_before_the_usual_places() {
        let mut r = rig();
        r.env.docker_host = Some("unix:///env/docker.sock".into());
        context(&r, "colima", "unix:///ctx/docker.sock");
        let list = candidates(&r.env);
        let home = r.env.home.clone();
        assert_eq!(
            list,
            [
                PathBuf::from("/env/docker.sock"),
                PathBuf::from("/ctx/docker.sock"),
                home.join(".docker/run/docker.sock"),
                r.dir.path().join("var-run-docker.sock"),
                r.dir.path().join("xdg/docker.sock"),
            ]
        );
    }

    #[test]
    fn a_remote_host_or_context_is_never_a_candidate() {
        let mut r = rig();
        r.env.docker_host = Some("tcp://10.0.0.5:2375".into());
        context(&r, "remote", "ssh://me@server");
        assert!(candidates(&r.env)
            .iter()
            .all(|p| p.starts_with("/") && !p.to_string_lossy().contains("10.0.0.5")));
        assert_eq!(candidates(&r.env).len(), 3);
        // the default context is the usual places
        context(&r, "default", "unix:///ignored.sock");
        assert_eq!(candidates(&r.env).len(), 3);
        // DOCKER_CONTEXT beats the file
        r.env.docker_context = Some("remote".into());
        context(&r, "remote", "unix:///other.sock");
        r.env.docker_context = Some("remote".into());
        assert_eq!(candidates(&r.env)[0], PathBuf::from("/other.sock"));
    }

    #[test]
    fn the_first_socket_that_exists_is_used() {
        let r = rig();
        assert_eq!(locate(&r.env), Located::NotInstalled);
        let _system = socket(&r.dir.path().join("var-run-docker.sock"));
        assert_eq!(
            locate(&r.env),
            Located::Socket(r.dir.path().join("var-run-docker.sock"))
        );
        let own = r.env.home.join(".docker/run/docker.sock");
        let _own = socket(&own);
        assert_eq!(locate(&r.env), Located::Socket(own));
    }

    #[test]
    fn a_link_to_a_socket_that_is_gone_means_installed_but_not_running() {
        let r = rig();
        let link = r.dir.path().join("var-run-docker.sock");
        std::os::unix::fs::symlink("/nowhere/docker.sock", &link).unwrap();
        assert_eq!(locate(&r.env), Located::Socket(link));
    }

    #[test]
    fn a_socket_in_a_folder_the_owner_may_not_enter_is_no_access() {
        use std::os::unix::fs::PermissionsExt;
        if unsafe { libc::geteuid() } == 0 {
            return;
        }
        let r = rig();
        let locked = r.dir.path().join("locked");
        std::fs::create_dir(&locked).unwrap();
        let mut env = r.env.clone();
        env.system_sockets = vec![locked.join("docker.sock")];
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o0)).unwrap();
        assert_eq!(locate(&env), Located::NoAccess);
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
}
