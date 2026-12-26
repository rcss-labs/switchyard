//! Core's runtime configuration: where things live and which tools to run.

use std::path::PathBuf;
use std::time::Duration;

pub type Sweep =
    fn(
        &str,
        &std::path::Path,
    ) -> Result<Vec<switchyard_proto::sweep::Killed>, switchyard_proto::sweep::SweepError>;

pub fn sweep_session(
    session: &str,
    socket: &std::path::Path,
) -> Result<Vec<switchyard_proto::sweep::Killed>, switchyard_proto::sweep::SweepError> {
    switchyard_proto::sweep::sweep_session(session, &Default::default(), socket)
}

#[derive(Debug, Clone)]
pub struct CoreConfig {
    /// How long after a Core start, or after a run's connection closed, `yard run` may adopt its
    /// run before the agent counts as interrupted.
    pub adopt_window: Duration,
    /// A launch that waited longer than this for a terminal is built again when it is claimed: the
    /// credentials may have changed since.
    pub offer_fresh: Duration,
    /// Seconds that Core's wall clock is ahead. Zero but in tests, which move it instead of
    /// waiting.
    pub clock_ahead: std::sync::Arc<std::sync::atomic::AtomicI64>,
    /// Ends what the earlier runs of a session left behind, given the session and Core's
    /// socket. Another one only in tests: no process there outlives SIGKILL.
    pub sweep: Sweep,
    pub home: PathBuf,
    /// The owner's AWS configuration, which the `aws` command reads too. Read, never written.
    pub aws_config_file: PathBuf,
    /// Database, per-session state and request files.
    pub data_dir: PathBuf,
    pub socket_path: PathBuf,
    pub yard_binary: PathBuf,
    pub ssh_binary: PathBuf,
    /// Overrides for the agent executables (tests and unusual installs).
    pub claude_executable: Option<String>,
    pub codex_executable: Option<String>,
    pub opencode_executable: Option<String>,
    /// Finds the agent CLIs and the `PATH` agents get.
    pub programs: std::sync::Arc<switchyard_runner::programs::ProgramFinder>,
    pub user: String,
    /// Where earlier versions had a socket for each agent, which their agents are known by.
    pub agent_socket_dir: PathBuf,
    /// How long a keychain, 1Password or credential-helper call may take.
    pub secret_timeout: std::time::Duration,
    /// How long one check of a connector's login may take.
    pub connector_check_timeout: Duration,
    pub monitor_interval: Duration,
    /// How often the Yumdrake token that agents get is checked.
    pub yumdrake_check_every: Duration,
    /// A round of AWS checks this often, and no look in between; `Duration::MAX`: no round at
    /// all. `None` but in tests: the rounds then keep their own times.
    pub aws_round_every: Option<Duration>,
    /// How long one old copy is measured before it shows as "more than".
    pub copy_measure_limit: Duration,
    /// How long the removal of a copy on a host is waited for before its outcome counts as
    /// unknown and is looked for again.
    pub copy_remove_limit: Duration,
    /// At most one `session_changed` for a change of progress in this time, for each session.
    pub progress_interval: Duration,
    pub usage_interval: Duration,
    /// Between two tries to bring back a tunnel whose `ssh` ended.
    pub tunnel_retry: Duration,
    /// How long the local port of a tunnel may take to answer before that try is given up.
    pub tunnel_wait: Duration,
    /// How often `machine.status` samples the computer; `None` turns sampling off (tests).
    pub machine_interval: Option<Duration>,
    pub docker: DockerConfig,
    /// How often the servers of agents are counted for their rows; `None` only when asked.
    pub running_interval: Option<Duration>,
    pub updates: crate::engine::updates::UpdateConfig,
}

