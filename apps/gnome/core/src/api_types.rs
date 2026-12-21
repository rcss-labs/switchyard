//! Result shapes from docs/api.md that `crates/proto` does not define yet.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use switchyard_proto::{AgentKind, Capability, Session};

/// A plugin offered by a marketplace. Core is adding `runs_code` (null when it cannot tell before
/// install); until proto has it this type reads it and treats a missing field as null.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AvailablePlugin {
    pub agent: AgentKind,
    pub name: String,
    pub marketplace: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub installed: bool,
    #[serde(default)]
    pub runs_code: Option<Vec<String>>,
}

/// Another gated part of the same command. Allowing the approval allows all of them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AlsoPart {
    pub capability: Capability,
    #[serde(default)]
    pub detail: String,
}

/// Reads `also` from a raw approval; missing or malformed means none.
pub fn also_of(approval: &Value) -> Vec<AlsoPart> {
    approval
        .get("also")
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default()
}

/// The fields of a policy profile that proto does not know yet (for example `mcp_allowlist`).
/// They are kept as received and sent back on save, so saving never drops them.
pub fn policy_extras(profile: &Value) -> Map<String, Value> {
    const KNOWN: &[&str] = &[
        "name",
        "rules",
        "network_allowlist",
        "protected_branches",
        "prod_aws_profiles",
        "credential_bindings",
    ];
    profile
        .as_object()
        .map(|o| {
            o.iter()
                .filter(|(k, _)| !KNOWN.contains(&k.as_str()))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect()
        })
        .unwrap_or_default()
}

/// The profile as sent to Core: what the editor produced, plus every field the editor does not know.
pub fn profile_for_save(profile: &impl Serialize, extras: &Map<String, Value>) -> Value {
    let mut value = serde_json::to_value(profile).unwrap_or(Value::Null);
    if let Some(object) = value.as_object_mut() {
        for (key, extra) in extras {
            object.insert(key.clone(), extra.clone());
        }
    }
    value
}

pub fn mcp_allowlist(extras: &Map<String, Value>) -> Vec<String> {
    extras
        .get("mcp_allowlist")
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default()
}

/// Connectors whose tokens Core stores (`connectors.set_token`).
pub const CONNECTOR_NAMES: &[&str] = &["jira", "github", "slack", "onepassword"];

pub fn connector_label(name: &str) -> &'static str {
    match name {
        "jira" => "Jira API token",
        "github" => "GitHub token",
        "slack" => "Slack token",
        "onepassword" => "1Password service account token",
        _ => "Connector token",
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct AttachCommand {
    pub argv: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct DiffResult {
    #[serde(default)]
    pub base: String,
    #[serde(default)]
    pub patch: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct MarkdownResult {
    #[serde(default)]
    pub markdown: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct FinishResult {
    pub session: Session,
    #[serde(default)]
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct AdminUnlock {
    pub admin_token: String,
    pub expires_at: chrono::DateTime<chrono::Utc>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct RefreshResult {
    #[serde(default)]
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct ExportResult {
    pub path: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_plugin_without_runs_code_reads_as_cannot_tell() {
        let p: AvailablePlugin =
            serde_json::from_value(json!({"agent": "claude", "name": "x", "marketplace": "m"}))
                .unwrap();
        assert_eq!(p.runs_code, None);
        let p: AvailablePlugin = serde_json::from_value(
            json!({"agent": "claude", "name": "x", "marketplace": "m", "runs_code": []}),
        )
        .unwrap();
        assert_eq!(p.runs_code, Some(vec![]));
    }

    #[test]
    fn also_defaults_to_empty_and_reads_every_part() {
        assert!(also_of(&json!({"id": "a"})).is_empty());
        let parts = also_of(
            &json!({"also": [{"capability": "git_push_own_branch", "detail": "git push"}, {"capability": "open_draft_pr", "detail": "curl x"}]}),
        );
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[1].detail, "curl x");
    }

    #[test]
    fn saving_a_profile_keeps_fields_the_editor_does_not_know() {
        let loaded = json!({"name": "p", "rules": {}, "mcp_allowlist": ["github__*"], "future": 1});
        let extras = policy_extras(&loaded);
        assert_eq!(mcp_allowlist(&extras), vec!["github__*".to_string()]);
        let saved = profile_for_save(&json!({"name": "p", "rules": {}}), &extras);
        assert_eq!(saved["mcp_allowlist"], json!(["github__*"]));
        assert_eq!(saved["future"], json!(1));
        // An edit of the list wins over what was loaded.
        let mut edited = extras.clone();
        edited.insert("mcp_allowlist".into(), json!(["jira__search"]));
        assert_eq!(
            profile_for_save(&json!({"name": "p"}), &edited)["mcp_allowlist"],
            json!(["jira__search"])
        );
    }
}
