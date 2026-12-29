//! The line after a limit reset (`terminal_type`): typed only into a prompt line that holds none of
//! the owner's words, and Core is told what happened. It is checked again before every step, so a
//! key pressed between the pasted line and Return holds Return back.

use crate::answering::Answering;
use app_core::agent_kinds::{kind_of, Kind};
use app_core::limits::{wind_down_holds, wind_down_starts, NotTyped, TypeReason, TypeRequest};
use app_core::questions::{dialog_open, terminal_steps, TerminalKey, TerminalStep, ENTER_DELAY};
use gtk::glib;
use std::rc::Rc;
use std::time::Duration;
use switchyard_proto::{Session, WaitingReason};
use vte::prelude::*;

/// A question or a dialog that a Return would answer, or the CLI asking in its terminal.
pub fn asks(session: &Session) -> bool {
    dialog_open(session) || session.waiting_reason == Some(WaitingReason::Terminal)
}

struct Going {
    request: TypeRequest,
    steps: Vec<TerminalStep>,
    at: usize,
    terminal: vte::Terminal,
    /// The inputs of the prompt line as of the app's own last step.
    mark: u64,
    pasted: bool,
    /// The engine the session worked with when the request came; a wind-down stops if it changes.
    engine: Kind,
}

/// The answer when the session is not there: a reset that has no session has no mark either.
fn missing(reason: TypeReason) -> NotTyped {
    if reason.needs_limit_mark() {
        NotTyped::NoMark
    } else {
        NotTyped::Failed
    }
}

pub fn type_after(answering: &Rc<Answering>, request: TypeRequest) {
    match begin(answering, request.clone()) {
        Ok(going) => step(answering.clone(), going),
        Err(why) => answering.controller().typed(&request.type_id, Err(why)),
    }
}

fn begin(answering: &Rc<Answering>, request: TypeRequest) -> Result<Going, NotTyped> {
    let controller = answering.controller();
    let state = controller.snapshot();
    let session = state.agents.get(&request.session_id);
    let session = session.filter(|s| marked(&request, s));
    let session = session.ok_or(missing(request.reason))?;
    if request.reason == TypeReason::WindDown {
        wind_down_starts(session.switching.as_ref().map(|switching| switching.phase))?;
    }
    let terminals = answering.terminals();
    let terminal = terminals.typable(&session.id).ok_or(NotTyped::NoTerminal)?;
    let prompt = terminals.prompt(&session.id).ok_or(NotTyped::Failed)?;
    prompt.may_type(request.submitted_at, asks(session), false)?;
    // The check of an empty line types nothing, whatever comes with it.
    let steps = match request.reason {
        TypeReason::CheckEmpty => vec![],
        _ => terminal_steps(&request.steps).ok_or(NotTyped::Failed)?,
    };
    if state.being_replaced() || !terminals.begin_typing_after_limit(&session.id) {
        return Err(NotTyped::Failed);
    }
    Ok(Going {
        steps,
        at: 0,
        mark: prompt.count(),
        pasted: false,
        terminal,
        engine: kind_of(session),
        request,
    })
}

/// A reset is typed only where the limit is marked; the other reasons need no mark.
fn marked(request: &TypeRequest, session: &Session) -> bool {
    !request.reason.needs_limit_mark() || session.limit_stop.is_some()
}

/// Why the next step must not be typed, if it must not.
fn check(answering: &Answering, going: &Going) -> Result<(), NotTyped> {
    let id = &going.request.session_id;
    let session = answering.controller().agent(id);
    let session = session.filter(|s| marked(&going.request, s));
    let session = session.ok_or(missing(going.request.reason))?;
    if going.request.reason == TypeReason::WindDown {
        let phase = session.switching.as_ref().map(|switching| switching.phase);
        wind_down_holds(going.engine, Some(kind_of(&session)), phase)?;
    }
    let terminals = answering.terminals();
    if terminals.typable(id).as_ref() != Some(&going.terminal) {
        return Err(NotTyped::NoTerminal);
    }
    let prompt = terminals.prompt(id).ok_or(NotTyped::Failed)?;
    if prompt.count() != going.mark {
        return Err(NotTyped::OwnerInput);
    }
    prompt.may_type(going.request.submitted_at, asks(&session), going.pasted)
}

fn step(answering: Rc<Answering>, mut going: Going) {
    let id = going.request.session_id.clone();
    let terminals = answering.terminals().clone();
    let end = |result| {
        terminals.end_typing_after_limit(&id);
        answering.controller().typed(&going.request.type_id, result);
    };
    let Some(next) = going.steps.get(going.at).cloned() else {
        return end(Ok(()));
    };
    if let Err(why) = check(&answering, &going) {
        return end(Err(why));
    }
    let mut wait = Duration::from_millis(1);
    match next {
        TerminalStep::Paste(text) => {
            terminals.typing_for_the_agent(|| going.terminal.paste_text(&text));
            terminals.app_pasted(&id);
            // Its own paste counts; any other that follows holds Return back.
            going.mark = terminals
                .prompt(&id)
                .map_or(going.mark, |prompt| prompt.count());
            going.pasted = true;
            // A CLI may take a Return that comes at once for a part of the paste.
            wait = ENTER_DELAY;
        }
        TerminalStep::Key(key) => {
            terminals.typing_for_the_agent(|| going.terminal.feed_child(key.bytes()));
            if key == TerminalKey::Enter && going.pasted {
                terminals.app_returned(&id);
                going.pasted = false;
            }
        }
        TerminalStep::WaitForPrompt => return end(Err(NotTyped::Failed)),
    }
    going.at += 1;
    glib::timeout_add_local_once(wait, move || step(answering, going));
}
