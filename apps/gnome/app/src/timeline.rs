//! The timeline of all agents: one row an agent with one bar, when it worked and when it waited
//! for the owner. What the bars are made of is Core's; this draws them. It is read while it is on
//! screen, every 30 seconds, and nothing moves under a pointer that is being used.

use crate::ctx::{Ctx, UiCommand};
use crate::util::*;
use adw::prelude::*;
use app_core::timeline::{self, Axis, Look, Scale, Segment, Span, SPANS};
use chrono::{DateTime, FixedOffset, Local, Offset, Utc};
use gtk::{cairo, gdk, glib, pango};
use serde_json::json;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};
use switchyard_proto::timeline::{Lane, Timeline};

const NAME_WIDTH: i32 = 248;
/// Below this the names go over the bars.
const NARROW: i32 = 640;
const ROW_HEIGHT: i32 = 64;
const MARGIN: i32 = 24;
const NARROW_HEIGHT: i32 = 36;
const BAR: f64 = 24.0;
/// The least a bar is wide.
const LEAST_BAR: f64 = 8.0;
/// The width that is reckoned with before the window has given one.
const GUESS: f64 = 736.0;
/// The seconds between two readings while the screen is shown.
const EVERY: u32 = 30;
/// How long a pointer that rests keeps a new reading away.
const HOLD: Duration = Duration::from_secs(60);
/// The longest one round of building rows takes before the window gets its turn.
const SLICE: Duration = Duration::from_millis(40);
/// The most rows of one round: each is drawn before the next round, and that costs too.
const AT_ONCE: usize = 8;
/// A shorter drag is a click.
const DRAG: f64 = 8.0;

type Range = (DateTime<Utc>, DateTime<Utc>);

fn zone() -> FixedOffset {
    Local::now().offset().fix()
}

/// The parts of a bar, with the axis and the width they were made for.
type Parts = (Axis, f64, Rc<Vec<Segment>>);

struct Row {
    root: gtk::Box,
    names: gtk::Box,
    name: gtk::Label,
    line: gtk::Label,
    canvas: gtk::DrawingArea,
    written: Cell<bool>,
    lane: RefCell<Lane>,
    parts: RefCell<Option<Parts>>,
    /// The part the keyboard or a click is on.
    cursor: Cell<Option<usize>>,
}

impl Row {
    fn bar(&self, axis: &Axis, width: f64) -> Rc<Vec<Segment>> {
        if let Some((of, wide, bar)) = &*self.parts.borrow() {
            if of == axis && *wide == width {
                return bar.clone();
            }
        }
        let bar = Rc::new(timeline::bar(&self.lane.borrow(), &Scale::new(axis, width)));
        *self.parts.borrow_mut() = Some((axis.clone(), width, bar.clone()));
        bar
    }
}

/// What is still to be built of the rows.
#[derive(Default)]
struct Pending {
    /// Places in the timeline's lanes, in the order they are shown.
    lanes: VecDeque<usize>,
    /// The row that was placed last.
    before: Option<gtk::Widget>,
    moved_axis: bool,
}

pub struct TimelineView {
    pub root: gtk::Box,
    ctx: Rc<Ctx>,
    summary: gtk::Box,
    sentence: gtk::Label,
    longest: gtk::Label,
    legend: gtk::Box,
    looks: RefCell<Vec<Look>>,
    scale: gtk::Box,
    ruler: gtk::DrawingArea,
    rows_box: gtk::Box,
    few: gtk::Box,
    few_words: gtk::Label,
    few_show: gtk::Button,
    /// Whether the agents that ran for under a minute have rows.
    all: Cell<bool>,
    empty: gtk::Label,
    pinned: gtk::Box,
    since: gtk::Label,
    spans: Vec<gtk::ToggleButton>,
    pending: RefCell<Pending>,
    /// Goes up with every drawing: a later one takes over from an earlier one.
    round: Cell<u64>,
    /// Whether Core is there and has a timeline, as the window last said.
    live: Cell<Option<bool>>,
    rows: RefCell<HashMap<String, Rc<Row>>>,
    narrow: Cell<bool>,
    span: Cell<Span>,
    /// A span the owner dragged; it does not move with the time.
    dragged: Cell<Option<Range>>,
    /// The answer on screen and the beginning that was asked for.
    data: RefCell<Option<(Rc<Timeline>, DateTime<Utc>)>>,
    axis: RefCell<Option<Rc<Axis>>>,
    /// An answer that came while the pointer was in use.
    held: RefCell<Option<(Timeline, DateTime<Utc>)>>,
    /// The number of the last question; an older answer is dropped.
    asked: Cell<u64>,
    shown: Cell<bool>,
    /// When the pointer last moved over the bars.
    moved: Cell<Option<Instant>>,
    me: Weak<TimelineView>,
}

