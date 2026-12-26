//! What a question says and what answers it: the content of the orange bar's dropdown, and of the
//! open question of the Questions page. Everything an agent wrote is shown as plain text.

use crate::answering::Answering;
use crate::util::*;
use adw::prelude::*;
use app_core::agent_kinds::{self, Answers};
use app_core::questions::*;
use gtk::{gdk, glib, pango};
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;
use switchyard_proto::Answer;

/// Where the card is.
pub enum Shape {
    /// Over the terminal, with a way to the question in it.
    Dropdown { show_in_terminal: Rc<dyn Fn()> },
    /// The open question of the Questions page: with its keys, and Skip.
    Listed {
        skip: Rc<dyn Fn()>,
        open: Rc<dyn Fn()>,
    },
    /// A finished turn of the Questions page: the field for the next message.
    Finished { open: Rc<dyn Fn()> },
}

/// Whether a click or Return may answer now; a question that has just come up takes neither.
pub type Takes = Rc<dyn Fn() -> bool>;

/// The widgets of one question. They stay while it is open, so that what is typed keeps the
/// keyboard.
pub struct Card {
    pub session: String,
    pub ask: AgentAsk,
    answering: Rc<Answering>,
    takes: Takes,
    listed: bool,
    pub content: Option<gtk::ScrolledWindow>,
    pub footer: gtk::Box,
    note: gtk::Label,
    answers: gtk::Box,
    pub buttons: Vec<gtk::Button>,
    field_row: gtk::Box,
    pub field: Option<gtk::TextView>,
    send: Option<gtk::Button>,
    /// Question, option, its button, its mark and its number.
    options: Vec<(usize, String, gtk::Button, gtk::Image, gtk::Label)>,
    own: Vec<(gtk::Overlay, gtk::TextView)>,
    /// "Open agent" in place of the answers, where only its own terminal can answer.
    open_here: Option<gtk::Button>,
}

