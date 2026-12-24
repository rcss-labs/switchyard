//! The timeline of all agents: one lane an agent, when it worked and when it waited for the
//! owner. It only shows recorded times. It is read while it is on screen, every 30 seconds; rows
//! are kept by their agents and do not change places under the pointer.

use crate::ctx::{Ctx, UiCommand};
use crate::graph::orange;
use crate::theme::TEAL;
use crate::util::*;
use adw::prelude::*;
use app_core::timeline::{self, Span, SPANS};
use chrono::{DateTime, FixedOffset, Local, Offset, Utc};
use gtk::{cairo, gdk, glib, pango};
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};
use switchyard_proto::method;
use switchyard_proto::timeline::{Lane, LaneMarkKind, PieceKind, Timeline};

const NAME_WIDTH: i32 = 180;
const SUMS_WIDTH: i32 = 170;
/// Below this the names and the sums give up room to the lanes.
const NARROW: i32 = 640;
const NARROW_SIDE: i32 = 108;
/// How long a pointer that moved keeps the lanes in their places.
const HOLD: Duration = Duration::from_secs(3);
const LANE_HEIGHT: i32 = 34;
/// The seconds between two readings while the screen is shown.
const EVERY: u32 = 30;
/// A shorter drag is a click.
const DRAG: f64 = 8.0;

type Range = (DateTime<Utc>, DateTime<Utc>);

fn zone() -> FixedOffset {
    Local::now().offset().fix()
}

struct LaneRow {
    root: gtk::Box,
    name: gtk::Label,
    place: gtk::Label,
    waited: gtk::Label,
    turn: gtk::Label,
    worked: gtk::Label,
    canvas: gtk::DrawingArea,
    /// How it was written: not yet, or with narrow sides or wide ones.
    written: Cell<Option<bool>>,
    lane: Rc<RefCell<Lane>>,
    /// The piece the keyboard is on.
    cursor: Rc<Cell<Option<usize>>>,
}

