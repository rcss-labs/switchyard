//! What Core watches about the agent that is shown, above its terminal: the limit it stopped at,
//! the sign that it goes in circles, and the files it changes together with another agent. The
//! widgets that hold typed words are kept, so that a change never takes the keyboard from them.

use crate::answering::Answering;
use crate::collision_views;
use crate::ctx::Ctx;
use crate::tell_field::TellField;
use crate::util::*;
use adw::prelude::*;
use app_core::pulls::cut;
use app_core::state::AppState;
use app_core::tell::{circles_key, receiver};
use app_core::viewmodel::agent_title;
use app_core::{circles, collisions, limits};
use chrono::{Local, Utc};
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use switchyard_proto::*;

const FALSE_ALARM: &str = "It can be a false alarm. Nothing is stopped.";

pub struct Watch {
    pub root: gtk::Box,
    ctx: Rc<Ctx>,
    answering: Rc<Answering>,
    limit: gtk::Label,
    bar: gtk::Box,
    headline: gtk::Label,
    sentence: gtk::Label,
    sample: gtk::Label,
    buttons: gtk::Box,
    tries_button: gtk::Button,
    bar_field: gtk::Box,
    cards: gtk::Box,
    cards_sig: Cell<u64>,
    kept: gtk::Box,
    fields: RefCell<HashMap<String, Rc<TellField>>>,
    agent: RefCell<Option<String>>,
    tries: RefCell<Option<adw::Dialog>>,
    /// The field to give the keyboard to when it is on the page.
    focus: RefCell<Option<String>>,
    me: Weak<Watch>,
}

fn wrapped(css: &[&str]) -> gtk::Label {
    let l = label("");
    l.set_wrap(true);
    l.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    for class in css {
        l.add_css_class(class);
    }
    l
}

fn button(name: &str, words: &str) -> gtk::Button {
    let b = gtk::Button::with_label(words);
    b.set_widget_name(name);
    b.set_valign(gtk::Align::Center);
    b
}

/// Takes a kept widget to `holder`, if it is elsewhere.
fn place(widget: &gtk::Box, holder: &gtk::Box) {
    let parent = widget.parent().and_downcast::<gtk::Box>();
    if parent.as_ref() == Some(holder) {
        return;
    }
    if let Some(parent) = parent {
        parent.remove(widget);
    }
    holder.append(widget);
}

