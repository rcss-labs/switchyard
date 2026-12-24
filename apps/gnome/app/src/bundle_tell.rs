//! Tells a running agent about its bundle: the words Core gives are pasted without Return.

use crate::ctx::Ctx;
use crate::terminal::Terminals;
use std::rc::Rc;
use switchyard_proto::Step;

const LINE_WAITS: &str = "There is a line in its terminal. Nothing was sent.";

pub fn tell(ctx: &Rc<Ctx>, terminals: &Rc<Terminals>, session: &str, id: &str) {
    let (ctx, terminals) = (Rc::downgrade(ctx), Rc::downgrade(terminals));
    let (session, id) = (session.to_string(), id.to_string());
    let Some(held) = ctx.upgrade() else { return };
    // The owner's own unsent words would go along: nothing is asked and nothing typed.
    if terminals
        .upgrade()
        .is_some_and(|t| t.input_has_text(&session))
    {
        held.controller.bundle_not_told(&session, &id);
        return held.toast(LINE_WAITS);
    }
    let (send, receive) = async_channel::bounded(1);
    held.controller.bundle_told(&session, &id, move |told| {
        let _ = send.try_send(told);
    });
    gtk::glib::spawn_future_local(async move {
        let Ok(told) = receive.recv().await else {
            return;
        };
        let (Some(ctx), Some(terminals)) = (ctx.upgrade(), terminals.upgrade()) else {
            return;
        };
        let told = match told {
            Ok(told) => told,
            Err(e) => return ctx.toast(&e.user_message()),
        };
        let words: String = told
            .steps
            .iter()
            .filter_map(|step| match step {
                Step::Paste(text) => Some(text.as_str()),
                _ => None,
            })
            .collect();
        let state = ctx.controller.snapshot();
        let waits = state.agents.get(&session).and_then(app_core::attach::block);
        // Typed while Core answered.
        if terminals.input_has_text(&session) {
            ctx.controller.bundle_not_told(&session, &id);
            return ctx.toast(LINE_WAITS);
        }
        match terminals.typable(&session).filter(|_| waits.is_none()) {
            Some(terminal) => {
                terminals.owner_gave(&session);
                terminals.paste_path(&session, &terminal, &words);
            }
            None => {
                ctx.controller.bundle_not_told(&session, &id);
                ctx.toast("The bundle is ready. The agent was not told: its terminal takes no words now. The path is on the card of the bundle.");
            }
        }
    });
}
