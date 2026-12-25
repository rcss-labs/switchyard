//! The list of agents and one agent's page. What is listed, chosen and in which section comes from
//! `app_core::plan`; here it is only drawn.

use super::*;
use app_core::plan::{Block, Head, Left, Line, Pick, Section, Tone, ALL, NOBODY};

/// Under this width of the screen the list is a drop-down above the content.
const COMPACT: f64 = 760.0;
/// The row of the whole plan, whose screen stands beside the list.
pub(super) const WHOLE: &str = ALL;
/// What holds a line of an agent's page together with its buttons.
const LINEBOX: &str = "sy-plan-linebox";
/// What the arrow keys go through on an agent's page.
const KEYLINE: &str = "sy-plan-keyline";

const ALL_SUBTITLE: &str = "Everything that is ordered, and what waits for you";
const AGENT_SUBTITLE: &str = "One agent at a time";

struct ListRow {
    row: gtk::ListBoxRow,
    dot: gtk::Box,
    name: gtk::Label,
    count: gtk::Label,
    badge: gtk::Label,
    heading: Rc<Cell<Option<&'static str>>>,
}

struct WaitNow {
    wait: PlanWait,
    step: Option<(String, PlanStep)>,
}

/// One block of the page; it keeps its widgets while it is wanted.
enum PieceOf {
    Heading {
        label: gtk::Label,
        arrow: Option<gtk::Image>,
        fold: Option<gtk::Button>,
    },
    Goal {
        label: gtk::Label,
        menu: gtk::MenuButton,
    },
    Steps {
        card: gtk::Box,
        rows: Keyed<Kept<StepRow>>,
    },
    Wait {
        card: gtk::Box,
        title: gtk::Label,
        text: gtk::Label,
        note: gtk::Label,
        since: gtk::Label,
        action: gtk::Button,
        menu: gtk::MenuButton,
        now: Rc<RefCell<WaitNow>>,
    },
    More(gtk::Button),
    Empty,
}

pub(super) struct ByAgent {
    pub root: adw::BreakpointBin,
    list_side: gtk::Box,
    list: gtk::ListBox,
    list_scroll: gtk::ScrolledWindow,
    rows: RefCell<HashMap<String, Rc<ListRow>>>,
    drop_side: gtk::Box,
    drop: gtk::DropDown,
    entries: gtk::StringList,
    ids: RefCell<Vec<String>>,
    stack: gtk::Stack,
    scroll: gtk::ScrolledWindow,
    name: gtk::Label,
    line: gtk::Label,
    failure: gtk::Label,
    buttons: gtk::Box,
    open: gtk::Button,
    ask: gtk::Button,
    said: gtk::Label,
    goal: gtk::Box,
    goal_title: gtk::Label,
    goal_id: Rc<RefCell<String>>,
    goal_menu: std::cell::OnceCell<gtk::MenuButton>,
    /// The keyboard is to go to the list once there is a row for it.
    owes_focus: Cell<bool>,
    blocks_box: gtk::Box,
    blocks: Keyed<Kept<PieceOf>>,
    footer: gtk::Box,
    since: gtk::Label,
    seen: gtk::Button,
    changes: gtk::Button,
    pick: RefCell<Pick>,
    drawn: RefCell<String>,
    /// The app sets what is chosen: that is not the owner's pick.
    syncing: Cell<bool>,
    pub compact: Cell<bool>,
    done_open: RefCell<HashSet<String>>,
    next_open: RefCell<HashSet<String>>,
    /// What the last request about an agent answered, shown beside its buttons.
    answer: RefCell<Option<(String, String)>>,
}

fn one_line(css: &[&str]) -> gtk::Label {
    let label = gtk::Label::new(None);
    label.set_xalign(0.0);
    label.set_ellipsize(pango::EllipsizeMode::End);
    for class in css {
        label.add_css_class(class);
    }
    label
}

/// A title that wraps up to `lines` lines.
fn title(css: &[&str], lines: i32) -> gtk::Label {
    let label = words(css);
    label.set_lines(lines);
    label.set_ellipsize(pango::EllipsizeMode::End);
    label
}

fn list_row(id: &str) -> Rc<ListRow> {
    let inside = line(8);
    margins(&inside, 4, 4);
    let dot = line(0);
    dot.add_css_class("sy-dot");
    dot.set_valign(gtk::Align::Center);
    inside.append(&dot);
    let name = one_line(&[]);
    name.set_hexpand(true);
    inside.append(&name);
    let count = one_line(&["dim-label", "caption", "numeric"]);
    count.set_ellipsize(pango::EllipsizeMode::None);
    inside.append(&count);
    let badge = chip("", "sy-count");
    badge.remove_css_class("sy-chip");
    badge.set_valign(gtk::Align::Center);
    inside.append(&badge);
    let row = gtk::ListBoxRow::new();
    row.set_child(Some(&inside));
    row.set_widget_name(&format!("sy-plan-agent:{id}"));
    dot.set_visible(id != ALL && id != NOBODY);
    Rc::new(ListRow {
        row,
        dot,
        name,
        count,
        badge,
        heading: Rc::default(),
    })
}

