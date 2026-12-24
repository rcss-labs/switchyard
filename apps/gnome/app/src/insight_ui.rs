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
                let new = build(item);
                let kept = held.holder.first_child();
                if !kept.is_some_and(|old| patch(&old, &new)) {
                    crate::util::clear_box(&held.holder);
                    held.holder.append(&new);
                }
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

fn children(of: &gtk::Widget) -> Vec<gtk::Widget> {
    std::iter::successors(of.first_child(), |w| w.next_sibling()).collect()
}

/// What makes two widgets the same thing. A button holds what its click does: its words and its
/// tooltip name that, so only one with the same of both is kept.
fn kind(widget: &gtk::Widget) -> String {
    let does = widget.downcast_ref::<gtk::Button>();
    let does = does.map(|b| (b.label(), b.tooltip_text()));
    format!(
        "{} {} {:?} {does:?}",
        widget.type_(),
        widget.widget_name(),
        widget.css_classes()
    )
}

/// Makes `old` say what `new` says, so that the keyboard stays where it is. False, with nothing
/// changed, when `old` cannot become it.
fn patch(old: &gtk::Widget, new: &gtk::Widget) -> bool {
    if kind(old) != kind(new) {
        return false;
    }
    if let (Some(old), Some(new)) = (
        old.downcast_ref::<gtk::Label>(),
        new.downcast_ref::<gtk::Label>(),
    ) {
        old.set_text(&new.text());
        old.set_tooltip_text(new.tooltip_text().as_deref());
    } else if let Some(bar) = old.downcast_ref::<gtk::ProgressBar>() {
        let new = new.downcast_ref::<gtk::ProgressBar>();
        bar.set_fraction(new.map_or(0.0, |new| new.fraction()));
    } else if let Some(button) = old.downcast_ref::<gtk::Button>() {
        // Its own words are part of its kind; a child given to it may say something new.
        if button.label().is_none() {
            let new = new.downcast_ref::<gtk::Button>().and_then(|b| b.child());
            if let (Some(old), Some(new)) = (button.child(), new) {
                patch(&old, &new);
            }
        }
    } else if old.is::<gtk::Grid>() {
        let (old, new) = (children(old), children(new));
        if old.len() != new.len() || old.iter().zip(&new).any(|(a, b)| kind(a) != kind(b)) {
            return false;
        }
        for (old, new) in old.iter().zip(&new) {
            patch(old, new);
        }
    } else if let Some(line) = old.downcast_ref::<gtk::Box>() {
        patch_box(line, new);
    } else {
        return false;
    }
    old.set_sensitive(new.get_sensitive());
    old.set_visible(new.get_visible());
    true
}

fn patch_box(old: &gtk::Box, new: &gtk::Widget) {
    let mut rest = children(old.upcast_ref());
    let mut after: Option<gtk::Widget> = None;
    for fresh in children(new) {
        let same = rest.iter().position(|w| kind(w) == kind(&fresh));
        let child = match same.map(|at| rest.remove(at)) {
            Some(child) if patch(&child, &fresh) => {
                if child.prev_sibling() != after {
                    old.reorder_child_after(&child, after.as_ref());
                }
                child
            }
            other => {
                rest.extend(other);
                fresh.unparent();
                old.insert_child_after(&fresh, after.as_ref());
                fresh
            }
        };
        after = Some(child);
    }
    for gone in rest {
        old.remove(&gone);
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
