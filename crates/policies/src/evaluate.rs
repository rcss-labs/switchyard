//! Turns classifications into one verdict: block > ask > allow.

use std::collections::BTreeMap;

use switchyard_proto::model::{Capability, GatedPart, RuleMode};
use switchyard_proto::rpc::{HookCheck, HookVerdict};

use crate::classify::{classify, Classified, Context, Floor};
use crate::profile::{effective_rule_mode, strictness};

/// "Allow for this agent". `detail: None` covers a whole capability; `Some` only that exact detail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grant {
    pub capability: Capability,
    pub detail: Option<String>,
    /// Used up by one call (Codex's armed retry). Only such a grant lifts [`Floor::AskAlways`].
    pub once: bool,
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
    if item.floor == Floor::AskAlways {
        // a decision for the session never covers it: it is asked about every time
        let once = grants.iter().any(|g| {
            g.once
                && g.capability == item.capability
                && g.detail.as_deref() == Some(item.detail.as_str())
        });
        return if approvable && once {
            RuleMode::Allow
        } else if strictness(mode) < strictness(RuleMode::Ask) || mode == RuleMode::Allow {
            RuleMode::Ask
        } else {
            mode
        };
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
            also: Vec::new(),
            no_dialog: false,
            in_opened_folder: false,
        };
    }
    let modes: Vec<RuleMode> = items
        .iter()
        .map(|item| item_mode(item, ctx, overrides, session_grants))
        .collect();
    let mut best = 0;
    for (i, mode) in modes.iter().enumerate() {
        if strictness(*mode) > strictness(modes[best]) {
            best = i;
        }
    }
    let item = &items[best];
    // every other part that still needs a decision, so an approval card can list them all
    // Parts with the same capability and the same full detail are one question asked several
    // times; they are merged with a count, never dropped.
    let mut counted: Vec<(GatedPart, usize)> = Vec::new();
    let mut repeats_of_primary = 0;
    for (i, other) in items.iter().enumerate() {
        if i == best || modes[i] == RuleMode::Allow {
            continue;
        }
        if other.capability == item.capability && other.detail == item.detail {
            repeats_of_primary += 1;
            continue;
        }
        match counted
            .iter_mut()
            .find(|(p, _)| p.capability == other.capability && p.detail == other.detail)
        {
            Some((_, n)) => *n += 1,
            None => counted.push((
                GatedPart {
                    capability: other.capability,
                    detail: other.detail.clone(),
                    host: other.host.clone(),
                },
                1,
            )),
        }
    }
    let mut also: Vec<GatedPart> = Vec::new();
    if repeats_of_primary > 0 {
        also.push(GatedPart {
            capability: item.capability,
            detail: format!("{} (x{repeats_of_primary})", item.detail),
            host: item.host.clone(),
        });
    }
    also.extend(counted.into_iter().map(|(mut part, n)| {
        if n > 1 {
            part.detail = format!("{} (x{n})", part.detail);
        }
        part
    }));
    HookVerdict {
        mode: modes[best],
        capability: item.capability,
        reason: format!("{}: {}", item.capability.label(), item.detail),
        approval_id: None,
        also,
        no_dialog: false,
        in_opened_folder: false,
    }
}
