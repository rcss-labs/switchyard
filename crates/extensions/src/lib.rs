//! Skills and plugins of Claude Code and Codex. See T11 in docs/plan.md.
//!
//! Reads files for display and uses each CLI's own plugin commands for every change.
//! The one exception is removing a stand-alone user skill, which has no CLI command and
//! deletes only that skill's own folder. Everything is synchronous; the daemon calls it
//! from a blocking task.

mod codexcfg;
mod fsx;
mod runner;
mod util;

pub use runner::{CommandOutput, CommandRunner, CommandSpec, RunError, SystemRunner};
pub use util::{redact, validate_marketplace_source, validate_name};

use serde_json::json;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use switchyard_proto::kinds;
use switchyard_proto::model::{
    AgentKind, AvailablePlugin, Extension, ExtensionDetail, ExtensionKind, ExtensionScope,
    Marketplace,
};

const LIST_TIMEOUT: Duration = Duration::from_secs(30);
/// How long `codex plugin list` may take before the plugins are read from Codex's settings.
/// Measured: with some marketplaces it contacts the network and does not answer for minutes.
const CODEX_LIST_TIMEOUT: Duration = Duration::from_secs(5);
/// After a timeout, Codex is not asked again for this long.
const CODEX_HANG_MEMORY: Duration = Duration::from_secs(10 * 60);
const CHANGE_TIMEOUT: Duration = Duration::from_secs(300);
const MAX_MESSAGE_CHARS: usize = 600;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ExtensionsError {
    #[error("invalid input: {0}")]
    Invalid(String),
    #[error("not found: {0}")]
    NotFound(String),
    /// The CLI offers no way to do this. Nothing was changed.
    #[error("not supported: {0}")]
    Unsupported(String),
    #[error("{program} failed: {message}")]
    Cli { program: String, message: String },
    #[error("{0} is not installed or could not be started")]
    CliUnavailable(String),
    #[error("{0} did not finish in time")]
    Timeout(String),
    #[error("{0}")]
    Io(String),
}

type Result<T> = std::result::Result<T, ExtensionsError>;

#[derive(Debug, Clone, Default)]
pub struct ListFilter {
    pub agent: Option<AgentKind>,
    pub kind: Option<ExtensionKind>,
    /// Adds the project's own skills and project-scoped plugins.
    pub repo_path: Option<PathBuf>,
}

#[derive(Debug, Default)]
pub struct Listing {
    pub extensions: Vec<Extension>,
    /// Things that could not be read, such as a CLI that is not installed.
    pub warnings: Vec<String>,
    /// The agents whose plugins could not be had at all, with the reason.
    pub failed: Vec<(AgentKind, String)>,
}

/// What is shared by every copy of `Extensions`.
#[derive(Default)]
struct Shared {
    codex_hung_until: Option<Instant>,
    warnings: Vec<String>,
}

#[derive(Clone)]
pub struct Extensions {
    path: Option<String>,
    runner: Arc<dyn CommandRunner>,
    home: PathBuf,
    claude: String,
    codex: String,
    shared: Arc<Mutex<Shared>>,
    codex_list_timeout: Duration,
    codex_hang_memory: Duration,
}

fn agent_tag(agent: AgentKind) -> &'static str {
    kinds::of(agent).wire
}

fn agent_name(agent: AgentKind) -> &'static str {
    kinds::of(agent).name
}

fn kind_of_wire(word: &str) -> Option<AgentKind> {
    AgentKind::ALL
        .iter()
        .copied()
        .find(|&kind| kinds::of(kind).wire == word)
}

/// The kinds whose table row has the ability `pick` reads.
fn kinds_with(pick: impl Fn(&kinds::Abilities) -> bool) -> Vec<AgentKind> {
    AgentKind::ALL
        .iter()
        .copied()
        .filter(|&kind| pick(&kinds::of(kind).abilities))
        .collect()
}

/// The refusal for a kind whose skills and plugins are not listed, else nothing.
fn has_skills(agent: AgentKind) -> Result<()> {
    match kinds::of(agent).abilities.skills {
        true => Ok(()),
        false => Err(no_skills(agent)),
    }
}

fn no_skills(agent: AgentKind) -> ExtensionsError {
    let name = agent_name(agent);
    ExtensionsError::Unsupported(format!("{name} has no skills and plugins in Switchyard."))
}

/// The folder of a tool in the home of the computer, without the `~/`.
fn tool_home(agent: AgentKind) -> &'static str {
    kinds::of(agent).home.trim_start_matches("~/")
}

fn hex_encode(text: &str) -> String {
    text.bytes().map(|b| format!("{b:02x}")).collect()
}

fn hex_decode_path(hex: &str) -> Option<PathBuf> {
    if hex.is_empty() || !hex.len().is_multiple_of(2) || !hex.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return None;
    }
    let bytes: Vec<u8> = (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).ok())
        .collect::<Option<_>>()?;
    let path = PathBuf::from(String::from_utf8(bytes).ok()?);
    (path.is_absolute() && !path.to_string_lossy().contains('\0')).then_some(path)
}

/// What an id says before it is looked up. Nothing in it is ever joined to a path unchecked.
#[derive(Debug, Clone)]
struct ParsedId {
    agent: AgentKind,
    scope: String,
    loc: String,
    name: String,
    marketplace: Option<String>,
}

const SCOPES: [&str; 6] = ["user", "project", "local", "managed", "builtin", "plugin"];
const LOCS: [&str; 4] = ["-", "codex", "agents", "system"];

fn parse_id(id: &str) -> Result<ParsedId> {
    let bad = || {
        ExtensionsError::Invalid(format!(
            "malformed id: {}",
            id.chars().take(80).collect::<String>()
        ))
    };
    let (base, plugin_skill) = match id.split_once('#') {
        Some((base, skill)) => {
            util::validate_name("skill", skill)?;
            (base, Some(skill.to_string()))
        }
        None => (id, None),
    };
    let parts: Vec<&str> = base.split(':').collect();
    if parts.len() != 5 {
        return Err(bad());
    }
    let Some(agent) = kind_of_wire(parts[0]) else {
        return Err(bad());
    };
    let kind = match parts[1] {
        "plugin" => ExtensionKind::Plugin,
        "skill" => ExtensionKind::Skill,
        _ => return Err(bad()),
    };
    if !SCOPES.contains(&parts[2]) {
        return Err(bad());
    }
    let loc = parts[3];
    if !(LOCS.contains(&loc) || hex_decode_path(loc).is_some()) {
        return Err(bad());
    }
    let (name, marketplace) = if kind == ExtensionKind::Plugin {
        let (n, m) = parts[4].split_once('@').ok_or_else(bad)?;
        util::validate_name("plugin name", n)?;
        util::validate_name("marketplace", m)?;
        (n.to_string(), Some(m.to_string()))
    } else {
        util::validate_name("skill", parts[4])?;
        (parts[4].to_string(), None)
    };
    if kind == ExtensionKind::Skill && plugin_skill.is_some() {
        return Err(bad());
    }
    Ok(ParsedId {
        agent,
        scope: parts[2].into(),
        loc: loc.into(),
        name,
        marketplace,
    })
}

