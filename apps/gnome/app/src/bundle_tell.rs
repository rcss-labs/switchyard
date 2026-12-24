//! Tells a running agent about its bundle: the words Core gives are pasted without Return.

use crate::ctx::Ctx;
use crate::terminal::Terminals;
use std::rc::Rc;
use switchyard_proto::Step;

pub fn tell(ctx: &Rc<Ctx>, terminals: &Rc<Terminals>, session: &str, id: &str) {
    let (ctx, terminals) = (Rc::downgrade(ctx), Rc::downgrade(terminals));
    let (session, id) = (session.to_string(), id.to_string());
    let Some(held) = ctx.upgrade() else { return };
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
        match terminals.typable(&session).filter(|_| waits.is_none()) {
            Some(terminal) => {
                terminals.owner_gave(&session);
                terminals.paste_path(&session, &terminal, &words);
            }
            None => ctx.toast("The bundle is ready. The agent was not told: its terminal takes no words now. The path is on the card of the bundle."),
        }
    });
}
