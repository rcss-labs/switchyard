//! The step lists of the agent on screen, first in the Info panel (docs/api.md, "Progress").
//! Read when the agent is shown and when its progress changed. Every text is the agent's: plain.

use crate::ctx::{signature, Ctx};
use crate::util::*;
use adw::prelude::*;
use app_core::progress::{ListView, Steps};
use app_core::RpcResult;
use gtk::pango;
use serde_json::json;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use switchyard_proto::*;

pub struct StepsView {
    ctx: Rc<Ctx>,
    pub root: gtk::Box,
    steps: RefCell<Steps>,
    /// Of the main list, as the agent's session counts it.
    total: Cell<u32>,
    drawn: Cell<u64>,
}

fn line(mark: &str, text: &str, css: Option<&str>) -> gtk::Box {
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let mark = label(mark);
    mark.set_valign(gtk::Align::Start);
    mark.set_width_chars(2);
    let words = label(text);
    words.set_wrap(true);
    words.set_wrap_mode(pango::WrapMode::WordChar);
    words.set_selectable(true);
    words.set_hexpand(true);
    if let Some(css) = css {
        mark.add_css_class(css);
        words.add_css_class(css);
    }
    line.append(&mark);
    line.append(&words);
    line
}

impl StepsView {
    pub fn new(ctx: Rc<Ctx>) -> Rc<StepsView> {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 12);
        root.set_widget_name("sy-steps");
        root.set_visible(false);
        Rc::new(StepsView {
            ctx,
            root,
            steps: RefCell::default(),
            total: Cell::new(0),
            drawn: Cell::new(0),
        })
    }

    /// Follows the agent on screen; `None` when it has no lists to show.
    pub fn watch(self: &Rc<Self>, session: Option<&Session>) {
        let state = self.ctx.controller.snapshot();
        let session = session.filter(|_| state.has(CAPABILITY_PROGRESS));
        let total = session
            .and_then(|s| s.progress.as_ref())
            .map_or(0, |p| p.total);
        self.total.set(total);
        let ticket = self.steps.borrow_mut().watch(session);
        if let (Some(ticket), Some(session)) = (ticket, session) {
            let weak = Rc::downgrade(self);
            self.ctx.call(
                method::SESSIONS_PROGRESS,
                json!({"id": session.id}),
                move |result: RpcResult<SessionProgress>| {
                    if let Some(view) = weak.upgrade() {
                        view.steps.borrow_mut().answered(ticket, result.ok());
                        view.draw();
                    }
                },
            );
        }
        self.draw();
    }

    fn draw(self: &Rc<Self>) {
        let lists = self.steps.borrow().lists(self.total.get());
        let sig = signature(&lists);
        if sig == self.drawn.get() {
            return;
        }
        self.drawn.set(sig);
        clear_box(&self.root);
        self.root.set_visible(!lists.is_empty());
        for list in &lists {
            self.root.append(&self.list(list));
        }
    }

    fn list(self: &Rc<Self>, list: &ListView) -> gtk::Box {
        let column = gtk::Box::new(gtk::Orientation::Vertical, 6);
        column.add_css_class("sy-writing");
        let heading = label(list.heading.as_deref().unwrap_or("Steps"));
        heading.add_css_class("heading");
        heading.set_ellipsize(pango::EllipsizeMode::End);
        column.append(&heading);
        if list.folded > 0 {
            let done = gtk::Button::with_label(&format!("{} done", list.folded));
            done.set_widget_name("sy-steps-done");
            done.add_css_class("flat");
            done.set_halign(gtk::Align::Start);
            let (weak, worker) = (Rc::downgrade(self), list.worker.clone());
            done.connect_clicked(move |_| {
                if let Some(view) = weak.upgrade() {
                    view.steps.borrow_mut().unfold(&worker);
                    view.draw();
                }
            });
            column.append(&done);
        }
        for step in &list.steps {
            let (mark, css) = match step.state {
                StepState::Done => ("\u{2713}", Some("dim-label")),
                StepState::InProgress => ("\u{25b6}", Some("heading")),
                StepState::Pending => ("\u{25cb}", None),
            };
            column.append(&line(mark, &step.text, css));
        }
        if list.more > 0 {
            let more = dim_label(&format!("\u{2026}and {} more", list.more));
            column.append(&more);
        }
        column
    }
}
