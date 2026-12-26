//! The Questions page: every open question of every agent in one place, answered from the keyboard.
//! The open one shows the dropdown's content and answers by the dropdown's path.

use crate::answering::{Answering, Told};
use crate::ctx::{signature, Ctx, UiCommand};
use crate::question_card::{Card, Shape};
use crate::util::*;
use adw::prelude::*;
use app_core::grouping::{color_name, project_path, project_title};
use app_core::questions::screen::{finished_turns, Effect, Key, OpenQuestion, Screen};
use app_core::state::AppState;
use app_core::viewmodel::{agent_title, relative_time, shown_key};
use gtk::{gdk, glib, pango};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Instant;

/// One agent's place on the page.
struct Entry {
    widget: gtk::Widget,
    sig: u64,
    card: Option<Rc<Card>>,
    /// Who asks, where and since when; the time moves on without the rest.
    since: Option<gtk::Label>,
}

/// Entries of one list of the page, kept while what they show does not change, so that what is typed
/// keeps the keyboard.
#[derive(Default)]
struct Entries(RefCell<HashMap<String, Entry>>);

pub struct QuestionsPage {
    pub root: gtk::ScrolledWindow,
    title: gtk::Label,
    place: gtk::Label,
    empty: gtk::Label,
    list: gtk::Box,
    hint: gtk::Label,
    finished: gtk::Button,
    finished_arrow: gtk::Image,
    finished_count: gtk::Label,
    finished_list: gtk::Box,
    finished_open: Cell<bool>,
    ctx: Rc<Ctx>,
    answering: Rc<Answering>,
    /// The order of the lines and the keys. Never borrowed over a GTK call.
    screen: RefCell<Screen>,
    open: Entries,
    done: Entries,
    /// The keys that are down, by their code: a held key answers nothing.
    held: RefCell<HashSet<u32>>,
}

impl QuestionsPage {
    /// The owner typed a key just now.
    #[cfg(test)]
    pub(crate) fn typed_now(&self) {
        self.screen.borrow_mut().typed(Instant::now());
    }

    pub fn new(ctx: Rc<Ctx>, answering: Rc<Answering>) -> Rc<QuestionsPage> {
        let column = gtk::Box::new(gtk::Orientation::Vertical, 8);
        let head = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let title = label("Questions");
        title.add_css_class("title-2");
        title.set_hexpand(true);
        head.append(&title);
        let place = dim_label("");
        place.add_css_class("numeric");
        head.append(&place);
        head.set_margin_bottom(6);
        column.append(&head);
        let empty = gtk::Label::new(Some("Nobody asks you anything."));
        empty.add_css_class("dim-label");
        empty.set_margin_top(24);
        empty.set_margin_bottom(24);
        column.append(&empty);
        let list = gtk::Box::new(gtk::Orientation::Vertical, 8);
        column.append(&list);
        let hint =
            dim_label("Y yes, N no, a number picks, T types, ↓ skips, Return opens the next one.");
        hint.add_css_class("caption");
        hint.set_wrap(true);
        column.append(&hint);

        let line = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let finished_arrow = gtk::Image::from_icon_name("pan-end-symbolic");
        line.append(&finished_arrow);
        let words = label("Finished, your turn");
        words.add_css_class("heading");
        line.append(&words);
        let finished_count = gtk::Label::new(None);
        finished_count.add_css_class("sy-count");
        finished_count.add_css_class("finished");
        line.append(&finished_count);
        let finished = gtk::Button::new();
        finished.set_child(Some(&line));
        finished.set_widget_name("sy-q-finished");
        finished.add_css_class("flat");
        finished.add_css_class("sy-q-finished");
        finished.set_halign(gtk::Align::Start);
        finished.set_margin_top(18);
        column.append(&finished);
        let finished_list = gtk::Box::new(gtk::Orientation::Vertical, 8);
        column.append(&finished_list);

        let root = scrolled(&clamped(&column, 820));
        root.set_focusable(true);

        let page = Rc::new(QuestionsPage {
            root,
            title,
            place,
            empty,
            list,
            hint,
            finished,
            finished_arrow,
            finished_count,
            finished_list,
            finished_open: Cell::new(false),
            ctx,
            answering,
            screen: RefCell::default(),
            open: Entries::default(),
            done: Entries::default(),
            held: RefCell::default(),
        });
        let weak = Rc::downgrade(&page);
        page.finished.connect_clicked(move |_| {
            if let Some(page) = weak.upgrade() {
                page.finished_open.set(!page.finished_open.get());
                page.again();
            }
        });
        let weak = Rc::downgrade(&page);
        page.answering.listen(move |told| {
            if let Some(page) = weak.upgrade() {
                page.told(told);
            }
        });
        page
    }

