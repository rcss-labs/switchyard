//! The field for words to a working agent ("Tell it something", "Tell the second one"). The words
//! are kept in `Ctx` by their place, so the field can be built again without losing them. Nothing is
//! sent but by the Send button.

use crate::answering::Answering;
use crate::ctx::Ctx;
use crate::util::*;
use adw::prelude::*;
use app_core::pulls::{ASKS_SOMETHING, TEXT_IN_INPUT};
use app_core::questions::{terminal_steps, Typing};
use app_core::tell::{receiver, NOT_OPEN};
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Instant;
use switchyard_proto::{method, Step};

const UNKNOWN_STEPS: &str = "Core asked for keys that this app does not know.";

pub struct TellField {
    pub root: gtk::Box,
    key: String,
    ctx: Rc<Ctx>,
    answering: Rc<Answering>,
    view: gtk::TextView,
    to: gtk::Label,
    said: gtk::Label,
    send: gtk::Button,
    prefill: RefCell<String>,
    name: RefCell<String>,
    setting: Cell<bool>,
    /// The owner threw the words away.
    discarded: Cell<bool>,
    /// Told when the words went, failed or were thrown away.
    changed: Rc<dyn Fn()>,
}

impl TellField {
    pub fn new(
        ctx: Rc<Ctx>,
        answering: Rc<Answering>,
        key: &str,
        changed: Rc<dyn Fn()>,
    ) -> Rc<TellField> {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 6);
        root.add_css_class("sy-tell");
        let view = gtk::TextView::new();
        view.set_widget_name("sy-tell-text");
        view.set_wrap_mode(gtk::WrapMode::WordChar);
        view.set_accepts_tab(false);
        view.set_left_margin(8);
        view.set_right_margin(8);
        view.set_top_margin(6);
        view.set_bottom_margin(6);
        view.update_property(&[gtk::accessible::Property::Label("Words for the agent")]);
        let scroll = gtk::ScrolledWindow::new();
        scroll.set_child(Some(&view));
        scroll.set_hscrollbar_policy(gtk::PolicyType::Never);
        scroll.set_min_content_height(56);
        scroll.set_max_content_height(120);
        scroll.set_propagate_natural_height(true);
        scroll.add_css_class("card");
        root.append(&scroll);
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let to = dim_label("");
        to.set_ellipsize(gtk::pango::EllipsizeMode::End);
        row.append(&to);
        let said = label("");
        said.set_hexpand(true);
        said.set_wrap(true);
        said.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        said.add_css_class("warning");
        row.append(&said);
        let discard = gtk::Button::with_label("Discard");
        discard.set_widget_name("sy-tell-drop");
        discard.add_css_class("flat");
        discard.set_valign(gtk::Align::Center);
        row.append(&discard);
        let send = gtk::Button::with_label("Send");
        send.set_widget_name("sy-tell-send");
        send.add_css_class("suggested-action");
        send.set_valign(gtk::Align::Center);
        row.append(&send);
        root.append(&row);