/// Which Docker Core looks at for `machine.status`, and how often (docs/api.md, "Containers").
#[derive(Debug, Clone)]
pub struct DockerConfig {
    pub socket: DockerSocketChoice,
    /// Between two looks while somebody has the machine screen open.
    pub rhythm: Duration,
    /// How long after the last `machine.status` of the owner Core keeps looking.
    pub linger: Duration,
    /// Between two light looks after that, while containers run (for their history).
    pub idle_every: Duration,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DockerSocketChoice {
    /// `DOCKER_HOST`, the Docker context, then the usual places.
    Discover,
    /// Only this socket (tests).
    Only(PathBuf),
    /// Never look (tests).
    Off,
}

impl DockerConfig {
    pub fn standard() -> Self {
        Self {
            socket: DockerSocketChoice::Discover,
            rhythm: Duration::from_secs(10),
            linger: Duration::from_secs(120),
            idle_every: Duration::from_secs(60),
        }
    }

    pub fn off() -> Self {
        Self {
            socket: DockerSocketChoice::Off,
            ..Self::standard()
        }
    }
}

impl CoreConfig {
    /// Everything from the environment: `SWITCHYARD_SOCKET`, `SWITCHYARD_DATA_DIR`,
    /// `SWITCHYARD_CLAUDE`, `SWITCHYARD_CODEX`, `SWITCHYARD_SSH`, then `$HOME`.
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
        // As the `aws` command does, which gets Core's environment.
        let aws_config_file = match std::env::var("AWS_CONFIG_FILE") {
            Ok(path) if !path.is_empty() => match path.strip_prefix("~/") {
                Some(rest) => home.join(rest),
                None => PathBuf::from(path),
            },
            _ => home.join(".aws/config"),
        };
        Ok(Self {
            aws_config_file,
            adopt_window: Duration::from_secs(5),
            offer_fresh: Duration::from_secs(30),
            clock_ahead: Default::default(),
            sweep: sweep_session,
            programs: std::sync::Arc::new(switchyard_runner::programs::ProgramFinder::from_env(
                &home,
            )),
            home,
            data_dir,
            socket_path,
            yard_binary: locate("yard").unwrap_or_else(|| PathBuf::from("yard")),
            ssh_binary: std::env::var_os("SWITCHYARD_SSH")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
                .or_else(|| locate("ssh"))
                .unwrap_or_else(|| PathBuf::from("/usr/bin/ssh")),
            claude_executable: std::env::var("SWITCHYARD_CLAUDE")
                .ok()
                .filter(|v| !v.is_empty()),
            codex_executable: std::env::var("SWITCHYARD_CODEX")
                .ok()
                .filter(|v| !v.is_empty()),
            opencode_executable: std::env::var("SWITCHYARD_OPENCODE")
                .ok()
                .filter(|v| !v.is_empty()),
            user,
            agent_socket_dir: agent_socket_dir(),
            secret_timeout: std::time::Duration::from_secs(20),
            connector_check_timeout: Duration::from_secs(20),
            monitor_interval: Duration::from_secs(2),
            yumdrake_check_every: Duration::from_secs(3600),
            aws_round_every: None,
            copy_measure_limit: Duration::from_secs(60),
            copy_remove_limit: Duration::from_secs(1800),
            progress_interval: Duration::from_secs(2),
            usage_interval: Duration::from_secs(60),
            tunnel_retry: Duration::from_secs(5),
            tunnel_wait: Duration::from_secs(20),
            machine_interval: Some(Duration::from_secs(10)),
            docker: DockerConfig::standard(),
            running_interval: Some(Duration::from_secs(60)),
            updates: crate::engine::updates::UpdateConfig::for_this_system(),
        })
    }

    pub fn db_path(&self) -> PathBuf {
        self.data_dir.join("switchyard.db")
    }

    /// Where earlier versions had their private tmux server.
    pub fn old_tmux_socket(&self) -> PathBuf {
        self.data_dir.join("tmux").join("server.sock")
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
/// `/`, 16 characters and `.sock` (`Engine::old_agent_socket_path`).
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