fn plugin_id(agent: AgentKind, scope: &str, loc: &str, name: &str, marketplace: &str) -> String {
    format!(
        "{}:plugin:{scope}:{loc}:{name}@{marketplace}",
        agent_tag(agent)
    )
}

fn skill_id(agent: AgentKind, scope: &str, loc: &str, name: &str) -> String {
    format!("{}:skill:{scope}:{loc}:{name}", agent_tag(agent))
}

impl Extensions {
    /// `home` is the directory that holds `.claude`, `.codex` and `.agents`. The CLIs are
    /// pointed at it through `HOME`, `CLAUDE_CONFIG_DIR` and `CODEX_HOME`.
    pub fn new(runner: Arc<dyn CommandRunner>, home: impl Into<PathBuf>) -> Self {
        Self {
            runner,
            home: home.into(),
            path: None,
            claude: kinds::of(AgentKind::Claude).program.into(),
            codex: kinds::of(AgentKind::Codex).program.into(),
            shared: Arc::default(),
            codex_list_timeout: CODEX_LIST_TIMEOUT,
            codex_hang_memory: CODEX_HANG_MEMORY,
        }
    }

    /// How long Codex may take to list its plugins, and for how long a failure to answer is
    /// remembered (tests, or other limits).
    pub fn with_codex_fallback(mut self, list_timeout: Duration, memory: Duration) -> Self {
        self.codex_list_timeout = list_timeout;
        self.codex_hang_memory = memory;
        self
    }

    fn shared(&self) -> std::sync::MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// What was not complete in the most recent `list`, in plain words. Empty when all is well.
    pub fn last_warnings(&self) -> Vec<String> {
        self.shared().warnings.clone()
    }

    /// Use other executables (tests, or `SWITCHYARD_CLAUDE` and `SWITCHYARD_CODEX`).
    pub fn with_executables(mut self, claude: impl Into<String>, codex: impl Into<String>) -> Self {
        self.claude = claude.into();
        self.codex = codex.into();
        self
    }

    /// The `PATH` the CLIs get, for programs they start themselves such as `node`.
    pub fn with_path(mut self, path: impl Into<String>) -> Self {
        self.path = Some(path.into());
        self
    }

    // ---------------------------------------------------------------- running CLIs

    fn program(&self, agent: AgentKind) -> &str {
        match agent {
            AgentKind::Claude => &self.claude,
            AgentKind::Codex => &self.codex,
            // Never run: every call that would is refused first.
            AgentKind::Opencode => kinds::of(agent).program,
        }
    }

    fn cli(
        &self,
        agent: AgentKind,
        args: &[&str],
        cwd: Option<PathBuf>,
        timeout: Duration,
    ) -> Result<String> {
        let program = self.program(agent).to_string();
        if agent == AgentKind::Codex && timeout == CHANGE_TIMEOUT {
            // Codex refuses to run changes when CODEX_HOME does not exist yet.
            let _ = fs::create_dir_all(self.home.join(tool_home(AgentKind::Codex)));
            // The owner is changing things: ask Codex again next time.
            self.shared().codex_hung_until = None;
        }
        let home = self.home.to_string_lossy().into_owned();
        let spec = CommandSpec {
            program: program.clone(),
            args: args.iter().map(|a| a.to_string()).collect(),
            env: vec![
                ("HOME".into(), home.clone()),
                (
                    "CLAUDE_CONFIG_DIR".into(),
                    format!("{home}/{}", tool_home(AgentKind::Claude)),
                ),
                (
                    "CODEX_HOME".into(),
                    format!("{home}/{}", tool_home(AgentKind::Codex)),
                ),
            ]
            .into_iter()
            .chain(self.path.clone().map(|p| ("PATH".into(), p)))
            .collect(),
            cwd: cwd.filter(|p| p.is_dir()),
            timeout,
        };
        let out = self.runner.run(&spec).map_err(|e| match e {
            RunError::Spawn(p) => ExtensionsError::CliUnavailable(p),
            RunError::Timeout => ExtensionsError::Timeout(program.clone()),
        })?;
        let failed_in_json = last_json_line(&out.stdout)
            .and_then(|v| v.get("outcome").and_then(|o| o.as_str()).map(|o| o != "ok"))
            .unwrap_or(false);
        if out.status != 0 || failed_in_json {
            return Err(ExtensionsError::Cli {
                program,
                message: cli_message(&out),
            });
        }
        Ok(out.stdout)
    }

    fn cli_json(
        &self,
        agent: AgentKind,
        args: &[&str],
        cwd: Option<PathBuf>,
    ) -> Result<serde_json::Value> {
        self.cli_json_within(agent, args, cwd, LIST_TIMEOUT)
    }

    fn cli_json_within(
        &self,
        agent: AgentKind,
        args: &[&str],
        cwd: Option<PathBuf>,
        timeout: Duration,
    ) -> Result<serde_json::Value> {
        let stdout = self.cli(agent, args, cwd, timeout)?;
        serde_json::from_str(&stdout).map_err(|_| ExtensionsError::Cli {
            program: self.program(agent).into(),
            message: "unexpected output (not JSON)".into(),
        })
    }

    // ---------------------------------------------------------------- listing

    /// A read-only listing command. Codex gets the short limit and is not asked at all while a
    /// recent hang is remembered; a hang is `Timeout`.
    fn list_json(&self, agent: AgentKind, args: &[&str]) -> Result<serde_json::Value> {
        if agent != AgentKind::Codex {
            return self.cli_json(agent, args, None);
        }
        if self.codex_hang_remembered() {
            return Err(ExtensionsError::Timeout("codex".into()));
        }
        let result = self.cli_json_within(agent, args, None, self.codex_list_timeout);
        if matches!(result, Err(ExtensionsError::Timeout(_))) {
            self.shared().codex_hung_until = Some(Instant::now() + self.codex_hang_memory);
        }
        result
    }

    fn codex_hang_remembered(&self) -> bool {
        self.shared()
            .codex_hung_until
            .is_some_and(|until| Instant::now() < until)
    }

    fn codex_did_not_answer() -> String {
        "Codex did not answer, so its plugins and marketplaces are not shown. Something may be missing."
            .into()
    }

