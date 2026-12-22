//! Core's runtime configuration: where things live and which tools to run.

use std::path::PathBuf;
use std::time::Duration;

/// The one switch between agents in tmux (`false`) and agents that `yard run` starts directly in a
/// terminal (`true`, docs/direct-terminal.md). It becomes `true` when every part works together
/// (task T11). `SWITCHYARD_DIRECT_TERMINAL=1` turns it on for one Core, for development.
pub const DIRECT_TERMINAL: bool = false;

#[derive(Debug, Clone)]
pub struct CoreConfig {
    /// Offer launches to `yard run` instead of starting tmux; see [`DIRECT_TERMINAL`].
    pub direct_terminal: bool,
    /// How long after a Core start, or after a run's connection closed, `yard run` may adopt its
    /// run before the agent counts as interrupted.
    pub adopt_window: Duration,
    /// A launch that waited longer than this for a terminal is built again when it is claimed: the
    /// repository's hooks, the policy and the credentials may have changed since.
    pub offer_fresh: Duration,
    pub home: PathBuf,
    /// Database, per-session state and request files.
    pub data_dir: PathBuf,
    pub socket_path: PathBuf,
    /// tmux `-L` server name.
    pub tmux_server: String,
    /// The private tmux server's socket, in a 0700 directory every agent sandbox hides.
    pub tmux_socket: PathBuf,
    /// Absolute path of tmux, or `None` when it cannot be found.
    pub tmux_binary: Option<PathBuf>,
    pub yard_binary: PathBuf,
    pub ssh_binary: PathBuf,
    /// Overrides for the agent executables (tests and unusual installs).
    pub claude_executable: Option<String>,
    pub codex_executable: Option<String>,
    /// Finds the agent CLIs and the `PATH` agents get.
    pub programs: std::sync::Arc<switchyard_runner::programs::ProgramFinder>,
    pub user: String,
    /// Private directory (0700, outside `data_dir`) holding the per-session agent sockets.
    pub agent_socket_dir: PathBuf,
    /// How long `approvals.decide` waits for the agent's prompt to be drawn.
    /// How long a keychain, 1Password or credential-helper call may take.
    pub secret_timeout: std::time::Duration,
    pub prompt_wait: Duration,
    /// How long a spent once-host waits for the agent to be idle at an empty input box before it
    /// is closed anyway (the owner's unsent text is put back after the restart).
    pub close_idle_limit: Duration,
    /// How long an approved-once Codex call may wait for its single retry.
    pub once_retry_ttl: Duration,
    pub monitor_interval: Duration,
    pub usage_interval: Duration,
    /// How often `machine.status` samples the computer; `None` turns sampling off (tests).
    pub machine_interval: Option<Duration>,
    pub updates: crate::engine::updates::UpdateConfig,
}

