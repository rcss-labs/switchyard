//! Machine: how busy this computer is and how much of it the agents use, from `machine.status`.
//!
//! Four line graphs (grey: the whole computer, orange: all agents, blue: the chosen agent), a table of
//! agents with a small processor graph each, and for the chosen agent round gauges, its processes and
//! the facts of the day. Core is asked every ten seconds, and only while this page is on screen.

use crate::ctx::{Ctx, UiCommand};
use crate::graph::{local_clock, set_sparkline, sparkline_area, LineGraph, RoundGauge};
use crate::util::*;
use adw::prelude::*;
use app_core::machine::*;
use app_core::state::{AppState, Remote};
use app_core::usage::NOT_AVAILABLE;
use gtk::{gio, glib};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use switchyard_proto::{MachinePeriod, MachineStatus};

struct Card {
    resource: Resource,
    root: gtk::Box,
    time: gtk::Label,
    value: gtk::Label,
    graph: Rc<LineGraph>,
    total: gtk::Label,
    agents: gtk::Label,
    selected_item: gtk::Box,
    selected_name: gtk::Label,
    selected: gtk::Label,
    series: RefCell<Option<Series>>,
}

struct Table {
    store: gio::ListStore,
    selection: gtk::SingleSelection,
    columns: Vec<(Column, gtk::ColumnViewColumn)>,
    scroller: gtk::ScrolledWindow,
    graph_title: gtk::Label,
}

fn line_of(object: &glib::Object) -> SessionLine {
    object
        .downcast_ref::<glib::BoxedAnyObject>()
        .map(|o| o.borrow::<SessionLine>().clone())
        .expect("rows of the table are agent lines")
}

pub struct MachineView {
    pub root: gtk::Box,
    ctx: Rc<Ctx>,
    stack: gtk::Stack,
    /// Says the figures shown are old when the newest request failed.
    stale: adw::Banner,
    /// Said only while an agent runs on another computer.
    others: gtk::Label,
    status: adw::StatusPage,
    cards: Vec<Rc<Card>>,
    table: Table,
    side_title: gtk::Label,
    open_agent: gtk::Button,
    effect: gtk::Label,
    gauges: Vec<(Resource, RoundGauge, gtk::Label, gtk::Label)>,
    processes: gtk::Box,
    today: gtk::Box,
    period: Cell<MachinePeriod>,
    selected: RefCell<Option<String>>,
    shown: RefCell<Option<Arc<MachineStatus>>>,
    syncing: Cell<bool>,
    timer: RefCell<Option<glib::SourceId>>,
}

fn card(resource: Resource) -> Rc<Card> {
    let root = gtk::Box::new(gtk::Orientation::Vertical, 6);
    root.add_css_class("card");
    root.add_css_class("sy-panel");
    let head = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let title = label(resource.label());
    title.add_css_class("heading");
    let time = dim_label("");
    time.add_css_class("numeric");
    time.set_hexpand(true);
    let value = gtk::Label::new(None);
    value.add_css_class("title-3");
    value.add_css_class("numeric");
    head.append(&title);
    head.append(&time);
    head.append(&value);
    root.append(&head);
    let graph = LineGraph::new(130);
    root.append(&graph.root);

    let legend = gtk::Box::new(gtk::Orientation::Horizontal, 14);
    let item = |css: &str, name: &str| {
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 5);
        line.append(&swatch(css));
        let n = dim_label(name);
        n.set_ellipsize(gtk::pango::EllipsizeMode::End);
        let v = gtk::Label::new(None);
        v.add_css_class("numeric");
        line.append(&n);
        line.append(&v);
        legend.append(&line);
        (line, n, v)
    };
    let (_, _, total) = item("sy-grey", "All");
    let (_, _, agents) = item("sy-claude", "Agents");
    let (selected_item, selected_name, selected) = item("sy-codex", "");
    root.append(&legend);
    Rc::new(Card {
        resource,
        root,
        time,
        value,
        graph,
        total,
        agents,
        selected_item,
        selected_name,
        selected,
        series: RefCell::new(None),
    })
}