    fn told(&self, told: &Told) {
        let cards: Vec<Rc<Card>> = [&self.open, &self.done]
            .iter()
            .flat_map(|entries| {
                let entries = entries.0.borrow();
                entries
                    .values()
                    .filter_map(|e| e.card.clone())
                    .collect::<Vec<_>>()
            })
            .collect();
        for card in cards {
            match told {
                Told::Updated => card.update(),
                Told::Sent { id, key } if card.session == *id && card.ask.key == *key => {
                    card.clear_field()
                }
                _ => {}
            }
        }
    }

    /// For screenshots: the finished turns, opened.
    pub fn show_finished(self: &Rc<Self>) {
        self.finished_open.set(true);
        self.again();
    }

    fn again(self: &Rc<Self>) {
        self.refresh(&self.ctx.controller.snapshot());
    }

    /// The owner came to the page: its first question is the one asked for, and it has to be drawn
    /// before a key answers it.
    pub fn entered(self: &Rc<Self>) {
        let state = self.ctx.controller.snapshot();
        self.screen.borrow_mut().enter(&state);
        self.open.0.borrow_mut().clear();
        clear_box(&self.list);
        self.refresh(&state);
        // After what brought the owner here has had the keyboard.
        let root = self.root.downgrade();
        glib::idle_add_local_once(move || {
            if let Some(root) = root.upgrade() {
                root.grab_focus();
            }
        });
    }

    pub fn refresh(self: &Rc<Self>, state: &AppState) {
        self.answering.sync(state);
        let (lines, active) = {
            let screen = self.screen.borrow();
            (screen.lines(state), screen.active(state))
        };
        let count = lines.len();
        self.title.set_text(&match count {
            0 => "Questions".to_string(),
            1 => "1 question for you".to_string(),
            many => format!("{many} questions for you"),
        });
        let at = active
            .as_ref()
            .and_then(|a| lines.iter().position(|q| q.id() == a.id()));
        self.place.set_visible(count > 1);
        self.place
            .set_text(&format!("{} of {count}", at.unwrap_or(0) + 1));
        self.empty.set_visible(count == 0);
        self.hint.set_visible(count > 0);

        let active = active.map(|q| q.id());
        let wanted: Vec<(String, &OpenQuestion, bool)> = lines
            .iter()
            .map(|q| {
                let open = active.as_deref() == Some(q.id().as_str());
                let kind = if open { "open" } else { "line" };
                (format!("{kind}:{}", q.id()), q, open)
            })
            .collect();
        self.place_entries(state, &self.open, &self.list, &wanted, false);

        let done = finished_turns(state);
        self.finished.set_visible(!done.is_empty());
        self.finished_count.set_text(&done.len().to_string());
        self.finished_arrow
            .set_icon_name(Some(if self.finished_open.get() {
                "pan-down-symbolic"
            } else {
                "pan-end-symbolic"
            }));
        self.finished
            .update_state(&[gtk::accessible::State::Expanded(Some(
                self.finished_open.get(),
            ))]);
        let shown: Vec<(String, &OpenQuestion, bool)> = done
            .iter()
            .filter(|_| self.finished_open.get())
            .map(|q| (q.id(), q, true))
            .collect();
        self.place_entries(state, &self.done, &self.finished_list, &shown, true);
    }