impl Card {
    pub fn new(
        answering: Rc<Answering>,
        session: &str,
        ask: AgentAsk,
        shape: Shape,
        takes: Takes,
    ) -> Rc<Card> {
        let draft = answering.draft(session, &ask.key);
        let listed = matches!(shape, Shape::Listed { .. });
        // Set once the card is whole; what its widgets do goes through it.
        Rc::new_cyclic(|card: &std::rc::Weak<Card>| {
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
                // A command that begins with a right-to-left letter still reads left to right. The
                // layout is made again when the label is shown, so the setting goes on at that point.
                detail.set_direction(gtk::TextDirection::Ltr);
                detail.set_xalign(0.0);
                detail.connect_map(|label| label.layout().set_auto_dir(false));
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
                // The page has it as the card's heading already.
                if !(listed && ask.questions.len() == 1 && question.question == ask.title) {
                    let asked = plain(&question.question);
                    asked.add_css_class("heading");
                    content.append(&asked);
                }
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
                    let number = key_hint(&(o + 1).to_string());
                    number.set_visible(false);
                    row.append(&number);
                    if sends_on_pick && !listed {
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
                    let weak = card.clone();
                    let label = option.label.clone();
                    let (text, multi) = (question.question.clone(), question.multi);
                    button.connect_clicked(move |_| {
                        let Some(card) = weak.upgrade().filter(|c| (c.takes)()) else {
                            return;
                        };
                        if sends_on_pick {
                            let chosen = [(text.clone(), label.clone())].into();
                            card.answer(Answer::Choices(chosen));
                            return;
                        }
                        card.edit(|d| d.pick(&label, q, multi));
                        card.clear_own(q);
                    });
                    content.append(&button);
                    options.push((q, option.label.clone(), button, mark, number));
                }
                let (holder, view) = field(
                    card,
                    "Or type your own answer…",
                    draft.own.get(&q).map_or("", String::as_str),
                );
                view.set_widget_name(&format!("sy-ask-own-{q}"));
                view.update_property(&[gtk::accessible::Property::Label(&format!(
                    "Your own answer to: {}",
                    question.question
                ))]);
                let weak = card.clone();
                let multi = question.multi;
                view.buffer().connect_changed(move |buffer| {
                    if let Some(card) = weak.upgrade() {
                        let text = contents(buffer);
                        card.edit(|d| d.set_own(&text, q, multi));
                    }
                });
                content.append(&holder);
                own.push((holder, view));
            }

            let content = content.first_child().is_some().then(|| {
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
                if !matches!(shape, Shape::Dropdown { .. }) {
                    // On the page a card is as high as what it says.
                    scroller.set_vexpand(false);
                    scroller.set_max_content_height(320);
                }
                // The end of a message is where it asks.
                if matches!(ask.kind, AskKind::Message | AskKind::Finished) {
                    let adjustment = scroller.vadjustment();
                    glib::idle_add_local_once(move || {
                        adjustment.set_value(adjustment.upper() - adjustment.page_size());
                    });
                }
                scroller
            });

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
            let kind = answering
                .session(session)
                .map_or(agent_kinds::Kind::CLAUDE, |s| agent_kinds::kind_of(&s));
            let nothing = AnswerControls::of(&ask, kind, true, false, false, &draft);
            let answers = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            let buttons: Vec<gtk::Button> = nothing
                .buttons
                .iter()
                .enumerate()
                .map(|(i, b)| {
                    let button = gtk::Button::with_label(b.title);
                    let hint = match &b.answer {
                        Answer::Yes { mode: None } => Some("Y"),
                        Answer::No {} => Some("N"),
                        _ => None,
                    };
                    if let Some(hint) = hint.filter(|_| listed) {
                        button.set_child(Some(&with_hint(b.title, hint)));
                    }
                    button.set_widget_name(&format!("sy-ask-answer-{i}"));
                    button.add_css_class(if b.primary {
                        "sy-ask-primary"
                    } else {
                        "sy-ask-button"
                    });
                    let (weak, answer) = (card.clone(), b.answer.clone());
                    button.connect_clicked(move |_| {
                        if let Some(card) = weak.upgrade() {
                            card.answer(answer.clone());
                        }
                    });
                    answers.append(&button);
                    button
                })
                .collect();
            footer.append(&answers);
            let open_here = match &shape {
                Shape::Listed { open, .. } | Shape::Finished { open } => {
                    let button = gtk::Button::with_label("Open agent");
                    button.set_widget_name("sy-q-open-agent-here");
                    button.add_css_class("sy-ask-primary");
                    button.set_halign(gtk::Align::Start);
                    let open = open.clone();
                    button.connect_clicked(move |_| open());
                    footer.append(&button);
                    Some(button)
                }
                Shape::Dropdown { .. } => None,
            };
            let field_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            let typed = nothing.field.as_ref().map(|f| {
                let (holder, view) = field(card, f.placeholder, &draft.text);
                view.set_widget_name("sy-ask-field");
                view.update_property(&[gtk::accessible::Property::Label(f.placeholder)]);
                let weak = card.clone();
                view.buffer().connect_changed(move |buffer| {
                    if let Some(card) = weak.upgrade() {
                        let text = contents(buffer);
                        card.edit(|d| d.text = text);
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
                let weak = card.clone();
                button.connect_clicked(move |_| {
                    if let Some(card) = weak.upgrade() {
                        card.send_typed();
                    }
                });
                if typed.is_some() {
                    field_row.append(&button);
                } else {
                    last.append(&button);
                }
                button
            });
            match &shape {
                Shape::Dropdown { show_in_terminal } => {
                    let show = gtk::Button::new();
                    let words = adw::ButtonContent::new();
                    words.set_icon_name("utilities-terminal-symbolic");
                    words.set_label("Show in terminal");
                    show.set_child(Some(&words));
                    show.set_widget_name("sy-ask-show");
                    show.add_css_class("sy-ask-button");
                    show.set_halign(gtk::Align::End);
                    show.set_hexpand(true);
                    let showing = show_in_terminal.clone();
                    show.connect_clicked(move |_| showing());
                    last.append(&show);
                }
                Shape::Listed { skip, .. } => {
                    let button = gtk::Button::new();
                    button.set_child(Some(&with_hint("Skip", "↓")));
                    button.set_widget_name("sy-q-skip");
                    button.add_css_class("sy-ask-button");
                    let skip = skip.clone();
                    button.connect_clicked(move |_| skip());
                    answers.append(&button);
                }
                Shape::Finished { .. } => {}
            }
            footer.append(&last);
            Card {
                session: session.to_string(),
                ask,
                answering,
                takes,
                listed,
                content,
                footer,
                note,
                answers,
                buttons,
                field_row,
                field: typed,
                send,
                options,
                own,
                open_here,
            }
        })
    }

    pub fn answer(self: &Rc<Self>, answer: Answer) {
        if (self.takes)() {
            self.answering
                .answer(&self.session, &self.ask.key, answer, |_| {});
        }
    }

    /// Return, or the Send button.
    pub fn send_typed(self: &Rc<Self>) {
        let Some(session) = self.answering.session(&self.session) else {
            return;
        };
        if let Some(send) = self.answering.controls(&session, &self.ask).0.send {
            if send.enabled {
                self.answer(send.answer);
            }
        }
    }

    fn edit(self: &Rc<Self>, change: impl FnOnce(&mut AnswerDraft)) {
        self.answering.edit(&self.session, &self.ask.key, change);
        self.update();
    }

    /// A choice takes the place of an own answer.
    fn clear_own(&self, question: usize) {
        let draft = self.answering.draft(&self.session, &self.ask.key);
        if let Some((_, view)) = self.own.get(question) {
            if !draft.own.contains_key(&question) && view.buffer().char_count() > 0 {
                view.buffer().set_text("");
            }
        }
    }

    pub fn clear_field(&self) {
        if let Some(field) = &self.field {
            field.buffer().set_text("");
        }
    }

    /// The field the keyboard goes to for typing an answer.
    pub fn text_field(&self) -> Option<&gtk::TextView> {
        self.field
            .as_ref()
            .or_else(|| self.own.first().map(|(_, view)| view))
    }

    /// What can be pressed, and what is said above it.
    pub fn update(self: &Rc<Self>) {
        let Some(session) = self.answering.session(&self.session) else {
            return;
        };
        let (controls, phase) = self.answering.controls(&session, &self.ask);
        let can_type = self.answering.can_type(&self.session);
        let terminal_only = matches!(phase, Phase::TerminalOnly(_));
        // On the page, what needs a terminal that is not here is not shown at all.
        // What needs no terminal: a waiting hook takes these, a server only a permission.
        let hook_takes = match agent_kinds::answers(agent_kinds::kind_of(&session)) {
            Answers::Hook => matches!(
                self.ask.kind,
                AskKind::Permission | AskKind::Plan | AskKind::Choice
            ),
            Answers::Api => self.ask.kind == AskKind::Permission,
            Answers::Keys | Answers::Unknown => false,
        };
        // A way of answering this app does not know is answered in the terminal only.
        let unknown_way = agent_kinds::answers(agent_kinds::kind_of(&session)) == Answers::Unknown;
        let unreachable = self.open_here.is_some()
            && (terminal_only
                || self.ask.kind == AskKind::Terminal
                || unknown_way
                || (!can_type && !hook_takes));
        let typing_off = self.open_here.is_some() && !can_type;
        if let Some(open) = &self.open_here {
            open.set_visible(unreachable);
        }
        let note = match &phase {
            Phase::Failed(s) | Phase::TerminalOnly(s) => Some(s.clone()),
            Phase::Waiting | Phase::Sending => Some("Sending…".into()),
            Phase::Ready if unknown_way => Some("Answer it in its terminal.".into()),
            Phase::Sent => Some("Sent. Waiting for the agent…".into()),
            Phase::Ready => controls
                .reason
                .filter(|_| self.open_here.is_none() || unreachable || self.ask.incomplete)
                .map(str::to_string),
        };
        self.note.set_visible(note.is_some());
        self.note.set_text(note.as_deref().unwrap_or(""));
        self.answers
            .set_visible(!unreachable && (!controls.buttons.is_empty() || self.listed));
        for (button, b) in self.buttons.iter().zip(&controls.buttons) {
            button.set_sensitive(b.enabled);
        }
        self.field_row
            .set_visible(controls.field.is_some() && !unreachable && !typing_off);
        if let (Some(view), Some(field)) = (&self.field, &controls.field) {
            view.set_sensitive(field.enabled);
        }
        if let Some(button) = &self.send {
            button.set_visible(controls.send.is_some() && !controls.sends_on_pick && !unreachable);
            button.set_sensitive(controls.send.as_ref().is_some_and(|s| s.enabled));
        }
        let draft = self.answering.draft(&self.session, &self.ask.key);
        // Typed elsewhere, on the page or in the dropdown: the same words.
        if let Some(view) = self.field.as_ref().filter(|v| !v.has_focus()) {
            if contents(&view.buffer()) != draft.text {
                view.buffer().set_text(&draft.text);
            }
        }
        // The digits pick in the first question that has no pick.
        let digits_for = (0..self.ask.questions.len())
            .find(|i| draft.picked.get(i).is_none_or(Vec::is_empty))
            .unwrap_or(0);
        let mut position = 0;
        let mut last = None;
        for (q, label, button, mark, number) in &self.options {
            position = if last == Some(*q) { position + 1 } else { 0 };
            last = Some(*q);
            let picked = draft.picked.get(q).is_some_and(|p| p.contains(label));
            let multi = self.ask.questions[*q].multi;
            mark.set_icon_name(Some(match (multi, picked) {
                (true, true) => "checkbox-checked-symbolic",
                (true, false) => "checkbox-symbolic",
                (false, true) => "radio-checked-symbolic",
                (false, false) => "radio-symbolic",
            }));
            number.set_visible(self.listed && !unreachable && *q == digits_for && position < 9);
            button.set_sensitive(controls.choices_enabled && !unreachable);
            if picked {
                button.add_css_class("picked");
            } else {
                button.remove_css_class("picked");
            }
        }
        for (holder, view) in &self.own {
            holder.set_visible(!unreachable && !typing_off);
            view.set_sensitive(controls.choices_enabled);
        }
    }
}

/// A field of a few lines: Return sends, as in the terminal; Shift+Return is a new line.
fn field(
    card: &std::rc::Weak<Card>,
    placeholder: &str,
    text: &str,
) -> (gtk::Overlay, gtk::TextView) {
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
    let weak = card.clone();
    // While an input method composes, Return belongs to it.
    let composing = Rc::new(Cell::new(false));
    let told = composing.clone();
    view.connect_preedit_changed(move |_, preedit| told.set(!preedit.is_empty()));
    keys.connect_key_pressed(move |_, key, _, modifiers| {
        let enter = matches!(key, gdk::Key::Return | gdk::Key::KP_Enter);
        let new_line = modifiers.contains(gdk::ModifierType::SHIFT_MASK)
            && !modifiers.contains(gdk::ModifierType::CONTROL_MASK);
        match weak.upgrade() {
            Some(card) if enter && !new_line && !composing.get() => {
                card.send_typed();
                glib::Propagation::Stop
            }
            _ => glib::Propagation::Proceed,
        }
    });
    view.add_controller(keys);
    (holder, view)
}

/// The key that does the same, shown in the button.
fn key_hint(key: &str) -> gtk::Label {
    let l = gtk::Label::new(Some(key));
    l.add_css_class("sy-key-hint");
    l.set_valign(gtk::Align::Center);
    l
}

fn with_hint(text: &str, key: &str) -> gtk::Box {
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    line.set_halign(gtk::Align::Center);
    line.append(&gtk::Label::new(Some(text)));
    line.append(&key_hint(key));
    line
}

pub fn contents(buffer: &gtk::TextBuffer) -> String {
    let (start, end) = buffer.bounds();
    buffer.text(&start, &end, false).to_string()
}

/// An agent's words: never markup, never a link.
pub fn plain(text: &str) -> gtk::Label {
    let l = label(text);
    l.set_wrap(true);
    l.set_wrap_mode(pango::WrapMode::WordChar);
    l.set_selectable(true);
    l
}

pub fn quiet(text: &str) -> gtk::Label {
    let l = plain(text);
    l.set_selectable(false);
    l.add_css_class("sy-ask-quiet");
    l
}