impl Table {
    fn new() -> Table {
        let store = gio::ListStore::new::<glib::BoxedAnyObject>();
        let view = gtk::ColumnView::new(None::<gtk::SelectionModel>);
        view.set_show_row_separators(true);
        view.set_reorderable(false);
        view.add_css_class("sy-table");
        view.set_single_click_activate(false);
        let selection = gtk::SingleSelection::new(Some(store.clone()));
        selection.set_autoselect(false);
        selection.set_can_unselect(false);
        view.set_model(Some(&selection));

        let graph_title = gtk::Label::new(Some("Processor, last hour"));
        let mut columns = vec![];
        for (column, title, width) in [
            (Column::Agent, "Agent", 0),
            (Column::State, "State", 110),
            (Column::Graph, "", 150),
            (Column::Now, "Now", 70),
            (Column::Memory, "Memory", 90),
            (Column::Disk, "Disk", 100),
            (Column::Folder, "Folder", 90),
        ] {
            let factory = gtk::SignalListItemFactory::new();
            factory.connect_setup(move |_, item| {
                let item = item.downcast_ref::<gtk::ListItem>().expect("a list item");
                if column == Column::Graph {
                    item.set_child(Some(&sparkline_area()));
                    return;
                }
                let text = gtk::Label::new(None);
                let numeric = matches!(
                    column,
                    Column::Now | Column::Memory | Column::Disk | Column::Folder
                );
                text.set_xalign(if numeric { 1.0 } else { 0.0 });
                text.set_ellipsize(gtk::pango::EllipsizeMode::End);
                if column == Column::Agent {
                    text.set_width_chars(8);
                }
                if numeric {
                    text.add_css_class("numeric");
                }
                item.set_child(Some(&text));
            });
            factory.connect_bind(move |_, item| {
                let item = item.downcast_ref::<gtk::ListItem>().expect("a list item");
                let (Some(child), Some(object)) = (item.child(), item.item()) else {
                    return;
                };
                let line = line_of(&object);
                if column == Column::Graph {
                    if let Some(area) = child.downcast_ref::<gtk::DrawingArea>() {
                        set_sparkline(
                            area,
                            line.cpu_history.clone(),
                            &format!("Processor history of {}", line.name),
                        );
                    }
                    return;
                }
                let Some(text) = child.downcast_ref::<gtk::Label>() else {
                    return;
                };
                let value = match column {
                    Column::Agent => line.name.clone(),
                    Column::State => line.state_text.clone(),
                    Column::Now => format_value(Resource::Processor, line.cpu_now),
                    Column::Memory => format_value(Resource::Memory, line.memory_now),
                    Column::Disk => format_value(Resource::Disk, line.disk_now),
                    Column::Folder => line
                        .folder_bytes
                        .map(|b| format_bytes(b as f64))
                        .unwrap_or_else(|| NOT_AVAILABLE.into()),
                    Column::Graph => String::new(),
                };
                text.set_tooltip_text((column == Column::Agent).then_some(value.as_str()));
                if value == NOT_AVAILABLE {
                    text.add_css_class("dim-label");
                } else {
                    text.remove_css_class("dim-label");
                }
                text.set_text(&value);
            });
            let col = gtk::ColumnViewColumn::new(Some(title), Some(factory));
            if column == Column::Agent {
                col.set_expand(true);
            } else {
                col.set_fixed_width(width);
            }
            col.set_resizable(false);
            view.append_column(&col);
            columns.push((column, col));
        }
        let scroller = gtk::ScrolledWindow::new();
        scroller.set_child(Some(&view));
        scroller.set_hscrollbar_policy(gtk::PolicyType::Never);
        scroller.set_vscrollbar_policy(gtk::PolicyType::Never);
        scroller.set_propagate_natural_height(true);
        scroller.set_hexpand(true);
        Table {
            store,
            selection,
            columns,
            scroller,
            graph_title,
        }
    }

    fn fit(&self) {
        let width = self.scroller.width();
        if width <= 0 {
            return;
        }
        let shown = columns_for_width(width);
        for (column, widget) in &self.columns {
            widget.set_visible(shown.contains(column));
        }
    }
}

