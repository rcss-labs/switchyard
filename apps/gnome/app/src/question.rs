//! The bar of a waiting agent (orange; teal after a finished turn) and the dropdown that hangs from it over the terminal. The
//! dropdown is an overlay, so the terminal never changes its size. Everything an agent wrote is shown
//! as plain text. What is typed goes into the terminal of the agent that was asked, or nowhere.

use crate::answering::{Answering, Changed, Told};
use crate::question_card::{Card, Shape};
use crate::terminal::Terminals;
use crate::util::*;
use adw::prelude::*;
use app_core::questions::*;
use gtk::{gdk, glib, pango};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};
use switchyard_proto::Session;

/// The dropdown is at most this part of the terminal area; then it scrolls.
const TALLEST_PERCENT: i32 = 60;

type Opened = Box<dyn Fn()>;
/// How long the question that follows an answer takes no click and no Return, so that a double
/// click or a held key does not answer it.
const ARMING: Duration = Duration::from_millis(500);

pub struct QuestionView {
    /// Between the header and the terminal.
    pub bar: gtk::Box,
    /// The terminal area with the dropdown over it.
    pub area: gtk::Overlay,
    drop: gtk::Box,
    answering: Rc<Answering>,
    terminals: Rc<Terminals>,
    agent: RefCell<Option<String>>,
    card: RefCell<Option<Rc<Card>>>,
    open: Cell<bool>,
    bar_sig: Cell<u64>,
    /// Until when the question on show takes no answer.
    armed_at: Cell<Option<Instant>>,
    /// A key that presses a button is down; true when it went down too early and stays dead.
    held: Cell<Option<bool>>,
    /// Told when the dropdown opens or closes.
    on_opened: RefCell<Option<Opened>>,
    /// Told before "Show in terminal" shows it.
    on_show_terminal: RefCell<Option<Opened>>,
}

impl QuestionView {
    pub fn new(answering: Rc<Answering>) -> Rc<QuestionView> {
        let terminals = answering.terminals.clone();
        let bar = gtk::Box::new(gtk::Orientation::Vertical, 0);
        bar.set_visible(false);
        let area = gtk::Overlay::new();
        area.set_child(Some(&terminals.root));
        area.set_hexpand(true);
        area.set_vexpand(true);
        let drop = gtk::Box::new(gtk::Orientation::Vertical, 0);
        drop.set_widget_name("sy-ask-card");
        drop.add_css_class("sy-ask");
        drop.add_css_class("sy-ask-drop");
        drop.set_focusable(true);
        drop.set_visible(false);
        drop.set_overflow(gtk::Overflow::Hidden);
        area.add_overlay(&drop);
        let this = Rc::new(QuestionView {
            bar,
            area,
            drop,
            answering,
            terminals,
            agent: RefCell::new(None),
            card: RefCell::new(None),
            open: Cell::new(false),
            bar_sig: Cell::new(0),
            armed_at: Cell::new(None),
            held: Cell::new(None),
            on_opened: RefCell::new(None),
            on_show_terminal: RefCell::new(None),
        });
        this.connect();
        this
    }

