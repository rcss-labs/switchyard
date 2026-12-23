//! The Workers panel: the diagram of who works inside one agent, and the details of one box. Core is
//! asked every two seconds, only while the panel is on screen.

use crate::ctx::Ctx;
use crate::util::*;
use crate::workers_canvas::{state_mark, Canvas};
use adw::prelude::*;
use app_core::workers::{self, Model, Phase, WorkersAnswer};
use chrono::Utc;
use gtk::{gdk, glib, pango};
use serde_json::json;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;
use switchyard_proto::{method, WorkerDetail};

const INTERVAL: Duration = Duration::from_secs(2);

pub struct WorkersPane {
    /// "loading", "message" or "diagram".
    pub root: gtk::Stack,
    message: gtk::Label,
    canvas: Canvas,
    zoom: gtk::Box,
    details: gtk::Box,
    /// The second line of the details, which counts the time.
    meta: gtk::Label,
    ctx: Rc<Ctx>,
    model: RefCell<Model>,
    /// Counts the watches: an answer for an earlier one is dropped.
    generation: Cell<u64>,
    interval: Cell<Duration>,
    redraws: Cell<u64>,
    whole_task: Cell<bool>,
}

impl WorkersPane {
    pub fn new(ctx: Rc<Ctx>) -> Rc<WorkersPane> {
        let root = gtk::Stack::new();
        // What is shown does not set the width of the panel.
        root.set_hhomogeneous(false);
        root.set_vhomogeneous(false);
        let spinner = gtk::Spinner::new();
        spinner.set_spinning(true);
        spinner.set_halign(gtk::Align::Center);
        spinner.set_valign(gtk::Align::Center);
        spinner.set_vexpand(true);
        root.add_named(&spinner, Some("loading"));
        let message = dim_label("");
        message.set_wrap(true);
        message.set_wrap_mode(pango::WrapMode::WordChar);
        message.set_justify(gtk::Justification::Center);
        message.set_xalign(0.5);
        message.set_max_width_chars(46);
        message.set_halign(gtk::Align::Center);
        message.set_valign(gtk::Align::Center);
        message.set_vexpand(true);
        message.set_margin_start(24);
        message.set_margin_end(24);
        root.add_named(&message, Some("message"));

        let canvas = Canvas::new();
        let diagram = gtk::Overlay::new();
        diagram.set_child(Some(&canvas));
        diagram.set_vexpand(true);
        let zoom = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        zoom.add_css_class("linked");
        zoom.add_css_class("sy-workers-zoom");
        zoom.set_halign(gtk::Align::End);
        zoom.set_valign(gtk::Align::End);
        diagram.add_overlay(&zoom);
        let details = gtk::Box::new(gtk::Orientation::Vertical, 0);
        details.set_widget_name("sy-workers-details");
        details.add_css_class("background");
        details.add_css_class("sy-workers-details");
        details.set_visible(false);
        details.set_overflow(gtk::Overflow::Hidden);
        diagram.add_overlay(&details);
        // The details take the lower part, at most 360 high.
        let panel_of_details = details.clone().upcast::<gtk::Widget>();
        diagram.connect_get_child_position(move |diagram, child| {
            if child != &panel_of_details {
                return None;
            }
            let (min, ..) = child.measure(gtk::Orientation::Vertical, diagram.width());
            let height = 360.min(diagram.height() * 55 / 100).max(min);
            child.measure(gtk::Orientation::Horizontal, -1);
            Some(gdk::Rectangle::new(
                0,
                diagram.height() - height,
                diagram.width(),
                height,
            ))
        });
        root.add_named(&diagram, Some("diagram"));

        let meta = dim_label("");
        meta.add_css_class("caption");
        meta.set_wrap(true);
        meta.set_wrap_mode(pango::WrapMode::WordChar);
        let this = Rc::new(WorkersPane {
            root,
            message,
            canvas,
            zoom,
            details,
            meta,
            ctx,
            model: RefCell::default(),
            generation: Cell::new(0),
            interval: Cell::new(INTERVAL),
            redraws: Cell::new(0),
            whole_task: Cell::new(false),
        });
        this.add_zoom_buttons();
        let weak = Rc::downgrade(&this);
        this.canvas.set_on_open(move |id| {
            if let Some(this) = weak.upgrade() {
                this.select(Some(id));
            }
        });
        // On screen is when Core is asked: a closed panel, another page or a hidden window is not.
        let weak = Rc::downgrade(&this);
        this.root.connect_map(move |_| {
            if let Some(this) = weak.upgrade() {
                this.canvas.reset_view();
                this.watch();
            }
        });
        let weak = Rc::downgrade(&this);
        this.root.connect_unmap(move |_| {
            if let Some(this) = weak.upgrade() {
                this.generation.set(this.generation.get() + 1);
            }
        });
        this
    }