impl Watch {
    pub fn new(ctx: Rc<Ctx>, answering: Rc<Answering>) -> Rc<Watch> {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let limit = wrapped(&["warning"]);
        limit.set_widget_name("sy-limit-line");
        limit.set_margin_start(12);
        limit.set_margin_end(12);
        limit.set_margin_top(4);
        limit.set_margin_bottom(4);
        root.append(&limit);
        let bar = gtk::Box::new(gtk::Orientation::Vertical, 4);
        bar.set_widget_name("sy-circles");
        bar.add_css_class("sy-banner");
        bar.add_css_class("sy-circles");
        let headline = wrapped(&["heading"]);
        let sentence = wrapped(&[]);
        let sample = wrapped(&["sy-mono", "caption"]);
        sample.set_selectable(true);
        sample.set_direction(gtk::TextDirection::Ltr);
        let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let tell = button("sy-circles-tell", "Tell it something");
        let tries_button = button("sy-circles-tries", "Show the tries");
        let fine = button("sy-circles-fine", "It is fine");
        fine.set_tooltip_text(Some(FALSE_ALARM));
        buttons.append(&tell);
        buttons.append(&tries_button);
        buttons.append(&fine);
        let bar_field = gtk::Box::new(gtk::Orientation::Vertical, 0);
        bar.append(&headline);
        bar.append(&sentence);
        bar.append(&sample);
        bar.append(&buttons);
        bar.append(&bar_field);
        root.append(&bar);
        let cards = gtk::Box::new(gtk::Orientation::Vertical, 6);
        let kept = gtk::Box::new(gtk::Orientation::Vertical, 6);
        kept.set_widget_name("sy-kept");
        for area in [&cards, &kept] {
            area.set_margin_start(12);
            area.set_margin_end(12);
        }
        // Many cards scroll, so that the terminal keeps its height.
        let scroll = gtk::ScrolledWindow::new();
        scroll.set_child(Some(&cards));
        scroll.set_hscrollbar_policy(gtk::PolicyType::Never);
        scroll.set_propagate_natural_height(true);
        scroll.set_max_content_height(320);
        root.append(&scroll);
        root.append(&kept);

        let watch = Rc::new_cyclic(|me| Watch {
            root,
            ctx,
            answering,
            limit,
            bar,
            headline,
            sentence,
            sample,
            buttons,
            tries_button,
            bar_field,
            cards,
            cards_sig: Cell::new(0),
            kept,
            fields: RefCell::default(),
            agent: RefCell::default(),
            tries: RefCell::default(),
            focus: RefCell::default(),
            me: me.clone(),
        });
        let weak = watch.me.clone();
        tell.connect_clicked(move |_| {
            let Some(this) = weak.upgrade() else { return };
            if let Some(id) = this.id() {
                this.open_field(&circles_key(&id));
            }
        });
        let weak = watch.me.clone();
        watch.tries_button.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                this.show_tries();
            }
        });
        let weak = watch.me.clone();
        fine.connect_clicked(move |_| {
            let Some(this) = weak.upgrade() else { return };
            let Some(id) = this.id() else { return };
            let report = this.ctx.clone();
            this.ctx.call::<Session>(
                method::SESSIONS_CIRCLES_QUIET,
                json!({"id": id, "quiet": true}),
                move |result| report.handle(result, |_| {}),
            );
        });
        watch
    }

    fn id(&self) -> Option<String> {
        self.agent.borrow().clone()
    }

    pub fn open_field(&self, key: &str) {
        self.ctx.tells.borrow_mut().open(key);
        *self.focus.borrow_mut() = Some(key.to_string());
        self.again();
    }

    fn again(&self) {
        if let Some(this) = self.me.upgrade() {
            this.refresh(&this.ctx.controller.snapshot());
            this.take_focus();
        }
    }

    /// Gives the keyboard to the field that was asked for.
    pub fn take_focus(&self) {
        let wanted = self.focus.borrow().clone();
        let field = wanted.and_then(|key| self.fields.borrow().get(&key).cloned());
        if let Some(field) = field.filter(|f| f.root.is_mapped()) {
            self.focus.borrow_mut().take();
            field.focus();
        }
    }

    /// Another agent is shown.
    pub fn set_agent(&self, id: &str) {
        *self.agent.borrow_mut() = Some(id.to_string());
        self.cards_sig.set(0);
        if let Some(tries) = self.tries.borrow_mut().take() {
            tries.force_close();
        }
        // A field that was asked for stays open on its agent's page.
        let asked: Vec<String> = self
            .fields
            .borrow()
            .keys()
            .filter(|key| receiver(key) != Some(id))
            .cloned()
            .collect();
        for key in asked {
            if let Some(field) = self.fields.borrow_mut().remove(&key) {
                if let Some(parent) = field.root.parent().and_downcast::<gtk::Box>() {
                    parent.remove(&field.root);
                }
            }
        }
        if self.ctx.tells.borrow().is_open(&circles_key(id)) {
            *self.focus.borrow_mut() = Some(circles_key(id));
        }
    }

    fn wanted(&self, key: &str) -> bool {
        let tells = self.ctx.tells.borrow();
        tells.is_open(key) || tells.draft(key).is_some() || tells.sending(key)
    }

    fn field(&self, key: &str) -> Rc<TellField> {
        if let Some(field) = self.fields.borrow().get(key) {
            return field.clone();
        }
        let weak = self.me.clone();
        let changed: Rc<dyn Fn()> = Rc::new(move || {
            if let Some(this) = weak.upgrade() {
                this.again();
            }
        });
        let field = TellField::new(self.ctx.clone(), self.answering.clone(), key, changed);
        self.fields
            .borrow_mut()
            .insert(key.to_string(), field.clone());
        field
    }

    pub fn refresh(self: &Rc<Self>, state: &AppState) {
        let Some(session) = self.id().and_then(|id| state.agents.get(&id)) else {
            return;
        };
        if state.loaded_once {
            // Words for an agent that is gone have nowhere to go.
            self.ctx
                .tells
                .borrow_mut()
                .forget(|key| receiver(key).is_some_and(|id| !state.agents.contains_key(id)));
        }
        // The keyboard stays where the owner types, wherever its widget moves.
        let typing = self
            .fields
            .borrow()
            .iter()
            .find(|(_, f)| f.has_focus())
            .map(|(key, _)| key.clone());
        let mut placed = vec![];
        self.draw_limit(session);
        self.draw_circles(state, session, &mut placed);
        self.draw_cards(state, session, &mut placed);
        self.draw_kept(state, session, &placed);
        if let Some(field) = typing.and_then(|key| self.fields.borrow().get(&key).cloned()) {
            if field.root.is_mapped() && !field.has_focus() {
                field.focus();
            }
        }
        self.take_focus();
    }

    fn draw_limit(&self, session: &Session) {
        let line = session
            .limit_stop
            .as_ref()
            .map(|stop| limits::stop_line(stop, Utc::now()));
        self.limit.set_visible(line.is_some());
        self.limit.set_text(line.as_deref().unwrap_or(""));
    }

    fn draw_circles(&self, state: &AppState, session: &Session, placed: &mut Vec<String>) {
        let key = circles_key(&session.id);
        let sign = circles::shown(state, session);
        let wanted = self.wanted(&key);
        self.bar.set_visible(sign.is_some() || wanted);
        self.buttons.set_visible(sign.is_some());
        self.sentence.set_visible(sign.is_some());
        let sample = sign.and_then(|c| c.sample.as_deref());
        self.sample.set_visible(sample.is_some());
        self.sample.set_text(&cut(sample.unwrap_or(""), 300));
        match sign {
            Some(sign) => {
                let now = Utc::now();
                self.headline.set_text(&circles::headline(sign, now));
                self.sentence.set_text(&circles::sentence(sign, now));
                self.tries_button
                    .set_visible(sign.kind == CircleKind::SameError);
            }
            None => self
                .headline
                .set_text("The sign is gone. What you typed is kept."),
        }
        if wanted {
            let field = self.field(&key);
            place(&field.root, &self.bar_field);
            field.root.set_visible(true);
            field.update("", &agent_title(session, state));
            placed.push(key);
        } else {
            self.hide(&key);
        }
    }

    fn hide(&self, key: &str) {
        if let Some(field) = self.fields.borrow().get(key) {
            field.root.set_visible(false);
        }
    }

    fn draw_cards(&self, state: &AppState, session: &Session, placed: &mut Vec<String>) {
        let cards = collisions::cards_of(state, &session.id);
        let states: Vec<_> = state
            .agents
            .values()
            .map(|s| (&s.id, s.state, s.waiting_reason))
            .collect();
        let keys: Vec<String> = cards
            .iter()
            .map(|c| collisions::tell_key(&c.id, &c.second))
            .collect();
        let open: Vec<bool> = keys.iter().map(|k| self.wanted(k)).collect();
        let sig = crate::ctx::signature(&(&session.id, &cards, states, &open));
        if sig != self.cards_sig.get() {
            self.cards_sig.set(sig);
            // The fields are kept: they leave their card before it goes.
            for field in self.fields.borrow().values() {
                if field.root.is_ancestor(&self.cards) {
                    if let Some(parent) = field.root.parent().and_downcast::<gtk::Box>() {
                        parent.remove(&field.root);
                    }
                }
            }
            clear_box(&self.cards);
            for (card, key) in cards.iter().zip(&keys) {
                let (weak, opens) = (self.me.clone(), key.clone());
                let tell: Rc<dyn Fn()> = Rc::new(move || {
                    if let Some(this) = weak.upgrade() {
                        this.open_field(&opens);
                    }
                });
                let widget = collision_views::card(&self.ctx, state, card, tell);
                if self.wanted(key) {
                    let field = self.field(key);
                    field.root.set_visible(true);
                    field.root.set_margin_start(12);
                    field.root.set_margin_end(12);
                    field.root.set_margin_bottom(8);
                    place(&field.root, &widget);
                }
                self.cards.append(&widget);
            }
        }
        for (card, key) in cards.iter().zip(keys) {
            if self.wanted(&key) {
                let name = card
                    .sides
                    .iter()
                    .find(|s| s.session_id == card.second)
                    .map_or("the agent", |s| s.name.as_str());
                self.field(&key)
                    .update(&collisions::words_for_the_second(card), name);
                placed.push(key);
            }
        }
    }

    /// Words for this agent whose place is gone: they are shown here, never lost or sent elsewhere.
    fn draw_kept(&self, state: &AppState, session: &Session, placed: &[String]) {
        let orphans: Vec<String> = {
            let tells = self.ctx.tells.borrow();
            tells
                .drafts()
                .filter(|key| receiver(key) == Some(session.id.as_str()))
                .filter(|key| tells.draft(key).is_some() && !placed.iter().any(|p| p == key))
                .map(str::to_string)
                .collect()
        };
        // What is no longer an orphan leaves the list.
        for (key, field) in self.fields.borrow().iter() {
            if field.root.is_ancestor(&self.kept) && !orphans.contains(key) {
                self.kept.remove(&field.root);
            }
        }
        for key in &orphans {
            let field = self.field(key);
            place(&field.root, &self.kept);
            field.root.set_visible(true);
            field.update("", &agent_title(session, state));
        }
        self.kept.set_visible(!orphans.is_empty());
    }

    #[cfg(test)]
    pub(crate) fn tries_dialog(&self) -> Option<adw::Dialog> {
        self.tries.borrow().clone()
    }

    /// For screenshots: `tell`, `second` or `tries`.
    pub fn screen(&self, what: &str) {
        let Some(id) = self.id() else { return };
        match what {
            "tell" => self.open_field(&circles_key(&id)),
            "tries" => self.show_tries(),
            "second" => {
                let state = self.ctx.controller.snapshot();
                if let Some(card) = collisions::cards_of(&state, &id).first() {
                    self.open_field(&collisions::tell_key(&card.id, &card.second));
                }
            }
            _ => {}
        }
    }

    fn show_tries(&self) {
        let Some(id) = self.id() else { return };
        let weak = self.me.clone();
        self.ctx
            .call::<CircleTries>(method::SESSIONS_CIRCLES, json!({"id": id}), move |result| {
                // The owner may be at another agent by now.
                let Some(this) = weak.upgrade().filter(|w| w.id().as_deref() == Some(&id)) else {
                    return;
                };
                match result {
                    Ok(tries) => this.present_tries(&tries),
                    Err(e) => this.ctx.report(&e),
                }
            });
    }

    fn present_tries(&self, tries: &CircleTries) {
        let list = gtk::Box::new(gtk::Orientation::Vertical, 14);
        list.set_margin_start(16);
        list.set_margin_end(16);
        list.set_margin_top(8);
        list.set_margin_bottom(16);
        for one in &tries.tries {
            let row = gtk::Box::new(gtk::Orientation::Vertical, 2);
            let head = wrapped(&["heading", "sy-mono"]);
            head.set_text(&format!(
                "{}  {}",
                one.at.with_timezone(&Local).format("%H:%M"),
                cut(&one.command, 300)
            ));
            row.append(&head);
            let error = wrapped(&["sy-mono", "caption"]);
            error.set_text(&cut(&one.error, 300));
            row.append(&error);
            if let Some(changed) = one.changed_before {
                let words = wrapped(&["dim-label", "caption"]);
                words.set_text(if changed {
                    "Files changed before this try"
                } else {
                    "No file changed before this try"
                });
                row.append(&words);
            }
            list.append(&row);
        }
        let view = adw::ToolbarView::new();
        view.add_top_bar(&adw::HeaderBar::new());
        view.set_content(Some(&scrolled(&list)));
        let dialog = adw::Dialog::new();
        dialog.set_title("The tries");
        dialog.set_content_width(640);
        dialog.set_content_height(480);
        dialog.set_child(Some(&view));
        let weak = self.me.clone();
        dialog.connect_closed(move |closed| {
            if let Some(this) = weak.upgrade() {
                let mine = this.tries.borrow().as_ref() == Some(closed);
                if mine {
                    this.tries.borrow_mut().take();
                }
            }
        });
        dialog.present(Some(&self.root));
        if let Some(old) = self.tries.replace(Some(dialog)) {
            old.force_close();
        }
    }

    /// The agent's menu: the sign is made again.
    pub fn watch_again(ctx: &Rc<Ctx>, id: &str) {
        let report = ctx.clone();
        ctx.call::<Value>(
            method::SESSIONS_CIRCLES_QUIET,
            json!({"id": id, "quiet": false}),
            move |result| report.handle(result, |_| {}),
        );
    }
}
