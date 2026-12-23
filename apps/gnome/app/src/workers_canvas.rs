//! The boxes and lines of the workers diagram. Each box is a real button, placed and scaled by its
//! allocation; the lines are drawn behind them. Only what is in view is allocated, and the widget asks
//! for no size of its own, so a large picture never widens the panel.

use crate::theme::{SIGNAL_ORANGE, TEAL};
use adw::prelude::*;
use adw::subclass::prelude::*;
use app_core::workers::{self, Content, Layout, Point, Viewport, BOX_HEIGHT, BOX_WIDTH};
use chrono::Utc;
use gtk::{cairo, gdk, glib, graphene, gsk, pango};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use switchyard_proto::{Worker, WorkerKind, WorkerState};

const RED: (f64, f64, f64) = (0.898, 0.282, 0.302);
/// A drag shorter than this is a click.
const DRAG_THRESHOLD: f64 = 4.0;
/// How far one notch of a wheel moves the picture.
const WHEEL_STEP: f64 = 40.0;

fn rgb(colour: &str) -> (f64, f64, f64) {
    let c = gdk::RGBA::parse(colour).expect("the brand colour");
    (c.red().into(), c.green().into(), c.blue().into())
}

fn orange() -> (f64, f64, f64) {
    rgb(SIGNAL_ORANGE)
}

/// How the picture follows the work.
#[derive(Debug, Clone, Copy, Default)]
enum View {
    /// As opened: fitted, but never too small to read.
    #[default]
    Opening,
    /// Everything, after "Fit".
    Fitted,
    /// Moved or zoomed by the owner: it no longer moves by itself.
    Held(Viewport),
}

/// The state, told by a shape of its own as well as by its colour.
/// `finished`: the box is the main agent's and its turn ended with nothing asked.
pub fn state_mark(state: WorkerState, kind: WorkerKind, finished: bool) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::new();
    area.set_content_width(14);
    area.set_content_height(16);
    area.set_valign(gtk::Align::Start);
    area.set_draw_func(move |area, cr, width, height| {
        let (x, y) = (f64::from(width) / 2.0, f64::from(height) / 2.0);
        let grey = area.color();
        let grey = || {
            cr.set_source_rgba(
                grey.red().into(),
                grey.green().into(),
                grey.blue().into(),
                0.6,
            )
        };
        let accent = |(r, g, b): (f64, f64, f64)| cr.set_source_rgb(r, g, b);
        let circle = |r: f64| {
            cr.new_sub_path();
            cr.arc(x, y, r, 0.0, std::f64::consts::TAU);
        };
        let line = |from: (f64, f64), to: (f64, f64)| {
            cr.move_to(x + from.0, y + from.1);
            cr.line_to(x + to.0, y + to.1);
        };
        cr.set_line_width(1.8);
        cr.set_line_cap(cairo::LineCap::Round);
        match state {
            // A gear for a command, a dot for an agent.
            WorkerState::Running if kind == WorkerKind::Command => {
                accent(orange());
                for tooth in 0..8 {
                    let angle = f64::from(tooth) * std::f64::consts::TAU / 8.0;
                    let (s, c) = angle.sin_cos();
                    line((3.5 * c, 3.5 * s), (5.5 * c, 5.5 * s));
                }
                let _ = cr.stroke();
                cr.set_line_width(2.4);
                circle(2.8);
                let _ = cr.stroke();
            }
            WorkerState::Running => {
                accent(orange());
                circle(4.5);
                let _ = cr.fill();
            }
            WorkerState::Waiting if finished => {
                accent(rgb(TEAL));
                circle(6.5);
                let _ = cr.fill();
                cr.set_source_rgb(0.07, 0.07, 0.07);
                cr.set_line_width(1.6);
                line((-3.0, 0.2), (-0.9, 2.3));
                cr.line_to(x + 3.2, y - 2.2);
                let _ = cr.stroke();
            }
            WorkerState::Waiting => {
                accent(orange());
                circle(6.5);
                let _ = cr.fill();
                cr.set_source_rgb(0.07, 0.07, 0.07);
                cr.set_line_width(1.6);
                cr.arc(
                    x,
                    y - 1.6,
                    2.2,
                    std::f64::consts::PI,
                    2.3 * std::f64::consts::PI,
                );
                cr.line_to(x, y + 1.4);
                let _ = cr.stroke();
                cr.new_sub_path();
                cr.arc(x, y + 3.8, 1.0, 0.0, std::f64::consts::TAU);
                let _ = cr.fill();
            }
            WorkerState::Done => {
                grey();
                line((-4.5, 0.5), (-1.5, 3.5));
                cr.line_to(x + 4.5, y - 3.5);
                let _ = cr.stroke();
            }
            WorkerState::Failed => {
                accent(RED);
                let (a, b) = (6.5, 2.7);
                cr.move_to(x - b, y - a);
                for (px, py) in [(b, -a), (a, -b), (a, b), (b, a), (-b, a), (-a, b), (-a, -b)] {
                    cr.line_to(x + px, y + py);
                }
                cr.close_path();
                let _ = cr.fill();
                cr.set_source_rgb(1.0, 1.0, 1.0);
                cr.set_line_width(1.5);
                line((-2.4, -2.4), (2.4, 2.4));
                line((-2.4, 2.4), (2.4, -2.4));
                let _ = cr.stroke();
            }
            WorkerState::Stopped => {
                grey();
                cr.set_line_width(1.3);
                circle(6.0);
                let _ = cr.stroke();
                cr.rectangle(x - 2.2, y - 2.2, 4.4, 4.4);
                let _ = cr.fill();
            }
        }
    });
    area
}