    fn add_zoom_buttons(&self) {
        let button = |name: &str, title: &str, button: gtk::Button, act: fn(&Canvas)| {
            button.set_widget_name(name);
            button.set_focus_on_click(false);
            button.set_tooltip_text(Some(title));
            button.update_property(&[gtk::accessible::Property::Label(title)]);
            let canvas = self.canvas.downgrade();
            button.connect_clicked(move |_| {
                if let Some(canvas) = canvas.upgrade() {
                    act(&canvas);
                }
            });
            self.zoom.append(&button);
        };
        button(
            "sy-workers-zoom-out",
            "Zoom out",
            gtk::Button::from_icon_name("zoom-out-symbolic"),
            |c| c.zoom_by(0.8),
        );
        button(
            "sy-workers-zoom-in",
            "Zoom in",
            gtk::Button::from_icon_name("zoom-in-symbolic"),
            |c| c.zoom_by(1.25),
        );
        button(
            "sy-workers-fit",
            "Show everything",
            gtk::Button::with_label("Fit"),
            Canvas::fit_all,
        );
    }

    /// The agent on screen. Another one starts with nothing.
    pub fn set_agent(self: &Rc<Self>, id: &str) {
        if !self.model.borrow_mut().watch(id) {
            return;
        }
        self.canvas.clear();
        self.show_details();
        self.root.set_visible_child_name("loading");
        if self.root.is_mapped() {
            self.watch();
        }
    }

    /// Asks Core until the panel goes or another agent is watched.
    fn watch(self: &Rc<Self>) {
        let generation = self.generation.get() + 1;
        self.generation.set(generation);
        self.ask(generation);
        let weak = Rc::downgrade(self);
        glib::timeout_add_local(Duration::from_secs(1), move || match weak.upgrade() {
            Some(this) if this.generation.get() == generation => {
                this.canvas.tick();
                this.tick_details();
                glib::ControlFlow::Continue
            }
            _ => glib::ControlFlow::Break,
        });
    }

    fn ask(self: &Rc<Self>, generation: u64) {
        let Some(id) = self.model.borrow().agent.clone() else {
            return;
        };
        let weak = Rc::downgrade(self);
        // Core's answer is read and decoded on the client's own thread.
        self.ctx.call::<WorkersAnswer>(
            method::SESSIONS_WORKERS,
            json!({"id": id}),
            move |answer| {
                let Some(this) = weak.upgrade() else { return };
                if this.generation.get() != generation || this.apply(answer) {
                    return;
                }
                this.load_detail();
                let weak = Rc::downgrade(&this);
                glib::timeout_add_local_once(this.interval.get(), move || {
                    if let Some(this) = weak.upgrade() {
                        if this.generation.get() == generation {
                            this.ask(generation);
                        }
                    }
                });
            },
        );
    }