fn tone_class(tone: Tone) -> Option<&'static str> {
    match tone {
        Tone::Grey => None,
        Tone::Failed => Some("state-failed"),
        Tone::Asks => Some("state-waiting"),
        Tone::FinishedTurn => Some("state-finished"),
        Tone::Works => Some("state-running"),
        Tone::Review => Some("state-review"),
    }
}

/// The widgets the arrow keys go through, in their order, and how many of them stand before the one
/// that has the keyboard.
fn keylines(
    widget: &gtk::Widget,
    focus: &gtk::Widget,
    found: &mut Vec<gtk::Widget>,
    before: &mut usize,
) {
    if !widget.is_mapped() {
        return;
    }
    if widget == focus {
        *before = found.len();
    }
    if widget.has_css_class(KEYLINE) {
        found.push(widget.clone());
    }
    let mut child = widget.first_child();
    while let Some(widget) = child {
        keylines(&widget, focus, found, before);
        child = widget.next_sibling();
    }
}

/// The line that this widget is, or belongs to.
fn line_of(focus: &gtk::Widget, lines: &[gtk::Widget]) -> Option<usize> {
    if let Some(at) = lines.iter().position(|l| l == focus) {
        return Some(at);
    }
    let mut holder = focus.clone();
    while !holder.has_css_class(LINEBOX) {
        holder = holder.parent()?;
    }
    lines
        .iter()
        .position(|l| *l == holder || l.is_ancestor(&holder))
}

impl ByAgent {
    /// `all`: the screen of the whole plan, which stands to the right of the list.
    pub(super) fn new(all: &impl IsA<gtk::Widget>) -> ByAgent {
        let list = gtk::ListBox::new();
        list.set_widget_name("sy-plan-agents");
        list.set_selection_mode(gtk::SelectionMode::Browse);
        list.add_css_class("navigation-sidebar");
        name_for_readers(&list, "Agents on the plan");
        let list_scroll = scrolled(&list);
        list_scroll.set_vexpand(true);
        list_scroll.set_hexpand(true);
        let list_side = line(0);
        list_side.set_size_request(272, -1);
        list_side.set_hexpand(false);
        list_side.append(&list_scroll);
        list_side.append(&gtk::Separator::new(gtk::Orientation::Vertical));

        let entries = gtk::StringList::new(&[]);
        let factory = gtk::SignalListItemFactory::new();
        factory.connect_setup(|_, item| {
            if let Some(item) = item.downcast_ref::<gtk::ListItem>() {
                let label = one_line(&[]);
                label.set_width_chars(16);
                label.set_max_width_chars(48);
                item.set_child(Some(&label));
            }
        });
        factory.connect_bind(|_, item| {
            let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
                return;
            };
            let entry = item.item().and_downcast::<gtk::StringObject>();
            let label = item.child().and_downcast::<gtk::Label>();
            if let (Some(entry), Some(label)) = (entry, label) {
                label.set_text(&entry.string());
            }
        });
        let drop = gtk::DropDown::new(Some(entries.clone()), None::<gtk::Expression>);
        drop.set_factory(Some(&factory));
        drop.set_widget_name("sy-plan-agent-choice");
        drop.set_hexpand(true);
        name_for_readers(&drop, "Whose plan");
        let drop_side = line(0);
        margins(&drop_side, 12, 6);
        drop_side.append(&drop);
        drop_side.set_visible(false);

        let page = column(8);
        margins(&page, 18, 14);
        let name = title(&["title-2"], 2);
        page.append(&name);
        let facts = words(&["dim-label"]);
        page.append(&facts);
        let failure = title(&["error"], 3);
        page.append(&failure);
        let buttons = wrap_box(8, 4);
        let open = gtk::Button::with_label("Open agent");
        open.set_widget_name("sy-plan-open-agent");
        buttons.append(&open);
        let ask = flat("Ask for its plan", "sy-plan-ask-agent");
        buttons.append(&ask);
        let said = words(&["dim-label"]);
        buttons.append(&said);
        page.append(&buttons);
        let goal = line(4);
        goal.add_css_class("sy-plan-line");
        let goal_title = title(&["heading"], 3);
        goal_title.set_hexpand(true);
        goal.append(&goal_title);
        page.append(&goal);
        let blocks_box = column(6);
        page.append(&blocks_box);

        let scroll = scrolled(&clamped(&page, 760));
        scroll.set_vexpand(true);
        let footer = column(0);
        footer.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        let footer_line = wrap_box(8, 4);
        margins(&footer_line, 18, 6);
        let since = words(&["dim-label", "caption"]);
        since.set_hexpand(true);
        footer_line.append(&since);
        let changes = flat("Show changes", "sy-plan-show-changes");
        footer_line.append(&changes);
        let seen = flat("Mark all as seen", "sy-plan-agent-seen");
        footer_line.append(&seen);
        // The words stand on the buttons' line: the box places each child at its own height, and a
        // size group does not reach a label that wraps.
        let words = since.downgrade();
        seen.connect_map(move |button| {
            if let Some(words) = words.upgrade() {
                let (_, height, ..) = button.measure(gtk::Orientation::Vertical, -1);
                words.set_size_request(-1, height);
            }
        });
        footer.append(&footer_line);
        let agent_page = column(0);
        agent_page.set_widget_name("sy-plan-agent-page");
        agent_page.append(&scroll);
        agent_page.append(&footer);

