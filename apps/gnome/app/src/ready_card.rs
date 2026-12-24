//! "Ready for an agent?" on an item (docs/api.md, "Ticket check"). The card is made once and
//! filled again, so that the question keeps the cursor; what is typed is kept in `Ctx`, by item.
//! It disables nothing but its own button: an agent can be sent whatever it says.

use crate::ctx::Ctx;
use crate::util::*;
use adw::prelude::*;
use app_core::state::AppState;
use app_core::RpcResult;
use gtk::pango;
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use switchyard_proto::*;

pub struct ReadyCard {
    ctx: Rc<Ctx>,
    pub root: gtk::Box,
    headline: gtk::Label,
    spinner: gtk::Spinner,
    again: gtk::Button,
    lists: gtk::Box,
    ask: gtk::Box,
    whom: gtk::Label,
    text: gtk::TextView,
    send: gtk::Button,
    copy: gtk::Button,
    note: gtk::Label,
    /// The check on screen: every button acts on it.
    check: RefCell<Option<TicketCheck>>,
    filling: Cell<bool>,
}

fn words() -> gtk::Label {
    let l = label("");
    l.set_wrap(true);
    l.set_wrap_mode(pango::WrapMode::WordChar);
    l.set_selectable(true);
    l
}

fn enabled(state: &AppState) -> bool {
    state.has(CAPABILITY_TICKET_CHECK) && state.settings.as_ref().is_some_and(|s| s.ticket_check)
}

impl ReadyCard {
    pub fn new(ctx: Rc<Ctx>) -> Rc<ReadyCard> {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 8);
        root.set_widget_name("sy-ready");
        root.add_css_class("sy-writing");
        root.set_visible(false);
        let head = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let title = dim_label("Ready for an agent?");
        title.add_css_class("caption-heading");
        head.append(&title);
        let spinner = gtk::Spinner::new();
        head.append(&spinner);
        let headline = words();
        headline.set_widget_name("sy-ready-headline");
        headline.add_css_class("heading");
        headline.set_hexpand(true);
        head.append(&headline);
        let again = gtk::Button::with_label("Check again");
        again.set_widget_name("sy-ready-again");
        again.add_css_class("flat");
        head.append(&again);
        root.append(&head);

        let lists = gtk::Box::new(gtk::Orientation::Vertical, 4);
        root.append(&lists);

        let ask = gtk::Box::new(gtk::Orientation::Vertical, 6);
        let whom = dim_label("");
        whom.set_wrap(true);
        ask.append(&whom);
        let text = gtk::TextView::new();
        text.set_widget_name("sy-ready-text");
        text.set_wrap_mode(gtk::WrapMode::WordChar);
        text.set_top_margin(8);
        text.set_bottom_margin(8);
        text.set_left_margin(10);
        text.set_right_margin(10);
        text.set_accepts_tab(false);
        text.update_property(&[gtk::accessible::Property::Label("The question")]);
        let scroller = gtk::ScrolledWindow::new();
        scroller.set_child(Some(&text));
        scroller.set_min_content_height(60);
        scroller.set_max_content_height(180);
        scroller.set_propagate_natural_height(true);
        let frame = gtk::Frame::new(None);
        frame.set_child(Some(&scroller));
        ask.append(&frame);
        let buttons = wrap_box(8, 8);
        buttons.set_halign(gtk::Align::End);
        let copy = gtk::Button::with_label("Copy");
        copy.set_widget_name("sy-ready-copy");
        buttons.append(&copy);
        let send = gtk::Button::with_label("Ask in ticket");
        send.set_widget_name("sy-ready-ask");
        buttons.append(&send);
        ask.append(&buttons);
        root.append(&ask);

        let note = words();
        note.set_widget_name("sy-ready-note");
        note.add_css_class("dim-label");
        root.append(&note);

