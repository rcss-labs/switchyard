//! Switching the engine of an agent (docs/api.md, "Switching the engine"): the tabs of its engines
//! and the order of the limit switch. No GTK and no I/O.

use crate::agent_kinds::{self, Kind};
use chrono::{DateTime, Utc};
use switchyard_proto::{EngineChoice, Session};

/// One engine of an agent, as its tab shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct Tab {
    pub agent: Kind,
    pub name: String,
    /// The engine that works now.
    pub working: bool,
    /// An engine that a switch paused; the conversation stays.
    pub paused: bool,
    /// When the limit of this engine resets, if it stopped at its limit.
    pub resets_at: Option<DateTime<Utc>>,
}

/// The tabs of an agent, in the order of first use. A session with one engine has one tab. An
/// engine that the shared types do not list is left out, unless it is the working one.
pub fn tabs(session: &Session) -> Vec<Tab> {
    let working_kind = agent_kinds::kind_of(session);
    if session.engines.is_empty() {
        return vec![tab(working_kind, true, None)];
    }
    session
        .engines
        .iter()
        .filter_map(|engine| {
            let kind = agent_kinds::tab_kind(engine);
            let working = kind == working_kind;
            if kind.shared().is_none() && !working {
                return None;
            }
            Some(tab(kind, working, engine.limit_resets_at))
        })
        .collect()
}

fn tab(agent: Kind, working: bool, resets_at: Option<DateTime<Utc>>) -> Tab {
    Tab {
        agent,
        name: agent_kinds::name(agent).to_string(),
        working,
        paused: !working,
        resets_at,
    }
}

/// Moves the engine at `index` by `by` places in the order of the limit switch. The place is kept
/// within the list, and an index past the end changes nothing.
pub fn move_choice(order: &mut Vec<EngineChoice>, index: usize, by: isize) {
    if index >= order.len() {
        return;
    }
    let last = order.len() as isize - 1;
    let target = (index as isize + by).clamp(0, last) as usize;
    let choice = order.remove(index);
    order.insert(target, choice);
}
