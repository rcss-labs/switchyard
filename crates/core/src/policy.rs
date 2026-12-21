//! The only place Core touches `switchyard-policies`, so the crate's API can settle without
//! rippling through the engine.

use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;
use switchyard_policies as p;
use switchyard_proto::{
    Approval, ApprovalDecision, Capability, HookCheck, HookVerdict, PolicyProfile, RuleMode,
};

pub fn balanced_profile() -> PolicyProfile {
    p::balanced_profile()
}

pub struct Evaluation {
    pub verdict: HookVerdict,
    /// What the approval card shows: the command, path or URL behind the verdict.
    pub detail: String,
}

/// Session-wide grants come from stored approvals decided `session` or `always`, so they
/// survive restarts. Each yields a grant for exactly the approved detail, which is the only kind
/// that lifts an ask floor. A capability-wide grant is added for `session` only where one is
/// safe: never for `local_commands`, where an approved unknown command must not open the door to
/// every command.
pub fn grants_from(approvals: &[Approval]) -> Vec<p::Grant> {
    let mut grants = Vec::new();
    for a in approvals {
        match a.decision {
            Some(ApprovalDecision::Session) => {
                grants.push(p::Grant {
                    capability: a.capability,
                    detail: Some(a.detail.clone()),
                });
                if a.capability != Capability::LocalCommands {
                    grants.push(p::Grant {
                        capability: a.capability,
                        detail: None,
                    });
                }
            }
            Some(ApprovalDecision::Always) => {
                grants.push(p::Grant {
                    capability: a.capability,
                    detail: Some(a.detail.clone()),
                });
            }
            _ => {}
        }
    }
    grants
}

pub fn exact_grant(capability: Capability, detail: &str) -> p::Grant {
    p::Grant {
        capability,
        detail: Some(detail.to_string()),
    }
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
    // The verdict's reason names the item that decided it; its detail is what a grant must match.
    let items = p::classify(check, &ctx);
    let detail = items
        .iter()
        .find(|c| verdict.reason == format!("{:?}: {}", c.capability, c.detail))
        .or_else(|| {
            items
                .iter()
                .find(|c| c.capability == verdict.capability && !c.detail.is_empty())
        })
        .cloned()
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

pub fn validate_overrides(
    profile: &PolicyProfile,
    overrides: &BTreeMap<Capability, RuleMode>,
) -> Result<(), String> {
    p::validate_overrides(profile, overrides).map_err(|e| format!("{e:?}"))
}

pub use p::SandboxPaths;

/// Claude Code's settings for one session. The OS sandbox is on unless `sandbox` is false.
pub fn claude_settings(
    yard: &str,
    session_id: &str,
    profile: &PolicyProfile,
    workspace: &Path,
    paths: &SandboxPaths,
    sandbox: bool,
) -> Value {
    p::claude_settings(yard, session_id, workspace, profile, paths, sandbox)
}

pub struct CodexFiles {
    pub args: Vec<String>,
    pub config_toml: String,
    pub profile_name: String,
}

pub fn codex_config(
    yard: &str,
    session_id: &str,
    profile: &PolicyProfile,
    workspace: &Path,
    home: &Path,
    paths: &SandboxPaths,
) -> CodexFiles {
    let launch = p::codex_config(yard, session_id, workspace, profile, home, paths);
    CodexFiles {
        args: launch.args,
        config_toml: launch.config_toml,
        profile_name: launch.profile_name,
    }
}
