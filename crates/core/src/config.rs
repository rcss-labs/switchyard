//! Core's runtime configuration: where things live and which tools to run.

use std::path::PathBuf;
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct CoreConfig {
    pub home: PathBuf,
    /// Database, per-session state and request files.
    pub data_dir: PathBuf,
    pub socket_path: PathBuf,
    /// tmux `-L` server name.
    pub tmux_server: String,
    /// Absolute path of tmux, or `None` when it cannot be found.
    pub tmux_binary: Option<PathBuf>,
    pub yard_binary: PathBuf,
    pub ssh_binary: PathBuf,
    /// Overrides for the agent executables (tests and unusual installs).
    pub claude_executable: Option<String>,
    pub codex_executable: Option<String>,
    pub user: String,
    pub monitor_interval: Duration,
    pub usage_interval: Duration,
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
        Ok(Self {
            home,
            data_dir,
            socket_path,
            tmux_server: std::env::var("SWITCHYARD_TMUX_SERVER")
                .unwrap_or_else(|_| "switchyard".into()),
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
            monitor_interval: Duration::from_secs(2),
            usage_interval: Duration::from_secs(60),
        })
    }

    pub fn db_path(&self) -> PathBuf {
        self.data_dir.join("switchyard.db")
    }

    pub fn requests_dir(&self) -> PathBuf {
        self.data_dir.join("requests")
    }
}
