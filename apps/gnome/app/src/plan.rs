//! The plan screen: every agent's goals and steps on one page. Rows are kept by their ids and only
//! what differs is changed, so that the scroll place, the open goals and the keyboard stay. It only
//! shows; a click does what its button says. Every text from an agent is plain text.

mod by_agent;
use by_agent::ByAgent;

use crate::answering::Answering;
use crate::ctx::{Ctx, UiCommand};
use crate::util::*;
use adw::prelude::*;
use app_core::panel::Panel;
use app_core::plan::{self, Opens, Read};
use app_core::pulls::ASKS_SOMETHING;
use app_core::questions::{terminal_steps, Typing};
use app_core::state::AppState;
use app_core::tell::NOT_OPEN;
use app_core::viewmodel::agent_title;
use chrono::{DateTime, FixedOffset, Local};
use gtk::{gdk, glib, pango};
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};
use std::time::Instant;
use switchyard_proto::{
    method, Plan, PlanEdit, PlanGoal, PlanGroup, PlanSource, PlanState, PlanStep, PlanWait,
    PlanWaitKind, SessionState, Step, StepSource,
};

/// Under this width the two columns are one, with what waits for the owner first.
const NARROW: f64 = 820.0;
const DRAG: &str = "sy-goal:";
/// Why a plan is not asked for: the owner's own unsent words would go along.
const LINE_WAITS: &str = "There is a line in its terminal. Nothing was sent.";

type Now = DateTime<FixedOffset>;

/// What an item of a menu does.
#[derive(Clone)]
enum Act {
    Ask(String),
    AddGroup,
    AddGoal(String),
    Rename(String, String),
    Edit(Vec<PlanEdit>),
}

/// Rows by id, in a box. What is still wanted keeps its widgets.
struct Keyed<T>(RefCell<HashMap<String, T>>);

impl<T> Default for Keyed<T> {
    fn default() -> Self {
        Keyed(RefCell::default())
    }
}

impl<T: Clone + AsRef<gtk::Box>> Keyed<T> {
    fn sync<D>(
        &self,
        parent: &gtk::Box,
        wanted: Vec<(String, D)>,
        make: impl Fn(&D) -> T,
        update: impl Fn(&T, &D),
    ) {
        // Taken out: nothing is borrowed while GTK is called.
        let mut old = self.0.take();
        let mut new = HashMap::with_capacity(wanted.len());
        let mut rows = Vec::with_capacity(wanted.len());
        for (mut id, data) in wanted {
            while new.contains_key(&id) {
                id.push('+');
            }
            let row = old.remove(&id).unwrap_or_else(|| make(&data));
            new.insert(id, row.clone());
            rows.push((row, data));
        }
        for row in old.values() {
            parent.remove(row.as_ref());
        }
        let mut before: Option<gtk::Widget> = None;
        for (row, data) in &rows {
            let widget = row.as_ref();
            if widget.parent().is_none() {
                parent.insert_child_after(widget, before.as_ref());
            } else if widget.prev_sibling() != before {
                parent.reorder_child_after(widget, before.as_ref());
            }
            update(row, data);
            before = Some(widget.clone().upcast());
        }
        self.0.replace(new);
    }

    fn get(&self, id: &str) -> Option<T> {
        self.0.borrow().get(id).cloned()
    }
}

/// A row: its box, and the widgets that are changed later.
struct Row<W> {
    root: gtk::Box,
    of: W,
    signature: Cell<u64>,
}

struct Kept<W>(Rc<Row<W>>);

impl<W> Clone for Kept<W> {
    fn clone(&self) -> Self {
        Kept(self.0.clone())
    }
}

impl<W> AsRef<gtk::Box> for Kept<W> {
    fn as_ref(&self) -> &gtk::Box {
        &self.0.root
    }
}

impl<W> std::ops::Deref for Kept<W> {
    type Target = Row<W>;
    fn deref(&self) -> &Row<W> {
        &self.0
    }
}

fn kept<W>(root: gtk::Box, of: W) -> Kept<W> {
    Kept(Rc::new(Row {
        root,
        of,
        signature: Cell::new(0),
    }))
}

impl<W> Row<W> {
    /// Whether what the row shows is new, which it then remembers.
    fn differs(&self, value: &impl std::fmt::Debug) -> bool {
        let signature = crate::ctx::signature(value);
        self.signature.replace(signature) != signature
    }
}

struct StepRow {
    open: gtk::Button,
    texts: gtk::Box,
    dot: gtk::Box,
    title: gtk::Label,
    detail: gtk::Label,
    source: gtk::Label,
    action: gtk::Button,
    now: Rc<RefCell<(String, PlanStep)>>,
}

struct GoalRow {
    toggle: gtk::Button,
    title: gtk::Label,
    badge: gtk::Label,
    wrong: gtk::Label,
    menu: gtk::MenuButton,
    stated: gtk::Label,
    ask: gtk::Button,
    ask_whom: Rc<RefCell<String>>,
    /// "4 done": the done steps of a goal in work, folded to one row.
    earlier: gtk::Button,
    steps_box: gtk::Box,
    steps: Keyed<Kept<StepRow>>,
    id: Rc<RefCell<String>>,
}

struct GroupRow {
    title: gtk::Label,
    badge: gtk::Label,
    id: Rc<RefCell<String>>,
    goals_box: gtk::Box,
    goals: Keyed<Kept<GoalRow>>,
}

struct LineRow {
    title: gtk::Label,
    detail: gtk::Label,
    button: gtk::Button,
}

/// What every row needs to draw itself.
struct Draw<'a> {
    state: &'a AppState,
    plan: &'a Read,
    now: Now,
    asking: HashSet<String>,
}

impl Draw<'_> {
    fn name(&self, session: &str) -> Option<String> {
        self.state
            .agents
            .get(session)
            .map(|s| agent_title(s, self.state))
    }
}

type Told = Box<dyn Fn(&str)>;

pub struct PlanView {
    pub root: adw::BreakpointBin,
    by_agent: ByAgent,
    told: RefCell<Option<Told>>,
    scroll: gtk::ScrolledWindow,
    #[cfg(test)]
    page: gtk::Box,
    waiting: gtk::Label,
    body: gtk::Box,
    totals: gtk::Label,
    tiles: [(gtk::Button, gtk::Label); 5],
    stale: gtk::Button,
    /// Where a count led last, by its word.
    led: RefCell<HashMap<&'static str, (String, String)>>,
    /// The screen is left by a notification while the window was behind: not the owner's look.
    keep_unseen: Cell<bool>,
    marks: Cell<u64>,
    marked: RefCell<HashMap<String, u64>>,
    since: gtk::Box,
    since_words: gtk::Label,
    since_button: gtk::Button,
    seen: gtk::Button,
    changes: gtk::Box,
    change_rows: Keyed<Kept<LineRow>>,
    notes: gtk::Label,
    columns: gtk::Box,
    main: gtk::Box,
    side: gtk::Box,
    groups_box: gtk::Box,
    groups: Keyed<Kept<GroupRow>>,
    waits: gtk::Box,
    waits_count: gtk::Label,
    waits_box: gtk::Box,
    wait_rows: Keyed<Kept<LineRow>>,
    sources: gtk::Box,
    finished: gtk::Button,
    hidden: gtk::Button,
    narrow: Cell<bool>,
    /// What the owner opened or closed by hand, by goal.
    opened: RefCell<HashMap<String, bool>>,
    show_finished: Cell<bool>,
    show_hidden: Cell<bool>,
    show_changes: Cell<bool>,
    /// Goals whose folded done steps are open.
    earlier: RefCell<HashSet<String>>,
    /// Agents being asked for their plan, from the click until the typing has ended.
    asked: RefCell<HashSet<String>>,
    shown: Cell<bool>,
    drawn: Cell<u64>,
    #[cfg(test)]
    dialog: RefCell<Option<(adw::AlertDialog, gtk::Entry)>>,
    ctx: Rc<Ctx>,
    answering: Rc<Answering>,
    me: Weak<PlanView>,
}

