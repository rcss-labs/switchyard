//! What the kinds of agent can do, as Core and the apps ask it.

use super::*;
use switchyard_proto::kinds::{self, Abilities, AgentKinds, KindOnWire};
use switchyard_proto::{AgentKind, Host};

/// What an agent of this kind can do.
pub(super) fn can(kind: AgentKind) -> &'static Abilities {
    &kinds::of(kind).abilities
}

/// The kinds whose program is looked for and shown.
pub(super) fn program_kinds() -> impl Iterator<Item = AgentKind> {
    AgentKind::ALL.iter().copied()
}

/// The kinds that tell the limits of a plan.
pub(super) fn limit_kinds() -> impl Iterator<Item = AgentKind> {
    program_kinds().filter(|&kind| can(kind).limits)
}

/// The kinds that answer Switchyard's own short questions.
pub(super) fn question_kinds() -> impl Iterator<Item = AgentKind> {
    program_kinds().filter(|&kind| can(kind).short_questions)
}

/// The owner's choice of a program on this computer, as Settings keep it.
pub(super) fn settings_path(settings: &Settings, kind: AgentKind) -> &str {
    match kind {
        AgentKind::Claude => &settings.claude_path,
        AgentKind::Codex => &settings.codex_path,
        AgentKind::Opencode => &settings.opencode_path,
    }
}

/// The owner's choice of a program on another computer.
pub(super) fn host_kind_setting(host: &Host, kind: AgentKind) -> Option<String> {
    match kind {
        AgentKind::Claude => host.claude_path.clone(),
        AgentKind::Codex => host.codex_path.clone(),
        AgentKind::Opencode => host.opencode_path.clone(),
    }
}

impl Engine {
    /// The program that the configuration of Core names in place of the one that is found.
    pub(super) fn kind_executable(&self, kind: AgentKind) -> Option<String> {
        match kind {
            AgentKind::Claude => self.cfg.claude_executable.clone(),
            AgentKind::Codex => self.cfg.codex_executable.clone(),
            // The configuration of Core cannot name one yet.
            AgentKind::Opencode => None,
        }
    }

    pub(super) fn kind_setting(&self, kind: AgentKind) -> String {
        settings_path(&self.settings(), kind).to_string()
    }

    pub(crate) fn agents_kinds(&self) -> ApiResult {
        to_value(&AgentKinds {
            kinds: kinds::built().map(KindOnWire::from).collect(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use switchyard_proto::{Host, HostStatus};

    #[test]
    fn each_kind_finds_its_setting_and_its_host_path() {
        let settings = Settings {
            claude_path: "/s/claude".into(),
            codex_path: "/s/codex".into(),
            opencode_path: "/s/opencode".into(),
            ..Default::default()
        };
        let host = Host {
            name: "box".into(),
            ssh_target: "me@box".into(),
            daemon_version: None,
            status: HostStatus::Connecting,
            update_command: None,
            claude_path: Some("/h/claude".into()),
            codex_path: Some("/h/codex".into()),
            opencode_path: Some("/h/opencode".into()),
        };
        for &kind in AgentKind::ALL {
            let program = kinds::of(kind).program;
            assert_eq!(settings_path(&settings, kind), format!("/s/{program}"));
            assert_eq!(
                host_kind_setting(&host, kind),
                Some(format!("/h/{program}"))
            );
        }
    }

    #[test]
    fn the_lists_of_agents_come_from_the_table() {
        let that = |has: fn(&Abilities) -> bool| -> Vec<&str> {
            kinds::built()
                .filter(|row| has(&row.abilities))
                .map(|row| row.wire)
                .collect()
        };
        let words = |list: Vec<AgentKind>| -> Vec<&str> {
            list.into_iter().map(|k| kinds::of(k).wire).collect()
        };
        assert_eq!(words(program_kinds().collect()), that(|_| true));
        assert_eq!(words(limit_kinds().collect()), that(|a| a.limits));
        assert_eq!(
            words(question_kinds().collect()),
            that(|a| a.short_questions)
        );
    }
}