    fn connect(self: &Rc<Self>) {
        // It takes the keyboard only for `close_by_itself`, and only until it is left.
        let left = gtk::EventControllerFocus::new();
        let bar = self.bar.downgrade();
        left.connect_leave(move |_| {
            if let Some(bar) = bar.upgrade() {
                bar.set_focusable(false);
                bar.set_widget_name("");
                bar.set_visible(bar.first_child().is_some());
            }
        });
        self.bar.add_controller(left);
        // As high as what it says, at most 60 % of the area.
        self.area.connect_get_child_position(|area, child| {
            // Only the dropdown is placed here; what else lies over the terminal fills it.
            if child.widget_name() != "sy-ask-card" {
                return None;
            }
            let (width, height) = (area.width(), area.height());
            child.measure(gtk::Orientation::Horizontal, -1);
            let (min, natural, ..) = child.measure(gtk::Orientation::Vertical, width);
            let tall = natural.min(height * TALLEST_PERCENT / 100).max(min);
            Some(gdk::Rectangle::new(0, 0, width, tall))
        });
        let keys = gtk::EventControllerKey::new();
        let weak = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, modifiers| {
            let held = gdk::ModifierType::SHIFT_MASK
                | gdk::ModifierType::CONTROL_MASK
                | gdk::ModifierType::ALT_MASK
                | gdk::ModifierType::SUPER_MASK;
            match weak.upgrade() {
                Some(this) if key == gdk::Key::Escape && !modifiers.intersects(held) => {
                    this.close(true);
                    glib::Propagation::Stop
                }
                _ => glib::Propagation::Proceed,
            }
        });
        self.drop.add_controller(keys);
        // Before the button or the field that has the keyboard.
        let presses = gtk::EventControllerKey::new();
        presses.set_propagation_phase(gtk::PropagationPhase::Capture);
        let presses_it = |key| {
            matches!(
                key,
                gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::ISO_Enter | gdk::Key::space
            )
        };
        let weak = Rc::downgrade(self);
        presses.connect_key_pressed(move |_, key, _, _| {
            let Some(this) = weak.upgrade().filter(|_| presses_it(key)) else {
                return glib::Propagation::Proceed;
            };
            let early = !this.armed();
            let dead = this.held.get().unwrap_or(early);
            this.held.set(Some(dead));
            if dead || early {
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });
        let weak = Rc::downgrade(self);
        presses.connect_key_released(move |_, key, _, _| {
            if let Some(this) = weak.upgrade().filter(|_| presses_it(key)) {
                this.held.set(None);
            }
        });
        self.drop.add_controller(presses);
        // A click on the terminal below closes it, once the button is up.
        let clicks = gtk::EventControllerLegacy::new();
        clicks.set_propagation_phase(gtk::PropagationPhase::Capture);
        let (weak, pressed) = (Rc::downgrade(self), Cell::new(false));
        clicks.connect_event(move |_, event| {
            let primary = event
                .downcast_ref::<gdk::ButtonEvent>()
                .is_some_and(|b| b.button() == gdk::BUTTON_PRIMARY);
            match event.event_type() {
                gdk::EventType::ButtonPress if primary => pressed.set(true),
                gdk::EventType::TouchBegin => pressed.set(true),
                gdk::EventType::ButtonRelease | gdk::EventType::TouchEnd
                    if pressed.replace(false) =>
                {
                    let weak = weak.clone();
                    glib::idle_add_local_once(move || {
                        if let Some(this) = weak.upgrade() {
                            this.close(true);
                        }
                    });
                }
                _ => {}
            }
            glib::Propagation::Proceed
        });
        self.terminals.root.add_controller(clicks);
        let weak = Rc::downgrade(self);
        self.answering.listen(move |told| {
            if let Some(this) = weak.upgrade() {
                this.told(told);
            }
        });
        let weak = Rc::downgrade(self);
        self.answering.set_on_screen(move |id| {
            weak.upgrade().is_some_and(|this| {
                this.agent.borrow().as_deref() == Some(id) && this.area.is_mapped()
            })
        });
    }

    fn told(self: &Rc<Self>, told: &Told) {
        match told {
            Told::Changed(changed) => self.changed(changed),
            Told::Updated => {
                self.update_card();
                if let Some(session) = self.current() {
                    let state = self.answering.answers_supported();
                    self.show_bar(AgentAsk::of(&session).as_ref(), state);
                }
            }
            Told::Sent { id, key } => {
                if let Some(card) = self
                    .card()
                    .filter(|c| c.session == *id && c.ask.key == *key)
                {
                    card.clear_field();
                }
            }
            Told::Gone(id) => {
                if self.agent.borrow().as_deref() == Some(id.as_str()) {
                    self.close_by_itself();
                }
            }
        }
    }