        let field = Rc::new(TellField {
            root,
            key: key.to_string(),
            ctx,
            answering,
            view,
            to,
            said,
            send,
            prefill: RefCell::default(),
            name: RefCell::default(),
            setting: Cell::new(false),
            discarded: Cell::new(false),
            changed,
        });
        let weak = Rc::downgrade(&field);
        field.view.buffer().connect_changed(move |_| {
            let Some(this) = weak.upgrade() else { return };
            if this.setting.get() {
                return;
            }
            let text = this.text();
            this.ctx
                .tells
                .borrow_mut()
                .set(&this.key, &text, &this.prefill.borrow());
            this.draw_status();
        });
        let weak = Rc::downgrade(&field);
        field.send.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                this.send();
            }
        });
        let weak = Rc::downgrade(&field);
        discard.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                this.discarded.set(true);
                this.ctx.tells.borrow_mut().forget(|key| key == this.key);
                (this.changed)();
            }
        });
        field
    }

    fn text(&self) -> String {
        let buffer = self.view.buffer();
        buffer
            .text(&buffer.start_iter(), &buffer.end_iter(), false)
            .to_string()
    }

    /// `name`: of the agent that gets the words.
    pub fn update(&self, prefill: &str, name: &str) {
        *self.prefill.borrow_mut() = prefill.to_string();
        *self.name.borrow_mut() = name.to_string();
        let wanted = self.ctx.tells.borrow().text(&self.key, prefill);
        if wanted != self.text() {
            self.setting.set(true);
            self.view.buffer().set_text(&wanted);
            self.setting.set(false);
        }
        self.to
            .set_text(&format!("To {}", app_core::pulls::cut(name, 80)));
        self.draw_status();
    }

    fn draw_status(&self) {
        let tells = self.ctx.tells.borrow();
        let sending = tells.sending(&self.key);
        let problem = tells.problem(&self.key);
        self.said.set_text(problem.unwrap_or(""));
        self.send
            .set_sensitive(!sending && !self.text().trim().is_empty());
    }

    pub fn focus(&self) {
        self.discarded.set(false);
        self.view.grab_focus();
    }

    pub fn discarded(&self) -> bool {
        self.discarded.get()
    }

    pub fn name(&self) -> String {
        self.name.borrow().clone()
    }

    pub fn prefill(&self) -> String {
        self.prefill.borrow().clone()
    }

    fn send(self: &Rc<Self>) {
        let words = self.text();
        let Some(id) = receiver(&self.key).map(str::to_string) else {
            return;
        };
        if words.trim().is_empty() {
            return;
        }
        {
            let mut tells = self.ctx.tells.borrow_mut();
            // A prefill that is sent as it is counts as the owner's words from here on.
            tells.set(&self.key, &words, "");
            if !tells.begin(&self.key) {
                return;
            }
        }
        let sending = Sending {
            ctx: self.ctx.clone(),
            answering: self.answering.clone(),
            key: self.key.clone(),
            name: self.name.borrow().clone(),
            id,
            words,
            changed: self.changed.clone(),
        };
        if let Some(block) = sending.block() {
            return sending.end(Some(block));
        }
        self.draw_status();
        sending.start();
    }
}

/// Words on their way. The field may be gone before they are there: how it ends is kept in
/// `Ctx::tells` and said from here.
struct Sending {
    ctx: Rc<Ctx>,
    answering: Rc<Answering>,
    key: String,
    name: String,
    id: String,
    words: String,
    changed: Rc<dyn Fn()>,
}

impl Sending {
    fn end(&self, problem: Option<String>) {
        match problem {
            Some(problem) => {
                self.ctx
                    .toast(&format!("Words for {}: {problem}", self.name));
                self.ctx.tells.borrow_mut().failed(&self.key, problem);
            }
            None => {
                self.ctx.tells.borrow_mut().went(&self.key, &self.words);
                self.ctx.toast(&format!("Sent to {}.", self.name));
            }
        }
        (self.changed)();
    }

    /// Why the words must not be typed now.
    fn block(&self) -> Option<String> {
        let terminals = self.answering.terminals();
        let session = self.ctx.controller.agent(&self.id);
        if session.is_none() || terminals.typable(&self.id).is_none() {
            Some(NOT_OPEN.to_string())
        } else if session.is_some_and(|s| crate::limit_typing::asks(&s)) {
            Some(ASKS_SOMETHING.to_string())
        } else {
            terminals
                .input_has_text(&self.id)
                .then(|| TEXT_IN_INPUT.to_string())
        }
    }

    fn start(self) {
        let terminal = self.answering.terminals().typable(&self.id);
        let ctx = self.ctx.clone();
        let params = json!({"id": self.id, "text": self.words});
        ctx.call::<Value>(method::SESSIONS_TELL, params, move |answer| {
            let steps = match answer {
                Ok(answer) => serde_json::from_value::<Vec<Step>>(answer["type"].clone())
                    .ok()
                    .and_then(|steps| terminal_steps(&steps)),
                Err(e) => return self.end(Some(e.user_message())),
            };
            // Typed while Core answered.
            if let Some(block) = self.block() {
                return self.end(Some(block));
            }
            let Some(steps) = steps else {
                return self.end(Some(UNKNOWN_STEPS.into()));
            };
            let answering = self.answering.clone();
            answering.type_into(
                self.id.clone(),
                terminal,
                Typing::new(steps),
                Instant::now(),
                Box::new(move |typed| self.end(typed.err())),
            );
        });
    }
}
