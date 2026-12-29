//! Which `claude`, `codex` and `opencode` on this computer are used: the owner's setting, else the one found.

use super::kinds::{host_kind_setting, program_kinds};
use super::opencode::check_row;
use super::*;
use switchyard_proto::{AgentKind, AgentProgram, ProgramSource};

pub(super) fn name(agent: AgentKind) -> &'static str {
    switchyard_proto::kinds::of(agent).program
}

pub(super) fn unusable(agent: AgentKind, problem: Option<String>) -> switchyard_proto::CliCheck {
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
    /// The full path of a program the owner typed, or why it cannot be used.
    pub(crate) fn check_program(&self, typed: &str) -> Result<String, String> {
        switchyard_runner::programs::check_typed(typed, &self.cfg.home)
    }

    /// The owner's choice, if there is one. A choice that stopped working is an error: another
    /// copy is never started in its place without the owner knowing.
    pub(crate) fn chosen_program(&self, agent: AgentKind) -> Result<Option<String>, String> {
        let setting = self.kind_setting(agent);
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
        let asked = self.asked_program_on(host, ws, agent).await;
        asked.map_err(|(why, _)| why)
    }

    /// The same, with whether the failure is only that the computer could not be asked.
    async fn asked_program_on(
        &self,
        host: &str,
        ws: &Workspace,
        agent: AgentKind,
    ) -> Result<Option<String>, (String, bool)> {
        let stored = self.store.get_host(host);
        let stored = stored.map_err(|e| (e.to_string(), true))?;
        let setting = stored.and_then(|h| host_kind_setting(&h, agent));
        let Some(setting) = setting.filter(|s| !s.trim().is_empty()) else {
            return Ok(None);
        };
        let path = format!("The path of {} on {host}", name(agent));
        match ws.check_program(&setting).await {
            Ok(Ok(found)) => Ok(Some(found)),
            Ok(Err(why)) => Err((format!("{path}, set in Hosts: {why}"), false)),
            Err(e) => Err((format!("{path} could not be checked: {}", e.0), true)),
        }
    }

    /// The OpenCode program that a read on `host` starts: the owner's choice there, else `None`,
    /// so that the Runner finds its own. A choice that stopped working is not used either.
    pub(super) async fn opencode_for(&self, host: &str, ws: &Workspace) -> Option<String> {
        if host == switchyard_proto::LOCAL_HOST {
            let engine = self.arc();
            return tokio::task::spawn_blocking(move || engine.program(AgentKind::Opencode).path)
                .await
                .ok()
                .flatten();
        }
        self.chosen_program_on(host, ws, AgentKind::Opencode)
            .await
            .ok()
            .flatten()
    }

    /// `hosts.check` of another computer, with the programs that agents start with there.
    pub(crate) async fn check_clis_on(
        &self,
        host: &str,
    ) -> Result<Vec<switchyard_proto::CliCheck>, String> {
        let ws = self.workspace(host).map_err(|e| e.message)?;
        // The Runner is asked with one place for each kind, by name.
        // OpenCode is asked about only when it is named, "" for the one that is found there.
        let (mut chosen, mut problems) = ([None, None, Some(String::new())], Vec::new());
        for agent in program_kinds() {
            match self.asked_program_on(host, &ws, agent).await {
                Ok(path) => match agent {
                    AgentKind::Claude => chosen[0] = path,
                    AgentKind::Codex => chosen[1] = path,
                    AgentKind::Opencode => chosen[2] = Some(path.unwrap_or_default()),
                },
                Err(problem) => problems.push((agent, problem)),
            }
        }
        let mut clis = ws.check_clis(chosen).await.map_err(|e| e.0)?;
        let third = clis.iter().position(|c| c.agent == AgentKind::Opencode);
        let third = check_row(third.map(|at| clis.remove(at)));
        clis.push(third);
        for (agent, (problem, unasked)) in problems {
            if let Some(entry) = clis.iter_mut().find(|c| c.agent == agent) {
                *entry = unusable(agent, Some(problem));
                // The program may well be there.
                entry.found = unasked;
            }
        }
        Ok(clis)
    }

    /// Blocks while the owner's shell starts.
    pub(crate) fn program(&self, agent: AgentKind) -> AgentProgram {
        let overridden = self.kind_executable(agent);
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
            program_kinds()
                .map(|a| engine.program(a))
                .collect::<Vec<_>>()
        })
        .await
        .map_err(internal)?;
        to_value(&list)
    }
}
