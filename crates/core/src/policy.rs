//! The only place Core touches `switchyard-policies`, so the crate's API can settle without
//! rippling through the engine.

use serde_json::Value;
use std::collections::BTreeMap;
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
    /// The path an outside write would touch, when that write is the one thing the verdict asks
    /// about (no other gated part): what an approval could open a folder for.
    pub outside_write: Option<std::path::PathBuf>,
    /// The file outside the workspace that one of the agent's own file tools (not a shell command)
    /// would write, whatever is decided about it.
    pub file_tool_outside: Option<std::path::PathBuf>,
}

/// Grants from stored approvals decided `session` or `always`, so they survive restarts. Each
/// covers exactly the parts the owner was shown and nothing else of the same kind: one outside
/// file approved for the session must not open every outside file. Widening a whole capability is
/// a policy change (`always`, or the profile), which is a separate decision.
pub fn grants_from(approvals: &[Approval]) -> Vec<p::Grant> {
    approvals
        .iter()
        .filter(|a| {
            matches!(
                a.decision,
                Some(ApprovalDecision::Session | ApprovalDecision::Always)
            )
        })
        .flat_map(|a| {
            std::iter::once(exact_grant(a.capability, &a.detail))
                .chain(a.also.iter().map(|g| exact_grant(g.capability, &g.detail)))
        })
        .collect()
}

pub fn exact_grant(capability: Capability, detail: &str) -> p::Grant {
    p::Grant {
        capability,
        detail: Some(detail.to_string()),
    }
}

/// `items` is the call as its agent's computer classified it.
pub fn evaluate(
    check: &HookCheck,
    items: &[p::Classified],
    profile: &PolicyProfile,
    overrides: &BTreeMap<Capability, RuleMode>,
    grants: &[p::Grant],
) -> Evaluation {
    let verdict = p::decide(items, profile, overrides, grants);
    // The verdict's reason names the item that decided it; its detail is what a grant must match.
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
    let outside_write = chosen
        .as_ref()
        .filter(|c| {
            verdict.mode == RuleMode::Ask
                && verdict.also.is_empty()
                && c.capability == Capability::FilesOutsideWorkspace
        })
        .and_then(|c| c.outside_write.clone());
    let file_tool_outside = is_file_tool(&check.tool_name)
        .then(|| items.iter().find_map(|i| i.outside_write.clone()))
        .flatten();
    let detail = chosen
        .map(|c| c.detail)
        .unwrap_or_else(|| fallback_detail(check));
    Evaluation {
        verdict,
        detail,
        host,
        outside_write,
        file_tool_outside,
    }
}

/// Claude's tools that write files by themselves, outside its sandbox.
pub(crate) fn is_file_tool(name: &str) -> bool {
    matches!(name, "Write" | "Edit" | "MultiEdit" | "NotebookEdit")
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

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use switchyard_proto::GatedPart;

    #[test]
    fn a_session_approval_of_one_outside_file_does_not_open_the_others() {
        let approval = Approval {
            host: None,
            id: "a".into(),
            session_id: "s".into(),
            capability: Capability::FilesOutsideWorkspace,
            detail: "read outside workspace: /etc/hosts".into(),
            requested_at: Utc::now(),
            decision: Some(ApprovalDecision::Session),
            answered_from: None,
            note: None,
            decided_at: None,
            also: vec![],
            warning: None,
            folder: None,
        };
        let grants = grants_from(&[approval]);
        assert_eq!(grants.len(), 1, "{grants:?}");
        assert_eq!(
            grants[0].detail.as_deref(),
            Some("read outside workspace: /etc/hosts")
        );
    }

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
            folder: None,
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