    /// Makes `list` hold `wanted` in that order. What stays as it was is moved, not made again.
    fn place_entries(
        self: &Rc<Self>,
        state: &AppState,
        entries: &Entries,
        list: &gtk::Box,
        wanted: &[(String, &OpenQuestion, bool)],
        finished: bool,
    ) {
        let sigs: Vec<u64> = wanted
            .iter()
            .map(|(_, q, _)| {
                let session = state.agents.get(&q.session_id);
                signature(&(
                    &q.ask,
                    session.map(|s| {
                        (
                            agent_title(s, state),
                            app_core::agent_kinds::kind_of(s),
                            self.color(state, s),
                        )
                    }),
                    state.answers_supported,
                ))
            })
            .collect();
        let stale: Vec<gtk::Widget> = {
            let mut entries = entries.0.borrow_mut();
            let keys: Vec<String> = entries
                .iter()
                .filter(|(key, entry)| {
                    !wanted
                        .iter()
                        .zip(&sigs)
                        .any(|((k, ..), sig)| k == *key && *sig == entry.sig)
                })
                .map(|(key, _)| key.clone())
                .collect();
            keys.iter()
                .filter_map(|key| entries.remove(key).map(|e| e.widget))
                .collect()
        };
        for widget in stale {
            // The keyboard goes back to the page: a field that comes in the place of one that had
            // it takes no text by itself.
            if let Some(window) = self.root.root() {
                let had_keyboard = window
                    .focus()
                    .is_some_and(|f| f == widget || f.is_ancestor(&widget));
                if had_keyboard {
                    window.set_focus(gtk::Widget::NONE);
                }
            }
            list.remove(&widget);
        }
        let mut before: Option<gtk::Widget> = None;
        for ((key, question, open), sig) in wanted.iter().zip(sigs) {
            if !entries.0.borrow().contains_key(key) {
                let Some(entry) = self.entry(state, question, *open, finished, sig) else {
                    continue;
                };
                list.append(&entry.widget);
                entries.0.borrow_mut().insert(key.clone(), entry);
            }
            let (widget, card, since) = {
                let entries = entries.0.borrow();
                let entry = &entries[key];
                (
                    entry.widget.clone(),
                    entry.card.clone(),
                    entry.since.clone(),
                )
            };
            list.reorder_child_after(&widget, before.as_ref());
            if let Some(since) = since {
                since.set_text(&self.where_and_when(state, question));
            }
            if let Some(card) = card {
                card.update();
            }
            before = Some(widget);
        }
    }

