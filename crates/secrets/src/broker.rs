use crate::aws::CachedCreds;
use crate::runner::{CommandOutput, CommandRunner, CommandSpec};
use crate::SecretsError;
use chrono::{DateTime, Utc};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use switchyard_proto::CredentialBinding;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    MacOs,
    Linux,
}

impl Platform {
    pub fn current() -> Self {
        if cfg!(target_os = "macos") {
            Platform::MacOs
        } else {
            Platform::Linux
        }
    }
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
    pub(crate) git_hosts: Vec<GitHostGrant>,
    pub(crate) env_lookup: EnvLookup,
    pub(crate) aws_cache: Mutex<HashMap<(String, String, String), CachedCreds>>,
}

impl Broker {
    pub fn new(runner: Arc<dyn CommandRunner>) -> Self {
        Broker {
            runner,
            clock: Arc::new(Utc::now),
            platform: Platform::current(),
            git_hosts: Vec::new(),
            env_lookup: Arc::new(|k| std::env::var(k).ok()),
            aws_cache: Mutex::new(HashMap::new()),
        }
    }
    pub fn with_clock(mut self, clock: Clock) -> Self {
        self.clock = clock;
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
