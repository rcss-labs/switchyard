//! The timeline of all agents: one row an agent with one bar, when it worked and when it waited
//! for the owner. What the bars are made of is Core's; this draws them. It is read while it is on
//! screen, every 30 seconds, and nothing moves under a pointer that is being used.

use crate::ctx::{Ctx, UiCommand};
use crate::util::*;
use adw::prelude::*;
use app_core::timeline::{self, Answer, Axis, Look, Scale, Segment, Span, Tick, TickKind, SPANS};
use chrono::{DateTime, Local, Utc};
use gtk::{cairo, gdk, glib, pango};
use serde_json::json;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};
use switchyard_proto::timeline::Lane;

const NAME_WIDTH: i32 = 248;
/// Below this the names go over the bars.
const NARROW: i32 = 640;
const ROW_HEIGHT: i32 = 64;
const MARGIN: i32 = 24;
const NARROW_HEIGHT: i32 = 36;
const BAR: f64 = 24.0;
/// The width that is reckoned with before the window has given one.
const GUESS: f64 = 736.0;
/// The seconds between two readings while the screen is shown.
const EVERY: u32 = 30;
/// How long a pointer that rests keeps a new reading away.
const HOLD: Duration = Duration::from_secs(4);
/// How long a width must stay before the answer is read again for it.
const SETTLE: Duration = Duration::from_millis(250);
/// The longest one round of building rows takes before the window gets its turn.
const SLICE: Duration = Duration::from_millis(40);
/// The most rows of one round: each is drawn before the next round, and that costs too.
const AT_ONCE: usize = 8;
/// A shorter drag is a click.
const DRAG: f64 = 8.0;

type Range = (DateTime<Utc>, DateTime<Utc>);

/// The labels of the axis, for the axis, the width and the end they were made for.
type Ticks = (Axis, f64, bool, Rc<Vec<Tick>>);

/// The parts of a bar, with the axis and the width they were made for.
type Parts = (Axis, f64, Rc<Vec<Segment>>);

struct Row {
    root: gtk::Box,
    names: gtk::Box,
    name: gtk::Label,
    line: gtk::Label,
    canvas: gtk::DrawingArea,
    written: Cell<bool>,
    /// Whether it is one of those that ran for under a minute.
    short: Cell<bool>,
    lane: RefCell<Lane>,
    parts: RefCell<Option<Parts>>,
    /// The moment the keyboard or a click is on: the parts change with a width or a reading.
    cursor: Cell<Option<DateTime<Utc>>>,
}