pub struct TimelineView {
    pub root: gtk::Box,
    ctx: Rc<Ctx>,
    sentence: gtk::Label,
    since: gtk::Label,
    notes: gtk::Label,
    empty: gtk::Label,
    strip: gtk::DrawingArea,
    ruler: gtk::DrawingArea,
    rows_box: gtk::Box,
    rows: RefCell<HashMap<String, Rc<LaneRow>>>,
    spans: Vec<gtk::ToggleButton>,
    /// The rows above the lanes, whose sides keep step with them.
    heads: Vec<gtk::Box>,
    narrow: Cell<bool>,
    only_waited: gtk::CheckButton,
    span: Cell<Span>,
    /// A span the owner dragged; it does not move with the time.
    dragged: Cell<Option<Range>>,
    data: RefCell<Option<Rc<Timeline>>>,
    /// The number of the last question; an older answer is dropped.
    asked: Cell<u64>,
    shown: Cell<bool>,
    /// When the pointer last moved over the lanes.
    moved: Cell<Option<Instant>>,
    /// The span the lanes were last drawn for.
    drawn: Cell<Option<Range>>,
    popover: RefCell<Option<gtk::Popover>>,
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

/// A name that never pushes out the figures beside it.
fn cut_label(css: &[&str]) -> gtk::Label {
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

fn row_of(left: &gtk::Widget, middle: &gtk::Widget, right: &gtk::Widget) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    left.set_size_request(NAME_WIDTH, -1);
    left.set_hexpand(false);
    middle.set_hexpand(true);
    right.set_size_request(SUMS_WIDTH, -1);
    right.set_hexpand(false);
    row.append(left);
    row.append(middle);
    row.append(right);
    row
}

fn sides(row: &gtk::Box, narrow: bool) {
    let widths = match narrow {
        true => (NARROW_SIDE, NARROW_SIDE),
        false => (NAME_WIDTH, SUMS_WIDTH),
    };
    for (side, width) in [(row.first_child(), widths.0), (row.last_child(), widths.1)] {
        if let Some(side) = side.filter(|s| s.width_request() != width) {
            side.set_size_request(width, -1);
        }
    }
}

impl TimelineView {
    pub fn new(ctx: Rc<Ctx>) -> Rc<TimelineView> {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.set_widget_name("sy-timeline");
        let page = gtk::Box::new(gtk::Orientation::Vertical, 8);
        page.set_margin_start(16);
        page.set_margin_end(16);
        page.set_margin_top(12);
        page.set_margin_bottom(12);

        let bar = wrap_box(12, 6);
        let choices = wrap_box(4, 4);
        let spans: Vec<gtk::ToggleButton> = SPANS
            .iter()
            .map(|(_, word)| {
                let button = gtk::ToggleButton::with_label(word);
                button.set_widget_name(&format!("sy-timeline-span:{word}"));
                choices.append(&button);
                button
            })
            .collect();
        spans[1].set_active(true);
        bar.append(&choices);
        let only_waited = gtk::CheckButton::with_label("Only agents that waited for you");
        only_waited.set_widget_name("sy-timeline-only");
        bar.append(&only_waited);
        page.append(&bar);

        let sentence = words(&["title-4"]);
        sentence.set_widget_name("sy-timeline-sentence");
        page.append(&sentence);
        let since = words(&["dim-label", "caption"]);
        page.append(&since);
        page.append(&key());

        let strip = gtk::DrawingArea::new();
        strip.set_content_height(44);
        strip.update_property(&[gtk::accessible::Property::Label(
            "How many agents worked and how many waited for you",
        )]);
        let legend = words(&["dim-label", "caption"]);
        legend.set_text("At once: working, waiting for you");
        legend.set_width_chars(1);
        legend.set_max_width_chars(1);
        legend.set_hexpand(false);
        let empty_right = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let at_once = row_of(
            legend.upcast_ref(),
            strip.upcast_ref(),
            empty_right.upcast_ref(),
        );
        page.append(&at_once);
        let ruler = gtk::DrawingArea::new();
        ruler.set_content_height(18);
        let left = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let right = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let scale = row_of(left.upcast_ref(), ruler.upcast_ref(), right.upcast_ref());
        page.append(&scale);

        let rows_box = gtk::Box::new(gtk::Orientation::Vertical, 2);
        let lanes = gtk::Box::new(gtk::Orientation::Vertical, 8);
        lanes.append(&rows_box);
        let empty = words(&["dim-label"]);
        empty.set_text("Reading the timeline\u{2026}");
        lanes.append(&empty);
        let notes = words(&["dim-label", "caption"]);
        lanes.append(&notes);
        page.append(&lanes);
        let scroll = scrolled(&page);
        scroll.set_vexpand(true);
        root.append(&scroll);

        let view = Rc::new_cyclic(|me| TimelineView {
            root,
            ctx,
            sentence,
            since,
            notes,
            empty,
            strip,
            ruler,
            rows_box,
            rows: RefCell::default(),
            spans,
            heads: vec![at_once, scale],
            narrow: Cell::new(false),
            only_waited,
            span: Cell::new(Span::Day),
            dragged: Cell::new(None),
            data: RefCell::default(),
            asked: Cell::new(0),
            shown: Cell::new(false),
            moved: Cell::new(None),
            drawn: Cell::new(None),
            popover: RefCell::default(),
            me: me.clone(),
        });
        view.connect(&lanes);
        view
    }

