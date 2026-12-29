//! The choice at a limit, of an agent and of Settings (docs/api.md, "Switching the engine"): the
//! words that say what it does, and the pending value while calls to Core are on their way. No GTK
//! and no I/O.

use crate::agent_kinds::{self, Kind};
use serde_json::Value;
use std::collections::HashMap;
use switchyard_proto::{AgentKind, EngineChoice, OnLimit};

const GIVEN_AWAY: &str =
    "At a limit the conversation is given to these engines and their providers without a question.";
const OPENCODE_NOTE: &str =
    "OpenCode tells no limits: nothing goes on by itself from it at its own limit.";

/// Whether an agent has its own choice; otherwise it follows Settings.
pub fn source_words(own: &Option<OnLimit>) -> &'static str {
    match own {
        Some(_) => "Set for this agent",
        None => "From Settings",
    }
}

/// The sentence for a switch that is turned on, and the words of each ticked engine that says what
/// it does without asking.
pub fn given_away(order: &[EngineChoice]) -> Vec<String> {
    let mut lines = vec![GIVEN_AWAY.to_string()];
    for choice in order.iter().filter(|choice| choice.used) {
        if let Some(words) = agent_kinds::asks_less(Kind::from(choice.agent)) {
            lines.push(words);
        }
    }
    lines
}

/// OpenCode ticked, with an engine that is ticked after it: nothing goes on from it by itself.
pub fn opencode_note(order: &[EngineChoice]) -> Option<&'static str> {
    let position = order
        .iter()
        .position(|choice| choice.used && choice.agent == AgentKind::Opencode)?;
    order[position + 1..]
        .iter()
        .any(|choice| choice.used)
        .then_some(OPENCODE_NOTE)
}

/// The key of the order of Settings among the remembered orders; no agent's id is like it.
pub const SETTINGS: &str = "settings";

fn unknown(choice: &Value) -> bool {
    let word = choice.get("agent").and_then(Value::as_str);
    word.is_some_and(|word| agent_kinds::shared(word).is_none())
}

/// Remembers, from what Core sent, the limit orders that name an engine this version does not know,
/// by the agent's id or `SETTINGS`: they are read without it, and a save has to put it back.
pub fn note_orders(orders: &mut HashMap<String, Vec<Value>>, value: &Value) {
    match value {
        Value::Object(map) => {
            let id = if map.contains_key("tmux_target") {
                map.get("id").and_then(Value::as_str)
            } else {
                (map.contains_key("on_limit") && map.contains_key("default_agent"))
                    .then_some(SETTINGS)
            };
            if let Some(id) = id {
                let order = map.get("on_limit").and_then(|v| v.get("order"));
                match order.and_then(Value::as_array) {
                    Some(order) if order.iter().any(unknown) => {
                        orders.insert(id.to_string(), order.clone());
                    }
                    _ => {
                        orders.remove(id);
                    }
                }
            }
            map.values().for_each(|v| note_orders(orders, v));
        }
        Value::Array(list) => list.iter().for_each(|v| note_orders(orders, v)),
        _ => {}
    }
}

/// Puts the engines that this version does not know back into an order that is sent, each at the
/// place it had.
pub fn keep_unknown(had: &[Value], sent: &mut Value) {
    let Some(sent) = sent.get_mut("order").and_then(Value::as_array_mut) else {
        return;
    };
    for (position, choice) in had.iter().enumerate().filter(|(_, c)| unknown(c)) {
        sent.insert(position.min(sent.len()), choice.clone());
    }
}

/// The value that a change of the choice shows at once, until Core has answered it. At most one call
/// to Core is in flight; a change made meanwhile builds on the pending value and is sent with the
/// next call.
#[derive(Debug, Default)]
pub struct Sync<T> {
    /// The newest value of the owner, not yet answered.
    pending: Option<T>,
    /// The value of the call in flight.
    sent: Option<T>,
}

impl<T: Clone + PartialEq> Sync<T> {
    /// What the rows show: the pending value, else what Core has.
    pub fn shown(&self, saved: &T) -> T {
        self.pending.clone().unwrap_or_else(|| saved.clone())
    }

    /// A change of the shown value. Returns the value to send now, or None while a call is in
    /// flight.
    pub fn change(&mut self, saved: &T, edit: impl FnOnce(T) -> T) -> Option<T> {
        let next = edit(self.shown(saved));
        self.pending = Some(next.clone());
        if self.sent.is_some() {
            return None;
        }
        self.sent = Some(next.clone());
        Some(next)
    }

    /// The answer to the call in flight. A failed call drops the pending value. After a good one the
    /// newest value is sent again when it differs from what was sent; otherwise it is dropped.
    pub fn answered(&mut self, ok: bool) -> Option<T> {
        let sent = self.sent.take();
        if !ok {
            self.pending = None;
            return None;
        }
        match self.pending.clone() {
            Some(pending) if Some(&pending) != sent.as_ref() => {
                self.sent = Some(pending.clone());
                Some(pending)
            }
            _ => {
                self.pending = None;
                None
            }
        }
    }
}

impl<T: Clone + PartialEq> Sync<T> {
    fn idle(&self) -> bool {
        self.pending.is_none() && self.sent.is_none()
    }
}

/// The pending choice of each agent, kept apart from any view so that closing the panel or showing
/// another agent loses nothing. Each agent has at most one call in flight, as in `Sync`.
#[derive(Debug)]
pub struct PendingChoices<T> {
    by_id: HashMap<String, Sync<T>>,
}

impl<T> Default for PendingChoices<T> {
    fn default() -> Self {
        PendingChoices {
            by_id: HashMap::new(),
        }
    }
}

impl<T: Clone + PartialEq> PendingChoices<T> {
    /// What the agent's rows show: its pending value, else what Core has.
    pub fn shown(&self, id: &str, saved: &T) -> T {
        self.by_id
            .get(id)
            .map_or_else(|| saved.clone(), |sync| sync.shown(saved))
    }

    /// A change of the agent's shown value; see `Sync::change`.
    pub fn change(&mut self, id: &str, saved: &T, edit: impl FnOnce(T) -> T) -> Option<T> {
        self.by_id
            .entry(id.to_string())
            .or_insert_with(|| Sync {
                pending: None,
                sent: None,
            })
            .change(saved, edit)
    }

    /// The answer to the agent's call in flight; see `Sync::answered`.
    pub fn answered(&mut self, id: &str, ok: bool) -> Option<T> {
        let sync = self.by_id.get_mut(id)?;
        let next = sync.answered(ok);
        if sync.idle() {
            self.by_id.remove(id);
        }
        next
    }
}
