//! Which `claude` and `codex` on this computer are used: the owner's setting, else the one found.

use super::*;
use switchyard_proto::{AgentKind, AgentProgram, ProgramSource};

pub(super) fn name(agent: AgentKind) -> &'static str {
    match agent {
        AgentKind::Claude => "claude",
        AgentKind::Codex => "codex",
    }
}

fn unusable(agent: AgentKind, problem: Option<String>) -> switchyard_proto::CliCheck {
    switchyard_proto::CliCheck {
        agent,
        found: false,
        path: None,
        version: None,
        logged_in: None,
        problem,
        providers: None,
        too_old: None,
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
        switchyard_runner::programs::check_typed(typed, &self.cfg.home)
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

    /// The owner's choice for another computer, as that computer resolves it now. As here, one
    /// that stopped working is an error.
    pub(crate) async fn chosen_program_on(
        &self,
        host: &str,
        ws: &Workspace,
        agent: AgentKind,
    ) -> Result<Option<String>, String> {
        let stored = self.store.get_host(host).map_err(|e| e.to_string())?;
        let setting = stored.and_then(|h| match agent {
            AgentKind::Claude => h.claude_path,
            AgentKind::Codex => h.codex_path,
        });
        let Some(setting) = setting.filter(|s| !s.trim().is_empty()) else {
            return Ok(None);
        };
        let path = format!("The path of {} on {host}", name(agent));
        match ws.check_program(&setting).await {
            Ok(Ok(found)) => Ok(Some(found)),
            Ok(Err(why)) => Err(format!("{path}, set in Hosts: {why}")),
            Err(e) => Err(format!("{path} could not be checked: {}", e.0)),
        }
    }

    /// `hosts.check` of another computer, with the programs that agents start with there.
    pub(crate) async fn check_clis_on(
        &self,
        host: &str,
    ) -> Result<Vec<switchyard_proto::CliCheck>, String> {
        let ws = self.workspace(host).map_err(|e| e.message)?;
        let agents = [AgentKind::Claude, AgentKind::Codex];
        let (mut chosen, mut problems) = ([None, None], [None, None]);
        for (at, agent) in agents.into_iter().enumerate() {
            match self.chosen_program_on(host, &ws, agent).await {
                Ok(path) => chosen[at] = path,
                Err(problem) => problems[at] = Some(problem),
            }
        }
        let mut clis = ws.check_clis(chosen).await.map_err(|e| e.0)?;
        for (agent, problem) in agents.into_iter().zip(problems) {
            let entry = clis.iter_mut().find(|c| c.agent == agent);
            if let (Some(entry), Some(problem)) = (entry, problem) {
                *entry = unusable(agent, Some(problem));
            }
        }
        Ok(clis)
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
            None => unusable(agent, used.problem),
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