    fn connect(&self, lanes: &gtk::Box) {
        for (button, (span, _)) in self.spans.iter().zip(SPANS) {
            let me = self.me.clone();
            button.connect_clicked(move |_| {
                if let Some(view) = me.upgrade() {
                    view.span.set(span);
                    view.dragged.set(None);
                    view.mark_span();
                    view.load();
                }
            });
        }
        let me = self.me.clone();
        self.only_waited.connect_toggled(move |_| {
            if let Some(view) = me.upgrade() {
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
            }
        });
        lanes.add_controller(motion);
        let me = self.me.clone();
        self.strip.set_draw_func(move |area, cr, width, height| {
            let Some(data) = me.upgrade().and_then(|v| v.data.borrow().clone()) else {
                return;
            };
            draw_strip(area, cr, &data, width as f64, height as f64);
        });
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
        self.ruler.set_draw_func(move |area, cr, width, _| {
            let Some(data) = me.upgrade().and_then(|v| v.data.borrow().clone()) else {
                return;
            };
            draw_ruler(area, cr, &data, width as f64);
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

    /// Narrow sides in a narrow window.
    fn fit(&self) {
        let width = self.root.width();
        let narrow = width > 0 && width < NARROW;
        let changed = self.narrow.replace(narrow) != narrow;
        for row in &self.heads {
            sides(row, narrow);
        }
        for row in self.rows.borrow().values() {
            sides(&row.root, narrow);
        }
        if changed {
            self.draw();
        }
    }

    fn mark_span(&self) {
        let custom = self.dragged.get().is_some();
        for (button, (span, _)) in self.spans.iter().zip(SPANS) {
            button.set_active(!custom && span == self.span.get());
        }
    }

    /// Whether the screen is what the owner sees: nothing is read otherwise.
    pub fn set_shown(&self, shown: bool) {
        if self.shown.replace(shown) != shown && shown {
            self.load();
        }
    }

    pub fn load(&self) {
        if !self.shown.get() {
            return;
        }
        let (from, to) = self
            .dragged
            .get()
            .unwrap_or_else(|| self.span.get().range(Utc::now()));
        let width = self.ruler.width().max(600) as u32;
        let params = json!({"from": from, "to": to,
            "resolution_seconds": timeline::resolution(from, to, width)});
        let asked = self.asked.get() + 1;
        self.asked.set(asked);
        let me = self.me.clone();
        self.ctx
            .call::<Value>(method::TIMELINE_GET, params, move |answer| {
                let Some(view) = me.upgrade().filter(|v| v.asked.get() == asked) else {
                    return;
                };
                let read = answer
                    .map_err(|e| e.user_message())
                    .and_then(timeline::read);
                match read {
                    Ok(data) => {
                        *view.data.borrow_mut() = Some(Rc::new(data));
                        view.draw();
                    }
                    Err(why) => {
                        view.empty.set_text(&why);
                        view.empty.set_visible(true);
                    }
                }
            });
    }

    fn draw(&self) {
        let Some(data) = self.data.borrow().clone() else {
            return;
        };
        self.sentence.set_text(&timeline::sentence(&data, zone()));
        self.sentence
            .set_tooltip_text(timeline::added_words(&data).as_deref());
        let since = timeline::since_words(&data, zone());
        self.since.set_visible(since.is_some());
        self.since.set_text(&since.unwrap_or_default());
        let mut notes: Vec<String> = data
            .notes
            .iter()
            .map(|n| app_core::plan::plain(n, 300))
            .collect();
        if let Some(more) = data.more_lanes.filter(|n| *n > 0) {
            notes.push(format!(
                "{more} more agents are left out: the busiest are shown."
            ));
        }
        self.notes.set_visible(!notes.is_empty());
        self.notes.set_text(&notes.join("\n"));
        let lanes = timeline::lanes(&data, self.only_waited.is_active());
        self.empty.set_visible(lanes.is_empty());
        self.empty.set_text("No agent did anything in this span.");

        // A moving span draws every lane anew; otherwise only those that changed.
        let range = Some((data.from, data.to));
        let moved_span = self.drawn.replace(range) != range;
        // Under a pointer that moved a moment ago nothing changes places.
        let held = self.moved.get().is_some_and(|at| at.elapsed() < HOLD);
        let mut old = self.rows.take();
        let mut new = HashMap::new();
        let mut ordered = vec![];
        for lane in lanes {
            let row = old
                .remove(&lane.session_id)
                .unwrap_or_else(|| self.row(lane));
            let short = Some(self.narrow.get());
            if row.written.get() != short || *row.lane.borrow() != *lane {
                self.update_row(&row, lane);
            } else if moved_span {
                row.canvas.queue_draw();
            }
            new.insert(lane.session_id.clone(), row.clone());
            ordered.push(row);
        }
        for row in old.values() {
            self.rows_box.remove(&row.root);
        }
        let mut before: Option<gtk::Widget> = None;
        for row in &ordered {
            let widget: gtk::Widget = row.root.clone().upcast();
            if widget.parent().is_none() {
                self.rows_box.insert_child_after(&widget, before.as_ref());
            } else if !held && widget.prev_sibling() != before {
                self.rows_box.reorder_child_after(&widget, before.as_ref());
            }
            before = Some(widget);
        }
        self.rows.replace(new);
        self.strip.queue_draw();
        self.ruler.queue_draw();
    }

    fn row(&self, lane: &Lane) -> Rc<LaneRow> {
        let names = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let name = cut_label(&[]);
        let place = cut_label(&["dim-label", "caption"]);
        names.append(&name);
        names.append(&place);
        let canvas = gtk::DrawingArea::new();
        canvas.set_content_height(LANE_HEIGHT);
        canvas.set_focusable(true);
        canvas.set_has_tooltip(true);
        canvas.set_widget_name(&format!("sy-timeline-lane:{}", lane.session_id));
        let sums = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let waited = cut_label(&[]);
        waited.set_widget_name("sy-timeline-waited");
        // "waited for you" first and strong, then "your turn", smaller.
        let turn = cut_label(&["caption"]);
        turn.set_widget_name("sy-timeline-turn");
        let worked = cut_label(&["dim-label", "caption"]);
        sums.append(&waited);
        sums.append(&turn);
        sums.append(&worked);
        let root = row_of(names.upcast_ref(), canvas.upcast_ref(), sums.upcast_ref());
        let row = Rc::new(LaneRow {
            root,
            name,
            place,
            waited,
            turn,
            worked,
            canvas,
            written: Cell::new(None),
            lane: Rc::new(RefCell::new(lane.clone())),
            cursor: Rc::default(),
        });
        sides(&row.root, self.narrow.get());
        self.connect_row(&row);
        row
    }

    fn update_row(&self, row: &LaneRow, lane: &Lane) {
        *row.lane.borrow_mut() = lane.clone();
        row.written.set(Some(self.narrow.get()));
        let name = timeline::lane_name(lane);
        row.name.set_text(&name);
        row.name.set_tooltip_text(Some(&name));
        let project = lane
            .project
            .as_deref()
            .and_then(|p| p.rsplit('/').next())
            .unwrap_or_default();
        let mut place = vec![];
        if !project.is_empty() {
            place.push(app_core::plan::plain(project, 60));
        }
        if let Some(host) = &lane.host {
            place.push(app_core::plan::plain(host, 60));
        }
        if lane.removed {
            place.push("removed".into());
        }
        row.place.set_text(&place.join(" \u{b7} "));
        row.root.set_opacity(if lane.removed { 0.6 } else { 1.0 });
        row.turn.set_visible(lane.your_turn_seconds > 0);
        let short = self.narrow.get();
        row.turn.set_text(&format!(
            "{} {}",
            if short { "turn" } else { "your turn" },
            timeline::duration(lane.your_turn_seconds)
        ));
        row.waited.set_text(&format!(
            "{} {}",
            if short { "waited" } else { "waited for you" },
            timeline::duration(lane.waited_seconds)
        ));
        if lane.waited_seconds > 0 {
            row.waited.add_css_class("sy-plan-yours");
            row.waited.add_css_class("heading");
        } else {
            row.waited.remove_css_class("sy-plan-yours");
            row.waited.remove_css_class("heading");
        }
        row.worked.set_text(&format!(
            "worked {}",
            timeline::duration(lane.worked_seconds)
        ));
        for label in [&row.waited, &row.turn, &row.worked] {
            label.set_tooltip_text(Some(&label.text()));
        }
        row.canvas
            .update_property(&[gtk::accessible::Property::Label(&format!(
                "{name}: {}, {}. Arrows go through it, Enter shows a piece.",
                row.waited.text(),
                row.worked.text()
            ))]);
        row.canvas.queue_draw();
    }

    fn range(&self) -> Option<Range> {
        self.data.borrow().as_ref().map(|d| (d.from, d.to))
    }

    fn connect_row(&self, row: &Rc<LaneRow>) {
        let me = self.me.clone();
        let (lane, cursor) = (row.lane.clone(), row.cursor.clone());
        row.canvas.set_draw_func(move |area, cr, width, height| {
            let Some(data) = me.upgrade().and_then(|v| v.data.borrow().clone()) else {
                return;
            };
            let chosen = cursor.get().filter(|_| area.has_focus());
            draw_lane(
                area,
                cr,
                &data,
                &lane.borrow(),
                chosen,
                width as f64,
                height as f64,
            );
        });
        let me = self.me.clone();
        let lane = row.lane.clone();
        row.canvas
            .connect_query_tooltip(move |area, x, _, keyboard, tip| {
                let range = me.upgrade().and_then(|v| v.range());
                let Some((from, to)) = range.filter(|_| !keyboard) else {
                    return false;
                };
                let lane = lane.borrow();
                let at = timeline::time_at(x as f64, from, to, area.width() as f64);
                let near = |mark: DateTime<Utc>| {
                    (timeline::x(mark, from, to, area.width() as f64) - x as f64).abs() <= 5.0
                };
                let mut said: Vec<String> = timeline::piece_at(&lane, at)
                    .map(|i| timeline::piece_words(&lane.pieces[i], zone()))
                    .into_iter()
                    .collect();
                let marked = lane.marks.iter().filter(|m| near(m.at));
                said.extend(marked.map(timeline::mark_words));
                tip.set_text(Some(&said.join("\n")));
                !said.is_empty()
            });
        let drag = gtk::GestureDrag::new();
        let (me, weak) = (self.me.clone(), Rc::downgrade(row));
        drag.connect_drag_end(move |gesture, dx, _| {
            let (Some(view), Some(row)) = (me.upgrade(), weak.upgrade()) else {
                return;
            };
            let Some((start, y)) = gesture.start_point() else {
                return;
            };
            let Some((from, to)) = view.range() else {
                return;
            };
            let width = row.canvas.width() as f64;
            let at = |x: f64| timeline::time_at(x.clamp(0.0, width), from, to, width);
            if dx.abs() >= DRAG {
                view.choose((at(start.min(start + dx)), at(start.max(start + dx))));
                return;
            }
            let found = timeline::piece_at(&row.lane.borrow(), at(start));
            if let Some(piece) = found {
                row.cursor.set(Some(piece));
                row.canvas.grab_focus();
                view.show_piece(&row, piece, start, y);
            }
        });
        row.canvas.add_controller(drag);
        let keys = gtk::EventControllerKey::new();
        let (me, weak) = (self.me.clone(), Rc::downgrade(row));
        keys.connect_key_pressed(move |_, key, _, _| {
            let (Some(view), Some(row)) = (me.upgrade(), weak.upgrade()) else {
                return glib::Propagation::Proceed;
            };
            let count = row.lane.borrow().pieces.len();
            let at = row.cursor.get();
            let to = match key {
                gdk::Key::Right => Some(at.map_or(0, |i| (i + 1).min(count.saturating_sub(1)))),
                gdk::Key::Left => Some(at.map_or(0, |i| i.saturating_sub(1))),
                gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::space => {
                    let at = at.unwrap_or(0);
                    if at < count {
                        let x = view.range().map_or(0.0, |(from, to)| {
                            let piece = row.lane.borrow().pieces[at].from;
                            timeline::x(piece, from, to, row.canvas.width() as f64)
                        });
                        view.show_piece(&row, at, x.max(0.0), LANE_HEIGHT as f64 / 2.0);
                    }
                    return glib::Propagation::Stop;
                }
                _ => return glib::Propagation::Proceed,
            };
            if count > 0 {
                row.cursor.set(to);
                row.canvas.queue_draw();
                if let Some(i) = to {
                    let words = timeline::piece_words(&row.lane.borrow().pieces[i], zone());
                    row.canvas.set_tooltip_text(Some(&words));
                    row.canvas.set_has_tooltip(true);
                }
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

    /// Looks at a span the owner dragged.
    fn choose(&self, range: Range) {
        if (range.1 - range.0).num_seconds() < 60 {
            return;
        }
        self.dragged.set(Some(range));
        self.mark_span();
        self.load();
    }

    /// One piece exactly, over it, with the way to its agent.
    fn show_piece(&self, row: &LaneRow, piece: usize, x: f64, y: f64) {
        let lane = row.lane.borrow().clone();
        let Some(piece) = lane.pieces.get(piece) else {
            return;
        };
        self.close_piece();
        let content = gtk::Box::new(gtk::Orientation::Vertical, 6);
        content.set_widget_name("sy-timeline-piece");
        let title = words(&["heading"]);
        title.set_text(&timeline::lane_name(&lane));
        title.set_max_width_chars(48);
        content.append(&title);
        let text = words(&[]);
        text.set_widget_name("sy-timeline-piece-words");
        text.set_max_width_chars(48);
        text.set_text(&timeline::piece_words(piece, zone()));
        content.append(&text);
        let there = self.ctx.controller.agent(&lane.session_id).is_some();
        let popover = gtk::Popover::new();
        if there {
            let open = gtk::Button::with_label("Open the agent");
            open.set_widget_name("sy-timeline-open");
            let (me, id) = (self.me.clone(), lane.session_id.clone());
            open.connect_clicked(move |_| {
                if let Some(view) = me.upgrade() {
                    view.close_piece();
                    view.ctx.command(UiCommand::OpenAgent(id.clone(), None));
                }
            });
            content.append(&open);
        }
        popover.set_child(Some(&content));
        popover.set_parent(&row.canvas);
        popover.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
        *self.popover.borrow_mut() = Some(popover.clone());
        popover.popup();
    }

    fn close_piece(&self) {
        if let Some(popover) = self.popover.take() {
            popover.popdown();
            popover.unparent();
        }
    }

    /// An answer as if Core had given it.
    #[cfg(test)]
    pub(crate) fn put(&self, data: Timeline) {
        *self.data.borrow_mut() = Some(Rc::new(data));
        self.draw();
    }

    #[cfg(test)]
    pub(crate) fn piece_popover(&self) -> Option<gtk::Widget> {
        self.popover.borrow().as_ref().and_then(|p| p.child())
    }
}

fn ink(area: &gtk::DrawingArea, alpha: f64, cr: &cairo::Context) {
    let c = area.color();
    cr.set_source_rgba(c.red().into(), c.green().into(), c.blue().into(), alpha);
}

/// The teal of "finished, your turn", as everywhere.
fn turn_colour(cr: &cairo::Context) {
    let teal = gdk::RGBA::parse(TEAL).unwrap_or(gdk::RGBA::BLACK);
    cr.set_source_rgb(teal.red().into(), teal.green().into(), teal.blue().into());
}

/// What each colour of a lane stands for.
fn key() -> gtk::Box {
    let key = wrap_box(12, 4);
    for kind in [
        PieceKind::Waited,
        PieceKind::YourTurn,
        PieceKind::Worked,
        PieceKind::Review,
        PieceKind::Limit,
        PieceKind::Failed,
    ] {
        let item = gtk::Box::new(gtk::Orientation::Horizontal, 5);
        let swatch = gtk::DrawingArea::new();
        swatch.set_content_width(12);
        swatch.set_content_height(if kind == PieceKind::Waited { 14 } else { 9 });
        swatch.set_valign(gtk::Align::Center);
        swatch.set_draw_func(move |area, cr, width, height| {
            piece_colour(area, cr, kind);
            cr.rectangle(0.0, 0.0, width.into(), height.into());
            let _ = cr.fill();
        });
        item.append(&swatch);
        let word = dim_label(timeline::kind_word(kind));
        word.add_css_class("caption");
        item.append(&word);
        key.append(&item);
    }
    key
}

fn piece_colour(area: &gtk::DrawingArea, cr: &cairo::Context, kind: PieceKind) {
    match kind {
        PieceKind::Waited => waiting_colour(cr),
        PieceKind::YourTurn => turn_colour(cr),
        PieceKind::Worked => cr.set_source_rgba(0.33, 0.49, 0.72, 0.65),
        PieceKind::Review => cr.set_source_rgba(0.15, 0.55, 0.30, 0.60),
        PieceKind::Limit => cr.set_source_rgba(0.80, 0.66, 0.10, 0.75),
        PieceKind::Failed => cr.set_source_rgba(0.80, 0.12, 0.16, 0.90),
        PieceKind::Ended => ink(area, 0.35, cr),
        PieceKind::Mixed => ink(area, 0.30, cr),
    }
}

fn waiting_colour(cr: &cairo::Context) {
    let (r, g, b) = orange();
    cr.set_source_rgb(r, g, b);
}

/// Slanted lines: a time that was not recorded, never guessed.
fn hatch(area: &gtk::DrawingArea, cr: &cairo::Context, x: f64, width: f64, height: f64) {
    let _ = cr.save();
    cr.rectangle(x, 0.0, width, height);
    cr.clip();
    ink(area, 0.25, cr);
    cr.set_line_width(1.0);
    let mut at = x - height;
    while at < x + width {
        cr.move_to(at, height);
        cr.line_to(at + height, 0.0);
        at += 6.0;
    }
    let _ = cr.stroke();
    let _ = cr.restore();
}

/// Words drawn with their top left corner at x, y.
fn text(cr: &cairo::Context, words: &str, x: f64, y: f64) {
    cr.set_font_size(11.0);
    cr.move_to(x, y + 10.0);
    let _ = cr.show_text(words);
}

fn draw_lane(
    area: &gtk::DrawingArea,
    cr: &cairo::Context,
    data: &Timeline,
    lane: &Lane,
    chosen: Option<usize>,
    width: f64,
    height: f64,
) {
    let x = |at| timeline::x(at, data.from, data.to, width).clamp(0.0, width);
    let body = height - 8.0;
    ink(area, 0.05, cr);
    cr.rectangle(0.0, 0.0, width, body);
    let _ = cr.fill();
    for gap in &data.gaps {
        hatch(area, cr, x(gap.from), x(gap.to) - x(gap.from), body);
    }
    for (i, piece) in lane.pieces.iter().enumerate() {
        let (left, right) = (x(piece.from), x(piece.to));
        let wide = (right - left).max(1.0);
        // What waited for the owner is the one strong colour, at full height.
        let (top, high) = match piece.kind {
            PieceKind::Waited => (0.0, body),
            PieceKind::Ended => (body / 2.0 - 1.0, 2.0),
            _ => (5.0, body - 10.0),
        };
        piece_colour(area, cr, piece.kind);
        cr.rectangle(left, top, wide, high);
        let _ = cr.fill();
        if piece.kind == PieceKind::Waited && wide >= 46.0 {
            let seconds = (piece.to - piece.from).num_seconds().max(0) as u64;
            cr.set_source_rgb(0.0, 0.0, 0.0);
            text(
                cr,
                &timeline::duration(seconds),
                left + 4.0,
                body / 2.0 - 7.0,
            );
        }
        if chosen == Some(i) {
            ink(area, 1.0, cr);
            cr.set_line_width(2.0);
            cr.rectangle(left + 1.0, 1.0, (wide - 2.0).max(1.0), body - 2.0);
            let _ = cr.stroke();
        }
    }
    for mark in &lane.marks {
        let left = x(mark.at);
        if mark.kind == LaneMarkKind::Subagent {
            ink(area, 0.55, cr);
            let right = mark.end.map_or(left + 2.0, x);
            cr.rectangle(left, body + 3.0, (right - left).max(2.0), 3.0);
        } else {
            match mark.kind {
                LaneMarkKind::ChecksFailed | LaneMarkKind::Circles => {
                    cr.set_source_rgb(0.80, 0.12, 0.16)
                }
                LaneMarkKind::Merged => cr.set_source_rgb(0.18, 0.65, 0.35),
                _ => ink(area, 0.85, cr),
            }
            cr.move_to(left - 3.5, height);
            cr.line_to(left, body + 1.0);
            cr.line_to(left + 3.5, height);
            cr.close_path();
        }
        let _ = cr.fill();
    }
}

fn draw_strip(
    area: &gtk::DrawingArea,
    cr: &cairo::Context,
    data: &Timeline,
    width: f64,
    height: f64,
) {
    let most = data
        .at_once
        .iter()
        .map(|a| a.working + a.waiting)
        .max()
        .unwrap_or(0)
        .max(1);
    let x = |at| timeline::x(at, data.from, data.to, width).clamp(0.0, width);
    let unit = (height - 2.0) / f64::from(most);
    for (i, now) in data.at_once.iter().enumerate() {
        let next = data.at_once.get(i + 1).map_or(data.to, |n| n.at);
        let (left, wide) = (x(now.at), (x(next) - x(now.at)).max(0.0));
        // Waiting stands on the floor, where it is compared at one look.
        // A wait is seen however short the bar would be.
        let waiting = match now.waiting {
            0 => 0.0,
            n => (f64::from(n) * unit).max(3.0),
        };
        waiting_colour(cr);
        cr.rectangle(left, height - waiting, wide, waiting);
        let _ = cr.fill();
        let working = f64::from(now.working) * unit;
        cr.set_source_rgba(0.33, 0.49, 0.72, 0.45);
        cr.rectangle(left, height - waiting - working, wide, working);
        let _ = cr.fill();
    }
    ink(area, 0.6, cr);
    text(cr, &most.to_string(), 2.0, 0.0);
}

fn draw_ruler(area: &gtk::DrawingArea, cr: &cairo::Context, data: &Timeline, width: f64) {
    let long = data.to - data.from;
    let format = if long > chrono::Duration::days(2) {
        "%-d %b"
    } else {
        "%H:%M"
    };
    let parts = (width / 110.0).floor().clamp(1.0, 8.0) as i32;
    ink(area, 0.6, cr);
    for i in 0..=parts {
        let at = data.from + long / parts * i;
        let words = at.with_timezone(&zone()).format(format).to_string();
        let words = if i == parts { "now".to_string() } else { words };
        // A dragged span does not end now.
        let words = match i == parts && (Utc::now() - data.to).num_minutes() > 2 {
            true => at.with_timezone(&zone()).format(format).to_string(),
            false => words,
        };
        cr.set_font_size(11.0);
        let own = cr.text_extents(&words).map_or(40.0, |e| e.width());
        let left = (width / f64::from(parts) * f64::from(i) - own / 2.0)
            .min(width - own)
            .max(0.0);
        text(cr, &words, left, 2.0);
    }
}
