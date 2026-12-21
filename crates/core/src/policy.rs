//! The only place Core touches `switchyard-policies`, so the crate's API can settle without
//! rippling through the engine.

use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;
use switchyard_policies as p;
use switchyard_proto::{Approval, ApprovalDecision, Capability, HookCheck, HookVerdict, PolicyProfile, RuleMode};

pub fn balanced_profile() -> PolicyProfile {
    p::balanced_profile()
}

pub struct Evaluation {
    pub verdict: HookVerdict,
    /// What the approval card shows: the command, path or URL behind the verdict.
    pub detail: String,
}

/// Session-wide grants come from stored approvals decided `session`, so they survive restarts.
pub fn grants_from(approvals: &[Approval]) -> Vec<p::Grant> {
    approvals
        .iter()
        .filter(|a| a.decision == Some(ApprovalDecision::Session))
        .map(|a| p::Grant { capability: a.capability, detail: None })
        .collect()
}

pub fn evaluate(
    check: &HookCheck,
    workspace: &Path,
    branch: Option<String>,
    profile: PolicyProfile,
    overrides: &BTreeMap<Capability, RuleMode>,
    grants: &[p::Grant],
) -> Evaluation {
    let ctx = p::Context::new(workspace.to_path_buf(), branch, profile);
    let verdict = p::evaluate(check, &ctx, overrides, grants);
    let detail = p::classify(check, &ctx)
        .into_iter()
        .find(|c| c.capability == verdict.capability && !c.detail.is_empty())
        .map(|c| c.detail)
        .unwrap_or_else(|| fallback_detail(check));
    Evaluation { verdict, detail }
}

/// Used when the classifier has no detail: the command, path or URL in the tool input.
pub fn fallback_detail(check: &HookCheck) -> String {
    for key in ["command", "file_path", "path", "url", "notebook_path"] {
        if let Some(v) = check.tool_input.get(key).and_then(Value::as_str) {
            return v.to_string();
        }
    }
    check.tool_name.clone()
}

pub fn validate_overrides(profile: &PolicyProfile, overrides: &BTreeMap<Capability, RuleMode>) -> Result<(), String> {
    p::validate_overrides(profile, overrides).map_err(|e| format!("{e:?}"))
}

pub fn claude_settings(yard: &str, session_id: &str, profile: &PolicyProfile) -> Value {
    p::claude_settings(yard, session_id, Path::new(yard), profile)
}

pub struct CodexFiles {
    pub args: Vec<String>,
    pub config_toml: String,
}

pub fn codex_config(yard: &str, session_id: &str, profile: &PolicyProfile, workspace: &Path) -> CodexFiles {
    let launch = p::codex_config(yard, session_id, Path::new(yard), profile, workspace);
    CodexFiles { args: launch.args, config_toml: launch.config_toml }
}