/// One line of a box, cut off with an ellipsis: a box never grows.
fn box_line(class: &str) -> gtk::Label {
    let label = gtk::Label::new(None);
    label.add_css_class(class);
    label.set_xalign(0.0);
    label.set_single_line_mode(true);
    label.set_ellipsize(pango::EllipsizeMode::End);
    label.set_width_chars(1);
    label.set_max_width_chars(1);
    label.set_hexpand(true);
    label
}

struct Card {
    widget: gtk::Widget,
    /// The second line, which counts the time.
    subtitle: Option<gtk::Label>,
    /// What the box was made from.
    made_from: String,
}

#[derive(Default)]
pub struct State {
    layout: Layout,
    workers: Vec<Worker>,
    /// The agent's turn ended with nothing asked: the main agent's box then does not ask.
    finished: bool,
    selected: Option<String>,
    cards: HashMap<String, Card>,
    view: View,
    /// As last laid out.
    viewport: Option<Viewport>,
    width: i32,
}

type Open = Rc<dyn Fn(&str)>;

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Canvas {
        pub state: RefCell<State>,
        pub open: RefCell<Option<Open>>,
        pub alone: gtk::Label,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Canvas {
        const NAME: &'static str = "SyWorkersCanvas";
        type Type = super::Canvas;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Canvas {
        fn constructed(&self) {
            self.parent_constructed();
            let canvas = self.obj();
            canvas.set_overflow(gtk::Overflow::Hidden);
            canvas.set_hexpand(true);
            canvas.set_vexpand(true);
            self.alone.set_label("No subagents or background work yet.");
            self.alone.add_css_class("dim-label");
            self.alone.set_wrap(true);
            self.alone.set_justify(gtk::Justification::Center);
            self.alone.set_visible(false);
            self.alone.set_parent(&*canvas);
        }

        fn dispose(&self) {
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for Canvas {
        fn measure(&self, _orientation: gtk::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            (0, 0, -1, -1)
        }

        fn size_allocate(&self, width: i32, height: i32, _baseline: i32) {
            let mut state = self.state.borrow_mut();
            // A picture the owner holds stays in the middle when the panel is filled or resized.
            if let View::Held(held) = state.view {
                if state.width > 0 && state.width != width {
                    let by = f64::from(width - state.width) / 2.0;
                    state.view = View::Held(held.moved(by, 0.0));
                }
            }
            state.width = width;
            let (w, h) = (f64::from(width), f64::from(height));
            let viewport = match state.view {
                View::Opening => Viewport::opening(&state.layout, w, h),
                View::Fitted => Viewport::fit(&state.layout, w, h),
                View::Held(held) => held,
            };
            state.viewport = Some(viewport);
            let offset = viewport.offset(&state.layout);
            let scale = viewport.scale;
            for node in &state.layout.boxes {
                let Some(card) = state.cards.get(&node.id) else {
                    continue;
                };
                let (x, y) = (offset.x + node.at.x * scale, offset.y + node.at.y * scale);
                let seen =
                    x < w && y < h && x + BOX_WIDTH * scale > 0.0 && y + BOX_HEIGHT * scale > 0.0;
                card.widget.set_child_visible(seen);
                if !seen {
                    continue;
                }
                // GTK wants a widget measured before it is given a size.
                card.widget.measure(gtk::Orientation::Horizontal, -1);
                let place = gsk::Transform::new()
                    .translate(&graphene::Point::new(x as f32, y as f32))
                    .scale(scale as f32, scale as f32);
                card.widget
                    .allocate(BOX_WIDTH as i32, BOX_HEIGHT as i32, -1, Some(place));
            }
            if let Some(main) = state
                .layout
                .boxes
                .first()
                .filter(|_| self.alone.is_visible())
            {
                let (_, natural, ..) = self.alone.measure(gtk::Orientation::Horizontal, -1);
                let wide = natural.min(width);
                let (_, tall, ..) = self.alone.measure(gtk::Orientation::Vertical, wide);
                let middle = offset.x + (main.at.x + BOX_WIDTH / 2.0) * scale;
                let below = offset.y + (main.at.y + BOX_HEIGHT) * scale + 16.0;
                let place = gsk::Transform::new().translate(&graphene::Point::new(
                    (middle - f64::from(wide) / 2.0).round() as f32,
                    below.round() as f32,
                ));
                self.alone.allocate(wide, tall, -1, Some(place));
            }
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let widget = self.obj();
            let (w, h) = (widget.width() as f32, widget.height() as f32);
            let state = self.state.borrow();
            if let Some(viewport) = state.viewport {
                let cr = snapshot.append_cairo(&graphene::Rect::new(0.0, 0.0, w, h));
                draw_lines(
                    &cr,
                    &state.layout,
                    viewport,
                    widget.color(),
                    (w.into(), h.into()),
                );
            }
            let mut child = widget.first_child();
            while let Some(c) = child {
                widget.snapshot_child(&c, snapshot);
                child = c.next_sibling();
            }
        }
    }

    /// Right-angled lines with small rounded corners, grey ones first.
    fn draw_lines(
        cr: &cairo::Context,
        layout: &Layout,
        viewport: Viewport,
        grey: gdk::RGBA,
        (width, height): (f64, f64),
    ) {
        let offset = viewport.offset(layout);
        let scale = viewport.scale;
        let at = |p: &Point| (offset.x + p.x * scale, offset.y + p.y * scale);
        cr.set_line_cap(cairo::LineCap::Round);
        cr.set_line_join(cairo::LineJoin::Round);
        for running in [false, true] {
            if running {
                let (r, g, b) = orange();
                cr.set_source_rgb(r, g, b);
            } else {
                cr.set_source_rgba(
                    grey.red().into(),
                    grey.green().into(),
                    grey.blue().into(),
                    0.35,
                );
            }
            cr.set_line_width(if running { 2.0 } else { 1.0 } * scale.max(0.6));
            for line in layout.lines.iter().filter(|l| l.running == running) {
                let points: Vec<(f64, f64)> = line.points.iter().map(at).collect();
                let xs = points.iter().map(|p| p.0);
                let ys = points.iter().map(|p| p.1);
                if xs.clone().fold(f64::MAX, f64::min) > width
                    || xs.fold(f64::MIN, f64::max) < 0.0
                    || ys.clone().fold(f64::MAX, f64::min) > height
                    || ys.fold(f64::MIN, f64::max) < 0.0
                {
                    continue;
                }
                cr.move_to(points[0].0, points[0].1);
                for corner in points.windows(3) {
                    let (a, b, c) = (corner[0], corner[1], corner[2]);
                    let before = (a.0 - b.0).hypot(a.1 - b.1);
                    let after = (c.0 - b.0).hypot(c.1 - b.1);
                    let radius = (6.0 * scale).min(before.min(after) / 2.0);
                    let toward = |p: (f64, f64), length: f64| {
                        let k = radius / length.max(f64::EPSILON);
                        (b.0 + (p.0 - b.0) * k, b.1 + (p.1 - b.1) * k)
                    };
                    let (start, end) = (toward(a, before), toward(c, after));
                    cr.line_to(start.0, start.1);
                    cr.curve_to(b.0, b.1, b.0, b.1, end.0, end.1);
                }
                let last = points[points.len() - 1];
                cr.line_to(last.0, last.1);
            }
            let _ = cr.stroke();
        }
    }
}

glib::wrapper! {
    pub struct Canvas(ObjectSubclass<imp::Canvas>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for Canvas {
    fn default() -> Self {
        Canvas::new()
    }
}

impl Canvas {
    pub fn new() -> Canvas {
        let canvas: Canvas = glib::Object::new();
        canvas.set_widget_name("sy-workers-canvas");
        canvas.connect_gestures();
        canvas
    }

    /// Told which box was clicked.
    pub fn set_on_open(&self, f: impl Fn(&str) + 'static) {
        *self.imp().open.borrow_mut() = Some(Rc::new(f));
    }

    /// Opens again as at first: following the work.
    pub fn reset_view(&self) {
        self.imp().state.borrow_mut().view = View::Opening;
        self.queue_allocate();
    }

    pub fn clear(&self) {
        self.show(&[], None);
        self.reset_view();
    }

    /// Follows what Core says about the agent now, without waiting for its workers.
    pub fn set_finished(&self, finished: bool) {
        let (workers, selected) = {
            let mut state = self.imp().state.borrow_mut();
            if std::mem::replace(&mut state.finished, finished) == finished {
                return;
            }
            (state.workers.clone(), state.selected.clone())
        };
        if !workers.is_empty() {
            self.show(&workers, selected.as_deref());
        }
    }

    pub fn finished(&self) -> bool {
        self.imp().state.borrow().finished
    }

    /// The new picture. A box that stays keeps its widget, and with it the keyboard.
    pub fn show(&self, workers: &[Worker], selected: Option<&str>) {
        let layout = Layout::new(workers);
        let titles: HashMap<&str, &str> = workers
            .iter()
            .map(|w| (w.id.as_str(), w.title.as_str()))
            .collect();
        let parents: HashMap<&str, &str> = layout
            .lines
            .iter()
            .map(|l| (l.to.as_str(), l.from.as_str()))
            .collect();
        let mut state = self.imp().state.borrow_mut();
        let kept: HashSet<&str> = layout.boxes.iter().map(|b| b.id.as_str()).collect();
        state.cards.retain(|id, card| {
            let stays = kept.contains(id.as_str());
            if !stays {
                card.widget.unparent();
            }
            stays
        });
        for node in &layout.boxes {
            let parent = parents
                .get(node.id.as_str())
                .and_then(|p| titles.get(p).copied());
            let finished = state.finished && node.id == "main";
            let made_from = match &node.content {
                Content::Worker(i) => format!("{:?} {parent:?} {finished}", workers[*i]),
                Content::Finished { count, .. } => format!("{count} {parent:?}"),
            };
            if state
                .cards
                .get(&node.id)
                .is_some_and(|c| c.made_from == made_from)
            {
                continue;
            }
            match &node.content {
                Content::Worker(i) => {
                    let button = match state.cards.get(&node.id) {
                        Some(card) => card.widget.clone().downcast().expect("a worker's button"),
                        None => self.button(&node.id),
                    };
                    let subtitle = fill(&button, &workers[*i], parent, finished);
                    state.cards.insert(
                        node.id.clone(),
                        Card {
                            widget: button.upcast(),
                            subtitle: Some(subtitle),
                            made_from,
                        },
                    );
                }
                Content::Finished { count, parent: of } => {
                    if let Some(old) = state.cards.remove(&node.id) {
                        old.widget.unparent();
                    }
                    let fold = fold_box(*count, titles.get(of.as_str()).copied().unwrap_or(""));
                    fold.set_widget_name(&format!("sy-worker-{}", node.id));
                    fold.set_parent(self);
                    state.cards.insert(
                        node.id.clone(),
                        Card {
                            widget: fold.upcast(),
                            subtitle: None,
                            made_from,
                        },
                    );
                }
            }
        }
        self.imp().alone.set_visible(layout.boxes.len() == 1);
        state.layout = layout;
        state.workers = workers.to_vec();
        drop(state);
        self.select(selected);
        self.queue_allocate();
        self.queue_draw();
    }

    fn button(&self, id: &str) -> gtk::Button {
        let button = gtk::Button::new();
        button.add_css_class("sy-worker");
        button.set_widget_name(&format!("sy-worker-{id}"));
        let (weak, id) = (self.downgrade(), id.to_string());
        button.connect_clicked(move |_| {
            let Some(canvas) = weak.upgrade() else { return };
            let open = canvas.imp().open.borrow().clone();
            if let Some(open) = open {
                open(&id);
            }
        });
        button.set_parent(self);
        button
    }

    pub fn select(&self, selected: Option<&str>) {
        self.imp().state.borrow_mut().selected = selected.map(str::to_string);
        for (id, card) in &self.imp().state.borrow().cards {
            if selected == Some(id.as_str()) {
                card.widget.add_css_class("selected");
            } else {
                card.widget.remove_css_class("selected");
            }
        }
    }

    /// Puts the keyboard on the box of `id`; false when it is not in view.
    pub fn focus_box(&self, id: &str) -> bool {
        let widget = self
            .imp()
            .state
            .borrow()
            .cards
            .get(id)
            .map(|c| c.widget.clone());
        widget.is_some_and(|w| w.is_child_visible() && w.grab_focus())
    }

    /// Moves the times of what runs on, without asking Core.
    pub fn tick(&self) {
        let now = Utc::now();
        let state = self.imp().state.borrow();
        for node in &state.layout.boxes {
            let Content::Worker(i) = node.content else {
                continue;
            };
            let subtitle = state.cards.get(&node.id).and_then(|c| c.subtitle.as_ref());
            if let Some(label) = subtitle {
                let text = workers::subtitle(&state.workers[i], now);
                if label.text() != text {
                    label.set_text(&text);
                }
            }
        }
    }

    // ----- moving and zooming -----

    fn viewport(&self) -> Option<Viewport> {
        self.imp().state.borrow().viewport
    }

    fn fit_scale(&self) -> f64 {
        let state = self.imp().state.borrow();
        Viewport::fit(&state.layout, self.width().into(), self.height().into()).scale
    }

    fn hold(&self, viewport: Viewport) {
        self.imp().state.borrow_mut().view = View::Held(viewport);
        self.queue_allocate();
        self.queue_draw();
    }

    /// Zooms with the middle of the view staying where it is.
    pub fn zoom_by(&self, factor: f64) {
        let middle = Point {
            x: f64::from(self.width()) / 2.0,
            y: f64::from(self.height()) / 2.0,
        };
        if let Some(viewport) = self.viewport() {
            self.hold(viewport.zoomed(factor, middle, self.fit_scale()));
        }
    }

    /// Everything, and following the work again.
    pub fn fit_all(&self) {
        self.imp().state.borrow_mut().view = View::Fitted;
        self.queue_allocate();
        self.queue_draw();
    }

    fn connect_gestures(&self) {
        let drag = gtk::GestureDrag::new();
        // Seen before the boxes: a drag that starts on one moves the picture and does not open it.
        drag.set_propagation_phase(gtk::PropagationPhase::Capture);
        let start: Rc<Cell<Option<Viewport>>> = Rc::default();
        let (weak, from) = (self.downgrade(), start.clone());
        let moving: Rc<Cell<bool>> = Rc::default();
        let dragging = moving.clone();
        drag.connect_drag_begin(move |_, _, _| {
            dragging.set(false);
            from.set(weak.upgrade().and_then(|c| c.viewport()));
        });
        let (weak, from) = (self.downgrade(), start.clone());
        drag.connect_drag_update(move |gesture, x, y| {
            let (Some(canvas), Some(start)) = (weak.upgrade(), from.get()) else {
                return;
            };
            // Once it is a drag it stays one, also when it comes back to where it began.
            if !moving.get() && x.hypot(y) <= DRAG_THRESHOLD {
                return;
            }
            moving.set(true);
            gesture.set_state(gtk::EventSequenceState::Claimed);
            canvas.hold(start.moved(x, y));
        });
        self.add_controller(drag);

        let zoom = gtk::GestureZoom::new();
        zoom.set_propagation_phase(gtk::PropagationPhase::Capture);
        let (weak, from) = (self.downgrade(), start.clone());
        zoom.connect_begin(move |_, _| {
            from.set(weak.upgrade().and_then(|c| c.viewport()));
        });
        let (weak, from) = (self.downgrade(), start);
        zoom.connect_scale_changed(move |gesture, factor| {
            let (Some(canvas), Some(start)) = (weak.upgrade(), from.get()) else {
                return;
            };
            gesture.set_state(gtk::EventSequenceState::Claimed);
            let (x, y) = gesture.bounding_box_center().unwrap_or_default();
            canvas.hold(start.zoomed(factor, Point { x, y }, canvas.fit_scale()));
        });
        self.add_controller(zoom);

        // As elsewhere on this desktop: scrolling moves, with Ctrl it zooms where the pointer is.
        let pointer: Rc<Cell<Point>> = Rc::default();
        let motion = gtk::EventControllerMotion::new();
        let at = pointer.clone();
        motion.connect_motion(move |_, x, y| at.set(Point { x, y }));
        self.add_controller(motion);
        let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::BOTH_AXES);
        let weak = self.downgrade();
        scroll.connect_scroll(move |scroll, dx, dy| {
            let Some(canvas) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            let Some(viewport) = canvas.viewport() else {
                return glib::Propagation::Proceed;
            };
            let wheel = scroll.unit() == gdk::ScrollUnit::Wheel;
            let step = if wheel { WHEEL_STEP } else { 1.0 };
            if scroll
                .current_event_state()
                .contains(gdk::ModifierType::CONTROL_MASK)
            {
                let factor = 1.25_f64.powf(-dy * step / WHEEL_STEP);
                canvas.hold(viewport.zoomed(factor, pointer.get(), canvas.fit_scale()));
            } else {
                canvas.hold(viewport.moved(-dx * step, -dy * step));
            }
            glib::Propagation::Stop
        });
        self.add_controller(scroll);
    }
}

/// Puts a worker on its button; returns the line that counts the time.
fn fill(button: &gtk::Button, worker: &Worker, parent: Option<&str>, finished: bool) -> gtk::Label {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let mark = state_mark(worker.state, worker.kind, finished);
    mark.set_margin_top(9);
    row.append(&mark);
    let lines = gtk::Box::new(gtk::Orientation::Vertical, 1);
    lines.set_valign(gtk::Align::Center);
    lines.set_hexpand(true);
    let title = box_line("sy-worker-title");
    title.set_text(&worker.title);
    let subtitle = box_line("sy-worker-line");
    subtitle.set_text(&workers::subtitle(worker, Utc::now()));
    let status = box_line("sy-worker-line");
    status.set_text(&workers::status(worker));
    if matches!(worker.state, WorkerState::Running | WorkerState::Waiting) {
        status.add_css_class("live");
    }
    lines.append(&title);
    lines.append(&subtitle);
    lines.append(&status);
    row.append(&lines);
    button.set_child(Some(&row));
    if worker.state == WorkerState::Done {
        button.add_css_class("done");
    } else {
        button.remove_css_class("done");
    }
    button.set_tooltip_text(Some(&worker.title));
    button.update_property(&[
        gtk::accessible::Property::Label(&workers::accessibility_label(worker, parent)),
        gtk::accessible::Property::Description("Shows the task and the latest steps"),
    ]);
    subtitle
}

/// Finished workers of one parent, folded away: not a button.
fn fold_box(count: usize, parent: &str) -> gtk::Box {
    let fold = gtk::Box::new(gtk::Orientation::Vertical, 0);
    fold.add_css_class("sy-worker-fold");
    let text = gtk::Label::new(Some(&format!("+{count} finished")));
    text.set_vexpand(true);
    fold.append(&text);
    fold.update_property(&[gtk::accessible::Property::Label(&format!(
        "{count} finished workers, started by {parent}"
    ))]);
    fold
}
