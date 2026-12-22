//! The question asked before quitting stops agents that are working.

use adw::prelude::*;
use app_core::terminalhost::{QuitAnswer, QuitDialog};
use gtk::glib;
use std::cell::RefCell;
use std::rc::Rc;

/// Shows the question with two buttons, Quit and Cancel, and calls `then` exactly once. Only the
/// Quit button quits: Escape, a click outside, the parent closing and the dialog being closed by
/// the program all end as Cancel.
pub fn present(
    parent: &impl IsA<gtk::Widget>,
    dialog: &QuitDialog,
    then: impl FnOnce(QuitAnswer) + 'static,
) -> adw::AlertDialog {
    // The names come from outside: shown as plain text, never as markup.
    let alert = adw::AlertDialog::new(Some(&dialog.heading), Some(&dialog.body));
    alert.set_body_use_markup(false);
    alert.set_heading_use_markup(false);
    alert.add_response("cancel", dialog.cancel_label);
    alert.add_response("quit", dialog.quit_label);
    alert.set_response_appearance("quit", adw::ResponseAppearance::Destructive);
    alert.set_default_response(Some("cancel"));
    alert.set_close_response("cancel");

    type Then = Box<dyn FnOnce(QuitAnswer)>;
    let then: Rc<RefCell<Option<Then>>> = Rc::new(RefCell::new(Some(Box::new(then))));
    let answer = {
        let then = then.clone();
        move |answer: QuitAnswer| {
            if let Some(then) = then.borrow_mut().take() {
                then(answer);
            }
        }
    };
    let on_response = answer.clone();
    alert.connect_response(None, move |_, response| {
        on_response(QuitAnswer::from_response(response))
    });
    // A dialog that is closed without any response is Cancel too. Libadwaita emits `closed` before
    // the `response` of a button, so Cancel waits for the main loop: a response that follows wins.
    alert.connect_closed(move |_| {
        let answer = answer.clone();
        glib::idle_add_local_once(move || answer(QuitAnswer::Cancel));
    });
    alert.present(Some(parent));
    alert
}