impl Row {
    fn bar(&self, data: &Answer, axis: &Axis, width: f64) -> Rc<Vec<Segment>> {
        if let Some((of, wide, bar)) = &*self.parts.borrow() {
            if of == axis && *wide == width {
                return bar.clone();
            }
        }
        let scale = Scale::new(axis, width);
        let bar = Rc::new(timeline::bar(data, &self.lane.borrow(), &scale));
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
    short: HashSet<String>,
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
    /// Whose words are pinned.
    pinned_agent: RefCell<String>,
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
    /// The answer on screen.
    data: RefCell<Option<Rc<Answer>>>,
    axis: RefCell<Option<Rc<Axis>>>,
    /// Made once for all rows: the local time of each label costs something.
    ticks: RefCell<Option<Ticks>>,
    /// An answer that came while the pointer was in use.
    held: RefCell<Option<Answer>>,
    /// Why a reading failed, while the pointer was in use.
    failure: RefCell<Option<String>>,
    /// Whether the owner is dragging over the times.
    dragging: Cell<bool>,
    /// The width the answer on screen was read for.
    read_for: Cell<f64>,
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
        empty.set_text("Reading\u{2026}");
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
            pinned_agent: RefCell::default(),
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
            ticks: RefCell::default(),
            held: RefCell::default(),
            failure: RefCell::default(),
            dragging: Cell::new(false),
            read_for: Cell::new(0.0),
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
                    view.forget_held();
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
            let Some(axis) = axis else {
                return false;
            };
            let said = break_at(&Scale::new(&axis, area.width().into()), x.into());
            tip.set_text(Some(
                said.as_deref()
                    .unwrap_or("Drag across to look at that time only"),
            ));
            true
        });
        let drag = self.drag();
        let me = self.me.clone();
        drag.connect_drag_end(move |gesture, dx, _| {
            let (Some(view), Some((start, _))) = (me.upgrade(), gesture.start_point()) else {
                return;
            };
            if dx.abs() >= DRAG {
                view.choose(start, start + dx, view.ruler.width().into());
            }
            view.dragged_over();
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

    /// A drag over the times: while it lasts no reading moves them.
    fn drag(&self) -> gtk::GestureDrag {
        let drag = gtk::GestureDrag::new();
        let me = self.me.clone();
        drag.connect_drag_begin(move |_, _, _| {
            if let Some(view) = me.upgrade() {
                view.dragging.set(true);
            }
        });
        let me = self.me.clone();
        drag.connect_cancel(move |_, _| {
            if let Some(view) = me.upgrade() {
                view.dragged_over();
            }
        });
        drag
    }

    fn dragged_over(&self) {
        self.dragging.set(false);
        self.take_held();
    }

    /// Whether what is on screen must stay where it is.
    fn in_use(&self) -> bool {
        self.dragging.get() || self.moved.get().is_some_and(|at| at.elapsed() < HOLD)
    }

    /// The held answer is shown when the pointer rests.
    fn release_later(&self) {
        let me = self.me.clone();
        glib::timeout_add_local_once(HOLD, move || {
            if let Some(view) = me.upgrade() {
                match view.in_use() {
                    true if view.holds() => view.release_later(),
                    true => {}
                    false => view.take_held(),
                }
            }
        });
    }

    /// What was joined for another width is too coarse or too fine for this one.
    fn read_again_for_the_width(&self) {
        let width = self.width();
        let read = self.read_for.get();
        if read == 0.0 || (width - read).abs() * 10.0 <= read {
            return;
        }
        let me = self.me.clone();
        glib::timeout_add_local_once(SETTLE, move || {
            if let Some(view) = me.upgrade() {
                let settled = view.width() == width && view.read_for.get() == read;
                if settled {
                    view.ask(false);
                }
            }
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
        // The rows draw themselves at their new width. The legend says what is in the picture,
        // so it reads what they made: after them.
        let me = self.me.clone();
        glib::idle_add_local_once(move || {
            if let Some(view) = me.upgrade() {
                view.show_legend();
            }
        });
        self.read_again_for_the_width();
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
        self.offer_to_open();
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
        self.read_for.set(self.width());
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
                    Ok(mut data) => {
                        data.asked_from = Some(from);
                        view.arrived(data, quiet);
                    }
                    Err(e) => view.failed(e.user_message(), quiet),
                }
            },
        );
    }

    fn failed(&self, message: String, quiet: bool) {
        *self.failure.borrow_mut() = Some(message);
        self.show_or_hold(quiet);
    }

    fn arrived(&self, data: Answer, quiet: bool) {
        *self.held.borrow_mut() = Some(data);
        self.failure.take();
        self.show_or_hold(quiet);
    }

    /// Nothing moves under a drag, and nothing that nobody asked for under the pointer.
    fn show_or_hold(&self, quiet: bool) {
        match self.dragging.get() || (quiet && self.in_use()) {
            true => self.release_later(),
            false => self.take_held(),
        }
    }

    fn take_held(&self) {
        if let Some(data) = self.held.take() {
            *self.data.borrow_mut() = Some(Rc::new(data));
            self.draw();
        }
        if let Some(message) = self.failure.take() {
            say(&self.empty, Some(&message));
        }
    }

    fn holds(&self) -> bool {
        self.held.borrow().is_some() || self.failure.borrow().is_some()
    }

    /// What was held belongs to the span that was left.
    fn forget_held(&self) {
        self.held.take();
        self.failure.take();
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
        let Some(data) = self.data.borrow().clone() else {
            return;
        };
        set_text(&self.sentence, &timeline::sentence(&data));
        let note = timeline::note(&data, Local);
        say(&self.since, note.as_deref());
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
        let axis = timeline::axis(&data, of, Local)
            .filter(|_| !lanes.is_empty())
            .map(Rc::new);
        let moved_axis = *self.axis.borrow() != axis;
        let dated = axis.as_ref().is_some_and(|a| timeline::dated(a, Local));
        let longest = timeline::longest_words(&data, dated, Local);
        say(&self.longest, longest.as_deref());
        *self.axis.borrow_mut() = axis;
        self.scale.set_visible(self.axis.borrow().is_some());
        say(
            &self.empty,
            Some("No agent was there in this time.")
                .filter(|_| rows.shown.is_empty() && rows.short.is_empty()),
        );

        let shown: HashSet<&str> = lanes.iter().map(|l| l.session_id.as_str()).collect();
        let mut gone = vec![];
        self.rows.borrow_mut().retain(|id, row| {
            let stays = shown.contains(id.as_str());
            if !stays {
                gone.push(row.root.clone());
            }
            stays
        });
        // With the borrow ended: a row that had the focus says so on its way out.
        for root in gone {
            self.rows_box.remove(&root);
        }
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
            // These say when they were instead of "did not wait".
            short: (rows.short.iter())
                .chain(
                    rows.shown
                        .iter()
                        .filter(|l| timeline::off_axis(l, data.from)),
                )
                .map(|l| l.session_id.clone())
                .collect(),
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
        let Some(data) = self.data.borrow().clone() else {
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
            let short = pending.short.contains(&lane.session_id);
            let same = row.short.replace(short) == short;
            if !row.written.get() || !same || *row.lane.borrow() != *lane {
                self.write(&row, lane);
            } else if pending.moved_axis {
                row.canvas.queue_draw();
            }
            row.bar(&data, &axis, self.width());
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
        self.write_pinned_again();
        let width = self.width();
        let looks = match self.drawn() {
            Some((data, axis)) => timeline::legend(self.rows.borrow().values().flat_map(|row| {
                let bar = row.bar(&data, &axis, width);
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
        let canvas = gtk::DrawingArea::builder()
            .accessible_role(gtk::AccessibleRole::Img)
            .hexpand(true)
            .build();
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
            short: Cell::new(false),
            lane: RefCell::new(lane.clone()),
            parts: RefCell::default(),
            cursor: Cell::new(None),
        });
        lay_out(&row, self.narrow.get());
        self.connect_row(&row);
        row
    }

    fn write(&self, row: &Row, lane: &Lane) {
        *row.lane.borrow_mut() = lane.clone();
        row.parts.take();
        row.written.set(true);
        let name = timeline::lane_name(lane);
        set_text(&row.name, &name);
        let project = lane
            .project
            .as_deref()
            .and_then(|p| p.rsplit('/').next())
            .filter(|p| !p.is_empty());
        let mut place = vec![name];
        place.extend(project.map(|p| app_core::plan::plain(p, 60)));
        let host = lane.host.as_deref();
        place.extend(host.map(|h| format!("on {}", app_core::plan::plain(h, 60))));
        if lane.removed {
            place.push("removed".into());
        }
        row.name.set_tooltip_text(Some(&place.join(" \u{b7} ")));
        let words = timeline::row_words(lane, row.short.get(), Local);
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
        row.canvas
            .update_property(&[gtk::accessible::Property::Label(&format!(
                "{}. Left and right go through its pieces, up and down through the agents, \
                 Enter opens the agent.",
                timeline::row_said(lane)
            ))]);
        row.canvas.queue_draw();
    }

    fn connect_row(&self, row: &Rc<Row>) {
        let (me, weak) = (self.me.clone(), Rc::downgrade(row));
        row.canvas.set_draw_func(move |area, cr, width, height| {
            let (Some(view), Some(row)) = (me.upgrade(), weak.upgrade()) else {
                return;
            };
            if let Some((data, axis)) = view.drawn() {
                let size = (width.into(), height.into());
                let ticks = view.ticks(&axis, size.0);
                draw_row(area, cr, &row, &data, &axis, &ticks, size);
            }
        });
        let (me, weak) = (self.me.clone(), Rc::downgrade(row));
        row.canvas
            .connect_query_tooltip(move |area, x, _, keyboard, tip| {
                let (Some(view), Some(row)) = (me.upgrade(), weak.upgrade()) else {
                    return false;
                };
                let Some((data, axis)) = view.drawn().filter(|_| !keyboard) else {
                    return false;
                };
                let width = area.width().into();
                let scale = Scale::new(&axis, width);
                let bar = row.bar(&data, &axis, width);
                let lane = row.lane.borrow();
                let short = row.short.get();
                let said = timeline::said_at(&data, &lane, &bar, &scale, x.into(), short, Local);
                tip.set_text(said.as_deref());
                said.is_some()
            });
        let drag = self.drag();
        let (me, weak) = (self.me.clone(), Rc::downgrade(row));
        drag.connect_drag_end(move |gesture, dx, _| {
            let (Some(view), Some(row)) = (me.upgrade(), weak.upgrade()) else {
                return;
            };
            let width = row.canvas.width().into();
            if let Some((start, _)) = gesture.start_point() {
                if dx.abs() >= DRAG {
                    view.choose(start, start + dx, width);
                } else if let Some((data, axis)) = view.drawn() {
                    let bar = row.bar(&data, &axis, width);
                    let scale = Scale::new(&axis, width);
                    if let Some(at) = timeline::segment_at(&bar, &scale, start) {
                        row.canvas.grab_focus();
                        view.pin(&row, at);
                    }
                }
            }
            view.dragged_over();
        });
        row.canvas.add_controller(drag);
        let keys = gtk::EventControllerKey::new();
        let (me, weak) = (self.me.clone(), Rc::downgrade(row));
        keys.connect_key_pressed(move |_, key, _, _| {
            let (Some(view), Some(row)) = (me.upgrade(), weak.upgrade()) else {
                return glib::Propagation::Proceed;
            };
            if matches!(key, gdk::Key::Up | gdk::Key::Down) {
                view.to_row(&row, key == gdk::Key::Down);
                return glib::Propagation::Stop;
            }
            let Some((data, axis)) = view.drawn() else {
                return glib::Propagation::Proceed;
            };
            let bar = row.bar(&data, &axis, row.canvas.width().into());
            let Some(last) = bar.len().checked_sub(1) else {
                return glib::Propagation::Proceed;
            };
            let at = row.cursor.get().and_then(|m| timeline::picked(&bar, m));
            match key {
                gdk::Key::Right => view.pin(&row, at.map_or(0, |i| (i + 1).min(last))),
                gdk::Key::Left => {
                    view.pin(&row, at.map_or(last, |i| i.saturating_sub(1).min(last)))
                }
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
        let shown = |row: &Weak<Row>, focused: bool| {
            if let Some(row) = row.upgrade() {
                match focused {
                    true => row.root.add_css_class("sy-timeline-focused"),
                    false => row.root.remove_css_class("sy-timeline-focused"),
                }
                row.canvas.queue_draw();
            }
        };
        let weak = Rc::downgrade(row);
        focus.connect_enter(move |_| shown(&weak, true));
        let weak = Rc::downgrade(row);
        focus.connect_leave(move |_| shown(&weak, false));
        row.canvas.add_controller(focus);
    }

    fn drawn(&self) -> Option<(Rc<Answer>, Rc<Axis>)> {
        let data = self.data.borrow().clone();
        data.zip(self.axis.borrow().clone())
    }

    fn ticks(&self, axis: &Axis, width: f64) -> Rc<Vec<Tick>> {
        // A dragged span does not end now.
        let now = self.dragged.get().is_none();
        if let Some((of, wide, ends_now, ticks)) = &*self.ticks.borrow() {
            if of == axis && *wide == width && *ends_now == now {
                return ticks.clone();
            }
        }
        let ticks = Rc::new(timeline::ticks(&Scale::new(axis, width), Local, now));
        *self.ticks.borrow_mut() = Some((axis.clone(), width, now, ticks.clone()));
        ticks
    }

    /// The row above or below.
    fn to_row(&self, row: &Row, down: bool) {
        let next = match down {
            true => row.root.next_sibling(),
            false => row.root.prev_sibling(),
        };
        let found = next.and_then(|next| {
            let rows = self.rows.borrow();
            rows.values()
                .find(|r| r.root.upcast_ref::<gtk::Widget>() == &next)
                .map(|r| r.canvas.clone())
        });
        if let Some(canvas) = found {
            canvas.grab_focus();
        }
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
        self.forget_held();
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
        let Some((data, axis)) = self.drawn() else {
            return;
        };
        let bar = row.bar(&data, &axis, row.canvas.width().into());
        let lane = row.lane.borrow();
        let dated = timeline::dated(&axis, Local);
        // A hole that Core recorded all the same has nothing to say.
        let said = timeline::segment_words(&data, &lane, &bar, at, dated, Local);
        let said = said.unwrap_or_default();
        row.cursor.set(bar.get(at).map(timeline::middle));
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
        let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let open = gtk::Button::with_label("Open the agent");
        open.set_widget_name("sy-timeline-open");
        let (me, id) = (self.me.clone(), lane.session_id.clone());
        open.connect_clicked(move |_| {
            if let Some(view) = me.upgrade() {
                view.open(&id);
            }
        });
        let close = gtk::Button::from_icon_name("window-close-symbolic");
        close.set_widget_name("sy-timeline-close");
        close.set_tooltip_text(Some("Close"));
        close.add_css_class("flat");
        let me = self.me.clone();
        close.connect_clicked(move |_| {
            if let Some(view) = me.upgrade() {
                view.unpin();
            }
        });
        buttons.append(&open);
        buttons.append(&close);
        self.pinned.append(&buttons);
        *self.pinned_agent.borrow_mut() = lane.session_id.clone();
        self.offer_to_open();
        // A hole has nothing to say: no empty box, but the keyboard stays on it.
        self.pinned.set_visible(!said.is_empty());
    }

    /// The pinned words are of the answer and the width on screen.
    fn write_pinned_again(&self) {
        let row = self
            .rows
            .borrow()
            .get(&*self.pinned_agent.borrow())
            .cloned();
        let chosen = row.and_then(|row| row.cursor.get().map(|m| (row, m)));
        let (Some((row, moment)), Some((data, axis))) = (chosen, self.drawn()) else {
            return;
        };
        let bar = row.bar(&data, &axis, row.canvas.width().into());
        let dated = timeline::dated(&axis, Local);
        let said = timeline::picked(&bar, moment).and_then(|at| {
            timeline::segment_words(&data, &row.lane.borrow(), &bar, at, dated, Local)
        });
        let name = self.pinned.first_child();
        let text = name.and_then(|n| n.next_sibling());
        if let Some(text) = text.and_downcast::<gtk::Label>() {
            set_text(&text, said.as_deref().unwrap_or_default());
        }
        self.pinned.set_visible(said.is_some());
    }

    /// "Open the agent" is offered while the agent exists.
    fn offer_to_open(&self) {
        let buttons = self.pinned.last_child();
        if let Some(open) = buttons.and_then(|b| b.first_child()) {
            let id = self.pinned_agent.borrow();
            open.set_visible(self.ctx.controller.agent(&id).is_some());
        }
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
        for tick in self.ticks(&axis, width).iter() {
            match tick.kind {
                TickKind::Start => {
                    cr.move_to(tick.x + 4.0, height - 8.0);
                    let _ = cr.show_text(&tick.words);
                }
                _ => write(&tick.words, tick.x),
            }
        }
    }

    /// An answer as if Core had given it.
    #[cfg(test)]
    pub(crate) fn put(&self, data: Answer) {
        self.arrived(data, false);
    }

    /// An answer of the reading that nobody asked for, with the pointer just moved.
    #[cfg(test)]
    pub(crate) fn put_under_the_pointer(&self, data: Answer) {
        self.moved.set(Some(Instant::now()));
        self.arrived(data, true);
    }

    #[cfg(test)]
    pub(crate) fn drag_begins(&self) {
        self.dragging.set(true);
    }

    #[cfg(test)]
    pub(crate) fn drag_ends(&self) {
        self.dragged_over();
    }

    #[cfg(test)]
    pub(crate) fn fail_under_the_pointer(&self, message: &str) {
        self.moved.set(Some(Instant::now()));
        self.failed(message.to_string(), true);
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
        Look::Unknown | Look::Unrecorded => return ink(area, if dark { 0.12 } else { 0.07 }, cr),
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
    data: &Answer,
    axis: &Axis,
    ticks: &[Tick],
    (width, height): (f64, f64),
) {
    let scale = Scale::new(axis, width);
    band(area, cr, &scale, height);
    // Where the axis says a time.
    ink(area, 0.06, cr);
    for tick in ticks {
        if tick.kind == TickKind::Time && tick.x < width {
            cr.rectangle(tick.x.floor(), 0.0, 1.0, height);
        }
    }
    let _ = cr.fill();
    let bar = row.bar(data, axis, width);
    if bar.is_empty() {
        return;
    }
    let (left, _) = timeline::extent(&bar, 0, &scale);
    let (_, right) = timeline::extent(&bar, bar.len() - 1, &scale);
    let wide = right - left;
    let top = (height - BAR) / 2.0;

    cr.push_group();
    rounded(cr, left, top, wide, BAR, 6.0);
    cr.clip();
    // The neutral ground is what was not recorded, or ended.
    colour(area, cr, Look::Unrecorded);
    cr.rectangle(left, top, wide, BAR);
    let _ = cr.fill();
    // One fill a colour: a bar may have hundreds of parts. Waits last: the least width of one
    // covers what follows it.
    for look in [
        Look::Worked,
        Look::YourTurn,
        Look::Failed,
        Look::Limit,
        Look::Review,
        Look::Waited,
    ] {
        for at in (0..bar.len()).filter(|&at| bar[at].look == look) {
            let (from, to) = timeline::extent(&bar, at, &scale);
            cr.rectangle(from, top, to - from, BAR);
        }
        colour(area, cr, look);
        let _ = cr.fill();
    }
    // Over a break a bar goes on in its neutral colour.
    // The bar of one that is listed on demand has moved no break: the band is not over it.
    let folded = if row.short.get() {
        vec![]
    } else {
        scale.breaks()
    };
    for (from, to, ..) in folded {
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

    let chosen = row.cursor.get().and_then(|m| timeline::picked(&bar, m));
    if let Some(at) = chosen.filter(|_| area.has_focus()) {
        let (from, to) = timeline::extent(&bar, at, &scale);
        ink(area, 0.9, cr);
        cr.set_line_width(2.0);
        let wide = (to - from).max(4.0);
        rounded(cr, from.min(width - wide), top - 2.0, wide, BAR + 4.0, 4.0);
        let _ = cr.stroke();
    }
}