fn words(css: &[&str]) -> gtk::Label {
    let label = gtk::Label::new(None);
    label.set_xalign(0.0);
    label.set_wrap(true);
    label.set_wrap_mode(pango::WrapMode::WordChar);
    for class in css {
        label.add_css_class(class);
    }
    label
}

fn one_line(css: &[&str]) -> gtk::Label {
    let label = gtk::Label::new(None);
    label.set_xalign(0.0);
    label.set_ellipsize(pango::EllipsizeMode::End);
    label.set_width_chars(1);
    label.set_max_width_chars(1);
    label.set_hexpand(true);
    for class in css {
        label.add_css_class(class);
    }
    label
}

/// Words that are there already are not written again.
fn set_text(label: &gtk::Label, text: &str) {
    if label.text() != text {
        label.set_text(text);
    }
}

fn say(label: &gtk::Label, text: Option<&str>) {
    label.set_visible(text.is_some());
    set_text(label, text.unwrap_or_default());
}

impl TimelineView {
    pub fn new(ctx: Rc<Ctx>) -> Rc<TimelineView> {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.set_widget_name("sy-timeline");
        let page = gtk::Box::new(gtk::Orientation::Vertical, 0);
        page.set_widget_name("sy-timeline-page");
        page.set_margin_start(MARGIN);
        page.set_margin_end(MARGIN);
        page.set_margin_top(16);
        page.set_margin_bottom(16);

        let choices = wrap_box(4, 4);
        choices.set_halign(gtk::Align::End);
        let spans: Vec<gtk::ToggleButton> = SPANS
            .iter()
            .map(|(_, word)| {
                let button = gtk::ToggleButton::with_label(word);
                button.set_widget_name(&format!("sy-timeline-span:{word}"));
                button.add_css_class("flat");
                choices.append(&button);
                button
            })
            .collect();
        spans[1].set_active(true);
        page.append(&choices);
        let line = gtk::Separator::new(gtk::Orientation::Horizontal);
        line.set_margin_top(12);
        page.append(&line);

        let summary = gtk::Box::new(gtk::Orientation::Horizontal, 16);
        summary.set_margin_top(20);
        summary.set_margin_bottom(24);
        let said = gtk::Box::new(gtk::Orientation::Vertical, 4);
        said.set_hexpand(true);
        let sentence = words(&["title-2"]);
        sentence.set_widget_name("sy-timeline-sentence");
        let longest = words(&["dim-label"]);
        longest.set_widget_name("sy-timeline-longest");
        said.append(&sentence);
        said.append(&longest);
        summary.append(&said);
        let legend = wrap_box(20, 4);
        legend.set_widget_name("sy-timeline-legend");
        legend.set_valign(gtk::Align::Start);
        summary.append(&legend);
        page.append(&summary);

        let scale = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        let gutter = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        gutter.set_size_request(NAME_WIDTH, -1);
        let ruler = gtk::DrawingArea::new();
        ruler.set_widget_name("sy-timeline-axis");
        ruler.set_content_height(24);
        ruler.set_hexpand(true);
        ruler.set_has_tooltip(true);
        scale.append(&gutter);
        scale.append(&ruler);
        scale.set_visible(false);
        page.append(&scale);

        let rows_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
        page.append(&rows_box);

        let empty = words(&["dim-label"]);
        empty.set_text("Reading the timeline\u{2026}");
        page.append(&empty);
        let few = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        few.set_margin_top(16);
        few.set_visible(false);
        let few_words = words(&["dim-label", "caption"]);
        few_words.set_widget_name("sy-timeline-few");
        few_words.set_wrap(false);
        let few_show = gtk::Button::with_label("Show");
        few_show.set_widget_name("sy-timeline-show");
        few_show.add_css_class("flat");
        few.append(&few_words);
        few.append(&few_show);
        page.append(&few);

        let pinned = gtk::Box::new(gtk::Orientation::Vertical, 6);
        pinned.set_widget_name("sy-timeline-piece");
        pinned.set_margin_top(16);
        pinned.set_visible(false);
        page.append(&pinned);
        let since = words(&["dim-label", "caption"]);
        since.set_widget_name("sy-timeline-since");
        since.set_margin_top(12);
        since.set_visible(false);
        page.append(&since);
        let scroll = scrolled(&page);
        scroll.set_vexpand(true);
        root.append(&scroll);

        let view = Rc::new_cyclic(|me| TimelineView {
            root,
            ctx,
            summary,
            sentence,
            longest,
            legend,
            looks: RefCell::default(),
            scale,
            ruler,
            rows_box,
            few,
            few_words,
            few_show,
            all: Cell::new(false),
            empty,
            pinned,
            since,
            spans,
            pending: RefCell::default(),
            round: Cell::new(0),
            live: Cell::new(None),
            rows: RefCell::default(),
            narrow: Cell::new(false),
            span: Cell::new(Span::Day),
            dragged: Cell::new(None),
            data: RefCell::default(),
            axis: RefCell::default(),
            held: RefCell::default(),
            asked: Cell::new(0),
            shown: Cell::new(false),
            moved: Cell::new(None),
            me: me.clone(),
        });
        view.connect();
        view
    }

