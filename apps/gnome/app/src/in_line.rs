//! Puts words into an agent's line without Return: the owner reads them there and sends them.
//! Nothing is typed while the agent asks something or the owner has words of their own there.

use crate::answering::Answering;
use app_core::pulls::{ASKS_SOMETHING, TEXT_IN_INPUT};
use app_core::questions::{TerminalStep, Typing};
use app_core::tell::NOT_OPEN;
use app_core::viewmodel::agent_title;
use std::rc::Rc;
use std::time::Instant;

pub fn name_of(answering: &Answering, agent: &str) -> String {
    let state = answering.controller().snapshot();
    state
        .agents
        .get(agent)
        .map_or_else(|| "The agent".into(), |s| agent_title(s, &state))
}

/// The agents whose terminal is open in this app, by title: only into those can words be put.
pub fn agents(answering: &Answering) -> Vec<(String, String)> {
    let state = answering.controller().snapshot();
    let terminals = answering.terminals();
    let mut agents: Vec<(String, String)> = state
        .agents
        .values()
        .filter(|s| terminals.typable(&s.id).is_some())
        .map(|s| (s.id.clone(), agent_title(s, &state)))
        .collect();
    agents.sort_by(|a, b| a.1.cmp(&b.1));
    agents
}

/// Why nothing may be typed into this agent's terminal now.
pub fn blocked(answering: &Answering, agent: &str) -> Option<&'static str> {
    let terminals = answering.terminals();
    let session = answering.controller().agent(agent);
    if terminals.typable(agent).is_none() {
        Some(NOT_OPEN)
    } else if session.is_some_and(|s| crate::limit_typing::asks(&s)) {
        Some(ASKS_SOMETHING)
    } else {
        terminals.input_has_text(agent).then_some(TEXT_IN_INPUT)
    }
}

/// Types `steps`, or says why not. `done` is what is said when they are in the line.
pub fn put(
    answering: &Rc<Answering>,
    terminal: Option<vte::Terminal>,
    agent: &str,
    steps: Vec<TerminalStep>,
    done: String,
    toast: impl Fn(&str) + 'static,
) {
    let name = name_of(answering, agent);
    // What changed since the click: the agent asks, or the owner typed.
    if let Some(why) = blocked(answering, agent) {
        toast(&format!("{name}: {why}"));
        return;
    }
    answering.type_into(
        agent.to_string(),
        terminal,
        Typing::new(steps),
        Instant::now(),
        Box::new(move |typed| match typed {
            Ok(()) => toast(&done),
            Err(why) => toast(&format!("{name}: {why}")),
        }),
    );
}
