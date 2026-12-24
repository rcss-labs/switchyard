//! What quitting, or starting again for an update, would lose of what the owner typed: comments
//! not sent, templates not saved and an address not followed. Asked about before the app goes.

use crate::ctx::Ctx;
use adw::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// What would be lost, one sentence each.
pub fn unsaved(ctx: &Ctx) -> Vec<String> {
    let mut lost = vec![];
    for title in ctx.actions.borrow().unsent() {
        let title = crate::util::cut(title, 80);
        lost.push(format!(
            "A comment you typed on \u{201c}{title}\u{201d} is not sent."
        ));
    }
    lost.extend(ctx.templates.borrow().unsaved());
    let typed = ctx.addresses.borrow().iter().any(|field| {
        field.upgrade().is_some_and(|field| {
            // A field that was taken off the page is gone, whatever still holds it.
            let on_page = field
                .dynamic_cast_ref::<gtk::Widget>()
                .is_some_and(|w| w.root().is_some());
            on_page && !field.text().trim().is_empty()
        })
    });
    if ctx.tells.borrow().has_typed() {
        lost.push("Words for an agent are not sent.".to_string());
    }
    if typed {
        lost.push("An address of a pull request you typed is not followed.".to_string());
    }
    let state = ctx.controller.snapshot();
    for title in ctx.asks.borrow().unsent(&state) {
        let title = crate::util::cut(title, 80);
        lost.push(format!(
            "A question for \u{201c}{title}\u{201d} is not sent."
        ));
    }
    if ctx.teach.borrow().has_typed_text(&state.teach) {
        lost.push("A line you changed is not added.".to_string());
    }
    let files = ctx.files.borrow();
    if files
        .iter()
        .filter_map(std::rc::Weak::upgrade)
        .any(|set| !set.borrow().is_empty())
    {
        lost.push("Files you added have not gone to an agent.".to_string());
    }
    lost
}

/// Asks before the typed words go. `then` gets true when nothing would be lost or the owner lets
/// it go, false when they keep editing. A question that is open already is not asked again.
pub struct Leaving {
    open: Rc<Cell<bool>>,
}

impl Leaving {
    pub fn new() -> Leaving {
        Leaving {
            open: Rc::default(),
        }
    }

    pub fn ask(
        &self,
        ctx: &Ctx,
        parent: &impl IsA<gtk::Widget>,
        then: impl FnOnce(bool) + 'static,
    ) -> Option<adw::AlertDialog> {
        let lost = unsaved(ctx);
        if lost.is_empty() {
            then(true);
            return None;
        }
        if self.open.replace(true) {
            return None;
        }
        let dialog = adw::AlertDialog::new(Some("Discard what you typed?"), Some(&lost.join("\n")));
        // Names of templates are the owner's or somebody else's words.
        dialog.set_body_use_markup(false);
        dialog.add_responses(&[("keep", "Keep Editing"), ("discard", "Discard")]);
        dialog.set_response_appearance("discard", adw::ResponseAppearance::Destructive);
        dialog.set_default_response(Some("keep"));
        dialog.set_close_response("keep");
        let (open, then) = (self.open.clone(), RefCell::new(Some(then)));
        dialog.connect_response(None, move |_, response| {
            open.set(false);
            let then = then.borrow_mut().take();
            if let Some(then) = then {
                then(response == "discard");
            }
        });
        dialog.present(Some(parent));
        Some(dialog)
    }
}