fn column(spacing: i32) -> gtk::Box {
    gtk::Box::new(gtk::Orientation::Vertical, spacing)
}

fn line(spacing: i32) -> gtk::Box {
    gtk::Box::new(gtk::Orientation::Horizontal, spacing)
}

fn name_for_readers(widget: &impl IsA<gtk::Accessible>, name: &str) {
    widget.update_property(&[gtk::accessible::Property::Label(name)]);
}

/// The pull request that the panel of this agent holds.
fn held_pull(state: &AppState, id: &str) -> Option<String> {
    if !state.has(switchyard_proto::CAPABILITY_PULLS) {
        return None;
    }
    let read = state.pulls.get(id).and_then(|view| view.pull.as_ref());
    read.map(|pull| pull.url.clone())
        .or_else(|| state.agents.get(id)?.pr_url.clone())
}

/// A button beside text, in a box of its own: GTK adds the baselines of neighbours to a height
/// only when it is asked for a width, and then says the two do not agree.
fn apart(button: &impl IsA<gtk::Widget>) -> gtk::Box {
    let holder = column(0);
    holder.set_valign(gtk::Align::Center);
    holder.append(button);
    holder
}

/// A label that wraps and never makes the page wide.
fn words(css: &[&str]) -> gtk::Label {
    let label = gtk::Label::new(None);
    label.set_xalign(0.0);
    label.set_wrap(true);
    label.set_wrap_mode(pango::WrapMode::WordChar);
    label.set_width_chars(8);
    label.set_max_width_chars(48);
    for class in css {
        label.add_css_class(class);
    }
    label
}

fn flat(text: &str, name: &str) -> gtk::Button {
    let button = gtk::Button::with_label(text);
    button.add_css_class("flat");
    button.set_widget_name(name);
    button
}

fn margins(widget: &impl IsA<gtk::Widget>, side: i32, top: i32) {
    widget.set_margin_start(side);
    widget.set_margin_end(side);
    widget.set_margin_top(top);
    widget.set_margin_bottom(top);
}

/// The button of the menu of a group or goal. The menu is made when it is opened: a long plan has
/// thousands of possible items.
fn menu_button(view: &Weak<PlanView>, id: &Rc<RefCell<String>>, group: bool) -> gtk::MenuButton {
    let button = gtk::MenuButton::new();
    button.set_icon_name("view-more-symbolic");
    button.add_css_class("flat");
    button.set_tooltip_text(Some("What can be done with it"));
    let (view, id) = (view.clone(), id.clone());
    button.set_create_popup_func(move |button| {
        let id = id.borrow().clone();
        let items = view.upgrade().map(|view| view.items(&id, group));
        button.set_popover(Some(&popover(&view, items.unwrap_or_default())));
    });
    button
}

fn popover(view: &Weak<PlanView>, items: Vec<(String, Act)>) -> gtk::Popover {
    let popover = gtk::Popover::new();
    fill(&popover, view, items);
    popover
}

fn fill(popover: &gtk::Popover, view: &Weak<PlanView>, items: Vec<(String, Act)>) {
    let list = column(0);
    for (text, act) in items {
        let button = gtk::Button::new();
        button.add_css_class("flat");
        let label = words(&[]);
        label.set_text(&text);
        button.set_child(Some(&label));
        let (view, popover) = (view.clone(), popover.downgrade());
        button.connect_clicked(move |_| {
            if let Some(popover) = popover.upgrade() {
                popover.popdown();
            }
            if let Some(view) = view.upgrade() {
                view.act(act.clone());
            }
        });
        list.append(&button);
    }
    let scroll = scrolled(&list);
    scroll.set_propagate_natural_height(true);
    scroll.set_propagate_natural_width(true);
    scroll.set_max_content_height(360);
    popover.set_child(Some(&scroll));
}