    pub fn list(&self, filter: &ListFilter) -> Result<Vec<Extension>> {
        filter.agent.map_or(Ok(()), has_skills)?;
        let listing = self.list_with_warnings(filter);
        self.shared().warnings = listing.warnings.clone();
        if let Some(agent) = filter.agent {
            if let Some((_, why)) = listing.failed.iter().find(|(a, _)| *a == agent) {
                if listing.extensions.is_empty() {
                    return Err(ExtensionsError::Io(format!("{}: {why}", agent_tag(agent))));
                }
            }
        }
        Ok(listing.extensions)
    }

    /// Both agents are asked at the same time, so a slow one does not delay the other.
    pub fn list_with_warnings(&self, filter: &ListFilter) -> Listing {
        if let Some(Err(why)) = filter.agent.map(has_skills) {
            return Listing {
                warnings: vec![why.to_string()],
                ..Default::default()
            };
        }
        let agents: Vec<AgentKind> = match filter.agent {
            Some(a) => vec![a],
            None => kinds_with(|abilities| abilities.skills),
        };
        let parts: Vec<Listing> = std::thread::scope(|scope| {
            let handles: Vec<_> = agents
                .iter()
                .map(|&agent| scope.spawn(move || self.list_agent(agent, filter)))
                .collect();
            handles
                .into_iter()
                .map(|h| h.join().unwrap_or_default())
                .collect()
        });
        let mut listing = Listing::default();
        for part in parts {
            listing.extensions.extend(part.extensions);
            listing.warnings.extend(part.warnings);
            listing.failed.extend(part.failed);
        }
        listing
    }

    fn list_agent(&self, agent: AgentKind, filter: &ListFilter) -> Listing {
        let want = |k: ExtensionKind| filter.kind.is_none_or(|f| f == k);
        let mut listing = Listing::default();
        let mut plugins = vec![];
        if want(ExtensionKind::Plugin) || want(ExtensionKind::Skill) {
            match self.installed_plugins(agent, filter.repo_path.as_deref()) {
                Ok((p, warnings)) => {
                    plugins = p;
                    listing.warnings.extend(warnings);
                }
                Err(e) => {
                    let who = agent_name(agent);
                    listing.warnings.push(format!(
                        "{who} could not be asked, so its plugins are missing ({e})."
                    ));
                    listing.failed.push((agent, e.to_string()));
                }
            }
        }
        if want(ExtensionKind::Skill) {
            for plugin in &plugins {
                listing.extensions.extend(self.plugin_skills(plugin));
            }
            listing
                .extensions
                .extend(self.standalone_skills(agent, filter.repo_path.as_deref()));
        }
        if want(ExtensionKind::Plugin) {
            listing.extensions.extend(plugins);
        }
        listing
    }

    /// The plugins, and what could not be had in full.
    fn installed_plugins(
        &self,
        agent: AgentKind,
        repo: Option<&Path>,
    ) -> Result<(Vec<Extension>, Vec<String>)> {
        match agent {
            AgentKind::Claude => Ok((self.claude_plugins(repo)?, vec![])),
            AgentKind::Codex => self.codex_plugins(),
            AgentKind::Opencode => Err(no_skills(agent)),
        }
    }

    fn claude_plugins(&self, repo: Option<&Path>) -> Result<Vec<Extension>> {
        let json = self.cli_json(
            AgentKind::Claude,
            &["plugin", "list", "--json"],
            repo.map(Path::to_path_buf),
        )?;
        let mut out = vec![];
        for entry in json.as_array().map(Vec::as_slice).unwrap_or(&[]) {
            if let Some(ext) = self.claude_plugin_from(entry, repo) {
                out.push(ext);
            }
        }
        Ok(out)
    }

    fn claude_plugin_from(
        &self,
        entry: &serde_json::Value,
        repo: Option<&Path>,
    ) -> Option<Extension> {
        let full = entry.get("id")?.as_str()?;
        let (name, marketplace) = full.split_once('@')?;
        if !util::is_valid_name(name) || !util::is_valid_name(marketplace) {
            return None;
        }
        let builtin = marketplace == "builtin";
        let scope_text = entry
            .get("scope")
            .and_then(|v| v.as_str())
            .unwrap_or("user");
        let project_path = entry.get("projectPath").and_then(|v| v.as_str());
        // Project and local installs belong to one repository: show them only for it.
        let (scope_tag, scope, loc) = match scope_text {
            _ if builtin => ("builtin", ExtensionScope::Builtin, "-".to_string()),
            "project" | "local" => {
                let pp = project_path?;
                if repo.is_none_or(|r| r != Path::new(pp)) {
                    return None;
                }
                if scope_text == "project" {
                    ("project", ExtensionScope::Project, hex_encode(pp))
                } else {
                    ("local", ExtensionScope::Local, hex_encode(pp))
                }
            }
            "managed" => ("managed", ExtensionScope::User, "-".to_string()),
            _ => ("user", ExtensionScope::User, "-".to_string()),
        };
        let install = entry
            .get("installPath")
            .and_then(|v| v.as_str())
            .map(PathBuf::from);
        let enabled = entry
            .get("enabled")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let mut description = match (&install, builtin) {
            (_, true) => entry
                .get("summary")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            (Some(dir), _) => fsx::plugin_description(dir).unwrap_or_default(),
            (None, _) => String::new(),
        };
        if description.is_empty() && !builtin {
            description = match &install {
                Some(dir) if dir.is_dir() => "[plugin has no description]".into(),
                _ => "[plugin files are missing]".into(),
            };
        }
        let mut flags = install
            .as_deref()
            .map(fsx::scan_runs_code)
            .unwrap_or_default();
        if entry
            .get("mcpServers")
            .and_then(|v| v.as_object())
            .is_some_and(|m| !m.is_empty())
        {
            flags = fsx::merge_flags(&[&flags, &["mcp_servers".to_string()]]);
        }
        Some(Extension {
            id: plugin_id(AgentKind::Claude, scope_tag, &loc, name, marketplace),
            kind: ExtensionKind::Plugin,
            agent: AgentKind::Claude,
            scope,
            name: entry
                .get("displayName")
                .and_then(|v| v.as_str())
                .unwrap_or(name)
                .to_string(),
            description,
            version: entry
                .get("version")
                .and_then(|v| v.as_str())
                .filter(|v| *v != "unknown")
                .map(String::from),
            source: Some(marketplace.to_string()),
            path: install
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default(),
            enabled,
            can_toggle: scope_tag != "managed",
            can_remove: !builtin && scope_tag != "managed",
            plugin_id: None,
            runs_code: flags,
        })
    }