    fn connect(&self) {
        for (button, (span, _)) in self.spans.iter().zip(SPANS) {
            let me = self.me.clone();
            button.connect_clicked(move |_| {
                if let Some(view) = me.upgrade() {
                    view.span.set(span);
                    view.dragged.set(None);
                    view.mark_span();
                    view.unpin();
                    view.ask(false);
                }
            });
        }
        let me = self.me.clone();
        self.few_show.connect_clicked(move |_| {
            if let Some(view) = me.upgrade() {
                view.all.set(!view.all.get());
                view.draw();
            }
        });
        let motion = gtk::EventControllerMotion::new();
        let me = self.me.clone();
        motion.connect_motion(move |_, _, _| {
            if let Some(view) = me.upgrade() {
                view.moved.set(Some(Instant::now()));
            }
        });
        let me = self.me.clone();
        motion.connect_leave(move |_| {
            if let Some(view) = me.upgrade() {
                view.moved.set(None);
                view.take_held();
            }
        });
        self.rows_box.add_controller(motion);

        let me = self.me.clone();
        self.ruler.connect_resize(move |_, _, _| {
            let me = me.clone();
            glib::idle_add_local_once(move || {
                if let Some(view) = me.upgrade() {
                    view.fit();
                }
            });
        });
        let me = self.me.clone();
        self.ruler.set_draw_func(move |area, cr, width, height| {
            if let Some(view) = me.upgrade() {
                view.draw_ruler(area, cr, width.into(), height.into());
            }
        });
        let me = self.me.clone();
        self.ruler.connect_query_tooltip(move |area, x, _, _, tip| {
            let axis = me.upgrade().and_then(|v| v.axis.borrow().clone());
            let said =
                axis.and_then(|axis| break_at(&Scale::new(&axis, area.width().into()), x.into()));
            tip.set_text(said.as_deref());
            said.is_some()
        });
        let drag = gtk::GestureDrag::new();
        let me = self.me.clone();
        drag.connect_drag_end(move |gesture, dx, _| {
            let (Some(view), Some((start, _))) = (me.upgrade(), gesture.start_point()) else {
                return;
            };
            if dx.abs() >= DRAG {
                view.choose(start, start + dx, view.ruler.width().into());
            }
        });
        self.ruler.add_controller(drag);

        // The window may be narrow before there is anything to draw.
        let me = self.me.clone();
        self.root.connect_map(move |_| {
            let me = me.clone();
            glib::idle_add_local_once(move || {
                if let Some(view) = me.upgrade() {
                    view.fit();
                }
            });
        });
        let me = self.me.clone();
        glib::timeout_add_seconds_local(EVERY, move || match me.upgrade() {
            Some(view) => {
                view.load();
                glib::ControlFlow::Continue
            }
            None => glib::ControlFlow::Break,
        });
    }

    /// Names over the bars in a narrow window.
    fn fit(&self) {
        let width = self.root.width();
        let narrow = width > 0 && width < NARROW;
        if self.narrow.replace(narrow) != narrow {
            self.summary.set_orientation(match narrow {
                true => gtk::Orientation::Vertical,
                false => gtk::Orientation::Horizontal,
            });
            if let Some(gutter) = self.scale.first_child() {
                gutter.set_visible(!narrow);
            }
            for row in self.rows.borrow().values() {
                lay_out(row, narrow);
            }
        }
        // The legend says what is in the picture, which depends on the width.
        self.draw();
    }

    fn mark_span(&self) {
        let custom = self.dragged.get().is_some();
        for (button, (span, _)) in self.spans.iter().zip(SPANS) {
            button.set_active(!custom && span == self.span.get());
        }
    }

    /// Whether the screen is what the owner sees: nothing is read otherwise.
    pub fn set_shown(&self, shown: bool) {
        if self.shown.replace(shown) != shown {
            match shown {
                true => self.ask(false),
                false => self.unpin(),
            }
        }
    }

    /// What Core can be asked for now: as soon as it is back, it is asked.
    pub fn refresh(&self, state: &app_core::state::AppState) {
        let live = state.is_connected() && timeline::supported(&state.capabilities);
        if self.live.replace(Some(live)) == Some(false) && live {
            self.ask(false);
        }
    }

