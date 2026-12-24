//! What the screens of the six instruments on agents share: rows kept by id and changed in place,
//! and reading only while a page is on show.

use crate::ctx::{signature, Ctx};
use adw::prelude::*;
use app_core::controller::Controller;
use gtk::glib;
use std::cell::RefCell;
use std::fmt::Debug;
use std::rc::Rc;

/// A text from outside: plain, and wrapped so that it never widens its page.
pub fn text(words: &str, css: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(words));
    label.set_xalign(0.0);
    label.set_wrap(true);
    label.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    label.set_natural_wrap_mode(gtk::NaturalWrapMode::None);
    label.set_max_width_chars(1);
    label.set_hexpand(true);
    for class in css.split(' ').filter(|c| !c.is_empty()) {
        label.add_css_class(class);
    }
    label
}

/// A small button that does one thing.
pub fn button(label: &str, name: &str, click: impl Fn(&gtk::Button) + 'static) -> gtk::Button {
    let button = gtk::Button::with_label(label);
    button.set_widget_name(name);
    button.add_css_class("flat");
    button.set_valign(gtk::Align::Center);
    button.connect_clicked(click);
    button
}

/// A line of buttons that goes on the next line where there is no room.
pub fn buttons(all: impl IntoIterator<Item = gtk::Button>) -> gtk::Box {
    let line = crate::util::wrap_box(6, 4);
    for button in all {
        line.append(&button);
    }
    line
}

pub fn column(spacing: i32, children: impl IntoIterator<Item = gtk::Widget>) -> gtk::Box {
    let column = gtk::Box::new(gtk::Orientation::Vertical, spacing);
    for child in children {
        column.append(&child);
    }
    column
}

struct Held {
    key: String,
    sig: u64,
    holder: gtk::Box,
}

/// Rows kept by key: one that did not change keeps its widget, and with it the keyboard.
pub struct Rows {
    pub root: gtk::Box,
    held: RefCell<Vec<Held>>,
}

impl Rows {
    pub fn new(spacing: i32) -> Rows {
        Rows {
            root: gtk::Box::new(gtk::Orientation::Vertical, spacing),
            held: RefCell::default(),
        }
    }

    pub fn set<T: Debug>(&self, items: &[(String, T)], build: impl Fn(&T) -> gtk::Widget) {
        // Nothing is borrowed while GTK is called: a signal may come back here.
        let mut old = self.held.take();
        let mut now: Vec<Held> = Vec::with_capacity(items.len());
        let mut after: Option<gtk::Box> = None;
        for (key, item) in items {
            let sig = signature(item);
            let held = match old.iter().position(|h| &h.key == key) {
                Some(at) => old.remove(at),
                None => {
                    let holder = gtk::Box::new(gtk::Orientation::Vertical, 0);
                    self.root.append(&holder);
                    Held {
                        key: key.clone(),
                        sig: sig.wrapping_add(1),
                        holder,
                    }
                }
            };
            if held.sig != sig {
                crate::util::clear_box(&held.holder);
                held.holder.append(&build(item));
            }
            if held.holder.prev_sibling().as_ref() != after.as_ref().map(|b| b.upcast_ref()) {
                self.root.reorder_child_after(&held.holder, after.as_ref());
            }
            after = Some(held.holder.clone());
            now.push(Held { sig, ..held });
        }
        for gone in old {
            self.root.remove(&gone.holder);
        }
        self.held.replace(now);
    }
}

/// Seconds, and what is read again after them.
pub type Every = (u32, fn(&Controller));

/// `shown` is told when `page` comes and goes; `tick` runs every `every` seconds in between.
pub fn while_shown(
    page: &impl IsA<gtk::Widget>,
    ctx: &Rc<Ctx>,
    shown: impl Fn(&Controller, bool) + 'static,
    every: Option<Every>,
) {
    let shown = Rc::new(shown);
    let timer: Rc<RefCell<Option<glib::SourceId>>> = Rc::default();
    let (tell, running, controller) = (shown.clone(), timer.clone(), ctx.controller.clone());
    page.connect_map(move |_| {
        tell(&controller, true);
        if let Some((seconds, tick)) = every {
            let controller = controller.clone();
            let id = glib::timeout_add_seconds_local(seconds, move || {
                tick(&controller);
                glib::ControlFlow::Continue
            });
            if let Some(old) = running.borrow_mut().replace(id) {
                old.remove();
            }
        }
    });
    let controller = ctx.controller.clone();
    page.connect_unmap(move |_| {
        shown(&controller, false);
        if let Some(id) = timer.borrow_mut().take() {
            id.remove();
        }
    });
}

pub fn copy(widget: &impl IsA<gtk::Widget>, words: &str) {
    widget.clipboard().set_text(words);
}