    /// Shows what an answer changed; true when there is no use in asking again.
    fn apply(self: &Rc<Self>, answer: app_core::RpcResult<WorkersAnswer>) -> bool {
        let changed = self.model.borrow_mut().answer(answer);
        if !changed.redraw {
            return changed.stop;
        }
        let phase = self.model.borrow().phase.clone();
        let message = match &phase {
            Phase::Loading => return changed.stop,
            Phase::Loaded => None,
            Phase::Unsupported => Some("Switchyard cannot show the workers of this agent: its logs are missing or in a format it does not know.".to_string()),
            Phase::CoreTooOld => Some("This version of Core does not report workers. Update Switchyard to see them.".to_string()),
            Phase::Failed(why) => Some(format!("The workers could not be read: {why}")),
        };
        // A box that is gone takes its details with it.
        let gone = {
            let model = self.model.borrow();
            model.selected.is_some() && (message.is_some() || model.chosen().is_none())
        };
        if gone {
            self.model.borrow_mut().select(None);
        }
        match message {
            Some(message) => {
                self.canvas.clear();
                self.message.set_text(&message);
                self.root.set_visible_child_name("message");
            }
            None => {
                let model = self.model.borrow();
                self.canvas.show(&model.workers, model.selected.as_deref());
                self.redraws.set(self.redraws.get() + 1);
                self.root.set_visible_child_name("diagram");
            }
        }
        // The head of the open details follows its box.
        if self.model.borrow().selected.is_some() || gone {
            self.show_details();
        }
        changed.stop
    }

    fn select(self: &Rc<Self>, worker: Option<&str>) {
        if self.model.borrow().selected.as_deref() == worker {
            return;
        }
        self.model.borrow_mut().select(worker);
        self.whole_task.set(false);
        self.canvas.select(worker);
        self.show_details();
        self.load_detail();
    }

    /// Escape closes the details first. False when there are none to close.
    pub fn escape(self: &Rc<Self>) -> bool {
        let Some(id) = self.model.borrow().selected.clone() else {
            return false;
        };
        self.select(None);
        self.canvas.focus_box(&id);
        true
    }

    fn load_detail(self: &Rc<Self>) {
        let (agent, worker) = {
            let model = self.model.borrow();
            match (&model.agent, &model.selected) {
                (Some(a), Some(w)) => (a.clone(), w.clone()),
                _ => return,
            }
        };
        let weak = Rc::downgrade(self);
        self.ctx.call::<WorkerDetail>(
            method::SESSIONS_WORKER,
            json!({"id": agent, "worker": worker}),
            move |answer| {
                let (Some(this), Ok(detail)) = (weak.upgrade(), answer) else {
                    return;
                };
                let changed = this.model.borrow_mut().detail(&agent, &worker, detail);
                if changed {
                    this.show_details();
                }
            },
        );
    }

    fn tick_details(&self) {
        let model = self.model.borrow();
        if let Some(worker) = model.chosen() {
            let text = [
                workers::subtitle(worker, Utc::now()),
                worker.role.clone().unwrap_or_default(),
                workers::state_word(worker.state).to_string(),
            ]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
            if self.meta.text() != text {
                self.meta.set_text(&text);
            }
        }
    }