    fn codex_plugins(&self) -> Result<(Vec<Extension>, Vec<String>)> {
        let outdated = "so its plugins were read from its settings. Something may be out of date.";
        let hung = self.codex_hang_remembered();
        let error = if hung {
            ExtensionsError::Timeout("codex".into())
        } else {
            match self.cli_json_within(
                AgentKind::Codex,
                &["plugin", "list", "--json"],
                None,
                self.codex_list_timeout,
            ) {
                Ok(json) => return Ok((self.codex_plugins_from_cli(&json), vec![])),
                Err(e) => e,
            }
        };
        let said = match &error {
            ExtensionsError::Timeout(_) => {
                if !hung {
                    self.shared().codex_hung_until = Some(Instant::now() + self.codex_hang_memory);
                }
                format!("Codex did not answer, {outdated}")
            }
            other => format!("Codex could not list its plugins ({other}), {outdated}"),
        };
        match self.codex_plugins_from_disk() {
            Some(plugins) => Ok((plugins, vec![said])),
            None => Err(error),
        }
    }

    /// Codex's settings and plugin cache, read when the CLI cannot be asked. `None` when the
    /// settings file is not there to read.
    fn codex_plugins_from_disk(&self) -> Option<Vec<Extension>> {
        let (text, _) = fsx::read_capped(
            &self
                .home
                .join(tool_home(AgentKind::Codex))
                .join("config.toml"),
            1024 * 1024,
        )
        .ok()?;
        Some(
            codexcfg::configured_plugins(&text)
                .into_iter()
                .map(|p| {
                    let dir = self.codex_plugin_dir(&p.name, &p.marketplace, None, &json!(null));
                    self.codex_plugin(&p.name, &p.marketplace, None, dir, p.enabled)
                })
                .collect(),
        )
    }

    fn codex_plugins_from_cli(&self, json: &serde_json::Value) -> Vec<Extension> {
        let mut out = vec![];
        for entry in json
            .get("installed")
            .and_then(|v| v.as_array())
            .map(Vec::as_slice)
            .unwrap_or(&[])
        {
            let (Some(name), Some(marketplace)) = (
                entry.get("name").and_then(|v| v.as_str()),
                entry.get("marketplaceName").and_then(|v| v.as_str()),
            ) else {
                continue;
            };
            if !util::is_valid_name(name) || !util::is_valid_name(marketplace) {
                continue;
            }
            let version = entry
                .get("version")
                .and_then(|v| v.as_str())
                .map(String::from);
            let dir = self.codex_plugin_dir(name, marketplace, version.as_deref(), entry);
            let enabled = entry
                .get("enabled")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            out.push(self.codex_plugin(name, marketplace, version, dir, enabled));
        }
        out
    }

    fn codex_plugin(
        &self,
        name: &str,
        marketplace: &str,
        version: Option<String>,
        dir: Option<PathBuf>,
        enabled: bool,
    ) -> Extension {
        let version = version.or_else(|| dir.as_deref().and_then(fsx::plugin_version));
        let mut description = dir
            .as_deref()
            .and_then(fsx::plugin_description)
            .unwrap_or_default();
        if description.is_empty() {
            description = if dir.is_some() {
                "[plugin has no description]".into()
            } else {
                "[plugin files are missing]".into()
            };
        }
        Extension {
            id: plugin_id(AgentKind::Codex, "user", "-", name, marketplace),
            kind: ExtensionKind::Plugin,
            agent: AgentKind::Codex,
            scope: ExtensionScope::User,
            name: name.to_string(),
            description,
            version,
            source: Some(marketplace.to_string()),
            path: dir
                .as_deref()
                .map(|d| d.to_string_lossy().into_owned())
                .unwrap_or_default(),
            enabled,
            // Codex has no enable/disable command; its config would have to be edited by hand.
            can_toggle: false,
            can_remove: true,
            plugin_id: None,
            runs_code: dir.as_deref().map(fsx::scan_runs_code).unwrap_or_default(),
        }
    }

    /// Where Codex keeps the installed copy: `plugins/cache/<marketplace>/<name>/<version>`.
    fn codex_plugin_dir(
        &self,
        name: &str,
        marketplace: &str,
        version: Option<&str>,
        entry: &serde_json::Value,
    ) -> Option<PathBuf> {
        let base = self
            .home
            .join(tool_home(AgentKind::Codex))
            .join("plugins/cache")
            .join(marketplace)
            .join(name);
        if let Some(v) = version.filter(|v| util::is_valid_name(v)) {
            let dir = base.join(v);
            if dir.is_dir() {
                return Some(dir);
            }
        }
        let mut subdirs: Vec<PathBuf> = fs::read_dir(&base)
            .ok()?
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .map(|e| e.path())
            .collect();
        subdirs.sort();
        subdirs.pop().or_else(|| {
            entry
                .pointer("/source/path")
                .and_then(|v| v.as_str())
                .map(PathBuf::from)
                .filter(|p| p.is_dir())
        })
    }

    fn plugin_skills(&self, plugin: &Extension) -> Vec<Extension> {
        if plugin.path.is_empty() {
            return vec![];
        }
        let mut seen = HashSet::new();
        let found: Vec<fsx::SkillEntry> = fsx::plugin_skill_roots(Path::new(&plugin.path))
            .iter()
            .flat_map(|root| match root.join("SKILL.md").exists() {
                // The manifest may name one skill folder instead of a folder of skills.
                true => root
                    .file_name()
                    .and_then(|n| n.to_str())
                    .filter(|n| util::is_valid_name(n))
                    .and_then(|n| fsx::read_skill(root, n))
                    .into_iter()
                    .collect(),
                false => fsx::scan_skills_dir(root),
            })
            .filter(|s| seen.insert(s.dir_name.clone()))
            .collect();
        found
            .into_iter()
            .map(|s| Extension {
                id: format!("{}#{}", plugin.id, s.dir_name),
                kind: ExtensionKind::Skill,
                agent: plugin.agent,
                scope: ExtensionScope::Plugin,
                name: s.name,
                description: s.description,
                version: s.version,
                source: plugin.source.clone(),
                path: s.path.to_string_lossy().into_owned(),
                enabled: plugin.enabled,
                can_toggle: false,
                can_remove: false,
                plugin_id: Some(plugin.id.clone()),
                runs_code: s.runs_code,
            })
            .collect()
    }