impl CoreConfig {
    /// Everything from the environment: `SWITCHYARD_SOCKET`, `SWITCHYARD_DATA_DIR`,
    /// `SWITCHYARD_TMUX_SERVER`, `SWITCHYARD_CLAUDE`, `SWITCHYARD_CODEX`, then `$HOME`.
    pub fn from_env() -> Result<Self, String> {
        let home: PathBuf = std::env::var_os("HOME")
            .filter(|h| !h.is_empty())
            .ok_or("HOME is not set")?
            .into();
        let socket_path = crate::paths::socket_path()
            .ok_or("cannot work out the socket path; set SWITCHYARD_SOCKET")?;
        let data_dir = match std::env::var_os("SWITCHYARD_DATA_DIR").filter(|d| !d.is_empty()) {
            Some(d) => PathBuf::from(d),
            None if cfg!(target_os = "macos") => {
                home.join("Library/Application Support/Switchyard")
            }
            None => std::env::var_os("XDG_DATA_HOME")
                .filter(|d| !d.is_empty())
                .map(|d| PathBuf::from(d).join("switchyard"))
                .unwrap_or_else(|| home.join(".local/share/switchyard")),
        };
        let user = std::env::var("USER")
            .or_else(|_| std::env::var("LOGNAME"))
            .unwrap_or_else(|_| "user".into());
        let locate = switchyard_runner::tools::locate;
        let tmux_socket = data_dir.join("tmux").join("server.sock");
        Ok(Self {
            direct_terminal: match std::env::var("SWITCHYARD_DIRECT_TERMINAL").as_deref() {
                Ok("1") => true,
                Ok("0") => false,
                _ => DIRECT_TERMINAL,
            },
            adopt_window: Duration::from_secs(5),
            offer_fresh: Duration::from_secs(30),
            programs: std::sync::Arc::new(switchyard_runner::programs::ProgramFinder::from_env(
                &home,
            )),
            home,
            data_dir,
            socket_path,
            tmux_server: std::env::var("SWITCHYARD_TMUX_SERVER")
                .unwrap_or_else(|_| "switchyard".into()),
            tmux_socket,
            tmux_binary: locate("tmux"),
            yard_binary: locate("yard").unwrap_or_else(|| PathBuf::from("yard")),
            ssh_binary: locate("ssh").unwrap_or_else(|| PathBuf::from("/usr/bin/ssh")),
            claude_executable: std::env::var("SWITCHYARD_CLAUDE")
                .ok()
                .filter(|v| !v.is_empty()),
            codex_executable: std::env::var("SWITCHYARD_CODEX")
                .ok()
                .filter(|v| !v.is_empty()),
            user,
            agent_socket_dir: agent_socket_dir(),
            secret_timeout: std::time::Duration::from_secs(20),
            // Another PreToolUse hook of the owner can delay the dialog by 15 s or more.
            prompt_wait: Duration::from_secs(45),
            close_idle_limit: Duration::from_secs(60),
            once_retry_ttl: Duration::from_secs(600),
            monitor_interval: Duration::from_secs(2),
            usage_interval: Duration::from_secs(60),
            machine_interval: Some(Duration::from_secs(10)),
            updates: crate::engine::updates::UpdateConfig::for_this_system(),
        })
    }

    pub fn db_path(&self) -> PathBuf {
        self.data_dir.join("switchyard.db")
    }

    pub fn requests_dir(&self) -> PathBuf {
        self.data_dir.join("requests")
    }
}

/// `$SWITCHYARD_AGENT_SOCKET_DIR`, else a per-user private runtime directory: `$XDG_RUNTIME_DIR`
/// on Linux, `$TMPDIR` (per-user on macOS), else `/tmp` with the uid in the name. Kept short
/// because unix socket paths are limited to about 104 bytes.
/// `sun_path` holds 104 bytes on macOS and 108 on Linux, the closing NUL included.
const SOCKET_PATH_MAX: usize = 103;
/// `/`, 16 characters and `.sock` (`Engine::agent_socket_path`).
const SOCKET_NAME_LEN: usize = 22;

fn agent_socket_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("SWITCHYARD_AGENT_SOCKET_DIR").filter(|d| !d.is_empty()) {
        return PathBuf::from(d);
    }
    let uid = switchyard_runner::secure_socket::current_uid();
    default_agent_socket_dir(|v| std::env::var_os(v), uid)
}

fn default_agent_socket_dir(env: impl Fn(&str) -> Option<std::ffi::OsString>, uid: u32) -> PathBuf {
    ["XDG_RUNTIME_DIR", "TMPDIR"]
        .iter()
        .filter_map(|v| env(v).filter(|d| !d.is_empty()))
        .map(|d| PathBuf::from(d).join("switchyard-agents"))
        .find(|p| p.is_absolute() && p.as_os_str().len() + SOCKET_NAME_LEN <= SOCKET_PATH_MAX)
        .unwrap_or_else(|| PathBuf::from(format!("/tmp/switchyard-agents-{uid}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agent_sockets_fit_into_a_socket_address() {
        let long = format!("/var/folders/{}/T", "x".repeat(80));
        for (tmp, dir) in [
            (
                "/var/folders/ab/abcdefghijklmnopqrstuvwxyz0123/T/",
                "/var/folders/ab/abcdefghijklmnopqrstuvwxyz0123/T/switchyard-agents",
            ),
            (long.as_str(), "/tmp/switchyard-agents-501"),
        ] {
            let found = default_agent_socket_dir(|v| (v == "TMPDIR").then(|| tmp.into()), 501);
            assert_eq!(found, PathBuf::from(dir));
            assert!(found.as_os_str().len() + SOCKET_NAME_LEN <= SOCKET_PATH_MAX);
        }
    }
}
