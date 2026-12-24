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
use switchyard_proto::{method, Worker, WorkerDetail, WorkerKind, WorkerState, WorkerStep};

const INTERVAL: Duration = Duration::from_secs(2);

struct Details {
    worker: String,
    mark: gtk::Box,
    marked: Cell<Option<(WorkerState, WorkerKind, bool)>>,
    title: gtk::Label,
    /// The second line, which counts the time.
    meta: gtk::Label,
    spinner: gtk::Spinner,
    /// Task and steps, hidden until Core has answered.
    content: gtk::Box,
    task: gtk::Label,
    more: gtk::Button,
    no_task: gtk::Label,
    steps: gtk::Box,
    /// The steps that have a row, in the order of the rows.
    shown: RefCell<Vec<WorkerStep>>,
    no_steps: gtk::Label,
}

impl Details {
    fn head(&self, worker: &Worker, finished: bool) {
        set_if_changed(&self.title, &worker.title);
        let finished = finished && worker.id == "main";
        let marked = Some((worker.state, worker.kind, finished));
        if self.marked.replace(marked) != marked {
            clear_box(&self.mark);
            self.mark
                .append(&state_mark(worker.state, worker.kind, finished));
        }
    }

    fn body(&self, detail: &WorkerDetail) {
        let first = !self.content.is_visible();
        self.spinner.set_visible(false);
        self.content.set_visible(true);
        let task = detail.task.as_deref().unwrap_or_default();
        if first || self.task.text() != task {
            self.task.set_text(task);
            // A long task must not push the steps out of sight.
            let long = task.chars().count() > 320 || task.matches('\n').count() > 4;
            shorten(&self.task, &self.more, long);
            self.more.set_visible(long);
            self.task.set_visible(!task.is_empty());
            self.no_task.set_visible(task.is_empty());
        }
        // Core sends the newest steps: the oldest rows go, new ones come below.
        let mut shown = self.shown.borrow_mut();
        let gone = (0..=shown.len())
            .find(|&from| detail.steps.starts_with(&shown[from..]))
            .unwrap_or(shown.len());
        for _ in 0..gone {
            if let Some(row) = self.steps.first_child() {
                self.steps.remove(&row);
            }
        }
        shown.drain(..gone);
        for step in &detail.steps[shown.len()..] {
            self.steps.append(&step_row(step));
            shown.push(step.clone());
        }
        self.no_steps.set_visible(shown.is_empty());
    }
}

/// Setting a text again would drop its selection.
fn set_if_changed(label: &gtk::Label, text: &str) {
    if label.text() != text {
        label.set_text(text);
    }
}

fn heading(text: &str) -> gtk::Label {
    let l = dim_label(text);
    l.add_css_class("caption-heading");
    l
}

/// Text that wraps anywhere and can be selected.
fn wrapped(text: &str) -> gtk::Label {
    let l = label(text);
    l.set_wrap(true);
    l.set_wrap_mode(pango::WrapMode::WordChar);
    l.set_selectable(true);
    l
}

/// Five lines of the task, or all of it.
fn shorten(task: &gtk::Label, more: &gtk::Button, short: bool) {
    task.set_lines(if short { 5 } else { -1 });
    task.set_ellipsize(if short {
        pango::EllipsizeMode::End
    } else {
        pango::EllipsizeMode::None
    });
    more.set_label(if short {
        "Show the whole task"
    } else {
        "Show less"
    });
}

fn step_row(step: &WorkerStep) -> gtk::Box {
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
    let what = wrapped(&step.text);
    what.set_hexpand(true);
    row.append(&what);
    row
}

pub struct WorkersPane {
    /// "loading", "message" or "diagram".
    pub root: gtk::Stack,
    message: gtk::Label,
    canvas: Canvas,
    zoom: gtk::Box,
    details: gtk::Box,
    /// The widgets of the open details. They stay while their box is open, so that what the owner
    /// reads keeps its scroll position, selection and focus.
    open: RefCell<Option<Rc<Details>>>,
    ctx: Rc<Ctx>,
    model: RefCell<Model>,
    /// A worker to choose once it is listed.
    wanted: RefCell<Option<String>>,
    /// Counts the watches: an answer for an earlier one is dropped.
    generation: Cell<u64>,
    interval: Cell<Duration>,
    redraws: Cell<u64>,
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