    /// What ends a question closes the dropdown, unless that was an answer from here and the next
    /// one waits. A failure that was read in it goes; one not yet seen stays.
    fn changed(self: &Rc<Self>, changed: &[Changed]) {
        let Some(id) = self.agent.borrow().clone() else {
            return;
        };
        let Some(change) = changed.iter().find(|c| c.id == id) else {
            return;
        };
        if !self.open.get() {
            return;
        }
        self.answering.questions.borrow_mut().seen(&id);
        let next = self.current().as_ref().and_then(AgentAsk::of);
        match next.filter(|_| change.advances) {
            Some(next) => self.advance(&id, next),
            // The last answer was given here: back to the agent.
            None if change.answered_here => {
                let had_keyboard = self.has_keyboard();
                if self.hide() && had_keyboard {
                    self.give_keyboard_back();
                }
            }
            None => self.close_by_itself(),
        }
    }

    pub fn set_on_show_terminal(&self, f: impl Fn() + 'static) {
        *self.on_show_terminal.borrow_mut() = Some(Box::new(f));
    }

    pub fn set_on_opened(&self, f: impl Fn() + 'static) {
        *self.on_opened.borrow_mut() = Some(Box::new(f));
    }

    pub fn is_open(&self) -> bool {
        self.open.get()
    }

    fn session(&self, id: &str) -> Option<Session> {
        self.answering.session(id)
    }

    fn current(&self) -> Option<Session> {
        let id = self.agent.borrow().clone()?;
        self.session(&id)
    }

    /// Another agent is on screen: the dropdown was about the one before.
    pub fn set_agent(self: &Rc<Self>, id: &str) {
        if self.agent.borrow().as_deref() != Some(id) {
            self.close(false);
            *self.agent.borrow_mut() = Some(id.to_string());
            self.bar_sig.set(0);
        }
    }

    /// Follows what Core says now.
    pub fn refresh(self: &Rc<Self>) {
        // One picture of Core for both: see `Answering::sync`.
        let state = self.answering.state();
        self.answering.sync(&state);
        let agent = self.agent.borrow().clone();
        let session = agent.and_then(|id| state.agents.get(&id).cloned());
        let ask = session.as_ref().and_then(AgentAsk::of);
        self.show_bar(ask.as_ref(), state.answers_supported);
        self.update_card();
    }

    /// The next question of the same agent takes the place of the answered one.
    fn advance(self: &Rc<Self>, id: &str, next: AgentAsk) {
        self.armed_at.set(Some(Instant::now() + ARMING));
        if self.held.get().is_some() {
            self.held.set(Some(true));
        }
        // The keyboard stays in the dropdown: the widgets that had it go.
        self.drop.grab_focus();
        let card = self.build(id, next);
        if !self.answering.questions.borrow().is_busy(id) {
            if let Some(field) = card.field.as_ref() {
                field.grab_focus();
            }
        }
        *self.card.borrow_mut() = Some(card);
        self.bar_sig.set(0);
    }

    /// The question ended elsewhere, maybe in the middle of a sentence: the rest of it, and its
    /// Return, must not reach the terminal or press a button. The bar itself takes the keyboard.
    fn close_by_itself(self: &Rc<Self>) {
        if self.has_keyboard() {
            self.bar.set_visible(true);
            self.bar.set_focusable(true);
            self.bar.set_widget_name("sy-ask-parked");
            self.bar.grab_focus();
        }
        self.hide();
    }

    fn armed(&self) -> bool {
        self.armed_at.get().is_none_or(|at| Instant::now() >= at)
    }

