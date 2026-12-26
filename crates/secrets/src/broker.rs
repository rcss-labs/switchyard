use crate::aws::CachedCreds;
use crate::runner::{CommandOutput, CommandRunner, CommandSpec};
use crate::SecretsError;
use chrono::{DateTime, Utc};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use switchyard_proto::CredentialBinding;

/// Where connector tokens and the 1Password service account token are kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    /// macOS Keychain.
    MacOs,
    /// KDE Wallet via `kwallet-query`.
    KWallet,
    /// freedesktop Secret Service (GNOME Keyring and others) via `secret-tool`.
    SecretService,
}

impl Platform {
    /// Picks KWallet only for a KDE desktop with `kwallet-query` installed;
    /// everything else, including an unknown desktop, uses Secret Service.
    pub fn detect_linux(desktop: Option<&str>, kwallet_query_available: bool) -> Self {
        let is_kde = desktop.is_some_and(|d| d.split(':').any(|p| p.eq_ignore_ascii_case("KDE")));
        if is_kde && kwallet_query_available {
            Platform::KWallet
        } else {
            Platform::SecretService
        }
    }

    /// Chooses the store for this machine at runtime.
    ///
    /// Core normally runs as a systemd user unit, which does not inherit the graphical
    /// session's environment, so `XDG_CURRENT_DESKTOP` may be absent. Detection order:
    /// 1. `SWITCHYARD_SECRET_STORE=kwallet|secret-service` (explicit override; set it with
    ///    `Environment=` in the unit or a drop-in).
    /// 2. `XDG_CURRENT_DESKTOP`, `XDG_SESSION_DESKTOP`, `DESKTOP_SESSION` in the process
    ///    environment.
    /// 3. `systemctl --user show-environment`, which holds the variable once the session
    ///    ran `systemctl --user import-environment XDG_CURRENT_DESKTOP` (or
    ///    `dbus-update-activation-environment --systemd XDG_CURRENT_DESKTOP`; most desktops
    ///    do this at login).
    ///
    /// Reads fall back to the other Linux store when the chosen one has no entry, so a
    /// detection change never hides a token that was already written.
    pub fn current() -> Self {
        if cfg!(target_os = "macos") {
            return Platform::MacOs;
        }
        match std::env::var("SWITCHYARD_SECRET_STORE").as_deref() {
            Ok("kwallet") => return Platform::KWallet,
            Ok("secret-service") => return Platform::SecretService,
            _ => {}
        }
        let desktop = [
            "XDG_CURRENT_DESKTOP",
            "XDG_SESSION_DESKTOP",
            "DESKTOP_SESSION",
        ]
        .iter()
        .find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()))
        .or_else(desktop_from_systemd_user_environment);
        Self::detect_linux(desktop.as_deref(), program_on_path("kwallet-query"))
    }
}

fn system_keychain(runner: Arc<dyn CommandRunner>) -> Arc<dyn crate::KeychainBackend> {
    #[cfg(target_os = "macos")]
    return Arc::new(crate::SystemKeychain::new(runner));
    #[cfg(not(target_os = "macos"))]
    {
        let _ = runner;
        Arc::new(crate::UnavailableKeychain)
    }
}

fn desktop_from_systemd_user_environment() -> Option<String> {
    let out = std::process::Command::new("systemctl")
        .args(["--user", "show-environment"])
        .output()
        .ok()?;
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .find_map(|l| l.strip_prefix("XDG_CURRENT_DESKTOP=").map(str::to_string))
        .filter(|v| !v.is_empty())
}

fn program_on_path(name: &str) -> bool {
    std::env::var_os("PATH")
        .map(|paths| std::env::split_paths(&paths).any(|dir| dir.join(name).is_file()))
        .unwrap_or(false)
}

/// Allows the git helper to answer for exactly one host, with a token from `binding`.
#[derive(Debug, Clone)]
pub struct GitHostGrant {
    /// Exact host (and port, if any) as git reports it, compared case-insensitively.
    pub host: String,
    /// Username sent with the token, for example `x-access-token`.
    pub username: String,
    pub binding: CredentialBinding,
}

type EnvLookup = Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;
type Clock = Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>;

pub struct Broker {
    pub(crate) runner: Arc<dyn CommandRunner>,
    pub(crate) clock: Clock,
    pub(crate) platform: Platform,
    pub(crate) keychain: Arc<dyn crate::KeychainBackend>,
    pub(crate) git_hosts: Vec<GitHostGrant>,
    pub(crate) env_lookup: EnvLookup,
    pub(crate) aws_cache: Mutex<HashMap<(String, String, String), CachedCreds>>,
}

impl Broker {
    /// Has no macOS Keychain access until `with_system_keychain` or `with_keychain` is
    /// called, so a test can never reach the owner's real keychain by omission.
    pub fn new(runner: Arc<dyn CommandRunner>) -> Self {
        Broker {
            runner,
            clock: Arc::new(Utc::now),
            platform: Platform::current(),
            keychain: Arc::new(crate::UnavailableKeychain),
            git_hosts: Vec::new(),
            env_lookup: Arc::new(|k| std::env::var(k).ok()),
            aws_cache: Mutex::new(HashMap::new()),
        }
    }
    /// Asks AWS through this broker's command runner, so that a stand-in for the one is a
    /// stand-in for the other.
    pub fn aws_cli(&self) -> crate::AwsCli {
        crate::AwsCli::new(self.runner.clone())
    }

    pub fn with_clock(mut self, clock: Clock) -> Self {
        self.clock = clock;
        self
    }
    /// Uses the owner's real login keychain on macOS. Only the Core binary calls this.
    pub fn with_system_keychain(self) -> Self {
        let keychain = system_keychain(self.runner.clone());
        self.with_keychain(keychain)
    }
    /// A broker over the same stores that answers git only for `hosts`.
    pub fn scoped_to_git_hosts(&self, hosts: Vec<GitHostGrant>) -> Self {
        Broker {
            runner: self.runner.clone(),
            clock: self.clock.clone(),
            platform: self.platform,
            keychain: self.keychain.clone(),
            git_hosts: hosts,
            env_lookup: self.env_lookup.clone(),
            aws_cache: Mutex::new(HashMap::new()),
        }
    }
    /// Replaces the keychain backend (tests use a fake).
    pub fn with_keychain(mut self, keychain: Arc<dyn crate::KeychainBackend>) -> Self {
        self.keychain = keychain;
        self
    }
    pub fn with_platform(mut self, platform: Platform) -> Self {
        self.platform = platform;
        self
    }
    pub fn with_git_hosts(mut self, hosts: Vec<GitHostGrant>) -> Self {
        self.git_hosts = hosts;
        self
    }
    pub fn with_env_lookup(mut self, lookup: EnvLookup) -> Self {
        self.env_lookup = lookup;
        self
    }

    pub(crate) fn now(&self) -> DateTime<Utc> {
        (self.clock)()
    }

    /// Runs a command; spawn failures never include output.
    pub(crate) fn run(&self, spec: &CommandSpec) -> Result<CommandOutput, SecretsError> {
        self.runner.run(spec).map_err(|e| SecretsError::Spawn {
            program: spec.program.clone(),
            reason: e.kind().to_string(),
        })
    }
}

/// Rejects values that could be parsed as a flag or contain control characters.
pub(crate) fn check_plain_arg(what: &str, value: &str) -> Result<(), SecretsError> {
    if value.is_empty() || value.starts_with('-') || value.chars().any(|c| c.is_control()) {
        return Err(SecretsError::InvalidInput(format!("bad {what}")));
    }
    Ok(())
}
