//! Turns classifications into one verdict: block > ask > allow.

use std::collections::BTreeMap;

use switchyard_proto::model::{Capability, RuleMode};
use switchyard_proto::rpc::{HookCheck, HookVerdict};

use crate::classify::{classify, Classified, Context, Floor};
use crate::profile::{effective_rule_mode, strictness};

/// "Allow for this agent". `detail: None` covers a whole capability; `Some` only that exact detail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grant {
    pub capability: Capability,
    pub detail: Option<String>,
}

fn item_mode(
    item: &Classified,
    ctx: &Context,
    overrides: &BTreeMap<Capability, RuleMode>,
    grants: &[Grant],
) -> RuleMode {
    if item.floor == Floor::Block {
        return RuleMode::Block;
    }
    let (mut mode, approvable) = effective_rule_mode(&ctx.profile, item.capability, overrides);
    let covers = |g: &&Grant| {
        g.capability == item.capability && g.detail.as_deref().is_none_or(|d| d == item.detail)
    };
    let exact = grants.iter().any(|g| {
        g.capability == item.capability && g.detail.as_deref() == Some(item.detail.as_str())
    });
    if approvable && grants.iter().any(|g| covers(&g)) {
        mode = RuleMode::Allow;
    }
    if item.floor == Floor::Ask
        && !(approvable && exact)
        && strictness(mode) < strictness(RuleMode::Ask)
    {
        mode = RuleMode::Ask;
    }
    mode
}

pub fn evaluate(
    check: &HookCheck,
    ctx: &Context,
    overrides: &BTreeMap<Capability, RuleMode>,
    session_grants: &[Grant],
) -> HookVerdict {
    let items = classify(check, ctx);
    if items.is_empty() {
        return HookVerdict {
            mode: RuleMode::Allow,
            capability: Capability::LocalCommands,
            reason: "nothing to check".into(),
            approval_id: None,
        };
    }
    let mut best: Option<(RuleMode, &Classified)> = None;
    for item in &items {
        let mode = item_mode(item, ctx, overrides, session_grants);
        let better = match &best {
            None => true,
            Some((m, _)) => strictness(mode) > strictness(*m),
        };
        if better {
            best = Some((mode, item));
        }
    }
    let (mode, item) = best.expect("items is not empty");
    HookVerdict {
        mode,
        capability: item.capability,
        reason: format!("{:?}: {}", item.capability, item.detail),
        approval_id: None,
    }
}