        let stack = gtk::Stack::new();
        stack.set_hhomogeneous(false);
        stack.set_vhomogeneous(false);
        stack.set_hexpand(true);
        stack.set_vexpand(true);
        stack.add_named(all, Some(ALL));
        stack.add_named(&agent_page, Some("agent"));

        let right = column(0);
        right.set_hexpand(true);
        right.append(&drop_side);
        right.append(&stack);
        let whole = line(0);
        whole.append(&list_side);
        whole.append(&right);
        let root = adw::BreakpointBin::new();
        root.set_widget_name("sy-plan");
        root.set_size_request(280, 200);
        root.set_child(Some(&whole));

        let goal_id: Rc<RefCell<String>> = Rc::default();
        ByAgent {
            root,
            list_side,
            list,
            list_scroll,
            rows: RefCell::default(),
            drop_side,
            drop,
            entries,
            ids: RefCell::default(),
            stack,
            scroll,
            name,
            line: facts,
            failure,
            buttons,
            open,
            ask,
            said,
            goal,
            goal_title,
            goal_id,
            goal_menu: Default::default(),
            owes_focus: Cell::new(false),
            blocks_box,
            blocks: Keyed::default(),
            footer,
            since,
            seen,
            changes,
            pick: RefCell::default(),
            drawn: RefCell::default(),
            syncing: Cell::new(false),
            compact: Cell::new(false),
            done_open: RefCell::default(),
            next_open: RefCell::default(),
            answer: RefCell::default(),
        }
    }

    fn current(&self) -> String {
        self.pick.borrow().current().unwrap_or(ALL).to_string()
    }
}