impl PlanView {
    pub fn new(ctx: Rc<Ctx>, answering: Rc<Answering>) -> Rc<PlanView> {
        let page = column(12);
        margins(&page, 12, 12);
        let waiting = words(&["dim-label"]);
        waiting.set_text("Reading the plan\u{2026}");
        page.append(&waiting);
        let body = column(12);
        body.set_visible(false);
        page.append(&body);

        let head = column(2);
        let heading = words(&["title-2"]);
        heading.set_text("Everything that is ordered");
        head.append(&heading);
        let totals = words(&["dim-label", "caption"]);
        head.append(&totals);
        body.append(&head);

        let tile_row = wrap_box(8, 8);
        let tiles = ["done", "running", "waiting", "failed", "to come"].map(|word| {
            let inside = column(0);
            let tile = gtk::Button::new();
            tile.set_widget_name(&format!("sy-plan-count:{word}"));
            tile.set_child(Some(&inside));
            tile.add_css_class("card");
            tile.add_css_class("sy-plan-tile");
            tile.set_size_request(100, -1);
            let number = gtk::Label::new(None);
            number.set_xalign(0.0);
            number.add_css_class("title-1");
            number.add_css_class("numeric");
            number.set_margin_start(10);
            number.set_margin_top(6);
            inside.append(&number);
            let name = dim_label(word);
            name.set_margin_start(10);
            name.set_margin_bottom(6);
            inside.append(&name);
            if word != "to come" {
                number.add_css_class(&format!("sy-plan-count-{word}"));
            }
            tile_row.append(&tile);
            (tile, number)
        });
        body.append(&tile_row);
        let stale = flat("", "sy-plan-stale");
        stale.set_halign(gtk::Align::Start);
        body.append(&stale);

        let since = column(4);
        since.add_css_class("card");
        let since_line = wrap_box(8, 4);
        margins(&since_line, 8, 6);
        let since_button = flat("", "sy-plan-since");
        let since_words = words(&[]);
        since_button.set_child(Some(&since_words));
        since_line.append(&since_button);
        let seen = flat("Mark as seen", "sy-plan-seen");
        since_line.append(&seen);
        since.append(&since_line);
        let changes = column(0);
        margins(&changes, 8, 0);
        changes.set_visible(false);
        since.append(&changes);
        body.append(&since);

        let notes = words(&["dim-label", "caption"]);
        body.append(&notes);

        let columns = line(16);
        let main = column(12);
        main.set_hexpand(true);
        let groups_box = column(16);
        main.append(&groups_box);
        let under = wrap_box(8, 4);
        let new_group = flat("New group\u{2026}", "sy-plan-new-group");
        under.append(&new_group);
        let finished = flat("Show finished", "sy-plan-finished");
        under.append(&finished);
        let hidden = flat("Show hidden", "sy-plan-hidden");
        under.append(&hidden);
        main.append(&under);
        columns.append(&main);

        let side = column(12);
        let waits = column(6);
        waits.set_widget_name("sy-plan-waits");
        let waits_head = line(8);
        let waits_title = words(&["heading", "sy-plan-yours"]);
        waits_title.set_text("Waits for you");
        waits_title.set_hexpand(true);
        waits_head.append(&waits_title);
        let waits_count = chip("", "sy-plan-yours");
        waits_head.append(&waits_count);
        waits.append(&waits_head);
        let waits_box = column(0);
        waits_box.add_css_class("card");
        waits.append(&waits_box);
        side.append(&waits);
        let sources = column(6);
        side.append(&sources);
        columns.append(&side);
        body.append(&columns);

        let scroll = scrolled(&clamped(&page, 1200));
        scroll.set_vexpand(true);
        // The whole plan: its two columns go by its own width, right of the list of agents.
        let whole = adw::BreakpointBin::new();
        whole.set_size_request(280, 200);
        whole.set_child(Some(&scroll));
        let by_agent = ByAgent::new(&whole);
        let root = by_agent.root.clone();

        let view = Rc::new_cyclic(|me| PlanView {
            root,
            by_agent,
            told: RefCell::default(),
            scroll,
            #[cfg(test)]
            page,
            waiting,
            body,
            totals,
            tiles,
            stale,
            led: RefCell::default(),
            keep_unseen: Cell::new(false),
            marks: Cell::new(0),
            marked: RefCell::default(),
            since,
            since_words,
            since_button,
            seen,
            changes,
            change_rows: Keyed::default(),
            notes,
            columns,
            main,
            side,
            groups_box,
            groups: Keyed::default(),
            waits,
            waits_count,
            waits_box,
            wait_rows: Keyed::default(),
            sources,
            finished,
            hidden,
            narrow: Cell::new(false),
            opened: RefCell::default(),
            show_finished: Cell::new(false),
            show_hidden: Cell::new(false),
            show_changes: Cell::new(false),
            earlier: RefCell::default(),
            asked: RefCell::default(),
            shown: Cell::new(false),
            drawn: Cell::new(0),
            #[cfg(test)]
            dialog: RefCell::default(),
            ctx,
            answering,
            me: me.clone(),
        });
        view.arrange();

        let narrow = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
            adw::BreakpointConditionLengthType::MaxWidth,
            NARROW,
            adw::LengthUnit::Sp,
        ));
        for (apply, on) in [(true, true), (false, false)] {
            let weak = view.me.clone();
            let set = move |_: &adw::Breakpoint| {
                if let Some(view) = weak.upgrade() {
                    view.narrow.set(on);
                    view.arrange();
                    view.redraw();
                }
            };
            if apply {
                narrow.connect_apply(set);
            } else {
                narrow.connect_unapply(set);
            }
        }
        whole.add_breakpoint(narrow);
        view.connect_by_agent();

        let weak = view.me.clone();
        view.since_button.connect_clicked(move |_| {
            if let Some(view) = weak.upgrade() {
                view.show_changes.set(!view.show_changes.get());
                view.redraw();
            }
        });
        let states = [
            ("done", Some(PlanState::Done)),
            ("running", Some(PlanState::Running)),
            ("waiting", Some(PlanState::Waiting)),
            ("failed", Some(PlanState::Failed)),
            ("to come", Some(PlanState::Todo)),
            ("stale", None),
        ];
        let buttons = view.tiles.iter().map(|t| &t.0).chain([&view.stale]);
        for (button, (word, state)) in buttons.zip(states) {
            let weak = view.me.clone();
            button.connect_clicked(move |_| {
                if let Some(view) = weak.upgrade() {
                    view.lead(word, state);
                }
            });
        }
        let ctx = view.ctx.clone();
        view.seen
            .connect_clicked(move |_| ctx.controller.mark_plan_seen());
        let weak = view.me.clone();
        new_group.connect_clicked(move |_| {
            if let Some(view) = weak.upgrade() {
                view.act(Act::AddGroup);
            }
        });
        for (button, of_finished) in [(&view.finished, true), (&view.hidden, false)] {
            let weak = view.me.clone();
            button.connect_clicked(move |_| {
                if let Some(view) = weak.upgrade() {
                    let flag = if of_finished {
                        &view.show_finished
                    } else {
                        &view.show_hidden
                    };
                    flag.set(!flag.get());
                    view.redraw();
                }
            });
        }
        // While it is on screen it is read again: that keeps Core reading the subagents.
        let weak = view.me.clone();
        glib::timeout_add_seconds_local(10, move || match weak.upgrade() {
            Some(view) => {
                if view.shown.get() {
                    view.ctx.controller.load_plan();
                } else {
                    view.ctx.controller.plan_tick(Instant::now());
                }
                glib::ControlFlow::Continue
            }
            None => glib::ControlFlow::Break,
        });
        view
    }

    /// Whether the screen is what the owner sees.
    pub fn set_shown(&self, shown: bool) {
        if self.shown.replace(shown) == shown {
            return;
        }
        if !shown {
            self.forget_answer();
        }
        if shown {
            self.keep_unseen.set(false);
            self.open_by_agent();
            // Said again once the screen is drawn.
            self.ctx.controller.plan_whole_shown(None);
            self.ctx.controller.plan_show();
        } else if self.keep_unseen.replace(false) {
            self.ctx.controller.plan_close();
        } else {
            self.ctx.controller.plan_hide();
        }
    }

    /// A notification was clicked. When the window was not in front, the owner did not leave the
    /// plan: what changed there meanwhile is not seen.
    pub fn leaving_by_notice(&self, in_front: bool) {
        if self.shown.get() && !in_front {
            self.keep_unseen.set(true);
        }
    }

    /// The next step of a count: its goal opened, scrolled there and marked.
    fn lead(&self, word: &'static str, state: Option<PlanState>) {
        let Some(plan) = self.ctx.controller.snapshot().plan else {
            return;
        };
        let after = self.led.borrow().get(word).cloned();
        let next = match state {
            Some(state) => plan::next_step(&plan, state, after.as_ref()),
            None => plan::next_stale(&plan, after.as_ref()),
        };
        if let Some((goal, step)) = next {
            self.led
                .borrow_mut()
                .insert(word, (goal.clone(), step.clone()));
            self.reveal(&goal, &step);
        }
    }

    fn open_url(&self, url: &str) {
        #[cfg(test)]
        self.ctx.commanded.borrow_mut().push(format!("url {url}"));
        #[cfg(not(test))]
        open_uri(url);
    }

    #[cfg(test)]
    pub(crate) fn content(&self) -> gtk::Widget {
        self.page.clone().upcast()
    }

    /// Two columns, or one with what waits for the owner first.
    fn arrange(&self) {
        let narrow = self.narrow.get();
        self.columns.set_orientation(if narrow {
            gtk::Orientation::Vertical
        } else {
            gtk::Orientation::Horizontal
        });
        if narrow {
            self.columns
                .reorder_child_after(&self.side, None::<&gtk::Widget>);
            self.side.set_size_request(-1, -1);
            // The legend of the sources is the least of it.
            self.sources.set_visible(false);
        } else {
            self.columns
                .reorder_child_after(&self.side, Some(&self.main));
            self.side.set_size_request(280, -1);
            self.sources.set_visible(true);
        }
    }

    fn redraw(&self) {
        self.drawn.set(0);
        let state = self.ctx.controller.snapshot();
        self.refresh(&state);
    }

    pub fn refresh(&self, state: &AppState) {
        self.draw_by_agent(state);
        // What is not on the screen is drawn when it is.
        if state.plan.is_some() && self.pick_shown() != by_agent::WHOLE {
            return;
        }
        let Some(plan) = state.plan.as_deref() else {
            let why = state.plan_error.as_deref();
            self.waiting
                .set_text(why.unwrap_or("Reading the plan\u{2026}"));
            self.waiting.set_visible(true);
            self.body.set_visible(false);
            self.drawn.set(0);
            return;
        };
        let now = Local::now().fixed_offset();
        let asking: HashSet<String> = app_core::questions::screen::open_questions(state)
            .iter()
            .map(|q| q.session_id.clone())
            .collect();
        // Agents change all the time; only what the page shows of them counts.
        let mut agents: Vec<_> = plan
            .groups
            .iter()
            .flat_map(|g| &g.goals)
            .flat_map(|g| &g.session_ids)
            .map(|id| {
                let agent = state.agents.get(id);
                (
                    id,
                    agent.map(|s| (agent_title(s, state), s.state)),
                    asking.contains(id),
                )
            })
            .collect();
        agents.dedup_by(|a, b| a.0 == b.0);
        let drawn =
            crate::ctx::signature(&(plan.number, &state.plan_error, now.timestamp() / 60, agents));
        if self.drawn.replace(drawn) == drawn {
            return;
        }
        let draw = Draw {
            state,
            plan,
            now,
            asking,
        };
        self.waiting.set_visible(false);
        self.body.set_visible(true);
        self.totals.set_text(&plan::totals(plan));
        for ((tile, number), (word, n)) in self.tiles.iter().zip(plan::tiles(plan)) {
            number.set_text(&n.to_string());
            tile.set_sensitive(n > 0);
            name_for_readers(tile, &format!("{n} {word}. Go to the next one"));
        }
        let stale = plan::stale_words(plan.counts.stale);
        self.stale.set_visible(stale.is_some());
        if let Some(words) = stale {
            self.stale.set_label(&words);
            name_for_readers(&self.stale, &format!("{words}. Go to the next one"));
        }
        self.draw_changes(&draw);
        // What could not be read again may hold changes that are not on the screen.
        self.seen.set_sensitive(state.plan_error.is_none());
        // A plan that could not be read again leaves the last one, and says so.
        let notes: Vec<String> = state
            .plan_error
            .iter()
            .chain(&plan.notes)
            .map(|n| plan::plain(n, 300))
            .collect();
        self.notes.set_visible(!notes.is_empty());
        self.notes.set_text(&notes.join("\n"));
        self.draw_waits(&draw);
        self.draw_sources(plan);
        self.draw_groups(&draw);
    }

    fn draw_changes(&self, draw: &Draw) {
        let line = draw.plan.since_line(draw.now);
        self.since.set_visible(line.is_some());
        self.since_words.set_text(&line.unwrap_or_default());
        let open = self.show_changes.get() && !draw.plan.changes.is_empty();
        self.changes.set_visible(open);
        let wanted = if open {
            draw.plan
                .changes
                .iter()
                .enumerate()
                .map(|(at, c)| (format!("{}\u{1}{}\u{1}{}", c.goal, c.step, c.at), (at, c)))
                .collect()
        } else {
            vec![]
        };
        self.change_rows.sync(
            &self.changes,
            wanted,
            |(_, change)| {
                let (goal, step) = (change.goal.clone(), change.step.clone());
                let view = self.me.clone();
                let row = line_row("sy-plan-change", "Show");
                row.of.button.connect_clicked(move |_| {
                    if let Some(view) = view.upgrade() {
                        view.reveal(&goal, &step);
                    }
                });
                row
            },
            |row, (at, change)| {
                let title = plan::plain(&change.title, 120);
                let there = plan::has_step(draw.plan, &change.goal, &change.step);
                row.of.button.set_visible(there);
                name_for_readers(&row.of.button, &format!("Show: {title}"));
                row.of.title.set_text(&title);
                row.of
                    .detail
                    .set_text(&draw.plan.change_detail(*at, draw.now));
            },
        );
    }

    fn draw_waits(&self, draw: &Draw) {
        let waits = &draw.plan.waits;
        self.waits.set_visible(!waits.is_empty());
        self.waits_count.set_text(&waits.len().to_string());
        let wanted = waits
            .iter()
            .enumerate()
            .map(|(at, w)| {
                let word = draw.plan.wait_word(at);
                let id = format!(
                    "{word:?}\u{1}{:?}\u{1}{}\u{1}{:?}\u{1}{:?}\u{1}{:?}\u{1}{:?}",
                    w.kind, w.session_id, w.goal, w.step, w.question_id, w.url
                );
                (id, (word, w))
            })
            .collect();
        self.wait_rows.sync(
            &self.waits_box,
            wanted,
            |(word, wait)| self.wait_row(*word, wait),
            |row, (word, wait)| {
                let title = plan::plain(&wait.title, 120);
                let agent = draw.state.agents.contains_key(&wait.session_id);
                let leads = match (wait.kind, &wait.goal, &wait.step) {
                    // Of a kind unknown here only the agent is sure.
                    _ if word.is_some() => agent,
                    (PlanWaitKind::Step, Some(goal), Some(step)) => {
                        plan::has_step(draw.plan, goal, step)
                    }
                    (PlanWaitKind::Pull, ..) => agent || wait.url.is_some(),
                    _ => agent,
                };
                row.of.button.set_visible(leads);
                let what = row.of.button.label().unwrap_or_default();
                name_for_readers(&row.of.button, &format!("{what}: {title}"));
                row.of.title.set_text(&title);
                let whom = wait
                    .text
                    .clone()
                    .or_else(|| draw.name(&wait.session_id))
                    .unwrap_or_default();
                let kind = word.map(|w| format!("{w} \u{b7} ")).unwrap_or_default();
                row.of.detail.set_text(&format!(
                    "{kind}{} \u{b7} {}",
                    plan::plain(&whom, 160),
                    plan::ago(wait.since, draw.now)
                ));
            },
        );
    }

    fn wait_row(&self, word: Option<&str>, wait: &PlanWait) -> Kept<LineRow> {
        let wait = wait.clone();
        let unknown = word.is_some();
        let kind = match wait.kind {
            _ if unknown => ("other", "Open"),
            PlanWaitKind::Question => ("question", "Answer"),
            PlanWaitKind::Step => ("step", "Show"),
            PlanWaitKind::Pull => ("pull", "Open"),
        };
        let row = line_row(
            &format!("sy-plan-wait:{}:{}", kind.0, wait.session_id),
            kind.1,
        );
        let view = self.me.clone();
        row.of.button.connect_clicked(move |_| {
            let Some(view) = view.upgrade() else { return };
            let session = wait.session_id.clone();
            match (wait.kind, &wait.goal, &wait.step) {
                _ if unknown => view.ctx.command(UiCommand::OpenAgent(session, None)),
                (PlanWaitKind::Question, ..) => view.ctx.command(UiCommand::AskAgent(session)),
                (PlanWaitKind::Step, Some(goal), Some(step)) => view.reveal(goal, step),
                (PlanWaitKind::Step, ..) => view.ctx.command(UiCommand::OpenAgent(session, None)),
                (PlanWaitKind::Pull, ..) => view.follow_pull(session, wait.url.as_deref()),
            }
        });
        row
    }

    /// The pull request in the agent's panel when it is the one asked for, else its address.
    fn follow_pull(&self, session: String, url: Option<&str>) {
        let held = held_pull(&self.ctx.controller.snapshot(), &session);
        let same = match (url, &held) {
            (Some(url), Some(held)) => plan::same_pull(url, held),
            (None, held) => held.is_some(),
            _ => false,
        };
        match url {
            Some(url) if !same => self.open_url(url),
            _ => self
                .ctx
                .command(UiCommand::OpenAgent(session, Some(Panel::PullRequest))),
        }
    }

    /// Where the steps come from: the legend of the source words.
    fn draw_sources(&self, plan: &Read) {
        clear_box(&self.sources);
        let title = words(&["heading", "dim-label"]);
        title.set_text("Where a step comes from");
        self.sources.append(&title);
        let card = column(4);
        card.add_css_class("card");
        card.add_css_class("sy-plan-legend");
        for (word, n) in plan.source_counts() {
            let row = line(8);
            margins(&row, 10, 2);
            let name = words(&["caption"]);
            name.set_text(word);
            name.set_hexpand(true);
            row.append(&name);
            row.append(&dim_label(&n.to_string()));
            card.append(&row);
        }
        self.sources.append(&card);
    }

    fn goal_open(&self, goal: &PlanGoal) -> bool {
        let by_hand = self.opened.borrow().get(&goal.id).copied();
        by_hand.unwrap_or(!goal.folded || self.show_finished.get())
    }

    fn draw_groups(&self, draw: &Draw) {
        let show_hidden = self.show_hidden.get();
        let goals = || draw.plan.groups.iter().flat_map(|g| &g.goals);
        self.finished.set_visible(goals().any(|g| g.folded));
        self.finished.set_label(if self.show_finished.get() {
            "Fold finished"
        } else {
            "Show finished"
        });
        self.hidden.set_visible(goals().any(|g| g.hidden));
        self.hidden.set_label(if show_hidden {
            "Leave hidden out"
        } else {
            "Show hidden"
        });
        // A group whose goals are all finished comes after those with work.
        let wanted = plan::ordered_groups(draw.plan)
            .into_iter()
            .map(|g| (g.id.clone(), g))
            .collect();
        self.groups.sync(
            &self.groups_box,
            wanted,
            |group| self.group_row(group),
            |row, group| self.update_group(row, group, draw),
        );
    }

    fn group_row(&self, group: &&PlanGroup) -> Kept<GroupRow> {
        let root = column(6);
        root.set_widget_name(&format!("sy-plan-group:{}", group.id));
        let head = line(8);
        let title = words(&["heading", "dim-label"]);
        title.set_hexpand(true);
        head.append(&title);
        let badge = chip("", "dim-label");
        badge.set_valign(gtk::Align::Start);
        head.append(&badge);
        let id = Rc::new(RefCell::new(group.id.clone()));
        let menu = menu_button(&self.me, &id, true);
        menu.set_widget_name(&format!("sy-plan-menu:{}", group.id));
        head.append(&apart(&menu));
        root.append(&head);
        let goals_box = column(8);
        root.append(&goals_box);
        self.drop_target(&head, id.clone(), true);
        kept(
            root,
            GroupRow {
                title,
                badge,
                id,
                goals_box,
                goals: Keyed::default(),
            },
        )
    }

    fn update_group(&self, row: &Kept<GroupRow>, group: &PlanGroup, draw: &Draw) {
        let of = &row.of;
        *of.id.borrow_mut() = group.id.clone();
        of.title.set_text(&plan::plain(&group.title, 120));
        of.badge.set_text(&plan::group_badge(group));
        let show_hidden = self.show_hidden.get();
        let wanted = plan::ordered_goals(group)
            .into_iter()
            .filter(|g| show_hidden || !g.hidden)
            .map(|g| (g.id.clone(), g))
            .collect();
        of.goals.sync(
            &of.goals_box,
            wanted,
            |goal| self.goal_row(goal),
            |row, goal| self.update_goal(row, goal, draw),
        );
    }

    fn goal_row(&self, goal: &&PlanGoal) -> Kept<GoalRow> {
        let root = column(0);
        root.add_css_class("card");
        root.set_widget_name(&format!("sy-plan-goal:{}", goal.id));
        let head = line(4);
        margins(&head, 4, 4);
        let toggle = flat("", &format!("sy-plan-toggle:{}", goal.id));
        toggle.set_hexpand(true);
        let inside = line(8);
        let title = words(&["heading"]);
        title.set_hexpand(true);
        let texts = column(2);
        texts.set_hexpand(true);
        texts.append(&title);
        let wrong = words(&["caption", "sy-plan-yours"]);
        texts.append(&wrong);
        inside.append(&texts);
        let badge = chip("", "dim-label");
        badge.set_valign(gtk::Align::Center);
        inside.append(&badge);
        toggle.set_child(Some(&inside));
        head.append(&toggle);
        let id = Rc::new(RefCell::new(goal.id.clone()));
        let menu = menu_button(&self.me, &id, false);
        menu.set_widget_name(&format!("sy-plan-menu:{}", goal.id));
        head.append(&apart(&menu));
        root.append(&head);
        let under = wrap_box(8, 4);
        under.set_margin_start(14);
        under.set_margin_end(10);
        let stated = words(&["dim-label", "caption"]);
        under.append(&stated);
        let ask = flat("Ask for its plan", "sy-plan-ask");
        under.append(&ask);
        root.append(&under);
        let earlier = flat("", &format!("sy-plan-done:{}", goal.id));
        earlier.add_css_class("sy-plan-earlier");
        earlier.set_halign(gtk::Align::Start);
        earlier.set_margin_start(4);
        root.append(&earlier);
        let steps_box = column(0);
        steps_box.set_margin_bottom(4);
        root.append(&steps_box);

        let ask_whom: Rc<RefCell<String>> = Rc::default();
        let (view, whom) = (self.me.clone(), ask_whom.clone());
        ask.connect_clicked(move |_| {
            let session = whom.borrow().clone();
            if let Some(view) = view.upgrade() {
                view.act(Act::Ask(session));
            }
        });
        let (view, this) = (self.me.clone(), id.clone());
        toggle.connect_clicked(move |_| {
            let Some(view) = view.upgrade() else { return };
            let goal = this.borrow().clone();
            let open = view
                .state_goal(&goal)
                .is_some_and(|goal| view.goal_open(&goal));
            view.opened.borrow_mut().insert(goal, !open);
            view.redraw();
        });
        let (view, this) = (self.me.clone(), id.clone());
        earlier.connect_clicked(move |_| {
            let Some(view) = view.upgrade() else { return };
            let goal = this.borrow().clone();
            let was = view.earlier.borrow_mut().remove(&goal);
            if !was {
                view.earlier.borrow_mut().insert(goal);
            }
            view.redraw();
        });
        let drag = gtk::DragSource::new();
        drag.set_actions(gdk::DragAction::COPY);
        let this = id.clone();
        drag.connect_prepare(move |_, _, _| {
            let id = format!("{DRAG}{}", this.borrow());
            Some(gdk::ContentProvider::for_value(&id.to_value()))
        });
        toggle.add_controller(drag);
        self.drop_target(&root, id.clone(), false);

        kept(
            root,
            GoalRow {
                toggle,
                title,
                badge,
                wrong,
                menu,
                stated,
                ask,
                ask_whom,
                earlier,
                steps_box,
                steps: Keyed::default(),
                id,
            },
        )
    }

    fn state_goal(&self, id: &str) -> Option<PlanGoal> {
        let state = self.ctx.controller.snapshot();
        let plan = state.plan?;
        let found = plan
            .groups
            .iter()
            .flat_map(|g| &g.goals)
            .find(|g| g.id == id);
        found.cloned()
    }

    fn drop_target(&self, widget: &gtk::Box, id: Rc<RefCell<String>>, group: bool) {
        let target = gtk::DropTarget::new(glib::Type::STRING, gdk::DragAction::COPY);
        let view = self.me.clone();
        target.connect_drop(move |_, value, _, _| {
            let dragged = value.get::<String>().ok();
            let dragged = dragged.as_deref().and_then(|d| d.strip_prefix(DRAG));
            let (Some(view), Some(dragged)) = (view.upgrade(), dragged) else {
                return false;
            };
            let Some(plan) = view.ctx.controller.snapshot().plan else {
                return false;
            };
            let target = id.borrow().clone();
            let edits = if group {
                plan::drop_on_group(&plan, dragged, &target)
            } else {
                plan::drop_on_goal(&plan, dragged, &target)
            };
            let takes = !edits.is_empty();
            view.act(Act::Edit(edits));
            takes
        });
        widget.add_controller(target);
    }

    fn update_goal(&self, row: &Kept<GoalRow>, goal: &PlanGoal, draw: &Draw) {
        let of = &row.of;
        *of.id.borrow_mut() = goal.id.clone();
        of.title.set_text(&plan::plain(&goal.title, 200));
        of.badge.set_text(&plan::goal_badge(goal));
        let title = plan::plain(&goal.title, 120);
        name_for_readers(&of.menu, &format!("Menu of {title}"));
        name_for_readers(&of.ask, &format!("Ask for its plan: {title}"));
        row.root.set_opacity(if goal.hidden { 0.6 } else { 1.0 });
        let agents: Vec<(&String, String)> = goal
            .session_ids
            .iter()
            .filter_map(|id| Some((id, draw.name(id)?)))
            .collect();
        of.stated.set_visible(goal.stated_at.is_some());
        if let Some(at) = goal.stated_at {
            of.stated
                .set_text(&format!("stated {}", plan::when(at, draw.now)));
        }
        // An agent that said nothing can be asked at its row; others from the menu.
        let ask = agents
            .first()
            .filter(|_| goal.stated_at.is_none() && goal.source == PlanSource::Project);
        of.ask.set_visible(ask.is_some());
        if let Some((id, _)) = ask {
            *of.ask_whom.borrow_mut() = (*id).clone();
        }
        if let Some(under) = of.stated.parent() {
            under.set_visible(of.stated.is_visible() || of.ask.is_visible());
        }
        let open = self.goal_open(goal);
        let wrong = plan::closed_words(goal);
        of.wrong.set_visible(!open && !wrong.is_empty());
        of.wrong.set_text(&wrong);
        of.toggle.set_tooltip_text(Some(if open {
            "Fold this goal"
        } else {
            "Show its steps"
        }));
        // Of a goal in work, the present steps come first: the done ones are one row.
        let in_work = goal.steps.iter().any(|s| {
            use PlanState::*;
            matches!(s.state, Running | Waiting | Failed) && !s.stale
        });
        let done = |s: &PlanStep| s.state == PlanState::Done;
        let finished = goal.steps.iter().filter(|s| done(s)).count();
        let folds = open && in_work && finished >= 2;
        let unfolded = self.earlier.borrow().contains(&goal.id);
        of.earlier.set_visible(folds);
        if folds {
            let words = if unfolded {
                format!("Hide the {finished} done")
            } else {
                format!("{finished} done")
            };
            of.earlier.set_label(&words);
            name_for_readers(&of.earlier, &format!("{words}: {title}"));
        }
        let wanted: Vec<(String, &PlanStep)> = goal
            .steps
            .iter()
            .filter(|s| open && !(folds && !unfolded && done(s)))
            .map(|s| (s.id.clone(), s))
            .collect();
        of.steps_box.set_visible(!wanted.is_empty());
        of.steps.sync(
            &of.steps_box,
            wanted,
            |step| self.step_row(&goal.id, step),
            |row, step| self.update_step(row, &goal.id, step, draw, false),
        );
    }

    /// The menu of the group or goal with this id.
    fn items(&self, id: &str, is_group: bool) -> Vec<(String, Act)> {
        let state = self.ctx.controller.snapshot();
        let Some(plan) = state.plan.as_deref() else {
            return vec![];
        };
        if is_group {
            return group_items(plan, id);
        }
        let found = plan.groups.iter().find_map(|group| {
            let goal = group.goals.iter().find(|g| g.id == id)?;
            Some((group, goal))
        });
        let Some((group, goal)) = found else {
            return vec![];
        };
        let agents: Vec<(&String, String)> = goal
            .session_ids
            .iter()
            .filter_map(|id| Some((id, agent_title(state.agents.get(id)?, &state))))
            .collect();
        goal_items(plan, group, goal, &agents)
    }

    fn step_row(&self, goal: &str, step: &&PlanStep) -> Kept<StepRow> {
        let root = line(4);
        root.set_widget_name(&format!("sy-plan-step:{goal}:{}", step.id));
        root.set_margin_start(4);
        root.set_margin_end(6);
        let open = flat("", "sy-plan-open");
        open.set_hexpand(true);
        open.add_css_class("sy-plan-step");
        let inside = line(8);
        let dot = line(0);
        dot.add_css_class("sy-plan-dot");
        dot.set_valign(gtk::Align::Center);
        dot.set_halign(gtk::Align::Center);
        inside.append(&dot);
        let texts = column(2);
        texts.set_hexpand(true);
        let title = words(&[]);
        title.set_hexpand(true);
        texts.append(&title);
        let right = line(8);
        let detail = words(&["dim-label", "caption"]);
        detail.set_max_width_chars(72);
        right.append(&detail);
        let source = words(&["dim-label", "caption", "sy-plan-source"]);
        right.append(&source);
        texts.append(&right);
        inside.append(&texts);
        open.set_child(Some(&inside));
        root.append(&open);
        let action = gtk::Button::new();
        action.set_widget_name("sy-plan-action");
        action.set_valign(gtk::Align::Center);
        root.append(&apart(&action));

        let now = Rc::new(RefCell::new((goal.to_string(), (*step).clone())));
        let (view, this) = (self.me.clone(), now.clone());
        open.connect_clicked(move |_| {
            let step = this.borrow().1.clone();
            if let Some(view) = view.upgrade() {
                view.open_step(&step);
            }
        });
        let (view, this) = (self.me.clone(), now.clone());
        action.connect_clicked(move |button| {
            let step = this.borrow().1.clone();
            let Some(view) = view.upgrade() else { return };
            match (&step.session_id, button.label().as_deref()) {
                (Some(session), Some("Answer")) => {
                    view.ctx.command(UiCommand::AskAgent(session.clone()));
                }
                _ => view.open_step(&step),
            }
        });
        // The owner's word about a step: a right click or the menu key.
        let show = {
            let (view, this) = (self.me.clone(), now.clone());
            // One popover for the row, kept as long as the button is: GTK ends the process when one
            // that was up over a redraw of the page is taken off again while the button lives on.
            let kept: RefCell<Option<gtk::Popover>> = RefCell::default();
            Rc::new(move |over: &gtk::Button| {
                let (goal, step) = this.borrow().clone();
                let popover = kept
                    .borrow_mut()
                    .get_or_insert_with(|| {
                        let popover = gtk::Popover::new();
                        popover.set_parent(over);
                        let weak = popover.downgrade();
                        over.connect_destroy(move |_| {
                            if let Some(popover) = weak.upgrade().filter(|p| p.parent().is_some()) {
                                popover.unparent();
                            }
                        });
                        popover
                    })
                    .clone();
                fill(&popover, &view, step_items(&goal, &step));
                popover.popup();
            })
        };
        let click = gtk::GestureClick::new();
        click.set_button(gdk::BUTTON_SECONDARY);
        let (weak, menu) = (open.downgrade(), show.clone());
        click.connect_pressed(move |_, _, _, _| {
            if let Some(open) = weak.upgrade() {
                menu(&open);
            }
        });
        open.add_controller(click);
        let keys = gtk::EventControllerKey::new();
        let weak = open.downgrade();
        keys.connect_key_pressed(move |_, key, _, modifiers| {
            let asked = key == gdk::Key::Menu
                || (key == gdk::Key::F10 && modifiers.contains(gdk::ModifierType::SHIFT_MASK));
            match weak.upgrade().filter(|_| asked) {
                Some(open) => {
                    show(&open);
                    glib::Propagation::Stop
                }
                None => glib::Propagation::Proceed,
            }
        });
        open.add_controller(keys);

        kept(
            root,
            StepRow {
                open,
                texts,
                dot,
                title,
                detail,
                source,
                action,
                now,
            },
        )
    }

    /// `own`: on its agent's page, where neither the agent nor the source is said.
    fn update_step(
        &self,
        row: &Kept<StepRow>,
        goal: &str,
        step: &PlanStep,
        draw: &Draw,
        own: bool,
    ) {
        let of = &row.of;
        *of.now.borrow_mut() = (goal.to_string(), step.clone());
        let id = step.session_id.as_deref();
        let agent = id.and_then(|id| Some((draw.name(id)?, draw.state.agents.get(id)?.state)));
        let detail = if own {
            plan::own_step_words(draw.state, draw.plan, goal, step, draw.now)
        } else {
            let agent = agent.as_ref().map(|(name, state)| (name.as_str(), *state));
            draw.plan.step_detail(goal, step, agent, draw.now)
        };
        let waits_for_owner = step.state == PlanState::Waiting
            && !step.stale
            && step.waiting_for.as_deref() == Some("you");
        let asking = id.is_some_and(|id| {
            draw.asking.contains(id)
                && draw.state.agents.get(id).map(|s| s.state) == Some(SessionState::WaitingOnMe)
        });
        let action = if waits_for_owner && asking {
            Some("Answer")
        } else if (waits_for_owner || step.state == PlanState::Failed) && agent.is_some() {
            Some("Open")
        } else {
            None
        };
        let narrow = if own {
            self.by_agent.compact.get()
        } else {
            self.narrow.get()
        };
        let source = if own {
            String::new()
        } else {
            draw.plan.source_word(goal, step).to_string()
        };
        let unknown = draw.plan.state_unknown(goal, &step.id).is_some();
        if !row.differs(&(step, &detail, &source, action, narrow, unknown)) {
            return;
        }
        of.texts.set_orientation(if narrow {
            gtk::Orientation::Vertical
        } else {
            gtk::Orientation::Horizontal
        });
        // The dot stands beside the title, also when the facts are below it.
        of.dot.set_valign(if narrow {
            gtk::Align::Start
        } else {
            gtk::Align::Center
        });
        of.dot.set_margin_top(if narrow { 5 } else { 0 });
        let title = plan::plain(&step.title, 200);
        if step.state == PlanState::Skipped && !unknown {
            let strike = pango::AttrList::new();
            strike.insert(pango::AttrInt::new_strikethrough(true));
            of.title.set_attributes(Some(&strike));
        } else {
            of.title.set_attributes(None);
        }
        of.title.set_text(&title);
        of.detail.set_text(&detail);
        of.detail.set_visible(!detail.is_empty());
        of.source.set_visible(!source.is_empty());
        of.source.set_text(&source);
        // In two columns the facts stand at the right, on one line with their source.
        if let Some(right) = of.detail.parent().and_downcast::<gtk::Box>() {
            right.set_orientation(if narrow {
                gtk::Orientation::Vertical
            } else {
                gtk::Orientation::Horizontal
            });
            right.set_halign(if narrow {
                gtk::Align::Start
            } else {
                gtk::Align::End
            });
        }
        let edge = if narrow { 0.0 } else { 1.0 };
        of.detail.set_xalign(edge);
        of.source.set_xalign(edge);
        for class in of.dot.css_classes() {
            if class.starts_with("state-") {
                of.dot.remove_css_class(&class);
            }
        }
        let class = if unknown {
            "unknown"
        } else if step.stale {
            "stale"
        } else {
            match step.state {
                PlanState::Todo => "todo",
                PlanState::Running => "running",
                PlanState::Waiting => "waiting",
                PlanState::Done => "done",
                PlanState::Failed => "failed",
                PlanState::Skipped => "skipped",
            }
        };
        of.dot.add_css_class(&format!("state-{class}"));
        name_for_readers(&of.open, &plan::spoken(&[&title, &detail, &source]));
        of.action.set_visible(action.is_some());
        of.action.set_label(action.unwrap_or_default());
        if let Some(action) = action {
            name_for_readers(&of.action, &format!("{action}: {title}"));
        }
        if action == Some("Answer") {
            of.action.add_css_class("suggested-action");
        } else {
            of.action.remove_css_class("suggested-action");
        }
    }

    fn open_step(&self, step: &PlanStep) {
        let state = self.ctx.controller.snapshot();
        let mut step = step.clone();
        // An agent that is gone is not opened; an address still is.
        let there = |id: &String| state.agents.contains_key(id);
        if !step.session_id.as_ref().is_some_and(there) {
            step.session_id = None;
            step.worker = None;
        }
        let held = step
            .session_id
            .as_deref()
            .and_then(|id| held_pull(&state, id));
        match plan::opens(&step, held.as_deref()) {
            Opens::Nothing => {}
            Opens::Agent(id) => self.ctx.command(UiCommand::OpenAgent(id, None)),
            Opens::Worker(id, worker) => self.ctx.command(UiCommand::OpenWorker(id, worker)),
            Opens::Pull(id) => self
                .ctx
                .command(UiCommand::OpenAgent(id, Some(Panel::PullRequest))),
            Opens::Url(url) => self.open_url(&url),
        }
    }

    /// Shows the step: its goal open, and the keyboard on it, which scrolls there.
    fn reveal(&self, goal: &str, step: &str) {
        self.opened.borrow_mut().insert(goal.to_string(), true);
        if let Some(found) = self.state_goal(goal) {
            if found.hidden {
                self.show_hidden.set(true);
            }
            let done = |s: &PlanStep| s.id == step && s.state == PlanState::Done;
            if found.steps.iter().any(done) {
                self.earlier.borrow_mut().insert(goal.to_string());
            }
        }
        self.redraw();
        let found = self
            .groups
            .0
            .borrow()
            .values()
            .find_map(|g| g.of.goals.get(goal));
        let row = found.and_then(|goal| goal.of.steps.get(step));
        if let Some(row) = row {
            let marked = row.0.root.clone();
            marked.add_css_class("sy-plan-marked");
            // Only the newest mark of a row ends it.
            let mark = self.marks.get() + 1;
            self.marks.set(mark);
            self.marked
                .borrow_mut()
                .insert(marked.widget_name().into(), mark);
            let view = self.me.clone();
            glib::timeout_add_local_once(std::time::Duration::from_millis(1800), move || {
                let Some(view) = view.upgrade() else { return };
                let name = marked.widget_name().to_string();
                if view.marked.borrow().get(&name) == Some(&mark) {
                    marked.remove_css_class("sy-plan-marked");
                }
            });
            // Once the row has its place.
            let open = row.of.open.clone();
            open.grab_focus();
            glib::idle_add_local_once(move || {
                open.grab_focus();
            });
        }
    }

    fn act(&self, act: Act) {
        match act {
            Act::Ask(session) => self.ask(session),
            Act::AddGroup => self.ask_title("New group", "", |title| PlanEdit::AddGroup { title }),
            Act::AddGoal(group) => self.ask_title("New goal", "", move |title| PlanEdit::AddGoal {
                group: group.clone(),
                title,
            }),
            Act::Rename(id, title) => {
                self.ask_title("Rename", &title, move |title| PlanEdit::Rename {
                    id: id.clone(),
                    title,
                })
            }
            Act::Edit(edits) => {
                for edit in edits {
                    self.edit(edit);
                }
            }
        }
    }

    fn edit(&self, edit: PlanEdit) {
        self.forget_answer();
        self.redraw();
        let controller = self.ctx.controller.clone();
        let ctx = self.ctx.clone();
        let (view, agent) = (self.me.clone(), self.pick_shown());
        crate::ctx::on_main(
            move |done| controller.edit_plan(edit, done),
            move |answer: app_core::RpcResult<()>| {
                if let Err(e) = answer {
                    if let Some(view) = view.upgrade() {
                        view.say(&agent, &e.to_string());
                    }
                    ctx.report(&e);
                }
            },
        );
    }

    fn ask_title(&self, heading: &str, initial: &str, edit: impl Fn(String) -> PlanEdit + 'static) {
        let dialog = adw::AlertDialog::new(Some(heading), None);
        let entry = gtk::Entry::new();
        entry.set_text(initial);
        entry.set_max_length(200);
        entry.set_activates_default(true);
        dialog.set_extra_child(Some(&entry));
        dialog.add_responses(&[("cancel", "Cancel"), ("save", "Save")]);
        dialog.set_response_appearance("save", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("save"));
        dialog.set_close_response("cancel");
        let (view, typed) = (self.me.clone(), entry.clone());
        dialog.connect_response(None, move |_, response| {
            if response != "save" {
                return;
            }
            let title = typed.text().trim().to_string();
            if let (Some(view), false) = (view.upgrade(), title.is_empty()) {
                view.edit(edit(title));
            }
        });
        #[cfg(test)]
        {
            *self.dialog.borrow_mut() = Some((dialog.clone(), entry.clone()));
        }
        dialog.present(Some(&self.scroll));
        entry.grab_focus();
    }

    #[cfg(test)]
    pub(crate) fn answer_title(&self, title: &str) {
        let (dialog, entry) = self.dialog.borrow_mut().take().expect("a dialog");
        entry.set_text(title);
        dialog.emit_by_name::<()>("response", &[&"save"]);
        dialog.force_close();
        crate::runterm::tests::pump_until_idle();
    }

    /// Types the message that asks an agent for its plan, as words for a working agent are typed.
    fn ask(&self, id: String) {
        // Once, however often it is clicked before the text is typed.
        if self.asked.borrow().contains(&id) {
            return;
        }
        let state = self.ctx.controller.snapshot();
        let Some(session) = state.agents.get(&id) else {
            return;
        };
        let name = agent_title(session, &state);
        let terminals = self.answering.terminals();
        let block = if terminals.typable(&id).is_none() {
            Some(NOT_OPEN)
        } else if crate::limit_typing::asks(session) {
            Some(ASKS_SOMETHING)
        } else {
            terminals.input_has_text(&id).then_some(LINE_WAITS)
        };
        if let Some(why) = block {
            self.say(&id, why);
            self.ctx.toast(&format!("{name}: {why}"));
            return;
        }
        let terminal = terminals.typable(&id);
        let (ctx, answering) = (self.ctx.clone(), self.answering.clone());
        let params = json!({"session_id": id});
        self.asked.borrow_mut().insert(id.clone());
        let (view, whom) = (self.me.clone(), id.clone());
        let ended = move |said: Option<&str>| {
            if let Some(view) = view.upgrade() {
                view.asked.borrow_mut().remove(&whom);
                if let Some(said) = said {
                    view.say(&whom, said);
                }
            }
        };
        self.ctx
            .call::<Value>(method::PLAN_ASK, params, move |answer| {
                let steps = match answer {
                    Ok(answer) => serde_json::from_value::<Vec<Step>>(answer["type"].clone())
                        .ok()
                        .and_then(|steps| terminal_steps(&steps)),
                    Err(e) => {
                        ended(Some(&e.to_string()));
                        return ctx.report(&e);
                    }
                };
                let Some(steps) = steps else {
                    let why = "Core asked for keys that this app does not know.";
                    ended(Some(why));
                    ctx.toast(why);
                    return;
                };
                // What changed while Core answered: the agent asks, or the owner typed.
                let now = ctx.controller.agent(&id);
                let block = if now.is_some_and(|s| crate::limit_typing::asks(&s)) {
                    Some(ASKS_SOMETHING)
                } else {
                    let typed = answering.terminals().input_has_text(&id);
                    typed.then_some(LINE_WAITS)
                };
                if let Some(why) = block {
                    ended(Some(why));
                    ctx.toast(&format!("{name}: {why}"));
                    return;
                }
                answering.type_into(
                    id.clone(),
                    terminal,
                    Typing::new(steps),
                    Instant::now(),
                    Box::new(move |typed| {
                        ended(Some(match &typed {
                            Ok(()) => "Asked for its plan.",
                            Err(why) => why,
                        }));
                        match typed {
                            Ok(()) => ctx.toast(&format!("Asked {name} for its plan.")),
                            Err(why) => ctx.toast(&format!("{name}: {why}")),
                        }
                    }),
                );
            });
    }
}