    /// The reading of every 30 seconds.
    pub fn load(&self) {
        self.ask(true);
    }

    /// `quiet`: nobody asked, so the answer waits while the pointer is in use.
    fn ask(&self, quiet: bool) {
        if !self.shown.get() || self.live.get() == Some(false) {
            return;
        }
        let state = self.ctx.controller.snapshot();
        if !state.is_connected() || !timeline::supported(&state.capabilities) {
            return;
        }
        let (from, to) = self
            .dragged
            .get()
            .unwrap_or_else(|| self.span.get().range(Utc::now()));
        let width = self.width() as u32;
        let params = json!({"from": from, "to": to, "fit": true,
            "resolution_seconds": timeline::resolution(from, to, width)});
        let asked = self.asked.get() + 1;
        self.asked.set(asked);
        let me = self.me.clone();
        let controller = self.ctx.controller.clone();
        crate::ctx::on_main(
            move |done| controller.timeline_get(params, done),
            move |answer| {
                let Some(view) = me.upgrade().filter(|v| v.asked.get() == asked) else {
                    return;
                };
                match answer {
                    Ok(data) => view.arrived(data, from, quiet),
                    Err(e) => say(&view.empty, Some(&e.user_message())),
                }
            },
        );
    }

    fn arrived(&self, data: Timeline, asked_from: DateTime<Utc>, quiet: bool) {
        let in_use = self.moved.get().is_some_and(|at| at.elapsed() < HOLD);
        *self.held.borrow_mut() = Some((data, asked_from));
        if !(quiet && in_use) {
            self.take_held();
        }
    }

    fn take_held(&self) {
        if let Some((data, asked_from)) = self.held.take() {
            *self.data.borrow_mut() = Some((Rc::new(data), asked_from));
            self.draw();
        }
    }

    /// The pixels of a bar. Before there is anything to show, what the window leaves for them.
    fn width(&self) -> f64 {
        let (bar, window) = (self.ruler.width(), self.root.width());
        let names = if window < NARROW { 0 } else { NAME_WIDTH };
        match (bar, window - names - 2 * MARGIN) {
            (0, left) if window > 0 && left > 0 => left.into(),
            (0, _) => GUESS,
            (bar, _) => bar.into(),
        }
    }

    fn draw(&self) {
        let Some((data, asked_from)) = self.data.borrow().clone() else {
            return;
        };
        set_text(&self.sentence, &timeline::sentence(&data));
        say(
            &self.longest,
            timeline::longest_words(&data, zone()).as_deref(),
        );
        let mut notes: Vec<String> = timeline::since_words(&data, asked_from, zone())
            .into_iter()
            .collect();
        if let Some(more) = data.more_lanes.filter(|n| *n > 0) {
            notes.push(format!(
                "{more} more agents are left out: the busiest are shown."
            ));
        }
        let notes = notes.join("\n");
        say(&self.since, Some(notes.as_str()).filter(|n| !n.is_empty()));

        let rows = timeline::rows(&data);
        let count = rows.short.len();
        self.few.set_visible(count > 0);
        set_text(&self.few_words, &timeline::short_words(count));
        self.few_show
            .set_label(if self.all.get() { "Hide" } else { "Show" });
        // The short ones move no axis, unless there are only such.
        let of = match rows.shown.is_empty() {
            true => &rows.short,
            false => &rows.shown,
        };
        let mut lanes = rows.shown.clone();
        if self.all.get() {
            lanes.extend(&rows.short);
        }
        let axis = timeline::axis(&data, of, zone())
            .filter(|_| !lanes.is_empty())
            .map(Rc::new);
        let moved_axis = *self.axis.borrow() != axis;
        *self.axis.borrow_mut() = axis;
        self.scale.set_visible(self.axis.borrow().is_some());
        say(
            &self.empty,
            Some("No agent did anything in this span.")
                .filter(|_| rows.shown.is_empty() && rows.short.is_empty()),
        );

        let shown: HashSet<&str> = lanes.iter().map(|l| l.session_id.as_str()).collect();
        self.rows.borrow_mut().retain(|id, row| {
            let stays = shown.contains(id.as_str());
            if !stays {
                self.rows_box.remove(&row.root);
            }
            stays
        });
        let places: HashMap<&str, usize> = data
            .lanes
            .iter()
            .enumerate()
            .map(|(at, l)| (l.session_id.as_str(), at))
            .collect();
        *self.pending.borrow_mut() = Pending {
            lanes: lanes
                .iter()
                .filter_map(|l| places.get(l.session_id.as_str()).copied())
                .collect(),
            before: None,
            moved_axis,
        };
        self.round.set(self.round.get() + 1);
        self.build(self.round.get());
        self.ruler.queue_draw();
    }