    fn standalone_skills(&self, agent: AgentKind, repo: Option<&Path>) -> Vec<Extension> {
        // (folder, scope, loc tag, removable)
        let mut roots: Vec<(PathBuf, ExtensionScope, String, bool)> = vec![];
        let mut off = BTreeSet::new();
        match agent {
            AgentKind::Claude => {
                let user = self.home.join(tool_home(AgentKind::Claude));
                roots.push((user.join("skills"), ExtensionScope::User, "-".into(), true));
                let mut settings = vec![user];
                if let Some(r) = repo {
                    roots.push((
                        r.join(".claude/skills"),
                        ExtensionScope::Project,
                        hex_encode(&r.to_string_lossy()),
                        false,
                    ));
                    settings.push(r.join(".claude"));
                }
                off = fsx::skills_switched_off(&settings);
            }
            AgentKind::Codex => {
                let codex = self.home.join(tool_home(AgentKind::Codex)).join("skills");
                roots.push((
                    self.home.join(".agents/skills"),
                    ExtensionScope::User,
                    "agents".into(),
                    true,
                ));
                roots.push((codex.clone(), ExtensionScope::User, "codex".into(), true));
                roots.push((
                    codex.join(".system"),
                    ExtensionScope::Builtin,
                    "system".into(),
                    false,
                ));
                if let Some(r) = repo {
                    roots.push((
                        r.join(".agents/skills"),
                        ExtensionScope::Project,
                        hex_encode(&r.to_string_lossy()),
                        false,
                    ));
                }
            }
            AgentKind::Opencode => {}
        }
        let mut seen: HashSet<PathBuf> = HashSet::new();
        let mut ids: HashSet<String> = HashSet::new();
        let mut out = vec![];
        for (root, scope, loc, removable) in roots {
            let tag = match scope {
                ExtensionScope::Builtin => "builtin",
                ExtensionScope::Project => "project",
                _ => "user",
            };
            for s in fsx::scan_skills_dir(&root) {
                // The same skill reachable through two roots (a symlink) is listed once.
                if let Some(c) = &s.canonical {
                    if !seen.insert(c.clone()) {
                        continue;
                    }
                }
                let switched_off = agent == AgentKind::Claude && off.contains(&s.name);
                let id = skill_id(agent, tag, &loc, &s.dir_name);
                // Skills below a container can share a folder name with another skill.
                if !ids.insert(id.clone()) {
                    continue;
                }
                out.push(Extension {
                    id,
                    kind: ExtensionKind::Skill,
                    agent,
                    scope,
                    name: s.name,
                    description: s.description,
                    version: s.version,
                    source: None,
                    path: s.path.to_string_lossy().into_owned(),
                    enabled: !switched_off,
                    // Neither CLI has a command that switches one skill off; the settings
                    // files would have to be edited by hand.
                    can_toggle: false,
                    can_remove: removable && !s.nested,
                    plugin_id: None,
                    runs_code: s.runs_code,
                });
            }
        }
        out
    }

    // ---------------------------------------------------------------- lookup and detail

    fn locate(&self, id: &str) -> Result<Extension> {
        let parsed = parse_id(id)?;
        has_skills(parsed.agent)?;
        let repo = hex_decode_path(&parsed.loc);
        let filter = ListFilter {
            agent: Some(parsed.agent),
            kind: None,
            repo_path: repo,
        };
        let listing = self.list_with_warnings(&filter);
        if let Some(found) = listing.extensions.into_iter().find(|e| e.id == id) {
            return Ok(found);
        }
        match listing.warnings.first() {
            Some(w) => Err(ExtensionsError::Io(w.clone())),
            None => Err(ExtensionsError::NotFound(id.chars().take(80).collect())),
        }
    }

    pub fn get(&self, id: &str) -> Result<ExtensionDetail> {
        let extension = self.locate(id)?;
        let root = Path::new(&extension.path);
        let has_files = !extension.path.is_empty() && root.is_dir();
        let candidates: &[&str] = match extension.kind {
            ExtensionKind::Skill => &["SKILL.md"],
            ExtensionKind::Plugin => &["README.md", "readme.md", "README.markdown", "README"],
        };
        let markdown = if has_files {
            fsx::read_markdown(root, candidates).unwrap_or_default()
        } else if extension.scope == ExtensionScope::Builtin {
            extension.description.clone()
        } else {
            String::new()
        };
        let files = if has_files {
            fsx::list_files(root)
        } else {
            vec![]
        };
        let skills = if extension.kind == ExtensionKind::Plugin {
            self.plugin_skills(&extension)
        } else {
            vec![]
        };
        Ok(ExtensionDetail {
            extension,
            markdown,
            files,
            skills,
        })
    }

    // ---------------------------------------------------------------- changes

    fn plugin_target(&self, id: &str) -> Result<(ParsedId, Extension)> {
        let parsed = parse_id(id)?;
        let ext = self.locate(id)?;
        Ok((parsed, ext))
    }

    fn after_change(&self, id: &str) -> Result<Extension> {
        self.locate(id)
    }

    fn plugin_cwd(parsed: &ParsedId) -> Option<PathBuf> {
        hex_decode_path(&parsed.loc)
    }

    pub fn set_enabled(&self, id: &str, enabled: bool) -> Result<Extension> {
        let (parsed, ext) = self.plugin_target(id)?;
        if ext.kind == ExtensionKind::Skill {
            return Err(ExtensionsError::Unsupported(
                "Neither Claude Code nor Codex has a command to switch one skill on or off. Disable the plugin that provides it, or remove a stand-alone skill.".into(),
            ));
        }
        if !ext.can_toggle {
            return Err(ExtensionsError::Unsupported(match parsed.agent {
                AgentKind::Codex => {
                    "Codex has no command to enable or disable a plugin; remove it instead.".into()
                }
                AgentKind::Claude => "This plugin is managed and cannot be switched here.".into(),
                AgentKind::Opencode => return Err(no_skills(parsed.agent)),
            }));
        }
        if ext.enabled == enabled {
            return Ok(ext);
        }
        let reference = format!(
            "{}@{}",
            parsed.name,
            parsed.marketplace.as_deref().unwrap_or("")
        );
        let verb = if enabled { "enable" } else { "disable" };
        let mut args = vec!["plugin", verb, reference.as_str()];
        if parsed.scope != "builtin" {
            args.extend(["--scope", parsed.scope.as_str()]);
        }
        args.push("--json");
        self.cli(
            AgentKind::Claude,
            &args,
            Self::plugin_cwd(&parsed),
            CHANGE_TIMEOUT,
        )?;
        let after = self.after_change(id)?;
        if after.enabled != enabled {
            return Err(ExtensionsError::Cli {
                program: self.claude.clone(),
                message: format!(
                    "the plugin is still {}",
                    if after.enabled { "enabled" } else { "disabled" }
                ),
            });
        }
        Ok(after)
    }

    /// Installs for the user (all projects). A marketplace-declared install command is never
    /// accepted automatically; the CLI refuses and its message is returned.
    pub fn install(&self, agent: AgentKind, name: &str, marketplace: &str) -> Result<Extension> {
        validate_name("plugin name", name)?;
        validate_name("marketplace", marketplace)?;
        let reference = format!("{name}@{marketplace}");
        match agent {
            AgentKind::Opencode => return Err(no_skills(agent)),
            AgentKind::Claude => self.cli(
                agent,
                &["plugin", "install", &reference, "--scope", "user", "--json"],
                None,
                CHANGE_TIMEOUT,
            )?,
            AgentKind::Codex => self.cli(
                agent,
                &["plugin", "add", &reference, "--json"],
                None,
                CHANGE_TIMEOUT,
            )?,
        };
        self.after_change(&plugin_id(agent, "user", "-", name, marketplace))
    }

