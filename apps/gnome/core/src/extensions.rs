//! Skills and plugins (design 12.6): filters, labels and the wording of confirmations.

use switchyard_proto::*;

/// Said after every change: Core applies it to the CLI's config, running agents read it at start.
pub const RESTART_NOTE: &str = "Running agents pick this up after a restart.";

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ExtensionFilter {
    pub agent: Option<AgentKind>,
    pub kind: Option<ExtensionKind>,
    pub scope: Option<ExtensionScope>,
    pub text: String,
}

pub fn kind_label(kind: ExtensionKind) -> &'static str {
    match kind {
        ExtensionKind::Plugin => "Plugin",
        ExtensionKind::Skill => "Skill",
    }
}

pub fn scope_label(scope: ExtensionScope) -> &'static str {
    match scope {
        ExtensionScope::User => "User",
        ExtensionScope::Project => "Project",
        ExtensionScope::Local => "Local",
        ExtensionScope::Plugin => "From a plugin",
        ExtensionScope::Builtin => "Built in",
    }
}

pub fn filter_extensions<'a>(
    list: &'a [Extension],
    filter: &ExtensionFilter,
) -> Vec<&'a Extension> {
    let query = filter.text.trim().to_lowercase();
    let mut out: Vec<&Extension> = list
        .iter()
        .filter(|e| filter.agent.is_none_or(|a| e.agent == a))
        .filter(|e| filter.kind.is_none_or(|k| e.kind == k))
        .filter(|e| filter.scope.is_none_or(|s| e.scope == s))
        .filter(|e| {
            query.is_empty()
                || e.name.to_lowercase().contains(&query)
                || e.description.to_lowercase().contains(&query)
        })
        .collect();
    out.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then(a.id.cmp(&b.id))
    });
    out
}

/// "hooks and MCP servers" from the `runs_code` parts Core reports.
pub fn runs_code_phrase(parts: &[String]) -> String {
    let names: Vec<String> = parts
        .iter()
        .map(|p| match p.as_str() {
            "hooks" => "hooks".to_string(),
            "mcp_servers" => "MCP servers".to_string(),
            other => other.replace('_', " "),
        })
        .collect();
    match names.as_slice() {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExtensionAction {
    Install,
    Enable,
    Update,
}

/// Text for the confirmation before an install, enable or update. None means no extra warning is needed.
/// An install always warns, because the plugin list does not say what a plugin contains.
pub fn confirmation_warning(_action: ExtensionAction, runs_code: &[String]) -> Option<String> {
    if runs_code.is_empty() {
        return None;
    }
    Some(format!(
        "This runs {} {SANDBOX_NOTE}. Continue only if you trust it.",
        runs_code_phrase(runs_code)
    ))
}

const SANDBOX_NOTE: &str = "outside the agent's sandbox, with your access to this computer";

/// The confirmation before installing. `None` for `runs_code` means Core cannot tell before the
/// install, which is said plainly; an empty list means no warning; otherwise the parts are named.
pub fn install_warning(runs_code: Option<&[String]>) -> Option<String> {
    match runs_code {
        None => Some(
            "This plugin may run code outside the agent's sandbox. Switchyard can't tell before it's installed."
                .to_string(),
        ),
        Some(parts) => confirmation_warning(ExtensionAction::Install, parts),
    }
}

/// Why a switch or a button is unavailable, for the tooltip. None when it is available.
pub fn toggle_blocked_reason(ext: &Extension) -> Option<&'static str> {
    (!ext.can_toggle).then_some("The CLI offers no way to switch this on or off")
}

pub fn remove_blocked_reason(ext: &Extension) -> Option<&'static str> {
    (!ext.can_remove).then_some(
        "This can only be removed by whoever manages it, for example the plugin that provides it",
    )
}

pub fn parent_name<'a>(ext: &Extension, all: &'a [Extension]) -> Option<&'a str> {
    let id = ext.plugin_id.as_ref()?;
    all.iter().find(|e| &e.id == id).map(|e| e.name.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::sample_data;

    #[test]
    fn filters_combine_and_text_matches_name_and_description() {
        let all = sample_data().extensions;
        assert!(all.len() >= 4);
        let skills = filter_extensions(
            &all,
            &ExtensionFilter {
                kind: Some(ExtensionKind::Skill),
                ..Default::default()
            },
        );
        assert!(!skills.is_empty() && skills.iter().all(|e| e.kind == ExtensionKind::Skill));
        let codex = filter_extensions(
            &all,
            &ExtensionFilter {
                agent: Some(AgentKind::Codex),
                ..Default::default()
            },
        );
        assert!(codex.iter().all(|e| e.agent == AgentKind::Codex));
        let found = filter_extensions(
            &all,
            &ExtensionFilter {
                text: " REVIEW ".into(),
                ..Default::default()
            },
        );
        assert!(!found.is_empty());
        assert!(filter_extensions(
            &all,
            &ExtensionFilter {
                text: "zzzz-none".into(),
                ..Default::default()
            }
        )
        .is_empty());
        let user_plugins = filter_extensions(
            &all,
            &ExtensionFilter {
                scope: Some(ExtensionScope::User),
                kind: Some(ExtensionKind::Plugin),
                ..Default::default()
            },
        );
        assert!(user_plugins
            .iter()
            .all(|e| e.scope == ExtensionScope::User && e.kind == ExtensionKind::Plugin));
    }

    #[test]
    fn code_running_parts_are_named_plainly() {
        let parts = vec!["hooks".to_string(), "mcp_servers".to_string()];
        let text = confirmation_warning(ExtensionAction::Enable, &parts).unwrap();
        assert!(text.contains("hooks and MCP servers"));
        assert!(text.contains("outside the agent's sandbox"));
        assert!(text.contains("your access"));
    }

    #[test]
    fn enabling_something_harmless_needs_no_warning() {
        assert!(confirmation_warning(ExtensionAction::Enable, &[]).is_none());
        assert!(confirmation_warning(ExtensionAction::Update, &[]).is_none());
    }

    #[test]
    fn install_warning_follows_what_core_knows_about_the_plugin() {
        assert_eq!(
            install_warning(None).unwrap(),
            "This plugin may run code outside the agent's sandbox. Switchyard can't tell before it's installed."
        );
        assert!(install_warning(Some(&[])).is_none());
        let listed = install_warning(Some(&["hooks".to_string()])).unwrap();
        assert!(listed.contains("hooks") && listed.contains("outside the agent's sandbox"));
    }

    #[test]
    fn can_toggle_and_can_remove_are_respected() {
        let mut e = sample_data().extensions.remove(0);
        e.can_toggle = false;
        e.can_remove = false;
        assert!(toggle_blocked_reason(&e).is_some() && remove_blocked_reason(&e).is_some());
        e.can_toggle = true;
        e.can_remove = true;
        assert!(toggle_blocked_reason(&e).is_none() && remove_blocked_reason(&e).is_none());
    }

    #[test]
    fn a_skill_names_its_parent_plugin() {
        let all = sample_data().extensions;
        let skill = all.iter().find(|e| e.plugin_id.is_some()).unwrap();
        assert!(parent_name(skill, &all).is_some());
    }
}
