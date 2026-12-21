//! TEMPORARY STUB of the policies API (task/policies is still in progress).
//!
//! Signatures follow the red-phase stub on task/policies. The real crate replaces this
//! file when it lands; Core touches the crate only through `switchyard_core::policy`.
//! The logic here is just enough for Core's own tests and e2e to see allow / ask / block.
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use switchyard_proto::model::*;
use switchyard_proto::rpc::*;

pub struct Context {
    pub workspace_root: PathBuf,
    pub own_branch: Option<String>,
    pub profile: PolicyProfile,
    pub extra_writable_roots: Vec<PathBuf>,
}
impl Context {
    pub fn new(w: PathBuf, b: Option<String>, p: PolicyProfile) -> Self {
        Self { workspace_root: w, own_branch: b, profile: p, extra_writable_roots: vec![] }
    }
}
#[derive(Debug, Clone, PartialEq)]
pub struct Classified {
    pub capability: Capability,
    pub detail: String,
}
#[derive(Debug, Clone)]
pub struct Grant {
    pub capability: Capability,
    pub detail: Option<String>,
}
#[derive(Debug)]
pub enum PolicyError {
    NotApprovable { capability: Capability },
}
pub struct HookOutput {
    pub stdout: Value,
    pub exit_code: i32,
}
pub struct CodexLaunch {
    pub args: Vec<String>,
    pub config_toml: String,
    pub profile_name: String,
}

fn rule(mode: RuleMode, approvable: bool) -> CapabilityRule {
    CapabilityRule { mode, approvable }
}

pub fn balanced_profile() -> PolicyProfile {
    use Capability::*;
    use RuleMode::*;
    let rows = [
        (WorkspaceFiles, Allow, true),
        (LocalCommands, Allow, true),
        (FilesOutsideWorkspace, Ask, true),
        (GitPushOwnBranch, Ask, true),
        (OpenDraftPr, Ask, true),
        (MarkPrReady, Ask, true),
        (PushProtectedOrMerge, Block, false),
        (AwsRead, Allow, true),
        (AwsWriteNonprod, Ask, true),
        (AwsWriteProd, Block, false),
        (TerraformPlan, Allow, true),
        (TerraformApply, Block, false),
        (UseCredentialHelpers, Allow, true),
        (ReadRawSecrets, Block, false),
        (WriteBackComments, Ask, true),
        (NetworkOutsideAllowlist, Ask, true),
        (InstallSystemPackages, Ask, true),
    ];
    PolicyProfile {
        name: "balanced".into(),
        rules: rows.into_iter().map(|(c, m, a)| (c, rule(m, a))).collect(),
        network_allowlist: vec![],
        protected_branches: vec!["main".into(), "master".into()],
        prod_aws_profiles: vec![],
        credential_bindings: vec![],
    }
}

fn command_of(check: &HookCheck) -> Option<&str> {
    check.tool_input.get("command").and_then(Value::as_str)
}

pub fn classify(check: &HookCheck, _: &Context) -> Vec<Classified> {
    let detail = command_of(check).unwrap_or_default().to_string();
    let capability = match command_of(check) {
        Some(c) if c.contains("git push") => Capability::GitPushOwnBranch,
        Some(c) if c.contains("terraform apply") => Capability::TerraformApply,
        _ => Capability::LocalCommands,
    };
    vec![Classified { capability, detail }]
}

pub fn evaluate(
    check: &HookCheck,
    ctx: &Context,
    overrides: &BTreeMap<Capability, RuleMode>,
    grants: &[Grant],
) -> HookVerdict {
    let class = classify(check, ctx).remove(0);
    let base = ctx.profile.rules.get(&class.capability).cloned().unwrap_or(rule(RuleMode::Ask, true));
    let mut mode = overrides.get(&class.capability).copied().filter(|_| base.approvable).unwrap_or(base.mode);
    if mode == RuleMode::Ask && base.approvable && grants.iter().any(|g| g.capability == class.capability) {
        mode = RuleMode::Allow;
    }
    HookVerdict { mode, capability: class.capability, reason: format!("{:?}", class.capability), approval_id: None }
}

pub fn validate_overrides(profile: &PolicyProfile, overrides: &BTreeMap<Capability, RuleMode>) -> Result<(), PolicyError> {
    for (capability, mode) in overrides {
        let rule = profile.rules.get(capability);
        if rule.is_some_and(|r| !r.approvable && *mode != RuleMode::Block) {
            return Err(PolicyError::NotApprovable { capability: *capability });
        }
    }
    Ok(())
}

pub fn claude_settings(yard_path: &str, session_id: &str, _hook_path: &Path, _: &PolicyProfile) -> Value {
    serde_json::json!({
        "hooks": {"PreToolUse": [{"matcher": "*", "hooks": [{
            "type": "command",
            "command": format!("{yard_path} hook check --session {session_id}"),
            "timeout": 10, "onFailure": "block"}]}]}
    })
}
pub fn codex_config(_: &str, _: &str, _: &Path, _: &PolicyProfile, _: &Path) -> CodexLaunch {
    CodexLaunch { args: vec![], config_toml: String::new(), profile_name: String::new() }
}
