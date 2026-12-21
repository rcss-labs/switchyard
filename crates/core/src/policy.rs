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
    /// The host the deciding item would open, from the classification.
    pub host: Option<String>,
}

/// Session-wide grants come from stored approvals decided `session` or `always`, so they
/// survive restarts. Each yields a grant for exactly the approved detail, which is the only kind
/// that lifts an ask floor. A capability-wide grant is added for `session` only where one is
/// safe: never for `local_commands`, where an approved unknown command must not open the door to
/// every command.
/// Does "allow for this session" cover the whole capability? Not for local commands (an approved
/// unknown command must not open every command) and not for the network (a host approved for one
/// call is that host: WebFetch runs outside the sandbox, and each other host is its own decision).
/// Every other capability is the same kind of decision wherever it applies, so it stays wide.
fn session_wide_capability(capability: Capability) -> bool {
    !matches!(
        capability,
        Capability::LocalCommands | Capability::NetworkOutsideAllowlist
    )
}

pub fn grants_from(approvals: &[Approval]) -> Vec<p::Grant> {
    let mut grants = Vec::new();
    for a in approvals {
        // An approval covers exactly the parts it lists: the first and every `also`.
        let parts = std::iter::once((a.capability, a.detail.as_str()))
            .chain(a.also.iter().map(|g| (g.capability, g.detail.as_str())));
        for (capability, detail) in parts {
            match a.decision {
                Some(ApprovalDecision::Session) => {
                    grants.push(p::Grant {
                        capability,
                        detail: Some(detail.to_string()),
                    });
                    if session_wide_capability(capability) {
                        grants.push(p::Grant {
                            capability,
                            detail: None,
                        });
                    }
                }
                Some(ApprovalDecision::Always) => {
                    grants.push(p::Grant {
                        capability,
                        detail: Some(detail.to_string()),
                    });
                }
                _ => {}
            }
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
    origin_url: Option<String>,
) -> Evaluation {
    let mut ctx = p::Context::new(workspace.to_path_buf(), branch, profile);
    ctx.origin_url = origin_url;
    let verdict = p::evaluate(check, &ctx, overrides, grants);
    // The verdict's reason names the item that decided it; its detail is what a grant must match.
    let items = p::classify(check, &ctx);
    let chosen = items
        .iter()
        .find(|c| verdict.reason == format!("{}: {}", c.capability.label(), c.detail))
        .or_else(|| {
            items
                .iter()
                .find(|c| c.capability == verdict.capability && !c.detail.is_empty())
        })
        .cloned();
    let host = chosen.as_ref().and_then(|c| c.host.clone());
    let detail = chosen
        .map(|c| c.detail)
        .unwrap_or_else(|| fallback_detail(check));
    Evaluation {
        verdict,
        detail,
        host,
    }
}

/// Every gated part of a check as (capability, exact detail), for using up approved-once grants.
pub fn parts_of(
    check: &HookCheck,
    workspace: &Path,
    branch: Option<String>,
    profile: PolicyProfile,
) -> Vec<(Capability, String)> {
    let ctx = p::Context::new(workspace.to_path_buf(), branch, profile);
    p::classify(check, &ctx)
        .into_iter()
        .map(|c| (c.capability, c.detail))
        .collect()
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
    read_only: bool,
) -> CodexFiles {
    let make = if read_only {
        p::codex_config_read_only
    } else {
        p::codex_config
    };
    let launch = make(yard, session_id, workspace, profile, home, paths);
    CodexFiles {
        args: launch.args,
        config_toml: launch.config_toml,
        profile_name: launch.profile_name,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use switchyard_proto::GatedPart;

    #[test]
    fn an_approval_grants_exactly_its_listed_parts() {
        let approval = Approval {
            host: None,
            id: "a".into(),
            session_id: "s".into(),
            capability: Capability::LocalCommands,
            detail: "make one".into(),
            requested_at: Utc::now(),
            decision: Some(ApprovalDecision::Session),
            answered_from: None,
            note: None,
            decided_at: None,
            also: vec![GatedPart {
                capability: Capability::LocalCommands,
                detail: "make two".into(),
                host: None,
            }],
            warning: None,
        };
        let details: Vec<Option<String>> = grants_from(&[approval])
            .into_iter()
            .map(|g| g.detail)
            .collect();
        assert_eq!(
            details,
            vec![Some("make one".to_string()), Some("make two".to_string())],
            "exact grants for both parts and nothing wider for local commands"
        );
    }
}
