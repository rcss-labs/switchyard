//! The bar of a waiting agent (orange; teal after a finished turn) and the dropdown that hangs from it over the terminal. The
//! dropdown is an overlay, so the terminal never changes its size. Everything an agent wrote is shown
//! as plain text. What is typed goes into the terminal of the agent that was asked, or nowhere.

use crate::ctx::Ctx;
use crate::terminal::Terminals;
use crate::util::*;
use adw::prelude::*;
use app_core::questions::*;
use gtk::{gdk, glib, pango};
use serde::Deserialize;
use serde_json::json;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};
use switchyard_proto::{method, Answer, Question, Session, Step};
use vte::prelude::*;

/// The dropdown is at most this part of the terminal area; then it scrolls.
const TALLEST_PERCENT: i32 = 60;

#[derive(Deserialize)]
struct Typed {
    #[serde(rename = "type")]
    steps: Vec<Step>,
}

/// One answer on its way.
struct Sending {
    id: String,
    key: String,
    question_id: Option<String>,
    answer: Answer,
    /// The agent's terminal at the click: the steps go there or nowhere.
    terminal: Option<vte::Terminal>,
    name: String,
}

/// The widgets of the open dropdown. They stay while its question is open, so that what is typed
/// keeps the keyboard.
struct Card {
    session: String,
    ask: AgentAsk,
    note: gtk::Label,
    answers: gtk::Box,
    buttons: Vec<gtk::Button>,
    field_row: gtk::Box,
    field: Option<gtk::TextView>,
    send: Option<gtk::Button>,
    /// Question, option, its button and its mark.
    options: Vec<(usize, String, gtk::Button, gtk::Image)>,
    own: Vec<gtk::TextView>,
}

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
    ctx: Rc<Ctx>,
    terminals: Rc<Terminals>,
    questions: RefCell<Questions>,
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
}

impl QuestionView {
    pub fn new(ctx: Rc<Ctx>, terminals: Rc<Terminals>) -> Rc<QuestionView> {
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
            ctx,
            terminals,
            questions: RefCell::default(),
            agent: RefCell::new(None),
            card: RefCell::new(None),
            open: Cell::new(false),
            bar_sig: Cell::new(0),
            armed_at: Cell::new(None),
            held: Cell::new(None),
            on_opened: RefCell::new(None),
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
        self.terminals.set_on_owner_key(move |id| {
            if let Some(this) = weak.upgrade() {
                this.answered_in_terminal(id);
            }
        });
    }

    pub fn set_on_opened(&self, f: impl Fn() + 'static) {
        *self.on_opened.borrow_mut() = Some(Box::new(f));
    }

    pub fn is_open(&self) -> bool {
        self.open.get()
    }