    fn show_details(self: &Rc<Self>) {
        clear_box(&self.details);
        let worker = self.model.borrow().chosen().cloned();
        self.details.set_visible(worker.is_some());
        self.zoom.set_visible(worker.is_none());
        let Some(worker) = worker else { return };

        self.details
            .append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        let head = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        head.add_css_class("sy-workers-details-head");
        let mark = state_mark(worker.state, worker.kind);
        mark.set_margin_top(2);
        head.append(&mark);
        let names = gtk::Box::new(gtk::Orientation::Vertical, 2);
        names.set_hexpand(true);
        let title = label(&worker.title);
        title.add_css_class("heading");
        title.set_wrap(true);
        title.set_wrap_mode(pango::WrapMode::WordChar);
        title.set_lines(3);
        title.set_ellipsize(pango::EllipsizeMode::End);
        title.set_selectable(true);
        names.append(&title);
        if let Some(parent) = self.meta.parent().and_downcast::<gtk::Box>() {
            parent.remove(&self.meta);
        }
        names.append(&self.meta);
        head.append(&names);
        let close = gtk::Button::from_icon_name("window-close-symbolic");
        close.set_widget_name("sy-workers-details-close");
        close.add_css_class("flat");
        close.set_valign(gtk::Align::Start);
        close.set_tooltip_text(Some("Close details"));
        close.update_property(&[gtk::accessible::Property::Label("Close details")]);
        let weak = Rc::downgrade(self);
        close.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                this.escape();
            }
        });
        head.append(&close);
        self.details.append(&head);
        self.details
            .append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        self.tick_details();

        let body = gtk::Box::new(gtk::Orientation::Vertical, 6);
        body.add_css_class("sy-workers-details-body");
        match self.model.borrow().detail.as_ref() {
            None => {
                let spinner = gtk::Spinner::new();
                spinner.set_spinning(true);
                body.append(&spinner);
            }
            Some(detail) => self.detail_body(&body, detail),
        }
        self.details.append(&scrolled(&body));
    }

    fn detail_body(self: &Rc<Self>, body: &gtk::Box, detail: &WorkerDetail) {
        let heading = |text: &str| {
            let l = dim_label(text);
            l.add_css_class("caption-heading");
            l
        };
        let text = |content: &str| {
            let l = label(content);
            l.set_wrap(true);
            l.set_wrap_mode(pango::WrapMode::WordChar);
            l.set_selectable(true);
            l
        };
        body.append(&heading("Task"));
        match detail.task.as_deref().filter(|t| !t.is_empty()) {
            Some(task) => {
                let label = text(task);
                // A long task must not push the steps out of sight.
                if task.chars().count() > 320 || task.matches('\n').count() > 4 {
                    let whole = self.whole_task.get();
                    if !whole {
                        label.set_lines(5);
                        label.set_ellipsize(pango::EllipsizeMode::End);
                    }
                    body.append(&label);
                    let more = gtk::Button::with_label(if whole {
                        "Show less"
                    } else {
                        "Show the whole task"
                    });
                    more.add_css_class("flat");
                    more.set_halign(gtk::Align::Start);
                    let weak = Rc::downgrade(self);
                    more.connect_clicked(move |_| {
                        if let Some(this) = weak.upgrade() {
                            this.whole_task.set(!this.whole_task.get());
                            // Not while the button that was clicked is being taken away.
                            glib::idle_add_local_once(move || this.show_details());
                        }
                    });
                    body.append(&more);
                } else {
                    body.append(&label);
                }
            }
            None => body.append(&dim_label("Not recorded.")),
        }
        let steps = heading("Latest steps");
        steps.set_margin_top(8);
        body.append(&steps);
        if detail.steps.is_empty() {
            body.append(&dim_label("None yet."));
        }
        for step in &detail.steps {
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
            let at = step
                .at
                .map(|at| {
                    at.with_timezone(&chrono::Local)
                        .format("%H:%M:%S")
                        .to_string()
                })
                .unwrap_or_default();
            let time = dim_label(&at);
            time.add_css_class("numeric");
            time.add_css_class("caption");
            time.set_width_chars(9);
            time.set_valign(gtk::Align::Start);
            row.append(&time);
            let what = text(&step.text);
            what.set_hexpand(true);
            row.append(&what);
            body.append(&row);
        }
    }

    /// For screenshots: opens the details of a box, or shows everything.
    pub fn open_for_screen(self: &Rc<Self>, what: &str) {
        match what {
            "fit" => self.canvas.fit_all(),
            id => self.select(Some(id)),
        }
    }

    #[cfg(test)]
    pub fn redraws(&self) -> u64 {
        self.redraws.get()
    }

    #[cfg(test)]
    pub fn set_interval(&self, interval: Duration) {
        self.interval.set(interval);
    }
}
