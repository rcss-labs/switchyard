//! The default profile, override validation and effective-mode lookup.

use std::collections::BTreeMap;

use switchyard_proto::model::{Capability, CapabilityRule, PolicyProfile, RuleMode};

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum PolicyError {
    #[error("{capability:?} is blocked by admin settings and cannot be loosened to {requested:?}")]
    NotApprovable {
        capability: Capability,
        requested: RuleMode,
    },
}

/// Strictness order used everywhere: allow < ask < block.
pub fn strictness(mode: RuleMode) -> u8 {
    match mode {
        RuleMode::Allow => 0,
        RuleMode::Ask => 1,
        RuleMode::Block => 2,
    }
}

/// Exactly the table in design 8.1. Blocked rows are not approvable.
pub fn balanced_profile() -> PolicyProfile {
    use Capability::*;
    use RuleMode::*;
    let table = [
        (WorkspaceFiles, Allow),
        (LocalCommands, Allow),
        (FilesOutsideWorkspace, Ask),
        (GitPushOwnBranch, Allow),
        (OpenDraftPr, Allow),
        (MarkPrReady, Ask),
        (PushProtectedOrMerge, Block),
        (AwsRead, Allow),
        (AwsWriteNonprod, Ask),
        (AwsWriteProd, Block),
        (TerraformPlan, Allow),
        (TerraformApply, Block),
        (UseCredentialHelpers, Allow),
        (ReadRawSecrets, Block),
        (WriteBackComments, Allow),
        (NetworkOutsideAllowlist, Ask),
        (InstallSystemPackages, Ask),
        (TamperWithGuardrails, Block),
    ];
    let rules: BTreeMap<_, _> = table
        .into_iter()
        .map(|(capability, mode)| {
            (
                capability,
                CapabilityRule {
                    mode,
                    approvable: mode != Block,
                },
            )
        })
        .collect();
    debug_assert_eq!(rules.len(), Capability::ALL.len());
    PolicyProfile {
        name: "balanced".into(),
        rules,
        network_allowlist: [
            "github.com",
            "api.github.com",
            // raw files and release assets only; user content hosts (gist, avatars, user-images)
            // would be an upload target for anyone
            "raw.githubusercontent.com",
            "objects.githubusercontent.com",
            "registry.npmjs.org",
            "pypi.org",
            "files.pythonhosted.org",
            "crates.io",
            "index.crates.io",
            "static.crates.io",
            "proxy.golang.org",
            "sum.golang.org",
        ]
        .map(String::from)
        .to_vec(),
        protected_branches: ["main", "master", "develop", "production", "release/*"]
            .map(String::from)
            .to_vec(),
        prod_aws_profiles: Vec::new(),
        credential_bindings: Vec::new(),
        mcp_allowlist: Vec::new(),
        aws_regions: Vec::new(),
    }
}

/// The rule for a capability. A row missing from the profile is an approvable ask, except
/// tampering with the guardrails, which stays blocked so older saved profiles are not weakened.
pub fn rule_for(profile: &PolicyProfile, capability: Capability) -> CapabilityRule {
    profile
        .rules
        .get(&capability)
        .cloned()
        .unwrap_or(match capability {
            Capability::TamperWithGuardrails => CapabilityRule {
                mode: RuleMode::Block,
                approvable: false,
            },
            _ => CapabilityRule {
                mode: RuleMode::Ask,
                approvable: true,
            },
        })
}

/// Rejects an override that loosens a rule admin settings mark as not approvable.
/// Tightening, keeping and loosening approvable rules are all fine.
pub fn validate_overrides(
    profile: &PolicyProfile,
    overrides: &BTreeMap<Capability, RuleMode>,
) -> Result<(), PolicyError> {
    for (&capability, &requested) in overrides {
        let rule = rule_for(profile, capability);
        if !rule.approvable && strictness(requested) < strictness(rule.mode) {
            return Err(PolicyError::NotApprovable {
                capability,
                requested,
            });
        }
    }
    Ok(())
}

/// Mode after applying overrides. Overrides that fail validation are ignored.
pub fn effective_rule_mode(
    profile: &PolicyProfile,
    capability: Capability,
    overrides: &BTreeMap<Capability, RuleMode>,
) -> (RuleMode, bool) {
    let rule = rule_for(profile, capability);
    match overrides.get(&capability) {
        Some(&requested) if rule.approvable || strictness(requested) >= strictness(rule.mode) => {
            (requested, rule.approvable)
        }
        _ => (rule.mode, rule.approvable),
    }
}