    fn color(&self, state: &AppState, session: &switchyard_proto::Session) -> Option<&'static str> {
        state
            .project_colors
            .get(project_path(session))
            .map(|c| color_name(*c))
    }

    fn where_and_when(&self, state: &AppState, question: &OpenQuestion) -> String {
        let session = state.agents.get(&question.session_id);
        let key = session.and_then(|s| shown_key(s, state));
        let project = session
            .map(project_path)
            .filter(|p| !p.is_empty())
            .map(|p| project_title(state, p));
        [
            key,
            project,
            Some(relative_time(question.since, chrono::Utc::now())),
        ]
        .into_iter()
        .flatten()
        .map(|part| format!("· {part}"))
        .collect::<Vec<_>>()
        .join(" ")
    }

    /// Who asks, where and since when. A long name gives way; the rest stays.
    fn meta(&self, state: &AppState, question: &OpenQuestion) -> (gtk::Box, gtk::Label) {
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 5);
        line.add_css_class("caption");
        let name = state
            .agents
            .get(&question.session_id)
            .map(|s| agent_title(s, state))
            .unwrap_or_default();
        let name = label(&name);
        name.set_widget_name("sy-q-name");
        name.add_css_class("heading");
        name.set_ellipsize(pango::EllipsizeMode::End);
        line.append(&name);
        let since = label(&self.where_and_when(state, question));
        line.append(&since);
        (line, since)
    }

    fn entry(
        self: &Rc<Self>,
        state: &AppState,
        question: &OpenQuestion,
        open: bool,
        finished: bool,
        sig: u64,
    ) -> Option<Entry> {
        let session = state.agents.get(&question.session_id)?;
        let color = self.color(state, session);
        if !open {
            let line = gtk::Box::new(gtk::Orientation::Horizontal, 12);
            let about = question.ask.summary();
            let title = label(&about);
            title.set_tooltip_text(Some(&about));
            title.add_css_class("heading");
            title.set_hexpand(true);
            title.set_ellipsize(pango::EllipsizeMode::End);
            line.append(&title);
            let (meta, since) = self.meta(state, question);
            meta.add_css_class("dim-label");
            line.append(&meta);
            let button = gtk::Button::new();
            button.set_child(Some(&line));
            button.set_widget_name("sy-q-line");
            button.add_css_class("sy-q-line");
            if let Some(color) = color {
                button.add_css_class(&format!("sy-edge-{color}"));
            }
            button.update_property(&[gtk::accessible::Property::Label(&format!(
                "{about}, {}",
                agent_title(session, state)
            ))]);
            let (weak, id) = (Rc::downgrade(self), question.id());
            button.connect_clicked(move |_| {
                if let Some(page) = weak.upgrade() {
                    page.screen.borrow_mut().show(&id);
                    page.again();
                    page.root.grab_focus();
                }
            });
            return Some(Entry {
                widget: button.upcast(),
                sig,
                card: None,
                since: Some(since),
            });
        }

        let ctx = self.ctx.clone();
        let agent = question.session_id.clone();
        let open_agent: Rc<dyn Fn()> =
            Rc::new(move || ctx.command(UiCommand::AskAgent(agent.clone())));
        let (shape, takes): (Shape, crate::question_card::Takes) = if finished {
            (
                Shape::Finished {
                    open: open_agent.clone(),
                },
                Rc::new(|| true),
            )
        } else {
            let weak = Rc::downgrade(self);
            let skip = Rc::new(move || {
                if let Some(page) = weak.upgrade() {
                    let state = page.ctx.controller.snapshot();
                    page.screen.borrow_mut().skip(&state);
                    page.again();
                    page.root.grab_focus();
                }
            });
            let (weak, id) = (Rc::downgrade(self), question.id());
            let takes = Rc::new(move || {
                weak.upgrade()
                    .is_some_and(|page| page.screen.borrow().takes_answer(&id, Instant::now()))
            });
            (
                Shape::Listed {
                    skip,
                    open: open_agent.clone(),
                },
                takes,
            )
        };
        let card = Card::new(
            self.answering.clone(),
            &question.session_id,
            question.ask.clone(),
            shape,
            takes,
        );

        let outer = gtk::Box::new(gtk::Orientation::Vertical, 0);
        outer.set_widget_name(if finished { "sy-q-done" } else { "sy-q-open" });
        outer.add_css_class("sy-ask");
        outer.add_css_class("sy-q-card");
        if finished {
            outer.add_css_class("finished");
        }
        if let Some(color) = color {
            outer.add_css_class(&format!("sy-edge-{color}"));
        }
        let head = gtk::Box::new(gtk::Orientation::Vertical, 2);
        head.add_css_class("sy-q-head");
        let top = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let title = label(&question.ask.title);
        title.add_css_class("heading");
        title.set_wrap(true);
        title.set_wrap_mode(pango::WrapMode::WordChar);
        title.set_xalign(0.0);
        title.set_hexpand(true);
        top.append(&title);
        if let Some(place) = &question.ask.place {
            let place = label(place);
            place.add_css_class("sy-ask-accent");
            place.set_valign(gtk::Align::Start);
            top.append(&place);
        }
        let go = gtk::Button::new();
        let words = adw::ButtonContent::new();
        words.set_icon_name("utilities-terminal-symbolic");
        words.set_label("Open agent");
        go.set_child(Some(&words));
        go.set_widget_name("sy-q-open-agent");
        go.add_css_class("flat");
        go.add_css_class("sy-ask-accent");
        go.set_valign(gtk::Align::Start);
        let opening = open_agent.clone();
        go.connect_clicked(move |_| opening());
        top.append(&go);
        head.append(&top);
        let (meta, since) = self.meta(state, question);
        meta.add_css_class("sy-ask-quiet");
        head.append(&meta);
        outer.append(&head);
        if let Some(content) = &card.content {
            outer.append(content);
        }
        outer.append(&card.footer);
        if !finished {
            // Its keys work once it has been drawn: on the frame after the first one that shows it.
            let (weak, id, frames) = (Rc::downgrade(self), question.id(), Cell::new(0));
            outer.add_tick_callback(move |_, _| {
                if frames.replace(frames.get() + 1) == 0 {
                    return glib::ControlFlow::Continue;
                }
                if let Some(page) = weak.upgrade() {
                    page.screen.borrow_mut().drawn(&id, Instant::now());
                }
                glib::ControlFlow::Break
            });
        }
        Some(Entry {
            widget: outer.upcast(),
            sig,
            card: Some(card),
            since: Some(since),
        })
    }

    /// The card of the open question.
    fn active_card(&self) -> Option<Rc<Card>> {
        let entries = self.open.0.borrow();
        entries.values().find_map(|e| e.card.clone())
    }

    /// The page's keys, seen by the window before what has the keyboard.
    pub fn attach_keys(self: &Rc<Self>, window: &impl IsA<gtk::Window>) {
        let keys = gtk::EventControllerKey::new();
        keys.set_name(Some("sy-questions-keys"));
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        let owner = window.upcast_ref::<gtk::Window>().downgrade();
        keys.connect_key_pressed(move |_, key, code, modifiers| {
            let (Some(page), Some(window)) = (weak.upgrade(), owner.upgrade()) else {
                return glib::Propagation::Proceed;
            };
            // Recorded on every page: a key held while the owner comes here is still held.
            let repeat = !page.held.borrow_mut().insert(code);
            if page.take_key(&window, key, modifiers, repeat) {
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });
        let weak = Rc::downgrade(self);
        keys.connect_key_released(move |_, _, code, _| {
            if let Some(page) = weak.upgrade() {
                page.held.borrow_mut().remove(&code);
            }
        });
        window.upcast_ref::<gtk::Window>().add_controller(keys);
        // A key that comes up while the keyboard is elsewhere is never heard of again.
        let weak = Rc::downgrade(self);
        window
            .upcast_ref::<gtk::Window>()
            .connect_is_active_notify(move |window| {
                if let Some(page) = weak.upgrade().filter(|_| !window.is_active()) {
                    page.held.borrow_mut().clear();
                }
            });
    }

    /// True when the page used the key.
    fn take_key(
        self: &Rc<Self>,
        window: &gtk::Window,
        key: gdk::Key,
        modifiers: gdk::ModifierType,
        repeat: bool,
    ) -> bool {
        if !self.root.is_mapped() {
            return false;
        }
        let dialog = window
            .downcast_ref::<adw::ApplicationWindow>()
            .is_some_and(|w| w.visible_dialog().is_some());
        // A field that went with its question may still be named as the focus: it is nowhere.
        let focus = gtk::prelude::GtkWindowExt::focus(window).filter(|f| f.is_mapped());
        let here = focus.as_ref().is_none_or(|f| {
            f == self.root.upcast_ref::<gtk::Widget>() || f.is_ancestor(&self.root)
        });
        if dialog || !here {
            return false;
        }
        // In a text field every letter is text.
        if focus.is_some_and(|f| f.is::<gtk::TextView>() || f.is::<gtk::Text>()) {
            // Escape leaves the field, and the letters answer again.
            if key == gdk::Key::Escape {
                self.root.grab_focus();
                return true;
            }
            self.screen.borrow_mut().typed(Instant::now());
            return false;
        }
        let command = gdk::ModifierType::CONTROL_MASK
            | gdk::ModifierType::ALT_MASK
            | gdk::ModifierType::SUPER_MASK;
        // Words still being typed for a field that is gone, T and Tab among them.
        let typed = !modifiers.intersects(command)
            && (key.to_unicode().is_some_and(|c| !c.is_control()) || key == gdk::Key::Tab);
        if typed && self.screen.borrow_mut().stray(Instant::now()) {
            return true;
        }
        let chord = command | gdk::ModifierType::SHIFT_MASK;
        if modifiers.intersects(chord) {
            return false;
        }
        let wanted = match key {
            gdk::Key::Down | gdk::Key::s | gdk::Key::S => Some(Key::Skip),
            gdk::Key::Return | gdk::Key::KP_Enter => Some(Key::Enter),
            gdk::Key::y | gdk::Key::Y => Some(Key::Yes),
            gdk::Key::n | gdk::Key::N => Some(Key::No),
            gdk::Key::Tab | gdk::Key::t | gdk::Key::T => None,
            other => match other.to_unicode().and_then(|c| c.to_digit(10)) {
                Some(digit) if digit > 0 => Some(Key::Digit(digit as usize)),
                _ => return false,
            },
        };
        if repeat {
            return true;
        }
        let Some(wanted) = wanted else {
            let field = self
                .active_card()
                .and_then(|c| c.text_field().cloned())
                .filter(|f| f.is_mapped() && f.is_sensitive());
            if let Some(field) = field {
                field.grab_focus();
            }
            return true;
        };
        let state = self.ctx.controller.snapshot();
        // No GTK call while these two are borrowed.
        let effect = {
            let mut screen = self.screen.borrow_mut();
            let mut questions = self.answering.questions.borrow_mut();
            screen.press(wanted, Instant::now(), &state, &mut questions, |id| {
                self.answering.can_type(id)
            })
        };
        match effect {
            Effect::Nothing => {}
            Effect::Changed => self.again(),
            Effect::Answer {
                session_id,
                key,
                answer,
            } => self.answering.answer(&session_id, &key, answer, |_| {}),
        }
        true
    }
}
