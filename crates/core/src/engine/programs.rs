//! Which `claude` and `codex` on this computer are used: the owner's setting, else the one found.

use super::*;
use switchyard_proto::{AgentKind, AgentProgram, ProgramSource};

pub(super) fn name(agent: AgentKind) -> &'static str {
    match agent {
        AgentKind::Claude => "claude",
        AgentKind::Codex => "codex",
    }
}

impl Engine {
    pub(crate) fn program_setting(&self, agent: AgentKind) -> String {
        let settings = self.settings();
        match agent {
            AgentKind::Claude => settings.claude_path,
            AgentKind::Codex => settings.codex_path,
        }
    }

    /// The full path of a program the owner typed, or why it cannot be used.
    pub(crate) fn check_program(&self, typed: &str) -> Result<String, String> {
        use std::os::unix::fs::PermissionsExt;
        let typed = typed.trim();
        let path = match typed.strip_prefix("~/") {
            Some(rest) => self.cfg.home.join(rest),
            None => std::path::PathBuf::from(typed),
        };
        if !path.is_absolute() {
            return Err(format!("{typed} is not a full path (start with / or ~/)"));
        }
        match std::fs::metadata(&path) {
            Err(_) => Err(format!("{typed} does not exist")),
            Ok(m) if !m.is_file() => Err(format!("{typed} is not a program")),
            Ok(m) if m.permissions().mode() & 0o111 == 0 => {
                Err(format!("{typed} is not allowed to run as a program"))
            }
            Ok(_) => Ok(path.to_string_lossy().into_owned()),
        }
    }

    /// The owner's choice, if there is one. A choice that stopped working is an error: another
    /// copy is never started in its place without the owner knowing.
    pub(crate) fn chosen_program(&self, agent: AgentKind) -> Result<Option<String>, String> {
        let setting = self.program_setting(agent);
        if setting.trim().is_empty() {
            return Ok(None);
        }
        self.check_program(&setting)
            .map(Some)
            .map_err(|e| format!("The path of {} in Settings: {e}", name(agent)))
    }

    /// Blocks while the owner's shell starts.
    pub(crate) fn program(&self, agent: AgentKind) -> AgentProgram {
        let overridden = match agent {
            AgentKind::Claude => self.cfg.claude_executable.clone(),
            AgentKind::Codex => self.cfg.codex_executable.clone(),
        };
        let entry = |source, path, problem| AgentProgram {
            agent,
            source,
            path,
            problem,
        };
        match self.chosen_program(agent) {
            Err(problem) => entry(ProgramSource::Setting, None, Some(problem)),
            Ok(Some(path)) => entry(ProgramSource::Setting, Some(path), None),
            Ok(None) => match overridden.or_else(|| {
                let found = self.cfg.programs.find(name(agent))?;
                Some(found.to_string_lossy().into_owned())
            }) {
                Some(path) => entry(ProgramSource::Found, Some(path), None),
                None => entry(
                    ProgramSource::Missing,
                    None,
                    Some(format!("{} was not found", name(agent))),
                ),
            },
        }
    }

    pub(crate) fn check_cli(
        &self,
        agent: AgentKind,
        limit: std::time::Duration,
    ) -> switchyard_proto::CliCheck {
        let used = self.program(agent);
        match used.path {
            Some(path) => switchyard_runner::check::check_cli(
                agent,
                Some(std::path::Path::new(&path)),
                &self.cfg.programs,
                limit,
            ),
            None => switchyard_proto::CliCheck {
                agent,
                found: false,
                path: None,
                version: None,
                logged_in: None,
                problem: used.problem,
            },
        }
    }

    pub(crate) async fn agents_programs(&self) -> ApiResult {
        let engine = self.arc();
        let list = tokio::task::spawn_blocking(move || {
            [AgentKind::Claude, AgentKind::Codex].map(|a| engine.program(a))
        })
        .await
        .map_err(internal)?;
        to_value(&list)
    }
}