impl MachineView {
    pub fn new(ctx: Rc<Ctx>) -> Rc<MachineView> {
        let saved_period = ctx
            .view
            .borrow()
            .machine_period
            .as_deref()
            .and_then(period_from_name)
            .unwrap_or(MachinePeriod::Hour);
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let bar = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        bar.set_margin_start(16);
        bar.set_margin_end(16);
        bar.set_margin_top(8);
        bar.set_margin_bottom(8);
        let periods = [MachinePeriod::Hour, MachinePeriod::Day];
        bar.append(&segmented(
            &periods.map(period_label),
            periods.iter().position(|p| *p == saved_period).unwrap_or(0),
            {
                let ctx = ctx.clone();
                move |i| ctx.command(UiCommand::MachinePeriod(periods[i]))
            },
        ));
        root.append(&bar);
        root.append(&gtk::Separator::new(gtk::Orientation::Horizontal));

        let status = adw::StatusPage::new();
        status.set_icon_name(Some("computer-symbolic"));

        let cards: Vec<Rc<Card>> = Resource::ALL.into_iter().map(card).collect();
        let graphs = gtk::FlowBox::new();
        graphs.set_selection_mode(gtk::SelectionMode::None);
        graphs.set_homogeneous(true);
        graphs.set_min_children_per_line(1);
        graphs.set_max_children_per_line(2);
        graphs.set_column_spacing(12);
        graphs.set_row_spacing(12);
        for c in &cards {
            graphs.append(&c.root);
        }

        let table = Table::new();
        let table_panel = panel("Agents on this computer", None, &table.scroller);
        let main = gtk::Box::new(gtk::Orientation::Vertical, 16);
        main.append(&graphs);
        main.append(&table_panel);
        let others = dim_label(app_core::otherhosts::NOT_MEASURED);
        others.add_css_class("caption");
        others.set_visible(false);
        main.append(&others);

        let side_title = gtk::Label::new(None);
        side_title.set_xalign(0.0);
        side_title.set_hexpand(true);
        side_title.set_wrap(true);
        side_title.add_css_class("heading");
        let open_agent = gtk::Button::with_label("Open agent");
        let effect = gtk::Label::new(None);
        effect.set_xalign(0.0);
        effect.set_wrap(true);
        effect.add_css_class("dim-label");
        let gauge_row = gtk::FlowBox::new();
        gauge_row.set_selection_mode(gtk::SelectionMode::None);
        gauge_row.set_homogeneous(true);
        gauge_row.set_min_children_per_line(2);
        gauge_row.set_max_children_per_line(4);
        gauge_row.set_column_spacing(8);
        gauge_row.set_row_spacing(8);
        let mut gauges = vec![];
        for resource in Resource::ALL {
            let column = gtk::Box::new(gtk::Orientation::Vertical, 4);
            let gauge = RoundGauge::new();
            column.append(&gauge.root);
            let name = gtk::Label::new(Some(resource.label()));
            let value = dim_label("");
            value.set_halign(gtk::Align::Center);
            value.add_css_class("caption");
            value.add_css_class("numeric");
            column.append(&name);
            column.append(&value);
            gauge_row.append(&column);
            gauges.push((resource, gauge, name, value));
        }
        let agent_body = gtk::Box::new(gtk::Orientation::Vertical, 12);
        agent_body.append(&effect);
        agent_body.append(&gauge_row);
        let agent_card = panel("", Some(open_agent.upcast_ref()), &agent_body);
        // The heading of the card is the agent's name, which changes: swap the placeholder label.
        if let Some(head) = agent_card.first_child().and_downcast::<gtk::Box>() {
            if let Some(old) = head.first_child() {
                head.remove(&old);
                head.prepend(&side_title);
            }
        }
        let processes = gtk::Box::new(gtk::Orientation::Vertical, 6);
        let today = gtk::Box::new(gtk::Orientation::Vertical, 6);
        let side = gtk::Box::new(gtk::Orientation::Vertical, 16);
        side.append(&agent_card);
        side.append(&panel("Its processes", None, &processes));
        side.append(&panel("This computer today", None, &today));

        let page = gtk::Box::new(gtk::Orientation::Vertical, 16);
        page.set_margin_top(16);
        page.set_margin_bottom(16);
        page.set_margin_start(16);
        page.set_margin_end(16);
        let columns = two_columns(&main, &side, 1300.0, 400);
        // A very wide window shows the four graphs side by side, and taller graphs.
        let wide = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
            adw::BreakpointConditionLengthType::MinWidth,
            2200.0,
            adw::LengthUnit::Px,
        ));
        wide.add_setter(&graphs, "max-children-per-line", Some(&4u32.to_value()));
        columns.add_breakpoint(wide);
        // A taller window gives the graphs more room.
        for (min_height, graph_height) in [(950.0, 190i32), (1250.0, 260)] {
            let tall = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
                adw::BreakpointConditionLengthType::MinHeight,
                min_height,
                adw::LengthUnit::Px,
            ));
            for c in &cards {
                tall.add_setter(
                    &c.graph.area,
                    "content-height",
                    Some(&graph_height.to_value()),
                );
            }
            columns.add_breakpoint(tall);
        }
        page.append(&columns);

        let stack = gtk::Stack::new();
        stack.set_vexpand(true);
        stack.add_named(&scrolled(&page), Some("content"));
        stack.add_named(&status, Some("status"));
        // Shown over the old figures when the newest request failed.
        let stale = adw::Banner::new("");
        stale.set_use_markup(false);
        root.append(&stale);
        root.append(&stack);

        let view = Rc::new(MachineView {
            root,
            ctx,
            stack,
            stale,
            others,
            status,
            cards,
            table,
            side_title,
            open_agent,
            effect,
            gauges,
            processes,
            today,
            period: Cell::new(saved_period),
            selected: RefCell::new(None),
            shown: RefCell::new(None),
            syncing: Cell::new(false),
            timer: RefCell::new(None),
        });

        for c in &view.cards {
            let weak = Rc::downgrade(&view);
            c.graph.connect_hover(move |index| {
                if let Some(v) = weak.upgrade() {
                    v.hover(index);
                }
            });
        }
        let weak = Rc::downgrade(&view);
        view.table
            .selection
            .connect_selected_notify(move |selection| {
                let Some(v) = weak.upgrade() else { return };
                if v.syncing.get() {
                    return;
                }
                if let Some(object) = selection.selected_item() {
                    *v.selected.borrow_mut() = Some(line_of(&object).id);
                    v.draw_all();
                }
            });
        let weak = Rc::downgrade(&view);
        view.open_agent.connect_clicked(move |_| {
            if let Some(v) = weak.upgrade() {
                if let Some(id) = v.selected.borrow().clone() {
                    v.ctx.command(UiCommand::OpenAgent(id, None));
                }
            }
        });
        let weak = Rc::downgrade(&view);
        view.table
            .scroller
            .add_tick_callback(move |_, _| match weak.upgrade() {
                Some(v) => {
                    v.table.fit();
                    glib::ControlFlow::Continue
                }
                None => glib::ControlFlow::Break,
            });
        let weak = Rc::downgrade(&view);
        view.root.connect_map(move |_| {
            if let Some(v) = weak.upgrade() {
                v.start();
            }
        });
        let weak = Rc::downgrade(&view);
        view.root.connect_unmap(move |_| {
            if let Some(v) = weak.upgrade() {
                if let Some(id) = v.timer.borrow_mut().take() {
                    id.remove();
                }
            }
        });
        view
    }

    fn start(self: &Rc<Self>) {
        self.fetch();
        if self.timer.borrow().is_none() {
            let weak = Rc::downgrade(self);
            let id = glib::timeout_add_seconds_local(POLL_SECONDS, move || match weak.upgrade() {
                Some(v) if v.root.is_mapped() => {
                    v.fetch();
                    glib::ControlFlow::Continue
                }
                _ => glib::ControlFlow::Break,
            });
            *self.timer.borrow_mut() = Some(id);
        }
    }

    fn fetch(&self) {
        self.ctx.controller.load_machine(self.period.get());
    }

    pub fn set_period(self: &Rc<Self>, period: MachinePeriod) {
        self.period.set(period);
        self.ctx.view.borrow_mut().machine_period = Some(period_name(period).into());
        self.ctx.save_view();
        self.table.graph_title.set_text(&format!(
            "Processor, {}",
            period_label(period).to_lowercase()
        ));
        if let Some((_, col)) = self.table.columns.iter().find(|(c, _)| *c == Column::Graph) {
            col.set_title(Some(&format!(
                "Processor, {}",
                period_label(period).to_lowercase()
            )));
        }
        self.fetch();
    }

    /// The first agent while none is chosen, so the side panel is never empty without a reason.
    fn show_status(&self, icon: &str, title: &str, text: &str) {
        self.status.set_icon_name(Some(icon));
        self.status.set_title(title);
        // A status page reads its description as markup, and Core's error texts are not markup.
        self.status
            .set_description(Some(&gtk::glib::markup_escape_text(text)));
        self.stack.set_visible_child_name("status");
    }

    fn set_stale(&self, reason: Option<&str>) {
        if let Some(reason) = reason {
            self.stale
                .set_title(&app_core::viewmodel::stale_message(reason));
        }
        self.stale.set_revealed(reason.is_some());
    }

    pub fn refresh(self: &Rc<Self>, state: &AppState) {
        self.set_stale(state.machine.stale_reason());
        let note = app_core::otherhosts::not_measured(state.agents.values());
        self.others.set_visible(note.is_some());
        let status = match &state.machine {
            Remote::NotAsked => {
                self.show_status(
                    "computer-symbolic",
                    "Loading",
                    "Asking Switchyard Core how busy this computer is.",
                );
                return;
            }
            Remote::Unsupported => {
                self.show_status("computer-symbolic", "Machine load is not available", "This version of Switchyard Core cannot measure this computer yet. Update Core to use this page.");
                return;
            }
            Remote::Failed(message) => {
                self.show_status(
                    "dialog-warning-symbolic",
                    "The machine could not be measured",
                    message,
                );
                return;
            }
            Remote::Loaded(status) | Remote::Stale(status, _) => status.clone(),
        };
        if let Some(message) = collecting_message(&status) {
            self.show_status("computer-symbolic", "Collecting data", message);
            return;
        }
        let same = self
            .shown
            .borrow()
            .as_ref()
            .is_some_and(|old| Arc::ptr_eq(old, &status));
        *self.shown.borrow_mut() = Some(status);
        self.stack.set_visible_child_name("content");
        if !same {
            self.draw_all();
        }
        // Agent names and states come from the agents list, which changes without a new sample.
        if same {
            self.draw_all();
        }
    }

    fn draw_all(self: &Rc<Self>) {
        let state = self.ctx.controller.snapshot();
        let Some(status) = self.shown.borrow().clone() else {
            return;
        };
        let lines = session_lines(&status, &state.agents);
        let chosen = default_selection(&lines, self.selected.borrow().as_deref());
        *self.selected.borrow_mut() = chosen.clone();
        let selected_name = chosen
            .as_ref()
            .and_then(|id| lines.iter().find(|l| l.id == *id))
            .map(|l| l.name.clone());
        let period = self.period.get();

        for card in &self.cards {
            let series = series(&status, card.resource, chosen.as_deref());
            let description = describe(card.resource, period, &series, selected_name.as_deref());
            card.graph.set(
                card.resource,
                series.clone(),
                chosen.is_some(),
                &description,
            );
            card.selected_item.set_visible(chosen.is_some());
            card.selected_name
                .set_text(selected_name.as_deref().unwrap_or(""));
            *card.series.borrow_mut() = Some(series);
            self.readout(card, None);
        }

        // Table: keep the chosen row chosen.
        self.syncing.set(true);
        let items: Vec<glib::BoxedAnyObject> = lines
            .iter()
            .cloned()
            .map(glib::BoxedAnyObject::new)
            .collect();
        self.table
            .store
            .splice(0, self.table.store.n_items(), &items);
        if let Some(position) = chosen
            .as_ref()
            .and_then(|id| lines.iter().position(|l| l.id == *id))
        {
            self.table.selection.set_selected(position as u32);
        }
        self.syncing.set(false);

        self.draw_side(&status, chosen.as_deref(), selected_name.as_deref());
    }

    fn draw_side(&self, status: &MachineStatus, chosen: Option<&str>, name: Option<&str>) {
        clear_box(&self.processes);
        clear_box(&self.today);
        let Some(id) = chosen else {
            self.side_title.set_text("No agent on this computer");
            self.open_agent.set_visible(false);
            self.effect.set_text("Agents running on this computer appear here with their share of its processor, memory, disk and network.");
            for (_, gauge, _, value) in &self.gauges {
                gauge.set(None, "", "");
                value.set_text("");
            }
            self.processes.append(&dim_label("Nothing running."));
            self.draw_today(status);
            return;
        };
        self.open_agent.set_visible(true);
        self.side_title.set_text(name.unwrap_or(id));
        self.effect.set_text(
            &effect_sentence(status, id)
                .unwrap_or_else(|| format!("Its processor figure is {NOT_AVAILABLE} right now.")),
        );
        for (gauge, (resource, widget, _, value)) in
            gauges(status, id).into_iter().zip(&self.gauges)
        {
            debug_assert_eq!(gauge.resource, *resource);
            widget.set(
                gauge.fraction,
                &gauge.percent_text,
                &format!(
                    "{}: {}, {} of the whole computer",
                    resource.label(),
                    gauge.value_text,
                    if gauge.fraction.is_some() {
                        &gauge.percent_text
                    } else {
                        "share not available"
                    }
                ),
            );
            value.set_text(&gauge.value_text);
        }
        let lines = process_lines(status, id);
        if lines.is_empty() {
            self.processes.append(&dim_label("No processes reported."));
        }
        for line in &lines {
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            let text = gtk::Box::new(gtk::Orientation::Vertical, 0);
            text.set_hexpand(true);
            let n = label(&line.name);
            n.set_ellipsize(gtk::pango::EllipsizeMode::End);
            text.append(&n);
            let d = dim_label(&line.detail);
            d.add_css_class("caption");
            text.append(&d);
            row.append(&text);
            let cpu = gtk::Label::new(Some(&line.cpu_text));
            cpu.add_css_class("numeric");
            cpu.set_valign(gtk::Align::Center);
            row.append(&cpu);
            self.processes.append(&row);
        }
        if let Some(count) = process_count(status, id) {
            let total = dim_label(&format!("{count} processes in all"));
            total.add_css_class("caption");
            self.processes.append(&total);
        }
        self.draw_today(status);
    }

    fn draw_today(&self, status: &MachineStatus) {
        for (name, value) in today_facts(status, local_clock) {
            let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            let n = label(&name);
            n.set_hexpand(true);
            line.append(&n);
            let v = gtk::Label::new(Some(&value));
            v.add_css_class("numeric");
            if value == NOT_AVAILABLE {
                v.add_css_class("dim-label");
            }
            line.append(&v);
            self.today.append(&line);
        }
    }

    /// The header and legend of a card show the newest sample, or the one under the pointer.
    fn readout(&self, card: &Card, hover: Option<usize>) {
        let series = card.series.borrow();
        let Some(series) = series.as_ref() else {
            return;
        };
        let Some(now) = app_core::machine::readout(series, hover) else {
            return;
        };
        let r = card.resource;
        card.time.set_text(&if hover.is_some() {
            local_clock(now.at)
        } else {
            String::new()
        });
        card.value.set_text(&format_value(r, now.total));
        card.total.set_text(&format_value(r, now.total));
        card.agents.set_text(&format_value(r, now.agents));
        card.selected.set_text(&format_value(r, now.selected));
    }

    fn hover(&self, index: Option<usize>) {
        for card in &self.cards {
            card.graph.hover_to(index);
            self.readout(card, index);
        }
    }
}