        let this = Rc::new(WorkersPane {
            root,
            message,
            canvas,
            zoom,
            details,
            open: RefCell::default(),
            ctx,
            model: RefCell::default(),
            wanted: RefCell::default(),
            generation: Cell::new(0),
            interval: Cell::new(INTERVAL),
            redraws: Cell::new(0),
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

    /// Whether the agent's turn ended with nothing asked.
    pub fn set_finished(self: &Rc<Self>, finished: bool) {
        if self.canvas.finished() != finished {
            self.canvas.set_finished(finished);
            self.show_details();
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
        let wanted = self.wanted.borrow().clone();
        if let Some(worker) = wanted {
            let listed = self.model.borrow().workers.iter().any(|w| w.id == worker);
            if listed {
                self.wanted.borrow_mut().take();
                self.select(Some(&worker));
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
        let open = self.open.borrow().clone();
        if let (Some(open), Some(worker)) = (open, self.model.borrow().chosen()) {
            let text = [
                workers::subtitle(worker, Utc::now()),
                worker.role.clone().unwrap_or_default(),
                workers::state_word(worker.state).to_string(),
            ]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
            set_if_changed(&open.meta, &text);
        }
    }

    /// Brings the details up to date; only another box starts them anew.
    fn show_details(self: &Rc<Self>) {
        let worker = self.model.borrow().chosen().cloned();
        self.details.set_visible(worker.is_some());
        self.zoom.set_visible(worker.is_none());
        let Some(worker) = worker else {
            self.open.replace(None);
            clear_box(&self.details);
            return;
        };
        let open = self.open.borrow().clone();
        let open = match open.filter(|open| open.worker == worker.id) {
            Some(open) => open,
            None => {
                clear_box(&self.details);
                let open = self.build_details(&worker.id);
                self.open.replace(Some(open.clone()));
                open
            }
        };
        open.head(&worker, self.canvas.finished());
        self.tick_details();
        if let Some(detail) = self.model.borrow().detail.as_ref() {
            open.body(detail);
        }
    }

    fn build_details(self: &Rc<Self>, worker: &str) -> Rc<Details> {
        self.details
            .append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        let head = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        head.add_css_class("sy-workers-details-head");
        let mark = gtk::Box::new(gtk::Orientation::Vertical, 0);
        mark.set_margin_top(2);
        head.append(&mark);
        let names = gtk::Box::new(gtk::Orientation::Vertical, 2);
        names.set_hexpand(true);
        let title = wrapped("");
        title.add_css_class("heading");
        title.set_lines(3);
        title.set_ellipsize(pango::EllipsizeMode::End);
        names.append(&title);
        let meta = dim_label("");
        meta.add_css_class("caption");
        meta.set_wrap(true);
        meta.set_wrap_mode(pango::WrapMode::WordChar);
        names.append(&meta);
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

        let body = gtk::Box::new(gtk::Orientation::Vertical, 6);
        body.add_css_class("sy-workers-details-body");
        let spinner = gtk::Spinner::new();
        spinner.set_spinning(true);
        body.append(&spinner);

        let content = gtk::Box::new(gtk::Orientation::Vertical, 6);
        content.set_visible(false);
        body.append(&content);
        content.append(&heading("Task"));
        let task = wrapped("");
        content.append(&task);
        let more = gtk::Button::with_label("Show the whole task");
        more.add_css_class("flat");
        more.set_halign(gtk::Align::Start);
        let label = task.clone();
        more.connect_clicked(move |more| {
            let whole = label.lines() < 0;
            shorten(&label, more, whole);
        });
        content.append(&more);
        let no_task = dim_label("Not recorded.");
        content.append(&no_task);
        let latest = heading("Latest steps");
        latest.set_margin_top(8);
        content.append(&latest);
        let no_steps = dim_label("None yet.");
        content.append(&no_steps);
        let steps = gtk::Box::new(gtk::Orientation::Vertical, 6);
        content.append(&steps);

        let scroller = scrolled(&body);
        scroller.set_widget_name("sy-workers-details-scroll");
        self.details.append(&scroller);
        Rc::new(Details {
            worker: worker.to_string(),
            mark,
            marked: Cell::new(None),
            title,
            meta,
            spinner,
            content,
            task,
            more,
            no_task,
            steps,
            shown: RefCell::default(),
            no_steps,
        })
    }

    /// For screenshots: opens the details of a box, or shows everything.
    /// Chooses the worker now, or when it is first listed.
    pub fn want(self: &Rc<Self>, worker: &str) {
        let listed = self.model.borrow().workers.iter().any(|w| w.id == worker);
        if listed {
            self.select(Some(worker));
        } else {
            *self.wanted.borrow_mut() = Some(worker.to_string());
        }
    }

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