    pub fn update(&self, id: &str) -> Result<Extension> {
        let (parsed, ext) = self.plugin_target(id)?;
        if ext.kind == ExtensionKind::Skill {
            return Err(ExtensionsError::Unsupported(
                "Skills are updated through the plugin or repository they came from.".into(),
            ));
        }
        let marketplace = parsed.marketplace.clone().unwrap_or_default();
        let reference = format!("{}@{marketplace}", parsed.name);
        match parsed.agent {
            AgentKind::Claude => {
                if ext.scope == ExtensionScope::Builtin {
                    return Err(ExtensionsError::Unsupported(
                        "Built-in plugins are updated with Claude Code itself.".into(),
                    ));
                }
                self.cli(
                    AgentKind::Claude,
                    &[
                        "plugin",
                        "update",
                        &reference,
                        "--scope",
                        parsed.scope.as_str(),
                        "--json",
                    ],
                    Self::plugin_cwd(&parsed),
                    CHANGE_TIMEOUT,
                )?;
            }
            AgentKind::Codex => {
                // Codex has no update command: refresh a git marketplace snapshot (a local one
                // has nothing to refresh, so that step may fail), then add the plugin again.
                let _ = self.cli(
                    AgentKind::Codex,
                    &["plugin", "marketplace", "upgrade", &marketplace, "--json"],
                    None,
                    CHANGE_TIMEOUT,
                );
                self.cli(
                    AgentKind::Codex,
                    &["plugin", "add", &reference, "--json"],
                    None,
                    CHANGE_TIMEOUT,
                )?;
            }
            AgentKind::Opencode => return Err(no_skills(parsed.agent)),
        }
        self.after_change(id)
    }

    pub fn remove(&self, id: &str) -> Result<()> {
        let (parsed, ext) = self.plugin_target(id)?;
        if !ext.can_remove {
            return Err(ExtensionsError::Unsupported(match (ext.kind, ext.scope) {
                (ExtensionKind::Skill, ExtensionScope::Plugin) => {
                    "A skill that comes from a plugin cannot be removed on its own; remove the plugin.".into()
                }
                (_, ExtensionScope::Builtin) => "Built-in items cannot be removed.".into(),
                (ExtensionKind::Skill, _) => "Only stand-alone user skills can be removed.".into(),
                _ => "This plugin cannot be removed here.".into(),
            }));
        }
        match ext.kind {
            ExtensionKind::Skill => self.remove_user_skill(&parsed),
            ExtensionKind::Plugin => {
                let reference = format!(
                    "{}@{}",
                    parsed.name,
                    parsed.marketplace.as_deref().unwrap_or("")
                );
                match parsed.agent {
                    AgentKind::Claude => {
                        self.cli(
                            AgentKind::Claude,
                            &[
                                "plugin",
                                "uninstall",
                                &reference,
                                "--scope",
                                parsed.scope.as_str(),
                                "--json",
                            ],
                            Self::plugin_cwd(&parsed),
                            CHANGE_TIMEOUT,
                        )?;
                    }
                    AgentKind::Codex => {
                        self.cli(
                            AgentKind::Codex,
                            &["plugin", "remove", &reference, "--json"],
                            None,
                            CHANGE_TIMEOUT,
                        )?;
                    }
                    AgentKind::Opencode => return Err(no_skills(parsed.agent)),
                }
                Ok(())
            }
        }
    }

    /// Deletes one stand-alone skill folder. The folder is rebuilt from the validated name
    /// under a fixed root, never taken from the listing, and checked after canonicalising.
    fn remove_user_skill(&self, parsed: &ParsedId) -> Result<()> {
        let root = match (parsed.agent, parsed.loc.as_str(), parsed.scope.as_str()) {
            (AgentKind::Claude, "-", "user") => {
                self.home.join(tool_home(AgentKind::Claude)).join("skills")
            }
            (AgentKind::Codex, "codex", "user") => {
                self.home.join(tool_home(AgentKind::Codex)).join("skills")
            }
            (AgentKind::Codex, "agents", "user") => self.home.join(".agents/skills"),
            _ => {
                return Err(ExtensionsError::Unsupported(
                    "Only stand-alone user skills can be removed.".into(),
                ))
            }
        };
        util::validate_name("skill", &parsed.name)?;
        let io =
            |e: std::io::Error| ExtensionsError::Io(format!("could not remove the skill: {e}"));
        let canonical_root = root.canonicalize().map_err(io)?;
        let entry = root.join(&parsed.name);
        let meta = fs::symlink_metadata(&entry).map_err(io)?;
        if meta.file_type().is_symlink() {
            // Only the link goes; whatever it points at stays.
            return fs::remove_file(&entry).map_err(io);
        }
        if !meta.is_dir() {
            return Err(ExtensionsError::Invalid("the skill is not a folder".into()));
        }
        let canonical = entry.canonicalize().map_err(io)?;
        if canonical.parent() != Some(canonical_root.as_path()) {
            return Err(ExtensionsError::Invalid(
                "the skill folder is outside the skills folder".into(),
            ));
        }
        fs::remove_dir_all(&canonical).map_err(io)
    }

    // ---------------------------------------------------------------- marketplaces

    pub fn available(
        &self,
        agent: Option<AgentKind>,
        query: Option<&str>,
    ) -> Result<Vec<AvailablePlugin>> {
        agent.map_or(Ok(()), has_skills)?;
        let agents = match agent {
            Some(a) => vec![a],
            None => kinds_with(|abilities| abilities.skills),
        };
        let results: Vec<(AgentKind, Result<Vec<AvailablePlugin>>)> = std::thread::scope(|scope| {
            let handles: Vec<_> = agents
                .iter()
                .map(|&a| {
                    scope.spawn(move || {
                        let args: &[&str] = match a {
                            AgentKind::Claude => &["plugin", "list", "--json", "--available"],
                            AgentKind::Codex => &["plugin", "list", "--available", "--json"],
                            AgentKind::Opencode => return (a, Err(no_skills(a))),
                        };
                        let found = self.list_json(a, args).map(|json| {
                            // A failed marketplace listing only costs the pre-install warning
                            // (it becomes unknown).
                            let catalogs = self.load_catalogs(a).unwrap_or_default();
                            self.available_from(a, &json, &catalogs)
                        });
                        (a, found)
                    })
                })
                .collect();
            handles
                .into_iter()
                .zip(&agents)
                .map(|(h, &a)| {
                    h.join()
                        .unwrap_or_else(|_| (a, Err(ExtensionsError::Io("listing failed".into()))))
                })
                .collect()
        });
        let mut out: Vec<AvailablePlugin> = vec![];
        let mut warnings = vec![];
        for (a, found) in results {
            match found {
                Ok(list) => out.extend(list),
                Err(ExtensionsError::CliUnavailable(_)) if agent.is_none() => {}
                Err(ExtensionsError::Timeout(_)) if agent.is_none() && a == AgentKind::Codex => {
                    warnings.push(Self::codex_did_not_answer());
                }
                Err(e) => return Err(e),
            }
        }
        self.shared().warnings = warnings;
        if let Some(q) = query.map(str::to_lowercase).filter(|q| !q.is_empty()) {
            out.retain(|p| {
                p.name.to_lowercase().contains(&q)
                    || p.description.to_lowercase().contains(&q)
                    || p.marketplace.to_lowercase().contains(&q)
            });
        }
        out.sort_by(|a, b| {
            (a.agent, &a.name, &a.marketplace).cmp(&(b.agent, &b.name, &b.marketplace))
        });
        Ok(out)
    }