    fn show_bar(self: &Rc<Self>, ask: Option<&AgentAsk>, supported: bool) {
        let open = self.open.get();
        let failed = !open
            && self
                .agent
                .borrow()
                .as_ref()
                .is_some_and(|id| self.answering.questions.borrow().failed(id));
        let sig = crate::ctx::signature(&(
            ask.map(|a| (&a.key, &a.title, &a.place, a.kind)),
            supported,
            open,
            failed,
        ));
        if sig == self.bar_sig.get() {
            return;
        }
        self.bar_sig.set(sig);
        clear_box(&self.bar);
        // While it holds the keyboard it stays, empty or not.
        self.bar.set_visible(ask.is_some() || self.bar.is_focus());
        let Some(ask) = ask else { return };
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let finished = ask.kind == AskKind::Finished;
        // A check mark, not a question mark: nothing is asked.
        let icon = gtk::Image::from_icon_name(if finished {
            "object-select-symbolic"
        } else {
            "dialog-question-symbolic"
        });
        icon.add_css_class("sy-ask-accent");
        row.append(&icon);
        let title = gtk::Label::new(Some(&one_line(&ask.title)));
        title.add_css_class("heading");
        title.set_xalign(0.0);
        title.set_hexpand(true);
        title.set_ellipsize(pango::EllipsizeMode::End);
        row.append(&title);
        if let Some(place) = &ask.place {
            let place = gtk::Label::new(Some(place));
            place.add_css_class("sy-ask-accent");
            row.append(&place);
        }
        let failed = failed.then_some("The answer was not sent");
        if let Some(failed) = failed {
            let failed = gtk::Label::new(Some(failed));
            failed.add_css_class("sy-ask-accent");
            row.append(&failed);
        }
        let spoken = [Some(ask.title.as_str()), ask.place.as_deref(), failed]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(", ");
        // An older Core cannot take answers: the words, and nothing to press.
        if !supported {
            row.set_widget_name("sy-ask-bar");
            row.add_css_class("sy-ask");
            row.add_css_class("sy-ask-bar");
            mark_finished(&row, finished);
            row.set_tooltip_text(Some(&ask.title));
            self.bar.append(&row);
            return;
        }
        let word = gtk::Label::new(Some(if open {
            "Hide"
        } else if finished {
            "Reply"
        } else {
            "Answer"
        }));
        word.add_css_class("sy-ask-accent");
        row.append(&word);
        let arrow = gtk::Image::from_icon_name(if open {
            "pan-up-symbolic"
        } else {
            "pan-down-symbolic"
        });
        arrow.add_css_class("sy-ask-accent");
        row.append(&arrow);
        let button = gtk::Button::new();
        button.set_child(Some(&row));
        button.set_widget_name("sy-ask-bar");
        button.add_css_class("flat");
        button.add_css_class("sy-ask");
        button.add_css_class("sy-ask-bar");
        mark_finished(&button, finished);
        button.set_tooltip_text(Some(&ask.title));
        button.update_property(&[gtk::accessible::Property::Label(&spoken)]);
        button.update_state(&[gtk::accessible::State::Expanded(Some(open))]);
        let weak = Rc::downgrade(self);
        button.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                this.toggle();
            }
        });
        self.bar.append(&button);
    }

    /// For screenshots: the first answer, clicked.
    pub fn answer_first(&self) {
        if let Some(button) = self.card().and_then(|c| c.buttons.first().cloned()) {
            button.emit_clicked();
        }
    }

    pub fn toggle(self: &Rc<Self>) {
        if self.open.get() {
            self.close(true);
        } else {
            self.open();
        }
    }

    /// Asked for from outside the window: the Return that asked may still be held, so the question
    /// takes none for a moment, as one that has just come up.
    pub fn open_from_search(self: &Rc<Self>) {
        self.open();
        if self.open.get() {
            self.armed_at.set(Some(Instant::now() + ARMING));
        }
    }

    pub fn open(self: &Rc<Self>) {
        self.answering.sync(&self.answering.state());
        let supported = self.answering.answers_supported();
        let Some(session) = self.current() else {
            return;
        };
        let Some(ask) = AgentAsk::of(&session).filter(|_| supported) else {
            return;
        };
        if self.open.replace(true) {
            return;
        }
        // Opened by the owner: it answers at once.
        self.armed_at.set(None);
        self.held.set(None);
        // The side panel goes first: the two are never open together.
        self.tell_opened();
        let card = self.build(&session.id, ask.clone());
        *self.card.borrow_mut() = Some(card.clone());
        self.drop.set_visible(true);
        // Filled while hidden, GTK still holds the height of what was there before.
        self.drop.queue_resize();
        self.bar_sig.set(0);
        self.show_bar(Some(&ask), true);
        self.update_card();
        let field = card.field.as_ref().filter(|f| f.is_sensitive());
        match field {
            Some(field) => field.grab_focus(),
            None => self.drop.grab_focus(),
        };
    }

    fn tell_opened(&self) {
        if let Some(told) = self.on_opened.borrow().as_ref() {
            told();
        }
    }

    /// Takes the dropdown away. True when it was there.
    fn hide(&self) -> bool {
        if !self.open.replace(false) {
            return false;
        }
        self.drop.set_visible(false);
        clear_box(&self.drop);
        self.card.replace(None);
        self.bar_sig.set(0);
        self.tell_opened();
        true
    }

    /// Closed by the owner; with `typing` the keyboard goes back to the agent.
    pub fn close(self: &Rc<Self>, typing: bool) {
        let had_keyboard = self.has_keyboard();
        if !self.hide() {
            return;
        }
        if let Some(session) = self.current() {
            self.answering.questions.borrow_mut().seen(&session.id);
            if typing && had_keyboard {
                self.give_keyboard_back();
            }
            self.show_bar(AgentAsk::of(&session).as_ref(), true);
        }
    }

    fn has_keyboard(&self) -> bool {
        let focus = self.drop.root().and_then(|root| root.focus());
        focus.is_some_and(|f| {
            f == *self.drop.upcast_ref::<gtk::Widget>() || f.is_ancestor(&self.drop)
        })
    }

    fn give_keyboard_back(&self) {
        if let Some(session) = self.current() {
            self.terminals.show(&session, true);
        }
    }

    fn build(self: &Rc<Self>, session: &str, ask: AgentAsk) -> Rc<Card> {
        clear_box(&self.drop);
        mark_finished(&self.drop, ask.kind == AskKind::Finished);
        let weak = Rc::downgrade(self);
        let armed = Rc::new(move || weak.upgrade().is_some_and(|this| this.armed()));
        let weak = Rc::downgrade(self);
        let shape = Shape::Dropdown {
            show_in_terminal: Rc::new(move || {
                if let Some(this) = weak.upgrade() {
                    this.show_in_terminal();
                }
            }),
        };
        let card = Card::new(self.answering.clone(), session, ask, shape, armed);
        if let Some(content) = &card.content {
            self.drop.append(content);
        }
        self.drop.append(&card.footer);
        card
    }

    fn card(&self) -> Option<Rc<Card>> {
        self.card.borrow().clone()
    }

    fn update_card(&self) {
        if let Some(card) = self.card() {
            // What had the keyboard may be disabled now; the dropdown keeps it.
            let had_keyboard = self.has_keyboard();
            card.update();
            let lost = self
                .drop
                .root()
                .and_then(|root| root.focus())
                .is_none_or(|f| !f.is_sensitive());
            if had_keyboard && lost {
                self.drop.grab_focus();
            }
        }
    }

    /// The terminal with the keyboard, at the question.
    fn show_in_terminal(self: &Rc<Self>) {
        let Some(card) = self.card() else { return };
        self.close(false);
        if let Some(told) = self.on_show_terminal.borrow().as_ref() {
            told();
        }
        let Some(session) = self.session(&card.session) else {
            return;
        };
        self.terminals.show(&session, true);
        let Some(terminal) = self.terminals.typable(&card.session) else {
            return;
        };
        let Some(adjustment) = terminal.vadjustment() else {
            return;
        };
        let bottom = adjustment.upper() - adjustment.page_size();
        // A dialog is on the last screen.
        let row = (card.ask.kind == AskKind::Message)
            .then(|| row_of(&terminal, &adjustment, &card.ask.title))
            .flatten();
        adjustment.set_value(row.unwrap_or(bottom));
    }
}

/// Where in the terminal's scrollback `needle` begins, as a value of its adjustment.
fn row_of(terminal: &vte::Terminal, adjustment: &gtk::Adjustment, needle: &str) -> Option<f64> {
    let first = adjustment.lower() as i64;
    let rows = (adjustment.upper() - adjustment.lower()) as usize;
    find_row(
        needle,
        rows,
        adjustment.page_size() as usize,
        |from, count| {
            let from = first + from as i64;
            crate::answering::text_of_rows(terminal, from, from + count as i64)
        },
    )
    .map(|row| (first + row as i64) as f64)
}

/// Teal instead of orange (theme).
fn mark_finished(widget: &impl IsA<gtk::Widget>, finished: bool) {
    if finished {
        widget.add_css_class("finished");
    } else {
        widget.remove_css_class("finished");
    }
}

/// The bar is one line.
fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}