/// "Move up" and "Move down" among `ids`.
fn moves(ids: &[&str], id: &str) -> Vec<(String, Act)> {
    let Some(at) = ids.iter().position(|g| *g == id) else {
        return vec![];
    };
    let to = |before: Option<&&str>| {
        Act::Edit(vec![PlanEdit::Move {
            id: id.to_string(),
            group: None,
            before: before.map(|b| b.to_string()),
        }])
    };
    let mut items = vec![];
    if at > 0 {
        items.push(("Move up".into(), to(ids.get(at - 1))));
    }
    if at + 1 < ids.len() {
        items.push(("Move down".into(), to(ids.get(at + 2))));
    }
    items
}

fn delete(id: &str) -> (String, Act) {
    let id = id.to_string();
    ("Delete".into(), Act::Edit(vec![PlanEdit::Delete { id }]))
}

fn group_items(plan: &Plan, id: &str) -> Vec<(String, Act)> {
    let Some(group) = plan.groups.iter().find(|g| g.id == id) else {
        return vec![];
    };
    let mut items = vec![];
    if group.source != PlanSource::Project {
        items.push(("Add a goal\u{2026}".into(), Act::AddGoal(group.id.clone())));
    }
    items.push((
        "Rename\u{2026}".into(),
        Act::Rename(group.id.clone(), group.title.clone()),
    ));
    let ids: Vec<&str> = plan.groups.iter().map(|g| g.id.as_str()).collect();
    items.extend(moves(&ids, &group.id));
    if group.source == PlanSource::Owner {
        items.push(delete(&group.id));
    }
    items
}