    fn available_from(
        &self,
        agent: AgentKind,
        json: &serde_json::Value,
        catalogs: &HashMap<String, Catalog>,
    ) -> Vec<AvailablePlugin> {
        let list = |key: &str| -> Vec<serde_json::Value> {
            json.get(key)
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default()
        };
        let mut seen: HashSet<(String, String)> = HashSet::new();
        let mut out = vec![];
        let split = |e: &serde_json::Value| -> Option<(String, String)> {
            if let (Some(n), Some(m)) = (
                e.get("name").and_then(|v| v.as_str()),
                e.get("marketplaceName").and_then(|v| v.as_str()),
            ) {
                return Some((n.into(), m.into()));
            }
            let (n, m) = e
                .get("id")
                .or_else(|| e.get("pluginId"))?
                .as_str()?
                .split_once('@')?;
            Some((n.into(), m.into()))
        };
        for e in list("installed") {
            let Some((name, marketplace)) = split(&e) else {
                continue;
            };
            if marketplace == "builtin" || !seen.insert((name.clone(), marketplace.clone())) {
                continue;
            }
            let description = e
                .get("installPath")
                .and_then(|v| v.as_str())
                .and_then(|p| fsx::plugin_description(Path::new(p)))
                .or_else(|| {
                    self.codex_plugin_dir(
                        &name,
                        &marketplace,
                        e.get("version").and_then(|v| v.as_str()),
                        &e,
                    )
                    .filter(|_| agent == AgentKind::Codex)
                    .and_then(|d| fsx::plugin_description(&d))
                })
                .unwrap_or_default();
            // Installed: the files on disk are what counts.
            let dir = e
                .get("installPath")
                .and_then(|v| v.as_str())
                .map(PathBuf::from)
                .filter(|p| p.is_dir())
                .or_else(|| {
                    self.codex_plugin_dir(
                        &name,
                        &marketplace,
                        e.get("version").and_then(|v| v.as_str()),
                        &e,
                    )
                    .filter(|_| agent == AgentKind::Codex)
                });
            let runs_code = match dir {
                Some(d) => {
                    let mut flags = fsx::scan_runs_code(&d);
                    if e.get("mcpServers")
                        .and_then(|v| v.as_object())
                        .is_some_and(|m| !m.is_empty())
                    {
                        flags = fsx::merge_flags(&[&flags, &["mcp_servers".to_string()]]);
                    }
                    Some(flags)
                }
                None => catalogs.get(&marketplace).and_then(|c| c.runs_code(&name)),
            };
            out.push(AvailablePlugin {
                agent,
                name,
                marketplace,
                runs_code,
                description,
                version: e
                    .get("version")
                    .and_then(|v| v.as_str())
                    .filter(|v| *v != "unknown")
                    .map(String::from),
                installed: true,
            });
        }
        for e in list("available") {
            let Some((name, marketplace)) = split(&e) else {
                continue;
            };
            if !util::is_valid_name(&name)
                || !util::is_valid_name(&marketplace)
                || !seen.insert((name.clone(), marketplace.clone()))
            {
                continue;
            }
            let runs_code = catalogs.get(&marketplace).and_then(|c| c.runs_code(&name));
            out.push(AvailablePlugin {
                agent,
                name,
                marketplace,
                runs_code,
                description: e
                    .get("description")
                    .and_then(|v| v.as_str())
                    .map(|d| d.chars().take(500).collect())
                    .unwrap_or_default(),
                version: e.get("version").and_then(|v| v.as_str()).map(String::from),
                installed: e
                    .get("installed")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
            });
        }
        out
    }

    pub fn marketplaces(&self) -> Result<Vec<Marketplace>> {
        let agents = kinds_with(|abilities| abilities.skills);
        let results: Vec<Result<Vec<Marketplace>>> = std::thread::scope(|scope| {
            let handles: Vec<_> = agents
                .iter()
                .map(|&a| scope.spawn(move || self.marketplaces_for(a)))
                .collect();
            handles
                .into_iter()
                .map(|h| {
                    h.join()
                        .unwrap_or_else(|_| Err(ExtensionsError::Io("listing failed".into())))
                })
                .collect()
        });
        let mut out = vec![];
        let mut warnings = vec![];
        for (agent, found) in agents.into_iter().zip(results) {
            match found {
                Ok(m) => out.extend(m),
                Err(ExtensionsError::CliUnavailable(_)) => {}
                Err(ExtensionsError::Timeout(_)) if agent == AgentKind::Codex => {
                    warnings.push(Self::codex_did_not_answer());
                }
                Err(e) => return Err(e),
            }
        }
        self.shared().warnings = warnings;
        Ok(out)
    }

    fn marketplace_entries(&self, agent: AgentKind) -> Result<Vec<serde_json::Value>> {
        has_skills(agent)?;
        let json = self.list_json(agent, &["plugin", "marketplace", "list", "--json"])?;
        let list = match agent {
            AgentKind::Claude => json,
            AgentKind::Codex => json.get("marketplaces").cloned().unwrap_or_default(),
            AgentKind::Opencode => return Err(no_skills(agent)),
        };
        Ok(list.as_array().cloned().unwrap_or_default())
    }

    fn marketplaces_for(&self, agent: AgentKind) -> Result<Vec<Marketplace>> {
        let str_of =
            |e: &serde_json::Value, k: &str| e.get(k).and_then(|v| v.as_str()).map(String::from);
        Ok(self
            .marketplace_entries(agent)?
            .iter()
            .filter_map(|e| {
                let name = str_of(e, "name").filter(|n| util::is_valid_name(n))?;
                let source = match agent {
                    AgentKind::Claude => match str_of(e, "source").as_deref() {
                        Some("github") => str_of(e, "repo"),
                        Some("git") | Some("url") => str_of(e, "url"),
                        Some("directory") | Some("file") => str_of(e, "path"),
                        _ => str_of(e, "repo")
                            .or_else(|| str_of(e, "url"))
                            .or_else(|| str_of(e, "path")),
                    },
                    AgentKind::Codex => e
                        .pointer("/marketplaceSource/source")
                        .and_then(|v| v.as_str())
                        .map(String::from)
                        .or_else(|| str_of(e, "root")),
                    AgentKind::Opencode => None,
                }
                .unwrap_or_default();
                Some(Marketplace {
                    agent,
                    name,
                    source: redact(&source),
                })
            })
            .collect())
    }