        let card = Rc::new(ReadyCard {
            ctx,
            root,
            headline,
            spinner,
            again,
            lists,
            ask,
            whom,
            text,
            send,
            copy,
            note,
            check: RefCell::new(None),
            filling: Cell::new(false),
        });
        let weak = Rc::downgrade(&card);
        card.text.buffer().connect_changed(move |_| {
            let Some(card) = weak.upgrade() else { return };
            if card.filling.get() {
                return;
            }
            let check = card.check.borrow().clone();
            if let Some(check) = check {
                let typed = text_of(&card.text);
                card.ctx.asks.borrow_mut().set_text(&check, &typed);
                card.fill(Some(&check));
            }
        });
        let weak = Rc::downgrade(&card);
        card.send.connect_clicked(move |_| {
            if let Some(card) = weak.upgrade() {
                card.send_question();
            }
        });
        let weak = Rc::downgrade(&card);
        card.copy.connect_clicked(move |button| {
            if let Some(card) = weak.upgrade() {
                button.clipboard().set_text(&text_of(&card.text));
                card.ctx.toast("Copied.");
            }
        });
        let weak = Rc::downgrade(&card);
        card.again.connect_clicked(move |_| {
            let Some(card) = weak.upgrade() else { return };
            let id = card.check.borrow().as_ref().map(|c| c.item_id.clone());
            if let Some(id) = id {
                card.ctx.controller.check_ticket(&id, true);
            }
        });
        card
    }

    /// Asks for the check of an item that is read, once for each state of it.
    pub fn look(&self, item: &SourceItem, state: &AppState) {
        if !state.is_connected() {
            self.ctx.asks.borrow_mut().look_again();
            return;
        }
        if enabled(state) && self.ctx.asks.borrow_mut().should_look(item) {
            self.ctx.controller.check_ticket(&item.id, false);
        }
    }

    /// The field lets go of the keyboard.
    pub fn keyboard_away(&self) {
        if self.text.is_focus() {
            if let Some(root) = self.text.root() {
                root.set_focus(None::<&gtk::Widget>);
            }
        }
    }

    /// Shows the check of the item on screen, or nothing.
    pub fn show(&self, item: &SourceItem, state: &AppState) {
        self.ctx.asks.borrow_mut().name_item(&item.id, &item.title);
        self.show_check(&item.id, state);
    }

    fn show_check(&self, item: &str, state: &AppState) {
        let check = state.ticket_checks.get(item).filter(|_| enabled(state));
        *self.check.borrow_mut() = check.cloned();
        self.fill(check);
    }

    fn fill(&self, check: Option<&TicketCheck>) {
        let card = self.ctx.asks.borrow().card(check);
        self.root.set_visible(card.is_some());
        let Some(card) = card else { return };
        self.headline.set_text(&card.headline);
        self.spinner.set_visible(card.working);
        self.spinner.set_spinning(card.working);
        self.again.set_sensitive(!card.working && !card.sending);
        clear_box(&self.lists);
        for (mark, what, items) in [
            ("\u{2713}", "In the ticket", &card.found),
            ("\u{2013}", "Missing", &card.missing),
        ] {
            for (at, item) in items.iter().enumerate() {
                if at == 0 {
                    let heading = dim_label(what);
                    heading.add_css_class("caption");
                    self.lists.append(&heading);
                }
                let line = words();
                line.set_text(&format!("{mark} {item}"));
                self.lists.append(&line);
            }
        }
        self.ask.set_visible(card.text.is_some());
        self.whom.set_text(&match &card.whom {
            Some(whom) => format!("A question for {whom}"),
            None => "A question for the ticket".to_string(),
        });
        let text = card.text.as_deref().unwrap_or("");
        if text_of(&self.text) != text {
            self.filling.set(true);
            set_text(&self.text, text);
            self.filling.set(false);
        }
        self.text
            .set_editable(!card.sending && card.asked_at.is_none());
        let can_send = check.is_some_and(|c| c.ask.as_ref().is_some_and(|a| a.action.is_some()));
        self.send.set_visible(can_send);
        self.send.set_sensitive(card.can_ask);
        self.send.set_label(match card.sending {
            true => "Sending\u{2026}",
            false => "Ask in ticket",
        });
        let asked = card.asked_at.map(|at| {
            format!(
                "Asked on {}.",
                at.with_timezone(&chrono::Local).format("%-d %b %Y")
            )
        });
        let notes: Vec<&str> = [
            card.problem.as_deref(),
            card.blocked.as_deref(),
            card.error.as_deref(),
            asked.as_deref(),
        ]
        .into_iter()
        .flatten()
        .collect();
        self.note.set_visible(!notes.is_empty());
        self.note.set_text(&notes.join("\n"));
    }

    fn send_question(self: &Rc<Self>) {
        if !self.ctx.controller.snapshot().is_connected() {
            return;
        }
        let Some(check) = self.check.borrow().clone() else {
            return;
        };
        let act = self.ctx.asks.borrow_mut().begin(&check);
        let Some(act) = act else { return };
        self.fill(Some(&check));
        let (weak, ctx, id) = (Rc::downgrade(self), self.ctx.clone(), act.id.clone());
        self.ctx.call(
            method::INBOX_ACT,
            json!(act),
            move |result: RpcResult<Value>| {
                ctx.asks.borrow_mut().sent(&id, result.as_ref().map(|_| ()));
                match &result {
                    Ok(_) => ctx.controller.ticket_asked(&id),
                    // It may have arrived: the ticket is read again, to be looked at.
                    Err(_) => ctx.controller.open_item(&id),
                }
                let Some(card) = weak.upgrade() else { return };
                // The card may show another ticket by now.
                let shown = card.check.borrow().as_ref().map(|c| c.item_id.clone());
                if let Some(shown) = shown {
                    card.show_check(&shown, &card.ctx.controller.snapshot());
                }
            },
        );
    }
}