    fn session(&self, id: &str) -> Option<Session> {
        self.ctx.controller.snapshot().agents.get(id).cloned()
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
        let state = self.ctx.controller.snapshot();
        let sessions: Vec<&Session> = state.agents.values().collect();
        let id = self.agent.borrow().clone();
        let session = id.as_ref().and_then(|id| state.agents.get(id));
        let ask = session.and_then(AgentAsk::of);
        let (advances, given, changed) = {
            let mut questions = self.questions.borrow_mut();
            let advances = session.is_some_and(|s| questions.advances(s));
            let given = id.as_ref().is_some_and(|id| questions.answered_here(id));
            (advances, given, questions.note(&sessions))
        };
        // What ends a question closes it, unless that was an answer from here and the next one
        // waits. A failure that was read in the dropdown goes; one not yet seen stays.
        if let Some(id) = id.filter(|id| changed.contains(id) && self.open.get()) {
            self.questions.borrow_mut().seen(&id);
            match ask.clone().filter(|_| advances) {
                Some(next) => self.advance(&id, next),
                // The last answer was given here: back to the agent.
                None if given => {
                    let had_keyboard = self.has_keyboard();
                    if self.hide() && had_keyboard {
                        self.give_keyboard_back();
                    }
                }
                None => self.close_by_itself(),
            }
        }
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
        if !self.questions.borrow().is_busy(id) {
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
                .is_some_and(|id| self.questions.borrow().failed(id));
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

    pub fn open(self: &Rc<Self>) {
        let state = self.ctx.controller.snapshot();
        let Some(session) = self.current() else {
            return;
        };
        let Some(ask) = AgentAsk::of(&session).filter(|_| state.answers_supported) else {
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
            self.questions.borrow_mut().seen(&session.id);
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
        let draft = self.questions.borrow().draft(session, &ask.key);
        let content = gtk::Box::new(gtk::Orientation::Vertical, 8);
        content.add_css_class("sy-ask-content");
        if let Some(asker) = &ask.asker {
            content.append(&quiet(&format!("Asked by the {asker} subagent")));
        }
        if let Some(text) = &ask.text {
            content.append(&plain(text));
        }
        if let Some(detail) = &ask.detail {
            let detail = plain(detail);
            detail.add_css_class("monospace");
            detail.add_css_class("sy-ask-box");
            content.append(&detail);
        }
        let (mut options, mut own) = (vec![], vec![]);
        let sends_on_pick = ask.questions.len() == 1 && !ask.questions[0].multi;
        for (q, question) in ask.questions.iter().enumerate() {
            let heading = [
                Some(question.header.as_str()).filter(|h| !h.is_empty()),
                question.multi.then_some("Pick any number"),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ");
            if !heading.is_empty() {
                let l = quiet(&heading);
                l.set_margin_top(if q == 0 { 0 } else { 8 });
                content.append(&l);
            }
            let asked = plain(&question.question);
            asked.add_css_class("heading");
            content.append(&asked);
            for (o, option) in question.options.iter().enumerate() {
                let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                let mark = gtk::Image::new();
                mark.set_valign(gtk::Align::Center);
                mark.set_visible(!sends_on_pick);
                row.append(&mark);
                let words = gtk::Box::new(gtk::Orientation::Vertical, 1);
                words.set_hexpand(true);
                let name = plain(&option.label);
                name.set_selectable(false);
                name.add_css_class("heading");
                words.append(&name);
                if !option.description.is_empty() {
                    let about = quiet(&option.description);
                    words.append(&about);
                }
                row.append(&words);
                if sends_on_pick {
                    let arrow = gtk::Image::from_icon_name("go-next-symbolic");
                    arrow.add_css_class("sy-ask-accent");
                    row.append(&arrow);
                }
                let button = gtk::Button::new();
                button.set_child(Some(&row));
                button.set_widget_name(&format!("sy-ask-option-{q}-{o}"));
                button.add_css_class("sy-ask-button");
                button.update_property(&[gtk::accessible::Property::Label(
                    &[option.label.as_str(), option.description.as_str()]
                        .into_iter()
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                        .join(", "),
                )]);
                let (weak, id) = (Rc::downgrade(self), session.to_string());
                let (label, key) = (option.label.clone(), ask.key.clone());
                let (text, multi) = (question.question.clone(), question.multi);
                button.connect_clicked(move |_| {
                    let Some(this) = weak.upgrade().filter(|this| this.armed()) else {
                        return;
                    };
                    if sends_on_pick {
                        let chosen = [(text.clone(), label.clone())].into();
                        this.answer(Answer::Choices(chosen));
                        return;
                    }
                    this.edit(&id, &key, |d| d.pick(&label, q, multi));
                    this.clear_own(q);
                });
                content.append(&button);
                options.push((q, option.label.clone(), button, mark));
            }
            let (holder, view) = self.field(
                "Or type your own answer…",
                draft.own.get(&q).map_or("", String::as_str),
            );
            view.set_widget_name(&format!("sy-ask-own-{q}"));
            view.update_property(&[gtk::accessible::Property::Label(&format!(
                "Your own answer to: {}",
                question.question
            ))]);
            let (weak, id, key) = (Rc::downgrade(self), session.to_string(), ask.key.clone());
            let multi = question.multi;
            view.buffer().connect_changed(move |buffer| {
                if let Some(this) = weak.upgrade() {
                    let text = contents(buffer);
                    this.edit(&id, &key, |d| d.set_own(&text, q, multi));
                }
            });
            content.append(&holder);
            own.push(view);
        }

        if content.first_child().is_some() {
            let scroller = gtk::ScrolledWindow::new();
            scroller.set_widget_name("sy-ask-scroll");
            scroller.set_hscrollbar_policy(gtk::PolicyType::Never);
            scroller.set_propagate_natural_height(true);
            scroller.set_vexpand(true);
            scroller.set_child(Some(&content));
            // At their full height, not their least: the fields in it grow with what is typed.
            if let Some(viewport) = scroller.child().and_downcast::<gtk::Viewport>() {
                viewport.set_vscroll_policy(gtk::ScrollablePolicy::Natural);
            }
            // The end of a message is where it asks.
            if matches!(ask.kind, AskKind::Message | AskKind::Finished) {
                let adjustment = scroller.vadjustment();
                glib::idle_add_local_once(move || {
                    adjustment.set_value(adjustment.upper() - adjustment.page_size());
                });
            }
            self.drop.append(&scroller);
        }

        // The answers stay in view.
        let footer = gtk::Box::new(gtk::Orientation::Vertical, 8);
        footer.add_css_class("sy-ask-footer");
        let note = gtk::Label::new(None);
        note.set_widget_name("sy-ask-note");
        note.add_css_class("sy-ask-accent");
        note.set_xalign(0.0);
        note.set_wrap(true);
        note.set_wrap_mode(pango::WrapMode::WordChar);
        footer.append(&note);
        let nothing = AnswerControls::of(
            &ask,
            switchyard_proto::AgentKind::Claude,
            true,
            false,
            false,
            &draft,
        );
        let answers = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let buttons: Vec<gtk::Button> = nothing
            .buttons
            .iter()
            .enumerate()
            .map(|(i, b)| {
                let button = gtk::Button::with_label(b.title);
                button.set_widget_name(&format!("sy-ask-answer-{i}"));
                button.add_css_class(if b.primary {
                    "sy-ask-primary"
                } else {
                    "sy-ask-button"
                });
                let (weak, answer) = (Rc::downgrade(self), b.answer.clone());
                button.connect_clicked(move |_| {
                    if let Some(this) = weak.upgrade() {
                        this.answer(answer.clone());
                    }
                });
                answers.append(&button);
                button
            })
            .collect();
        footer.append(&answers);
        let field_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let field = nothing.field.as_ref().map(|f| {
            let (holder, view) = self.field(f.placeholder, &draft.text);
            view.set_widget_name("sy-ask-field");
            view.update_property(&[gtk::accessible::Property::Label(f.placeholder)]);
            let (weak, id, key) = (Rc::downgrade(self), session.to_string(), ask.key.clone());
            view.buffer().connect_changed(move |buffer| {
                if let Some(this) = weak.upgrade() {
                    let text = contents(buffer);
                    this.edit(&id, &key, |d| d.text = text);
                }
            });
            field_row.append(&holder);
            view
        });
        footer.append(&field_row);
        let last = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let send = nothing.send.as_ref().map(|s| {
            let button = gtk::Button::with_label(s.title);
            button.set_widget_name("sy-ask-send");
            button.add_css_class(if s.primary {
                "sy-ask-primary"
            } else {
                "sy-ask-button"
            });
            button.set_valign(gtk::Align::End);
            button.set_tooltip_text(Some("Return"));
            let weak = Rc::downgrade(self);
            button.connect_clicked(move |_| {
                if let Some(this) = weak.upgrade() {
                    this.send_typed();
                }
            });
            if field.is_some() {
                field_row.append(&button);
            } else {
                last.append(&button);
            }
            button
        });
        let show = gtk::Button::new();
        let words = adw::ButtonContent::new();
        words.set_icon_name("utilities-terminal-symbolic");
        words.set_label("Show in terminal");
        show.set_child(Some(&words));
        show.set_widget_name("sy-ask-show");
        show.add_css_class("sy-ask-button");
        show.set_halign(gtk::Align::End);
        show.set_hexpand(true);
        let weak = Rc::downgrade(self);
        show.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                this.show_in_terminal();
            }
        });
        last.append(&show);
        footer.append(&last);
        self.drop.append(&footer);
        Rc::new(Card {
            session: session.to_string(),
            ask,
            note,
            answers,
            buttons,
            field_row,
            field,
            send,
            options,
            own,
        })
    }

    /// A field of a few lines: Return sends, as in the terminal; Shift+Return is a new line.
    fn field(self: &Rc<Self>, placeholder: &str, text: &str) -> (gtk::Overlay, gtk::TextView) {
        let view = gtk::TextView::new();
        view.set_wrap_mode(gtk::WrapMode::WordChar);
        view.set_accepts_tab(false);
        view.set_top_margin(5);
        view.set_bottom_margin(5);
        view.set_left_margin(8);
        view.set_right_margin(8);
        view.buffer().set_text(text);
        let scroller = gtk::ScrolledWindow::new();
        scroller.set_hscrollbar_policy(gtk::PolicyType::Never);
        // A field as high as its lines: a scrollbar of its own would ask for more.
        scroller.set_vscrollbar_policy(gtk::PolicyType::External);
        scroller.set_propagate_natural_height(true);
        scroller.set_min_content_height(32);
        scroller.set_max_content_height(90);
        scroller.set_child(Some(&view));
        scroller.add_css_class("sy-ask-field");
        let holder = gtk::Overlay::new();
        holder.set_child(Some(&scroller));
        holder.set_hexpand(true);
        let hint = quiet(placeholder);
        hint.set_wrap(false);
        hint.set_ellipsize(pango::EllipsizeMode::End);
        hint.set_can_target(false);
        // Where the first line is typed.
        hint.set_margin_start(9);
        hint.set_margin_top(6);
        hint.set_valign(gtk::Align::Start);
        hint.set_visible(text.is_empty());
        holder.add_overlay(&hint);
        let shown = hint.clone();
        view.buffer()
            .connect_changed(move |b| shown.set_visible(b.char_count() == 0));
        // A field that grew can be left scrolled as when it was lower, with its first line cut:
        // laid out once more, it is right.
        // Weakly: the view holds its buffer, which holds this.
        let grown = view.downgrade();
        view.buffer().connect_changed(move |_| {
            let view = grown.clone();
            glib::timeout_add_local_once(Duration::from_millis(100), move || {
                if let Some(view) = view.upgrade() {
                    view.queue_allocate();
                }
            });
        });
        let keys = gtk::EventControllerKey::new();
        keys.set_name(Some("sy-ask-send-keys"));
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        // While an input method composes, Return belongs to it.
        let composing = Rc::new(Cell::new(false));
        let told = composing.clone();
        view.connect_preedit_changed(move |_, preedit| told.set(!preedit.is_empty()));
        keys.connect_key_pressed(move |_, key, _, modifiers| {
            let enter = matches!(key, gdk::Key::Return | gdk::Key::KP_Enter);
            let new_line = modifiers.contains(gdk::ModifierType::SHIFT_MASK)
                && !modifiers.contains(gdk::ModifierType::CONTROL_MASK);
            match weak.upgrade() {
                Some(this) if enter && !new_line && !composing.get() => {
                    this.send_typed();
                    glib::Propagation::Stop
                }
                _ => glib::Propagation::Proceed,
            }
        });
        view.add_controller(keys);
        (holder, view)
    }

    fn card(&self) -> Option<Rc<Card>> {
        self.card.borrow().clone()
    }

    fn edit(self: &Rc<Self>, id: &str, key: &str, change: impl FnOnce(&mut AnswerDraft)) {
        let mut draft = self.questions.borrow().draft(id, key);
        change(&mut draft);
        self.questions.borrow_mut().set_draft(id, key, draft);
        self.update_card();
    }

    /// A choice takes the place of an own answer.
    fn clear_own(&self, question: usize) {
        let Some(card) = self.card() else { return };
        let draft = self.questions.borrow().draft(&card.session, &card.ask.key);
        if let Some(view) = card.own.get(question) {
            if !draft.own.contains_key(&question) && view.buffer().char_count() > 0 {
                view.buffer().set_text("");
            }
        }
    }

    fn controls(&self, card: &Card, session: &Session) -> (AnswerControls, Phase) {
        let questions = self.questions.borrow();
        let phase = questions.phase(&card.session, &card.ask.key);
        let controls = AnswerControls::of(
            &card.ask,
            session.agent,
            self.terminals.typable(&card.session).is_some(),
            matches!(phase, Phase::TerminalOnly(_)),
            questions.is_busy(&card.session) || phase == Phase::Sent,
            &questions.draft(&card.session, &card.ask.key),
        );
        (controls, phase)
    }

    /// What can be pressed, and what is said above it.
    fn update_card(self: &Rc<Self>) {
        let Some(card) = self.card() else { return };
        let Some(session) = self.session(&card.session) else {
            return;
        };
        let (controls, phase) = self.controls(&card, &session);
        let note = match &phase {
            Phase::Failed(s) | Phase::TerminalOnly(s) => Some(s.clone()),
            Phase::Waiting | Phase::Sending => Some("Sending…".into()),
            Phase::Sent => Some("Sent. Waiting for the agent…".into()),
            Phase::Ready => controls.reason.map(str::to_string),
        };
        card.note.set_visible(note.is_some());
        card.note.set_text(note.as_deref().unwrap_or(""));
        card.answers.set_visible(!controls.buttons.is_empty());
        for (button, b) in card.buttons.iter().zip(&controls.buttons) {
            button.set_sensitive(b.enabled);
        }
        card.field_row.set_visible(controls.field.is_some());
        if let (Some(view), Some(field)) = (&card.field, &controls.field) {
            view.set_sensitive(field.enabled);
        }
        if let Some(button) = &card.send {
            button.set_visible(controls.send.is_some() && !controls.sends_on_pick);
            button.set_sensitive(controls.send.as_ref().is_some_and(|s| s.enabled));
        }
        let draft = self.questions.borrow().draft(&card.session, &card.ask.key);
        for (q, label, button, mark) in &card.options {
            let picked = draft.picked.get(q).is_some_and(|p| p.contains(label));
            let multi = card.ask.questions[*q].multi;
            mark.set_icon_name(Some(match (multi, picked) {
                (true, true) => "checkbox-checked-symbolic",
                (true, false) => "checkbox-symbolic",
                (false, true) => "radio-checked-symbolic",
                (false, false) => "radio-symbolic",
            }));
            button.set_sensitive(controls.choices_enabled);
            if picked {
                button.add_css_class("picked");
            } else {
                button.remove_css_class("picked");
            }
        }
        for view in &card.own {
            view.set_sensitive(controls.choices_enabled);
        }
    }

    fn send_typed(self: &Rc<Self>) {
        let Some(card) = self.card() else { return };
        let Some(session) = self.session(&card.session) else {
            return;
        };
        if let Some(send) = self.controls(&card, &session).0.send {
            if send.enabled {
                self.answer(send.answer);
            }
        }
    }

    /// Sends a click to Core, then types what Core says into this agent's terminal only.
    fn answer(self: &Rc<Self>, answer: Answer) {
        let Some(card) = self.card() else { return };
        let Some(session) = self.session(&card.session) else {
            return;
        };
        let id = card.session.clone();
        if !self.armed() || self.questions.borrow().is_busy(&id) {
            return;
        }
        let sending = Sending {
            key: card.ask.key.clone(),
            question_id: card.ask.question_id.clone(),
            answer: answer.clone(),
            // Before the call: the steps go to the terminal that was there at the click, or nowhere.
            terminal: self.terminals.typable(&id),
            name: session.name.clone(),
            id,
        };
        // What had the keyboard is disabled now; the dropdown keeps it.
        if self.has_keyboard() {
            self.drop.grab_focus();
        }
        // Codex takes no key before its dialog is up, and a lost one leaves it waiting.
        match session.question.filter(|q| q.dialog.is_some()) {
            Some(question) => {
                self.questions.borrow_mut().wait(&sending.id, &sending.key);
                self.update_card();
                self.await_dialog(sending, question, Instant::now());
            }
            None => self.send(sending),
        }
    }

    /// Sends once the question's dialog is on the agent's screen, or not at all.
    fn await_dialog(self: &Rc<Self>, sending: Sending, question: Question, started: Instant) {
        let now = self.session(&sending.id).and_then(|s| AgentAsk::of(&s));
        let terminal = self.terminals.typable(&sending.id);
        let seen = Waiting {
            open: now.is_some_and(|ask| ask.key == sending.key),
            here: self.agent.borrow().as_deref() == Some(sending.id.as_str())
                && self.area.is_mapped()
                && terminal == sending.terminal,
            up: terminal.is_some_and(|t| dialog_is_up(&screen_of(&t), &question)),
        };
        match dialog_wait(started.elapsed(), seen) {
            Wait::Go => self.send(sending),
            Wait::Sleep(long) => {
                let weak = Rc::downgrade(self);
                glib::timeout_add_local_once(long, move || {
                    if let Some(this) = weak.upgrade() {
                        this.await_dialog(sending, question, started);
                    }
                });
            }
            Wait::Drop => {
                self.questions
                    .borrow_mut()
                    .ended(&sending.id, &sending.key, Phase::Ready);
                self.update_card();
            }
            Wait::GiveUp(sentence) => self.report(sending, sentence),
        }
    }

    fn send(self: &Rc<Self>, sending: Sending) {
        // Another question has taken the place of the one that was answered: nothing is sent.
        if !still_asks(self.session(&sending.id).as_ref(), &sending.key) {
            self.questions
                .borrow_mut()
                .ended(&sending.id, &sending.key, Phase::Ready);
            self.refresh();
            self.update_card();
            return;
        }
        self.questions.borrow_mut().began(&sending.id, &sending.key);
        self.update_card();
        let answer = sending.answer.clone();
        let params =
            json!({"id": sending.id, "question_id": sending.question_id, "answer": answer});
        let weak = Rc::downgrade(self);
        self.ctx
            .call::<Typed>(method::SESSIONS_ANSWER, params, move |result| {
                let Some(this) = weak.upgrade() else { return };
                match result {
                    Err(error) => this.refused(sending, refusal(&error)),
                    Ok(typed) => match terminal_steps(&typed.steps) {
                        Some(steps) => this.type_steps(sending, Typing::new(steps), Instant::now()),
                        None => this.refused(sending, unknown_step()),
                    },
                }
            });
    }

    fn refused(self: &Rc<Self>, sending: Sending, why: Refusal) {
        let (id, key) = (&sending.id, &sending.key);
        match why {
            Refusal::Gone(sentence) => {
                self.questions.borrow_mut().ended(id, key, Phase::Ready);
                if self.agent.borrow().as_deref() == Some(id.as_str()) {
                    self.close_by_itself();
                }
                self.ctx.toast(sentence);
            }
            Refusal::TerminalOnly(sentence) => {
                let phase = Phase::TerminalOnly(sentence.into());
                self.questions.borrow_mut().ended(id, key, phase);
                self.update_card();
            }
            Refusal::Failed(sentence) => self.report(sending, &sentence),
        }
    }

    /// Says so where the owner looks, and keeps what was typed.
    fn report(self: &Rc<Self>, sending: Sending, sentence: &str) {
        // Whatever changed meanwhile is taken in first, so that it does not take the sentence along.
        self.refresh();
        let now = self.session(&sending.id).and_then(|s| AgentAsk::of(&s));
        // What was typed for one question is never put into the next one.
        let keeps = match &now {
            Some(ask) if ask.question_id.is_some() => Some(sending.key.as_str()),
            other => other.as_ref().map(|ask| ask.key.as_str()),
        };
        {
            let mut questions = self.questions.borrow_mut();
            questions.ended(&sending.id, &sending.key, Phase::Ready);
            questions.report(&sending.id, keeps, sentence, &sending.answer);
        }
        let on_screen = self.bar.is_mapped() || self.area.is_mapped();
        if now.is_some() && on_screen && self.agent.borrow().as_deref() == Some(sending.id.as_str())
        {
            // Not opened again: the dropdown says it if it is open, else the bar does.
            self.bar_sig.set(0);
            self.refresh();
        } else {
            self.ctx.toast(&format!("{}: {sentence}", sending.name));
        }
    }

    fn type_steps(self: &Rc<Self>, sending: Sending, mut typing: Typing, started: Instant) {
        let session = self.session(&sending.id);
        let terminal = sending
            .terminal
            .clone()
            .filter(|t| self.terminals.typable(&sending.id).as_ref() == Some(t));
        let facts = Facts {
            here: terminal.is_some() && session.is_some(),
            dialog: session.as_ref().is_some_and(dialog_open),
            at_prompt: session.as_ref().is_some_and(at_prompt),
        };
        let mut wait = std::time::Duration::from_millis(1);
        match typing.next(started.elapsed(), facts) {
            // `here` was true, so there is a terminal.
            Act::Press(key) => {
                if let Some(t) = &terminal {
                    t.feed_child(key.bytes());
                }
            }
            // A bracketed paste: a line break in it does not send.
            Act::Paste(text) => {
                if let Some(t) = &terminal {
                    t.paste_text(&text);
                }
            }
            Act::Sleep(long) => wait = long,
            Act::Done => return self.sent(sending),
            Act::Failed(why) => return self.report(sending, &why),
        }
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(wait, move || {
            if let Some(this) = weak.upgrade() {
                this.type_steps(sending, typing, started);
            }
        });
    }

    fn sent(self: &Rc<Self>, sending: Sending) {
        // A finished turn has no question that would go away.
        let phase = if sending.question_id.is_none() {
            Phase::Ready
        } else {
            Phase::Sent
        };
        {
            let mut questions = self.questions.borrow_mut();
            questions.set_draft(&sending.id, &sending.key, AnswerDraft::default());
            questions.ended(&sending.id, &sending.key, phase);
        }
        let field = self
            .card()
            .filter(|c| c.session == sending.id && c.ask.key == sending.key)
            .and_then(|c| c.field.clone());
        if let Some(field) = field {
            field.buffer().set_text("");
        }
        self.refresh();
    }

    /// Core cannot see that a permission or a plan was answered in the terminal.
    fn answered_in_terminal(self: &Rc<Self>, id: &str) {
        if !self.ctx.controller.snapshot().answers_supported {
            return;
        }
        let Some(session) = self.session(id) else {
            return;
        };
        let screen = self
            .terminals
            .typable(id)
            .map(|t| screen_of(&t))
            .unwrap_or_default();
        let Some(question) = self
            .questions
            .borrow_mut()
            .answered_in_terminal(&session, &screen)
        else {
            return;
        };
        let params = json!({"id": id, "question_id": question, "answer": Answer::InTerminal {}});
        // What went wrong with it is nothing the owner can do anything about; the next key tries
        // again.
        let weak = Rc::downgrade(self);
        self.ctx
            .call::<serde_json::Value>(method::SESSIONS_ANSWER, params, move |result| {
                if let (Err(_), Some(this)) = (result, weak.upgrade()) {
                    this.questions.borrow_mut().not_told(&question);
                }
            });
    }

    /// The terminal with the keyboard, at the question.
    fn show_in_terminal(self: &Rc<Self>) {
        let Some(card) = self.card() else { return };
        self.close(false);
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

/// What the program's screen holds, wherever the owner has scrolled to.
fn screen_of(terminal: &vte::Terminal) -> String {
    let Some(adjustment) = terminal.vadjustment() else {
        return String::new();
    };
    let end = adjustment.upper() as i64;
    let first = end - adjustment.page_size() as i64;
    text_of_rows(terminal, first, end)
}

/// The rows from `first` up to `end`.
fn text_of_rows(terminal: &vte::Terminal, first: i64, end: i64) -> String {
    let (text, _) = terminal.text_range_format(
        vte::Format::Text,
        first as _,
        0,
        (end - 1) as _,
        terminal.column_count(),
    );
    text.map(|t| t.to_string()).unwrap_or_default()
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
            text_of_rows(terminal, from, from + count as i64)
        },
    )
    .map(|row| (first + row as i64) as f64)
}

fn contents(buffer: &gtk::TextBuffer) -> String {
    let (start, end) = buffer.bounds();
    buffer.text(&start, &end, false).to_string()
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

/// An agent's words: never markup, never a link.
fn plain(text: &str) -> gtk::Label {
    let l = label(text);
    l.set_wrap(true);
    l.set_wrap_mode(pango::WrapMode::WordChar);
    l.set_selectable(true);
    l
}

fn quiet(text: &str) -> gtk::Label {
    let l = plain(text);
    l.set_selectable(false);
    l.add_css_class("sy-ask-quiet");
    l
}