fn goal_items(
    plan: &Plan,
    group: &PlanGroup,
    goal: &PlanGoal,
    agents: &[(&String, String)],
) -> Vec<(String, Act)> {
    let mut items = vec![];
    let one = agents.len() == 1;
    for (id, name) in agents {
        let text = if one {
            "Ask for its plan".to_string()
        } else {
            format!("Ask {name} for its plan")
        };
        items.push((text, Act::Ask((*id).clone())));
    }
    let id = goal.id.clone();
    items.push((
        "Rename\u{2026}".into(),
        Act::Rename(id.clone(), goal.title.clone()),
    ));
    let ids: Vec<&str> = group.goals.iter().map(|g| g.id.as_str()).collect();
    items.extend(moves(&ids, &id));
    let (word, edit) = if goal.hidden {
        ("Show", PlanEdit::Show { id: id.clone() })
    } else {
        ("Hide", PlanEdit::Hide { id: id.clone() })
    };
    items.push((word.into(), Act::Edit(vec![edit])));
    if goal.source == PlanSource::Owner {
        for (session, name) in agents {
            items.push((
                format!("Take {name} off this goal"),
                Act::Edit(vec![PlanEdit::Unassign {
                    session_id: (*session).clone(),
                }]),
            ));
        }
        items.push(delete(&id));
    }
    // What dragging does, for the keyboard.
    for to in plan.groups.iter().flat_map(|g| &g.goals) {
        if to.source == PlanSource::Project || to.hidden {
            continue;
        }
        let edits = plan::drop_on_goal(plan, &id, &to.id);
        if !edits.is_empty() {
            items.push((
                format!("Works for: {}", plan::plain(&to.title, 60)),
                Act::Edit(edits),
            ));
        }
    }
    for to in &plan.groups {
        let edits = plan::drop_on_group(plan, &id, &to.id);
        if !edits.is_empty() {
            items.push((
                format!("Move to: {}", plan::plain(&to.title, 60)),
                Act::Edit(edits),
            ));
        }
    }
    items
}