    pub fn add_marketplace(&self, agent: AgentKind, source: &str) -> Result<Marketplace> {
        has_skills(agent)?;
        validate_marketplace_source(source)?;
        let stdout = self.cli(
            agent,
            &["plugin", "marketplace", "add", source, "--json"],
            None,
            CHANGE_TIMEOUT,
        )?;
        let key = match agent {
            AgentKind::Claude => "marketplace",
            AgentKind::Codex => "marketplaceName",
            AgentKind::Opencode => return Err(no_skills(agent)),
        };
        let name = last_json_line(&stdout)
            .and_then(|v| v.get(key).and_then(|n| n.as_str()).map(String::from))
            .ok_or_else(|| ExtensionsError::Cli {
                program: self.program(agent).into(),
                message: "the CLI did not report the marketplace name".into(),
            })?;
        let found = self
            .marketplaces_for(agent)?
            .into_iter()
            .find(|m| m.name == name);
        Ok(found.unwrap_or(Marketplace {
            agent,
            name,
            source: redact(source),
        }))
    }

    pub fn remove_marketplace(&self, agent: AgentKind, name: &str) -> Result<()> {
        has_skills(agent)?;
        validate_name("marketplace", name)?;
        self.cli(
            agent,
            &["plugin", "marketplace", "remove", name, "--json"],
            None,
            CHANGE_TIMEOUT,
        )?;
        Ok(())
    }

    /// What a plugin would run, judged from its marketplace catalog before it is installed.
    /// `None` means it can't be told (a plugin fetched from a remote repository, whose files
    /// may hold undeclared hooks); `Some([])` only when its files are present locally and
    /// were checked; otherwise the parts found or declared.
    pub fn runs_code_preview(
        &self,
        agent: AgentKind,
        name: &str,
        marketplace: &str,
    ) -> Result<Option<Vec<String>>> {
        validate_name("plugin name", name)?;
        validate_name("marketplace", marketplace)?;
        let catalogs = self.load_catalogs(agent)?;
        let Some(catalog) = catalogs.get(marketplace) else {
            return Err(ExtensionsError::NotFound(format!(
                "marketplace {marketplace}"
            )));
        };
        if !catalog.plugins.contains_key(name) {
            return Err(ExtensionsError::NotFound(format!(
                "plugin {name} in {marketplace}"
            )));
        }
        Ok(catalog.runs_code(name))
    }

    /// One marketplace listing, then one catalog file read per marketplace.
    fn load_catalogs(&self, agent: AgentKind) -> Result<HashMap<String, Catalog>> {
        let catalog_path = match agent {
            AgentKind::Claude => ".claude-plugin/marketplace.json",
            AgentKind::Codex => ".agents/plugins/marketplace.json",
            AgentKind::Opencode => return Err(no_skills(agent)),
        };
        let mut out = HashMap::new();
        for entry in self.marketplace_entries(agent)? {
            let Some(name) = entry.get("name").and_then(|v| v.as_str()) else {
                continue;
            };
            let Some(root) = ["installLocation", "path", "root"]
                .iter()
                .find_map(|k| entry.get(*k).and_then(|v| v.as_str()))
                .map(PathBuf::from)
            else {
                continue;
            };
            let plugins = fsx::contained(&root, catalog_path)
                .and_then(|f| fsx::read_capped(&f, fsx::MAX_MARKDOWN_BYTES * 16).ok())
                .and_then(|(text, _)| serde_json::from_str::<serde_json::Value>(&text).ok())
                .and_then(|c| c.get("plugins").and_then(|p| p.as_array()).cloned())
                .unwrap_or_default()
                .into_iter()
                .filter_map(|p| Some((p.get("name")?.as_str()?.to_string(), p)))
                .collect();
            out.insert(name.to_string(), Catalog { root, plugins });
        }
        Ok(out)
    }
}

/// A marketplace's catalog, read once.
struct Catalog {
    root: PathBuf,
    plugins: HashMap<String, serde_json::Value>,
}

impl Catalog {
    fn runs_code(&self, name: &str) -> Option<Vec<String>> {
        let plugin = self.plugins.get(name)?;
        let mut inline = vec![];
        for (key, label) in [
            ("hooks", "hooks"),
            ("mcpServers", "mcp_servers"),
            ("lspServers", "lsp_servers"),
            ("apps", "apps"),
        ] {
            if plugin.get(key).is_some_and(|v| !v.is_null()) {
                inline.push(label.to_string());
            }
        }
        let relative = plugin
            .get("source")
            .and_then(|s| {
                s.as_str().or_else(|| {
                    s.get("path")
                        .filter(|_| s.get("source").and_then(|k| k.as_str()) == Some("local"))
                        .and_then(|p| p.as_str())
                })
            })
            .filter(|s| s.starts_with("./"));
        // Only a folder that exists locally and was scanned can vouch for "nothing runs".
        let scanned = relative
            .and_then(|rel| fsx::contained(&self.root, rel))
            .filter(|dir| dir.is_dir())
            .map(|dir| fsx::scan_runs_code(&dir));
        match scanned {
            Some(found) => Some(fsx::merge_flags(&[&inline, &found])),
            None if !inline.is_empty() => Some(inline),
            None => None,
        }
    }
}

fn last_json_line(text: &str) -> Option<serde_json::Value> {
    text.lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .and_then(|l| serde_json::from_str(l.trim()).ok())
        .or_else(|| serde_json::from_str(text.trim()).ok())
}

/// The CLI's own message, without tokens, and short enough for an error.
fn cli_message(out: &CommandOutput) -> String {
    let from_json = last_json_line(&out.stdout)
        .and_then(|v| v.get("message").and_then(|m| m.as_str()).map(String::from));
    let raw = from_json
        .or_else(|| Some(out.stderr.trim().to_string()).filter(|s| !s.is_empty()))
        .or_else(|| Some(out.stdout.trim().to_string()).filter(|s| !s.is_empty()))
        .unwrap_or_else(|| format!("exited with status {}", out.status));
    redact(&raw).chars().take(MAX_MESSAGE_CHARS).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kind_without_skills_lists_none() {
        assert!(kinds_with(|_| false).is_empty());
        assert_eq!(
            kinds_with(|abilities| abilities.skills),
            vec![AgentKind::Claude, AgentKind::Codex]
        );
    }
}