    /// Rows for as long as a slice lasts; the rest follows after the window has drawn them.
    fn build(&self, round: u64) {
        if round != self.round.get() {
            return;
        }
        let Some((data, _)) = self.data.borrow().clone() else {
            return;
        };
        let Some(axis) = self.axis.borrow().clone() else {
            self.show_legend();
            return;
        };
        let started = Instant::now();
        let mut pending = self.pending.borrow_mut();
        let mut built = 0;
        while let Some(at) = pending.lanes.pop_front() {
            let Some(lane) = data.lanes.get(at) else {
                continue;
            };
            let known = self.rows.borrow().get(&lane.session_id).cloned();
            let row = known.unwrap_or_else(|| {
                let row = self.row(lane);
                self.rows
                    .borrow_mut()
                    .insert(lane.session_id.clone(), row.clone());
                row
            });
            if !row.written.get() || *row.lane.borrow() != *lane {
                self.write(&row, lane, &axis);
            } else if pending.moved_axis {
                let words = timeline::row_words(lane, axis.from, zone());
                set_text(&row.line, &words);
                row.canvas.queue_draw();
            }
            row.bar(&axis, self.width());
            let widget: gtk::Widget = row.root.clone().upcast();
            let before = pending.before.clone();
            if widget.parent().is_none() {
                self.rows_box.insert_child_after(&widget, before.as_ref());
            } else if widget.prev_sibling() != before {
                self.rows_box.reorder_child_after(&widget, before.as_ref());
            }
            match before {
                Some(_) => widget.add_css_class("sy-timeline-next"),
                None => widget.remove_css_class("sy-timeline-next"),
            }
            pending.before = Some(widget);
            built += 1;
            if (built >= AT_ONCE || started.elapsed() >= SLICE) && !pending.lanes.is_empty() {
                let me = self.me.clone();
                // After the drawing of this turn, which comes before an idle of this priority.
                glib::idle_add_local_once(move || {
                    if let Some(view) = me.upgrade() {
                        view.build(round);
                    }
                });
                return;
            }
        }
        drop(pending);
        self.show_legend();
    }

    /// Only what is in the picture.
    fn show_legend(&self) {
        let width = self.width();
        let looks = match self.axis.borrow().clone() {
            Some(axis) => timeline::legend(self.rows.borrow().values().flat_map(|row| {
                let bar = row.bar(&axis, width);
                (0..bar.len()).map(move |i| bar[i].look)
            })),
            None => vec![],
        };
        if *self.looks.borrow() == looks {
            return;
        }
        while let Some(child) = self.legend.first_child() {
            self.legend.remove(&child);
        }
        for look in &looks {
            let item = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            let swatch = gtk::DrawingArea::new();
            swatch.set_content_width(12);
            swatch.set_content_height(12);
            swatch.set_valign(gtk::Align::Center);
            let look = *look;
            swatch.set_draw_func(move |area, cr, width, height| {
                colour(area, cr, look);
                rounded(cr, 0.0, 0.0, width.into(), height.into(), 3.0);
                let _ = cr.fill();
            });
            item.append(&swatch);
            let word = dim_label(timeline::look_word(look).unwrap_or_default());
            word.add_css_class("caption");
            item.append(&word);
            self.legend.append(&item);
        }
        *self.looks.borrow_mut() = looks;
    }

    fn row(&self, lane: &Lane) -> Rc<Row> {
        let root = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        root.add_css_class("sy-timeline-row");
        let names = gtk::Box::new(gtk::Orientation::Vertical, 2);
        names.set_valign(gtk::Align::Center);
        // Its labels would take half of the bar's room.
        names.set_hexpand(false);
        let name = one_line(&["heading"]);
        let line = one_line(&["caption"]);
        line.set_widget_name("sy-timeline-waited");
        names.append(&name);
        names.append(&line);
        let canvas = gtk::DrawingArea::new();
        canvas.set_hexpand(true);
        canvas.set_focusable(true);
        canvas.set_has_tooltip(true);
        canvas.set_widget_name(&format!("sy-timeline-lane:{}", lane.session_id));
        root.append(&names);
        root.append(&canvas);
        let row = Rc::new(Row {
            root,
            names,
            name,
            line,
            canvas,
            written: Cell::new(false),
            lane: RefCell::new(lane.clone()),
            parts: RefCell::default(),
            cursor: Cell::new(None),
        });
        lay_out(&row, self.narrow.get());
        self.connect_row(&row);
        row
    }