fn step_items(goal: &str, step: &PlanStep) -> Vec<(String, Act)> {
    let set = |state| {
        Act::Edit(vec![PlanEdit::SetStep {
            goal: goal.to_string(),
            step: step.id.clone(),
            state,
        }])
    };
    let mut items: Vec<(String, Act)> = [
        PlanState::Done,
        PlanState::Running,
        PlanState::Waiting,
        PlanState::Failed,
        PlanState::Skipped,
        PlanState::Todo,
    ]
    .into_iter()
    .filter(|state| *state != step.state)
    .map(|state| {
        (
            format!("Set to \u{201c}{}\u{201d}", plan::state_word(state)),
            set(Some(state)),
        )
    })
    .collect();
    if step.source == StepSource::Owner {
        items.push(("Take my word back".into(), set(None)));
    }
    items
}

/// A line of "Waits for you" and of the changes.
fn line_row(name: &str, button_text: &str) -> Kept<LineRow> {
    let root = line(8);
    margins(&root, 10, 6);
    let texts = column(2);
    texts.set_hexpand(true);
    let title = words(&[]);
    texts.append(&title);
    let detail = words(&["dim-label", "caption"]);
    texts.append(&detail);
    root.append(&texts);
    let button = flat(button_text, name);
    button.set_valign(gtk::Align::Center);
    root.append(&apart(&button));
    kept(
        root,
        LineRow {
            title,
            detail,
            button,
        },
    )
}