impl PlanView {
    pub(super) fn connect_by_agent(&self) {
        let by = &self.by_agent;
        let menu = menu_button(&self.me, &by.goal_id, false);
        menu.add_css_class("sy-plan-more");
        by.goal.append(&apart(&menu));
        let _ = by.goal_menu.set(menu);

        let compact = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
            adw::BreakpointConditionLengthType::MaxWidth,
            COMPACT,
            adw::LengthUnit::Sp,
        ));
        for (apply, on) in [(true, true), (false, false)] {
            let weak = self.me.clone();
            let set = move |_: &adw::Breakpoint| {
                if let Some(view) = weak.upgrade() {
                    let by = &view.by_agent;
                    by.compact.set(on);
                    by.list_side.set_visible(!on);
                    by.drop_side.set_visible(on);
                    view.redraw();
                }
            };
            if apply {
                compact.connect_apply(set);
            } else {
                compact.connect_unapply(set);
            }
        }
        by.root.add_breakpoint(compact);

        by.list.set_header_func(|row, before| {
            let heading = |row: &gtk::ListBoxRow| unsafe {
                row.data::<Rc<Cell<Option<&'static str>>>>("heading")
                    .and_then(|h| h.as_ref().get())
            };
            let own = heading(row);
            match own.filter(|_| before.and_then(heading) != own) {
                Some(text) => {
                    let label = one_line(&["dim-label", "caption-heading"]);
                    label.set_text(text);
                    margins(&label, 10, 4);
                    row.set_header(Some(&label));
                }
                None => row.set_header(None::<&gtk::Widget>),
            }
        });
        // No going round, and no leaving the list at its ends.
        by.list
            .connect_keynav_failed(|_, _| glib::Propagation::Stop);
        let weak = self.me.clone();
        by.list.connect_row_selected(move |_, row| {
            let (Some(view), Some(row)) = (weak.upgrade(), row) else {
                return;
            };
            if !view.by_agent.syncing.get() {
                let name = row.widget_name();
                view.choose(name.trim_start_matches("sy-plan-agent:"));
            }
        });
        // A click on the row that is chosen already is a pick too.
        let weak = self.me.clone();
        by.list.connect_row_activated(move |_, row| {
            if let Some(view) = weak.upgrade() {
                let name = row.widget_name();
                view.choose(name.trim_start_matches("sy-plan-agent:"));
            }
        });
        let weak = self.me.clone();
        by.drop.connect_selected_notify(move |drop| {
            let Some(view) = weak.upgrade() else { return };
            if view.by_agent.syncing.get() {
                return;
            }
            let id = view
                .by_agent
                .ids
                .borrow()
                .get(drop.selected() as usize)
                .cloned();
            if let Some(id) = id {
                view.choose(&id);
            }
        });

        let weak = self.me.clone();
        by.open.connect_clicked(move |_| {
            if let Some(view) = weak.upgrade() {
                let id = view.by_agent.current();
                view.ctx.command(UiCommand::OpenAgent(id, None));
            }
        });
        let weak = self.me.clone();
        by.ask.connect_clicked(move |_| {
            if let Some(view) = weak.upgrade() {
                view.by_agent.answer.take();
                view.ask(view.by_agent.current());
                view.redraw();
            }
        });
        let ctx = self.ctx.clone();
        by.seen
            .connect_clicked(move |_| ctx.controller.mark_plan_seen());
        let weak = self.me.clone();
        by.changes.connect_clicked(move |_| {
            if let Some(view) = weak.upgrade() {
                view.show_changes.set(true);
                // Looked at, not picked: the saved pick stays.
                view.forget_answer();
                view.by_agent.pick.borrow_mut().choose(ALL);
                view.redraw();
            }
        });

        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = self.me.clone();
        keys.connect_key_pressed(move |_, key, _, modifiers| {
            let by = match key {
                gdk::Key::Up => -1,
                gdk::Key::Down => 1,
                _ => return glib::Propagation::Proceed,
            };
            let held = gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK;
            match weak.upgrade() {
                Some(view) if !modifiers.intersects(held) && view.move_line(by) => {
                    glib::Propagation::Stop
                }
                _ => glib::Propagation::Proceed,
            }
        });
        by.scroll.add_controller(keys);
    }

    /// The keyboard goes to the line above or below. False when it is not on a line or a button of
    /// the page.
    pub(crate) fn move_line(&self, by: i32) -> bool {
        let page = self.by_agent.scroll.clone().upcast::<gtk::Widget>();
        let Some(focus) = page.root().and_then(|r| r.focus()) else {
            return false;
        };
        // A menu that is open moves through its own items.
        if focus.ancestor(gtk::Popover::static_type()).is_some() {
            return false;
        }
        let (mut lines, mut before) = (vec![], 0);
        keylines(&page, &focus, &mut lines, &mut before);
        let next = match line_of(&focus, &lines) {
            Some(at) => at.checked_add_signed(by as isize),
            // Between lines: the one below, or the one above.
            None if by > 0 => Some(before),
            None => before.checked_sub(1),
        };
        if let Some(line) = next.and_then(|n| lines.get(n)) {
            line.grab_focus();
        }
        true
    }

    /// The words beside the buttons were about what has passed.
    pub(super) fn forget_answer(&self) {
        self.by_agent.answer.take();
    }

    /// Whose page is on screen.
    pub(super) fn pick_shown(&self) -> String {
        self.by_agent.current()
    }

    /// The owner picked a row.
    fn choose(&self, id: &str) {
        // A click says it twice, as chosen and as activated.
        let saved = self.ctx.view.borrow().plan_agent.clone();
        if self.by_agent.current() == id && saved.as_deref() == Some(id) {
            return;
        }
        if self.by_agent.current() != id {
            self.forget_answer();
        }
        self.by_agent.pick.borrow_mut().choose(id);
        let saved = Some(id.to_string());
        if self.ctx.view.borrow().plan_agent != saved {
            self.ctx.view.borrow_mut().plan_agent = saved;
            self.ctx.save_view();
        }
        self.redraw();
    }

    /// The screen is opened: the saved pick counts again, and the keyboard is on the list.
    pub(super) fn open_by_agent(&self) {
        self.by_agent.pick.borrow_mut().reopened();
        // The same choice as before still counts as new on a screen that opens.
        self.by_agent.drawn.borrow_mut().clear();
        self.by_agent.owes_focus.set(true);
        self.focus_soon();
    }

    /// Once the screen has its place, and a row is there.
    fn focus_soon(&self) {
        let me = self.me.clone();
        glib::idle_add_local_once(move || {
            let Some(view) = me.upgrade() else { return };
            let by = &view.by_agent;
            if !by.owes_focus.get() {
                return;
            }
            let taken = match by.list.selected_row() {
                _ if by.compact.get() => by.drop.grab_focus(),
                Some(row) => row.grab_focus(),
                None => false,
            };
            by.owes_focus.set(!taken);
        });
    }

    pub fn subtitle(&self) -> &'static str {
        if self.by_agent.current() == ALL {
            ALL_SUBTITLE
        } else {
            AGENT_SUBTITLE
        }
    }

    /// Told when the owner or the plan changes whose page is shown.
    pub fn on_subtitle(&self, told: impl Fn(&str) + 'static) {
        self.told.replace(Some(Box::new(told)));
    }

    /// Words about a request, beside the buttons of the agent's page.
    pub(super) fn say(&self, agent: &str, text: &str) {
        let answer = (agent.to_string(), text.to_string());
        self.by_agent.answer.replace(Some(answer));
        self.redraw();
    }

    pub(super) fn draw_by_agent(&self, state: &AppState) {
        let by = &self.by_agent;
        let Some(plan) = state.plan.as_deref() else {
            // Nothing is chosen before the plan is read; the whole screen says that it reads.
            self.draw_list(&Left::default(), false);
            by.stack.set_visible_child_name(ALL);
            self.ctx.controller.plan_whole_shown(None);
            return;
        };
        let left = plan::left(state, plan, self.show_hidden.get());
        let saved = self.ctx.view.borrow().plan_agent.clone();
        by.pick.borrow_mut().read(&left, saved.as_deref());
        self.draw_list(&left, true);
        if by.owes_focus.get() {
            self.focus_soon();
        }
        let agent = by.current();
        // Said only now: a reading may have moved the choice.
        self.ctx
            .controller
            .plan_whole_shown((agent == ALL).then_some(plan.number));
        let changed = *by.drawn.borrow() != agent;
        if changed {
            *by.drawn.borrow_mut() = agent.clone();
        }
        if agent == ALL {
            by.stack.set_visible_child_name(ALL);
        } else {
            self.draw_page(state, plan, &agent);
            by.stack.set_visible_child_name("agent");
            if changed {
                by.scroll.vadjustment().set_value(0.0);
            }
        }
        if changed && agent == ALL {
            self.scroll.vadjustment().set_value(0.0);
        }
        if changed {
            self.scroll_to_choice();
            if let Some(told) = self.told.borrow().as_ref() {
                told(self.subtitle());
            }
        }
    }

    /// Brings the chosen row into the list's view, once it has its place.
    fn scroll_to_choice(&self) {
        let me = self.me.clone();
        glib::idle_add_local_once(move || {
            let Some(view) = me.upgrade() else { return };
            let by = &view.by_agent;
            let row = by.list.selected_row();
            let bounds = row.and_then(|row| row.compute_bounds(&by.list));
            if let Some(bounds) = bounds {
                let (top, height) = (f64::from(bounds.y()), f64::from(bounds.height()));
                by.list_scroll.vadjustment().clamp_page(top, top + height);
            }
        });
    }

    fn draw_list(&self, left: &Left, read: bool) {
        let by = &self.by_agent;
        let mut wanted: Vec<(&str, Option<&Line>)> = vec![];
        if read {
            wanted.push((ALL, None));
            wanted.extend(left.agents.iter().map(|l| (l.id.as_str(), Some(l))));
            if left.nobody {
                wanted.push((NOBODY, None));
            }
        }
        by.syncing.set(true);
        let mut old = by.rows.take();
        let mut new = HashMap::with_capacity(wanted.len());
        let mut entries = Vec::with_capacity(wanted.len());
        let mut order = Vec::with_capacity(wanted.len());
        let mut headings_moved = false;
        for (id, agent) in &wanted {
            let row = old.remove(*id).unwrap_or_else(|| {
                let row = list_row(id);
                // The header function reads it.
                unsafe { row.row.set_data("heading", row.heading.clone()) };
                row
            });
            let (name, count, badge) = match agent {
                Some(a) => (a.name.clone(), a.count(), a.badge),
                None if *id == ALL => (
                    "All agents".to_string(),
                    Some(format!("{}/{}", left.done, left.total)),
                    0,
                ),
                None => ("No agent".to_string(), None, 0),
            };
            row.name.set_text(&name);
            row.name.set_tooltip_text(agent.map(|_| name.as_str()));
            row.count.set_visible(count.is_some());
            row.count.set_text(count.as_deref().unwrap_or_default());
            row.badge.set_visible(badge > 0);
            row.badge.set_text(&badge.to_string());
            for class in row.dot.css_classes() {
                if class.starts_with("state-") {
                    row.dot.remove_css_class(&class);
                }
            }
            if let Some(class) = agent.and_then(|a| tone_class(a.tone)) {
                row.dot.add_css_class(class);
            }
            let said = match (agent, &count) {
                (Some(agent), _) => agent.spoken(),
                (None, Some(_)) => left.spoken(),
                (None, None) => name.clone(),
            };
            name_for_readers(&row.row, &said);
            let heading = agent.map(|a| a.group.heading());
            headings_moved |= row.heading.replace(heading) != heading;
            entries.push(match agent {
                Some(a) => format!("{name} \u{b7} {}", a.group.word()),
                None => name,
            });
            order.push(row.row.clone());
            new.insert(id.to_string(), row);
        }
        let focused = by.list.focus_child().is_some();
        // Rows that move must not take the list along.
        let port = by.list.parent().and_downcast::<gtk::Viewport>();
        let scroll = by.list_scroll.vadjustment();
        let place = scroll.value();
        if let Some(port) = &port {
            port.set_scroll_to_focus(false);
        }
        for row in old.values() {
            by.list.remove(&row.row);
        }
        for (at, row) in order.iter().enumerate() {
            if by.list.row_at_index(at as i32).as_ref() != Some(row) {
                if row.parent().is_some() {
                    by.list.remove(row);
                }
                by.list.insert(row, at as i32);
            }
        }
        if headings_moved {
            by.list.invalidate_headers();
        }
        let ids: Vec<String> = wanted.iter().map(|w| w.0.to_string()).collect();
        let current = by.current();
        if let Some(row) = new.get(&current) {
            if by.list.selected_row().as_ref() != Some(&row.row) {
                by.list.select_row(Some(&row.row));
            }
            if focused {
                row.row.grab_focus();
            }
        }
        if let Some(port) = &port {
            port.set_scroll_to_focus(true);
        }
        scroll.set_value(place);
        by.rows.replace(new);
        let same = *by.ids.borrow() == ids
            && entries
                .iter()
                .enumerate()
                .all(|(at, e)| by.entries.string(at as u32).as_deref() == Some(e.as_str()));
        if !same {
            let entries: Vec<&str> = entries.iter().map(String::as_str).collect();
            by.entries.splice(0, by.entries.n_items(), &entries);
        }
        if let Some(at) = ids.iter().position(|id| *id == current) {
            by.drop.set_selected(at as u32);
        }
        by.ids.replace(ids);
        by.syncing.set(false);
    }

    fn draw_page(&self, state: &AppState, plan: &Read, agent: &str) {
        let by = &self.by_agent;
        let now = Local::now().fixed_offset();
        let hidden = self.show_hidden.get();
        let head: Head = plan::head(state, plan, agent, hidden, now);
        by.name.set_text(&head.name);
        by.name.set_tooltip_text(Some(&head.name));
        by.line.set_text(&head.line);
        by.failure.set_visible(head.failure.is_some());
        by.failure
            .set_text(head.failure.as_deref().unwrap_or_default());
        by.open.set_visible(head.open);
        by.ask.set_visible(head.ask);
        let said = by.answer.borrow().clone().filter(|a| a.0 == agent);
        by.said.set_visible(said.is_some());
        by.said.set_text(&said.map(|a| a.1).unwrap_or_default());
        by.buttons
            .set_visible(head.open || head.ask || by.said.is_visible());
        let goal = head.goal.as_ref().and_then(|id| {
            let mut goals = plan.groups.iter().flat_map(|g| &g.goals);
            goals.find(|g| g.id == *id)
        });
        by.goal.set_visible(goal.is_some());
        if let Some(goal) = goal {
            by.goal_id.replace(goal.id.clone());
            if let Some(menu) = by.goal_menu.get() {
                menu.set_widget_name(&format!("sy-plan-menu:{}", goal.id));
                let title = plan::plain(&goal.title, 120);
                name_for_readers(menu, &format!("More for the goal {title}"));
            }
            by.goal_title.set_text(&plan::plain(&goal.title, 200));
        }

        let done_open = by.done_open.borrow().contains(agent);
        let next_open = by.next_open.borrow().contains(agent);
        let blocks = plan::page(plan, agent, hidden, done_open, next_open);
        let wanted = blocks
            .iter()
            .map(|block| {
                let id = match block {
                    Block::Heading { section, .. } => format!("head\u{1}{section:?}"),
                    Block::Goal { section, goal } => {
                        format!("goal\u{1}{section:?}\u{1}{}", goal.id)
                    }
                    Block::Steps { section, goal, .. } => {
                        format!("steps\u{1}{section:?}\u{1}{}", goal.id)
                    }
                    Block::Wait { wait, .. } => format!(
                        "wait\u{1}{:?}\u{1}{:?}\u{1}{:?}\u{1}{:?}\u{1}{:?}",
                        wait.kind, wait.goal, wait.step, wait.question_id, wait.url
                    ),
                    Block::More { .. } => "more".into(),
                    Block::Empty => "empty".into(),
                };
                (format!("{agent}\u{1}{id}"), block)
            })
            .collect();
        let draw = Draw {
            state,
            plan,
            now,
            asking: app_core::questions::screen::open_questions(state)
                .iter()
                .map(|q| q.session_id.clone())
                .collect(),
        };
        // A goal's name stands where there is no single one under the buttons.
        by.blocks.sync(
            &by.blocks_box,
            wanted,
            |block| self.piece(block),
            |piece, block| self.update_piece(piece, block, &draw),
        );

        let line = plan.since_line(now).filter(|_| !plan.changes.is_empty());
        by.footer.set_visible(line.is_some());
        by.since.set_text(&line.unwrap_or_default());
        by.seen.set_sensitive(state.plan_error.is_none());
    }

    fn piece(&self, block: &Block) -> Kept<PieceOf> {
        let root = column(0);
        let of = match block {
            Block::Heading { section, folds, .. } => {
                root.set_margin_top(10);
                let label = words(&["caption-heading", "sy-plan-section"]);
                if *section == Section::Waits {
                    label.add_css_class("sy-plan-yours");
                }
                if *section == Section::Failed {
                    label.add_css_class("error");
                }
                if *folds {
                    let inside = line(6);
                    let arrow = gtk::Image::from_icon_name("pan-end-symbolic");
                    inside.append(&arrow);
                    inside.append(&label);
                    let button = flat("", "sy-plan-section:done");
                    button.set_child(Some(&inside));
                    button.add_css_class(KEYLINE);
                    button.set_halign(gtk::Align::Start);
                    let weak = self.me.clone();
                    button.connect_clicked(move |_| {
                        if let Some(view) = weak.upgrade() {
                            let agent = view.by_agent.current();
                            let mut open = view.by_agent.done_open.borrow_mut();
                            if !open.remove(&agent) {
                                open.insert(agent);
                            }
                            drop(open);
                            view.redraw();
                        }
                    });
                    root.append(&button);
                    PieceOf::Heading {
                        label,
                        arrow: Some(arrow),
                        fold: Some(button),
                    }
                } else {
                    root.append(&label);
                    PieceOf::Heading {
                        label,
                        arrow: None,
                        fold: None,
                    }
                }
            }
            Block::Goal { goal, .. } => {
                let row = line(4);
                row.add_css_class("sy-plan-line");
                let label = title(&["dim-label"], 3);
                label.set_hexpand(true);
                row.append(&label);
                let id = Rc::new(RefCell::new(goal.id.clone()));
                let menu = menu_button(&self.me, &id, false);
                menu.set_widget_name(&format!("sy-plan-menu:{}", goal.id));
                menu.add_css_class("sy-plan-more");
                row.append(&apart(&menu));
                root.append(&row);
                PieceOf::Goal { label, menu }
            }
            Block::Steps { .. } => {
                let card = column(0);
                card.add_css_class("card");
                root.append(&card);
                PieceOf::Steps {
                    card,
                    rows: Keyed::default(),
                }
            }
            Block::Wait { wait, .. } => self.wait_piece(&root, wait),
            Block::More { .. } => {
                let button = flat("", "sy-plan-more-next");
                button.add_css_class(KEYLINE);
                button.set_halign(gtk::Align::Start);
                let weak = self.me.clone();
                button.connect_clicked(move |_| {
                    if let Some(view) = weak.upgrade() {
                        let agent = view.by_agent.current();
                        let mut open = view.by_agent.next_open.borrow_mut();
                        if !open.remove(&agent) {
                            open.insert(agent);
                        }
                        drop(open);
                        view.redraw();
                    }
                });
                root.append(&button);
                PieceOf::More(button)
            }
            Block::Empty => {
                let label = words(&["dim-label"]);
                label.set_text("No steps yet.");
                root.append(&label);
                PieceOf::Empty
            }
        };
        kept(root, of)
    }

    fn wait_piece(&self, root: &gtk::Box, wait: &PlanWait) -> PieceOf {
        // A group, so that it can have a name when it is a line itself.
        let card = gtk::Box::builder()
            .spacing(8)
            .accessible_role(gtk::AccessibleRole::Group)
            .build();
        card.add_css_class("card");
        card.add_css_class("sy-plan-wait-card");
        card.add_css_class("sy-plan-line");
        card.add_css_class(LINEBOX);
        let texts = column(2);
        texts.set_hexpand(true);
        margins(&texts, 12, 10);
        let heading = title(&["heading"], 3);
        texts.append(&heading);
        let text = title(&[], 3);
        texts.append(&text);
        let note = title(&[], 3);
        texts.append(&note);
        let since = words(&["dim-label", "caption"]);
        texts.append(&since);
        card.append(&texts);
        let kind = match wait.kind {
            PlanWaitKind::Question => "question",
            PlanWaitKind::Step => "step",
            PlanWaitKind::Pull => "pull",
        };
        let action = gtk::Button::new();
        action.set_widget_name(&format!("sy-plan-wait-action:{kind}"));
        action.add_css_class(KEYLINE);
        card.append(&apart(&action));
        let now = Rc::new(RefCell::new(WaitNow {
            wait: wait.clone(),
            step: None,
        }));
        let menu = gtk::MenuButton::new();
        menu.set_icon_name("view-more-symbolic");
        menu.add_css_class("flat");
        menu.add_css_class("sy-plan-more");
        let (view, this) = (self.me.clone(), now.clone());
        menu.set_create_popup_func(move |button| {
            let step = this.borrow().step.clone();
            let items = step.map(|(goal, step)| step_items(&goal, &step));
            button.set_popover(Some(&popover(&view, items.unwrap_or_default())));
        });
        let holder = apart(&menu);
        holder.set_margin_end(6);
        card.append(&holder);
        let (view, this) = (self.me.clone(), now.clone());
        action.connect_clicked(move |_| {
            let Some(view) = view.upgrade() else { return };
            let (wait, step) = {
                let now = this.borrow();
                (now.wait.clone(), now.step.clone())
            };
            let session = wait.session_id.clone();
            match (wait.kind, step) {
                (PlanWaitKind::Question, _) => view.ctx.command(UiCommand::AskAgent(session)),
                (PlanWaitKind::Pull, _) => view.follow_pull(session, wait.url.as_deref()),
                (PlanWaitKind::Step, Some((_, step))) => view.open_step(&step),
                (PlanWaitKind::Step, None) => {}
            }
        });
        let keys = gtk::EventControllerKey::new();
        let weak = menu.downgrade();
        keys.connect_key_pressed(move |_, key, _, modifiers| {
            let asked = key == gdk::Key::Menu
                || (key == gdk::Key::F10 && modifiers.contains(gdk::ModifierType::SHIFT_MASK));
            let menu = weak.upgrade();
            match menu.filter(|m| asked && m.is_child_visible()) {
                Some(menu) => {
                    menu.popup();
                    glib::Propagation::Stop
                }
                None => glib::Propagation::Proceed,
            }
        });
        card.add_controller(keys);
        root.append(&card);
        PieceOf::Wait {
            card,
            title: heading,
            text,
            note,
            since,
            action,
            menu,
            now,
        }
    }

    fn update_piece(&self, piece: &Kept<PieceOf>, block: &Block, draw: &Draw) {
        match (&piece.of, block) {
            (
                PieceOf::Heading { label, arrow, fold },
                Block::Heading {
                    section,
                    count,
                    skipped,
                    open,
                    ..
                },
            ) => {
                let mut text = section.title().to_string();
                if let Some(count) = count {
                    text += &format!(" {count}");
                }
                if *skipped > 0 {
                    text += &format!(" \u{b7} {skipped} skipped");
                }
                label.set_text(&text);
                if let (Some(arrow), Some(fold)) = (arrow, fold) {
                    arrow.set_icon_name(Some(if *open {
                        "pan-down-symbolic"
                    } else {
                        "pan-end-symbolic"
                    }));
                    fold.update_state(&[gtk::accessible::State::Expanded(Some(*open))]);
                    name_for_readers(fold, &text);
                }
            }
            (PieceOf::Goal { label, menu }, Block::Goal { goal, .. }) => {
                label.set_text(&plan::plain(&goal.title, 200));
                let title = plan::plain(&goal.title, 120);
                name_for_readers(menu, &format!("More for the goal {title}"));
            }
            (PieceOf::Steps { card, rows }, Block::Steps { goal, steps, .. }) => {
                let wanted = steps.iter().map(|s| (s.id.clone(), *s)).collect();
                rows.sync(
                    card,
                    wanted,
                    |step| {
                        let row = self.step_row(&goal.id, step);
                        row.root.add_css_class(LINEBOX);
                        row.root
                            .set_widget_name(&format!("sy-plan-own:{}:{}", goal.id, step.id));
                        row.of.open.add_css_class(KEYLINE);
                        row.of.title.set_lines(3);
                        row.of.title.set_ellipsize(pango::EllipsizeMode::End);
                        row
                    },
                    |row, step| self.update_step(row, &goal.id, step, draw, true),
                );
            }
            (
                PieceOf::Wait {
                    card: holder,
                    title,
                    text,
                    note,
                    since,
                    action,
                    menu,
                    now,
                },
                Block::Wait { at, wait },
            ) => {
                let card = plan::wait_card(draw.state, draw.plan, *at, draw.now);
                let step = wait
                    .goal
                    .as_ref()
                    .zip(wait.step.as_ref())
                    .and_then(|(g, s)| {
                        let goals = draw.plan.groups.iter().flat_map(|group| &group.goals);
                        let goal = goals.into_iter().find(|goal| goal.id == *g)?;
                        let step = goal.steps.iter().find(|step| step.id == *s)?;
                        Some((goal.id.clone(), step.clone()))
                    });
                let heading = card.title.clone();
                title.set_text(&heading);
                text.set_visible(!card.text.is_empty());
                text.set_text(&card.text);
                note.set_visible(card.note.is_some());
                note.set_text(card.note.as_deref().unwrap_or_default());
                since.set_text(&match card.why {
                    Some(why) => format!("{} \u{b7} {why}", card.since),
                    None => card.since.clone(),
                });
                action.set_visible(card.action.is_some());
                // A card without a button is a line itself.
                holder.set_focusable(card.action.is_none());
                if card.action.is_none() {
                    holder.add_css_class(KEYLINE);
                } else {
                    holder.remove_css_class(KEYLINE);
                }
                action.set_label(card.action.unwrap_or_default());
                // To answer is the main thing to do here.
                if wait.kind == PlanWaitKind::Question {
                    action.add_css_class("suggested-action");
                }
                let why = card.why.unwrap_or_default();
                name_for_readers(
                    holder,
                    &plan::spoken(&[&heading, &card.text, &card.since, why]),
                );
                if let Some(what) = card.action {
                    name_for_readers(action, &format!("{what}: {heading}"));
                }
                let step_wait = wait.kind == PlanWaitKind::Step && step.is_some();
                // Its place is kept where there is none, so that the buttons stand in one line.
                menu.set_child_visible(step_wait);
                name_for_readers(menu, &format!("Set the state of {heading}"));
                *now.borrow_mut() = WaitNow {
                    wait: (*wait).clone(),
                    step,
                };
            }
            (PieceOf::More(button), Block::More { rest, open }) => {
                button.set_label(&if *open {
                    "Show less".to_string()
                } else {
                    format!("{rest} more to come")
                });
            }
            _ => {}
        }
    }
}