    fn write(&self, row: &Row, lane: &Lane, axis: &Axis) {
        *row.lane.borrow_mut() = lane.clone();
        row.parts.take();
        row.written.set(true);
        let name = timeline::lane_name(lane);
        set_text(&row.name, &name);
        row.name.set_tooltip_text(Some(&name));
        let words = timeline::row_words(lane, axis.from, zone());
        set_text(&row.line, &words);
        let waited = words.starts_with("waited");
        for (class, on) in [("sy-plan-yours", waited), ("dim-label", !waited)] {
            match on {
                true => row.line.add_css_class(class),
                false => row.line.remove_css_class(class),
            }
        }
        match lane.removed {
            true => row.name.add_css_class("dim-label"),
            false => row.name.remove_css_class("dim-label"),
        }
        let removed = if lane.removed { ", removed" } else { "" };
        row.canvas
            .update_property(&[gtk::accessible::Property::Label(&format!(
                "{name}{removed}: {words}, worked {}. Arrows go through it, Enter opens the agent.",
                timeline::duration(lane.worked_seconds)
            ))]);
        row.canvas.queue_draw();
    }

    fn connect_row(&self, row: &Rc<Row>) {
        let (me, weak) = (self.me.clone(), Rc::downgrade(row));
        row.canvas.set_draw_func(move |area, cr, width, height| {
            let (Some(view), Some(row)) = (me.upgrade(), weak.upgrade()) else {
                return;
            };
            let axis = view.axis.borrow().clone();
            if let Some(axis) = axis {
                draw_row(area, cr, &row, &axis, width.into(), height.into());
            }
        });
        let (me, weak) = (self.me.clone(), Rc::downgrade(row));
        row.canvas
            .connect_query_tooltip(move |area, x, _, keyboard, tip| {
                let (Some(view), Some(row)) = (me.upgrade(), weak.upgrade()) else {
                    return false;
                };
                let Some(axis) = view.axis.borrow().clone().filter(|_| !keyboard) else {
                    return false;
                };
                let width = area.width().into();
                let scale = Scale::new(&axis, width);
                let bar = row.bar(&axis, width);
                let said = timeline::segment_at(&bar, &scale, x.into())
                    .map(|at| timeline::segment_words(&row.lane.borrow(), &bar, at, zone()))
                    .or_else(|| break_at(&scale, x.into()));
                tip.set_text(said.as_deref());
                said.is_some()
            });
        let drag = gtk::GestureDrag::new();
        let (me, weak) = (self.me.clone(), Rc::downgrade(row));
        drag.connect_drag_end(move |gesture, dx, _| {
            let (Some(view), Some(row)) = (me.upgrade(), weak.upgrade()) else {
                return;
            };
            let Some((start, _)) = gesture.start_point() else {
                return;
            };
            let width = row.canvas.width().into();
            if dx.abs() >= DRAG {
                view.choose(start, start + dx, width);
                return;
            }
            let Some(axis) = view.axis.borrow().clone() else {
                return;
            };
            let bar = row.bar(&axis, width);
            if let Some(at) = timeline::segment_at(&bar, &Scale::new(&axis, width), start) {
                row.canvas.grab_focus();
                view.pin(&row, at);
            }
        });
        row.canvas.add_controller(drag);
        let keys = gtk::EventControllerKey::new();
        let (me, weak) = (self.me.clone(), Rc::downgrade(row));
        keys.connect_key_pressed(move |_, key, _, _| {
            let (Some(view), Some(row)) = (me.upgrade(), weak.upgrade()) else {
                return glib::Propagation::Proceed;
            };
            let Some(axis) = view.axis.borrow().clone() else {
                return glib::Propagation::Proceed;
            };
            let count = row.bar(&axis, row.canvas.width().into()).len();
            let Some(last) = count.checked_sub(1) else {
                return glib::Propagation::Proceed;
            };
            let at = row.cursor.get();
            match key {
                gdk::Key::Right => view.pin(&row, at.map_or(0, |i| (i + 1).min(last))),
                gdk::Key::Left => view.pin(&row, at.map_or(0, |i| i.saturating_sub(1).min(last))),
                gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::space => match at {
                    Some(_) => view.open(&row.lane.borrow().session_id),
                    None => view.pin(&row, 0),
                },
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        });
        row.canvas.add_controller(keys);
        let focus = gtk::EventControllerFocus::new();
        let canvas = row.canvas.downgrade();
        focus.connect_leave(move |_| {
            if let Some(canvas) = canvas.upgrade() {
                canvas.queue_draw();
            }
        });
        row.canvas.add_controller(focus);
    }

    /// Looks at the span between two pixels the owner dragged over.
    fn choose(&self, a: f64, b: f64, width: f64) {
        let Some(axis) = self.axis.borrow().clone() else {
            return;
        };
        let scale = Scale::new(&axis, width);
        let range = (scale.time_at(a.min(b)), scale.time_at(a.max(b)));
        if (range.1 - range.0).num_seconds() < 60 {
            return;
        }
        self.dragged.set(Some(range));
        self.mark_span();
        self.unpin();
        self.ask(false);
    }

    fn open(&self, id: &str) {
        if self.ctx.controller.agent(id).is_some() {
            self.ctx.command(UiCommand::OpenAgent(id.to_string(), None));
        }
    }

    /// The words about one part, kept under the rows with the way to its agent.
    fn pin(&self, row: &Row, at: usize) {
        let Some(axis) = self.axis.borrow().clone() else {
            return;
        };
        let bar = row.bar(&axis, row.canvas.width().into());
        let lane = row.lane.borrow();
        let said = timeline::segment_words(&lane, &bar, at, zone());
        row.cursor.set(Some(at));
        row.canvas.queue_draw();
        row.canvas
            .update_property(&[gtk::accessible::Property::Description(&said)]);
        while let Some(child) = self.pinned.first_child() {
            self.pinned.remove(&child);
        }
        let name = words(&["heading"]);
        name.set_text(&timeline::lane_name(&lane));
        self.pinned.append(&name);
        let text = words(&[]);
        text.set_widget_name("sy-timeline-piece-words");
        text.set_selectable(true);
        text.set_text(&said);
        self.pinned.append(&text);
        if self.ctx.controller.agent(&lane.session_id).is_some() {
            let open = gtk::Button::with_label("Open the agent");
            open.set_widget_name("sy-timeline-open");
            open.set_halign(gtk::Align::Start);
            let (me, id) = (self.me.clone(), lane.session_id.clone());
            open.connect_clicked(move |_| {
                if let Some(view) = me.upgrade() {
                    view.open(&id);
                }
            });
            self.pinned.append(&open);
        }
        self.pinned.set_visible(true);
    }

    fn unpin(&self) {
        self.pinned.set_visible(false);
        for row in self.rows.borrow().values() {
            row.cursor.set(None);
        }
    }

    fn draw_ruler(&self, area: &gtk::DrawingArea, cr: &cairo::Context, width: f64, height: f64) {
        let Some(axis) = self.axis.borrow().clone() else {
            return;
        };
        let scale = Scale::new(&axis, width);
        band(area, cr, &scale, height);
        ink(area, 0.6, cr);
        cr.set_font_size(12.0);
        let wide = |words: &str| cr.text_extents(words).map_or(40.0, |e| e.width());
        let write = |words: &str, centre: f64| {
            let own = wide(words);
            cr.move_to((centre - own / 2.0).min(width - own).max(0.0), height - 8.0);
            let _ = cr.show_text(words);
        };
        for tick in timeline::ticks(&scale, zone(), ends_now(&axis), apart(width)) {
            write(&tick.words, tick.x);
        }
        for (left, right, from, to) in scale.breaks() {
            write(&timeline::break_label(from, to), (left + right) / 2.0);
        }
    }

    /// An answer as if Core had given it.
    #[cfg(test)]
    pub(crate) fn put(&self, data: Timeline) {
        let from = data.from;
        self.arrived(data, from, false);
    }

    /// An answer of the reading that nobody asked for, with the pointer just moved.
    #[cfg(test)]
    pub(crate) fn put_under_the_pointer(&self, data: Timeline) {
        self.moved.set(Some(Instant::now()));
        let from = data.from;
        self.arrived(data, from, true);
    }

    #[cfg(test)]
    pub(crate) fn pointer_leaves(&self) {
        self.moved.set(None);
        self.take_held();
    }
}

fn lay_out(row: &Row, narrow: bool) {
    row.root.set_orientation(match narrow {
        true => gtk::Orientation::Vertical,
        false => gtk::Orientation::Horizontal,
    });
    row.names
        .set_size_request(if narrow { -1 } else { NAME_WIDTH }, -1);
    row.names.set_margin_top(if narrow { 8 } else { 0 });
    row.canvas.set_content_height(match narrow {
        true => NARROW_HEIGHT,
        false => ROW_HEIGHT,
    });
}

/// The room between two times on the axis.
fn apart(width: f64) -> f64 {
    if width < 500.0 {
        70.0
    } else {
        100.0
    }
}

fn ends_now(axis: &Axis) -> bool {
    (Utc::now() - axis.to).num_minutes() <= 2
}

fn break_at(scale: &Scale, x: f64) -> Option<String> {
    let breaks = scale.breaks().into_iter();
    breaks
        .filter(|(left, right, ..)| (*left..*right).contains(&x))
        .map(|(.., from, to)| timeline::break_words(from, to))
        .next()
}

fn ink(area: &gtk::DrawingArea, alpha: f64, cr: &cairo::Context) {
    let c = area.color();
    cr.set_source_rgba(c.red().into(), c.green().into(), c.blue().into(), alpha);
}

fn colour(area: &gtk::DrawingArea, cr: &cairo::Context, look: Look) {
    let dark = adw::StyleManager::default().is_dark();
    let (light, night) = match look {
        Look::Worked => (0x8DB36B, 0x6E9450),
        Look::Waited => (0xF77F00, 0xF77F00),
        Look::YourTurn => (0xCFE9E4, 0x27504A),
        Look::Failed => (0xB3261E, 0xE0584F),
        Look::Limit => (0x7E22CE, 0xA45BE6),
        Look::Review => (0xA9C0DA, 0x46638A),
        Look::Ended | Look::Unrecorded => return ink(area, if dark { 0.12 } else { 0.07 }, cr),
    };
    let rgb: u32 = if dark { night } else { light };
    let part = |shift: u32| f64::from((rgb >> shift) & 0xFF) / 255.0;
    cr.set_source_rgb(part(16), part(8), part(0));
}

fn rounded(cr: &cairo::Context, x: f64, y: f64, width: f64, height: f64, radius: f64) {
    use std::f64::consts::PI;
    let r = radius.min(width / 2.0);
    cr.new_sub_path();
    cr.arc(x + width - r, y + r, r, -PI / 2.0, 0.0);
    cr.arc(x + width - r, y + height - r, r, 0.0, PI / 2.0);
    cr.arc(x + r, y + height - r, r, PI / 2.0, PI);
    cr.arc(x + r, y + r, r, PI, PI * 1.5);
    cr.close_path();
}

/// The very light band of each break, over the whole height.
fn band(area: &gtk::DrawingArea, cr: &cairo::Context, scale: &Scale, height: f64) {
    ink(area, 0.04, cr);
    for (left, right, ..) in scale.breaks() {
        cr.rectangle(left, 0.0, right - left, height);
    }
    let _ = cr.fill();
}

fn draw_row(
    area: &gtk::DrawingArea,
    cr: &cairo::Context,
    row: &Row,
    axis: &Axis,
    width: f64,
    height: f64,
) {
    let scale = Scale::new(axis, width);
    band(area, cr, &scale, height);
    // Where the axis says a time.
    ink(area, 0.06, cr);
    for tick in timeline::ticks(&scale, zone(), ends_now(axis), apart(width)) {
        if tick.x < width {
            cr.rectangle(tick.x.floor(), 0.0, 1.0, height);
        }
    }
    let _ = cr.fill();
    let bar = row.bar(axis, width);
    let (Some(first), Some(last)) = (bar.first(), bar.last()) else {
        return;
    };
    let left = scale.x(first.from);
    let right = timeline::drawn(last, &scale).1.max(left + LEAST_BAR);
    let left = left.min(right.min(width) - LEAST_BAR);
    let wide = right.min(width) - left;
    let top = (height - BAR) / 2.0;

    cr.push_group();
    rounded(cr, left, top, wide, BAR, 6.0);
    cr.clip();
    // The neutral ground is what was not recorded, or ended.
    colour(area, cr, Look::Unrecorded);
    cr.rectangle(left, top, wide, BAR);
    let _ = cr.fill();
    // A bar of one short part fills the least a bar is wide.
    let extent = |part: &Segment| match bar.len() {
        1 => (left, left + wide),
        _ => timeline::drawn(part, &scale),
    };
    // Waits last: the least width of one covers what follows it.
    for waits in [false, true] {
        let painted = |p: &&Segment| {
            !matches!(p.look, Look::Ended | Look::Unrecorded) && (p.look == Look::Waited) == waits
        };
        for part in bar.iter().filter(painted) {
            let (from, to) = extent(part);
            colour(area, cr, part.look);
            cr.rectangle(from, top, to - from, BAR);
            let _ = cr.fill();
        }
    }
    // Over a break a bar goes on in its neutral colour.
    for (from, to, ..) in scale.breaks() {
        if from < left + wide && to > left {
            cr.set_operator(cairo::Operator::Source);
            colour(area, cr, Look::Unrecorded);
            cr.rectangle(from, top, to - from, BAR);
            let _ = cr.fill();
            cr.set_operator(cairo::Operator::Over);
        }
    }
    let _ = cr.pop_group_to_source();
    let removed = row.lane.borrow().removed;
    let _ = cr.paint_with_alpha(if removed { 0.6 } else { 1.0 });

    let chosen = row.cursor.get().and_then(|at| bar.get(at));
    if let Some(part) = chosen.filter(|_| area.has_focus()) {
        let (from, to) = timeline::drawn(part, &scale);
        ink(area, 0.9, cr);
        cr.set_line_width(2.0);
        rounded(cr, from, top - 2.0, (to - from).max(4.0), BAR + 4.0, 4.0);
        let _ = cr.stroke();
    }
}
