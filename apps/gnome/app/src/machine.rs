//! Machine: how busy this computer is and how much of it the agents use, from `machine.status`.
//!
//! Four line graphs (grey: the whole computer, orange: all agents, blue: the chosen agent), a table of
//! agents with a small processor graph each, and for the chosen agent round gauges, its processes and
//! the facts of the day. Core is asked every ten seconds, and only while this page is on screen.

use crate::ctx::{Ctx, UiCommand};
use crate::graph::{
    local_clock, set_sparkline, set_sparkline_to, sparkline_area, LineGraph, RoundGauge,
};
use crate::util::*;
use adw::prelude::*;
use app_core::containers::{self, ContainerColumn, DockerView, Filter};
use app_core::machine::*;
use app_core::state::{AppState, Remote};
use app_core::usage::NOT_AVAILABLE;
use gtk::{gio, glib};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use switchyard_proto::{
    ContainerHealth, DockerStatus, MachineContainer, MachinePeriod, MachineStatus,
};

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
    /// The Containers column is there only while Core reports Docker with containers.
    with_containers: Cell<bool>,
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
    /// The main column: other modules put their cards in it.
    main: gtk::Box,
    running: Rc<crate::running_card::RunningCard>,
    status: adw::StatusPage,
    cards: Vec<Rc<Card>>,
    table: Table,
    side_title: gtk::Label,
    open_agent: gtk::Button,
    effect: gtk::Label,
    gauges: Vec<(Resource, RoundGauge, gtk::Label, gtk::Label)>,
    processes: gtk::Box,
    today: gtk::Box,
    /// The containers under their agents, in the main column.
    containers: Rc<ContainerList>,
    /// The chosen container in the side column, in place of the agent while one is chosen.
    container_detail: gtk::Box,
    agent_card: gtk::Box,
    its_containers: gtk::Box,
    its_containers_panel: gtk::Box,
    processes_panel: gtk::Box,
    docker_panel: gtk::Box,
    docker_engine: gtk::Label,
    docker_body: gtk::Box,
    period: Cell<MachinePeriod>,
    selected: RefCell<Option<String>>,
    /// The container chosen in the list: kept while it runs, gone when it stops.
    selected_container: RefCell<Option<String>>,
    /// This view, for buttons made while drawing.
    this: RefCell<Option<std::rc::Weak<MachineView>>>,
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

/// A name and its figure, the figure on the right.
fn fact_line(name: &str, value: &str) -> gtk::Box {
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let n = label(name);
    n.set_hexpand(true);
    n.set_wrap(true);
    line.append(&n);
    let v = gtk::Label::new(Some(value));
    v.add_css_class("numeric");
    v.set_xalign(1.0);
    v.set_wrap(true);
    if value == NOT_AVAILABLE {
        v.add_css_class("dim-label");
    }
    line.append(&v);
    line
}

/// The icon and colour of a container's state.
fn health_icon(health: ContainerHealth) -> (&'static str, &'static str) {
    match health {
        ContainerHealth::Healthy => ("emblem-ok-symbolic", "success"),
        ContainerHealth::Starting => ("document-open-recent-symbolic", "accent"),
        ContainerHealth::Unhealthy => ("dialog-warning-symbolic", "error"),
        ContainerHealth::None => ("media-record-symbolic", "dim-label"),
    }
}

/// An icon and the word for the state of a container.
fn health_line(health: ContainerHealth) -> gtk::Box {
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 5);
    let (icon, css) = health_icon(health);
    let image = gtk::Image::from_icon_name(icon);
    image.add_css_class(css);
    line.append(&image);
    let text = gtk::Label::new(Some(containers::health_label(health)));
    text.set_ellipsize(gtk::pango::EllipsizeMode::End);
    line.append(&text);
    line
}

/// A cell of the list of containers: its widget, sized for its column.
fn cell(column: ContainerColumn, widget: &impl IsA<gtk::Widget>) -> gtk::Widget {
    let widget = widget.clone().upcast::<gtk::Widget>();
    if column == ContainerColumn::Container {
        widget.set_hexpand(true);
        widget.set_size_request(column.width() - 30, -1);
    } else {
        widget.set_hexpand(false);
        widget.set_size_request(column.width(), -1);
    }
    widget.set_halign(gtk::Align::Fill);
    widget.set_valign(gtk::Align::Center);
    widget
}

fn number_cell(column: ContainerColumn, text: &str) -> gtk::Widget {
    let l = gtk::Label::new(Some(text));
    l.set_xalign(1.0);
    l.add_css_class("numeric");
    l.set_ellipsize(gtk::pango::EllipsizeMode::End);
    cell(column, &l)
}

/// What one row of a group says; the group's header is built separately.
struct GroupHeader {
    title: String,
    summary: String,
    agent: bool,
}

/// The running containers under the agent each belongs to, as one list whose rows can be chosen.
struct ContainerList {
    root: gtk::Box,
    trailing: gtk::Box,
    summary: gtk::Label,
    notice: gtk::Label,
    titles: gtk::Box,
    scroller: gtk::ScrolledWindow,
    list: gtk::ListBox,
    filter: Cell<Filter>,
    /// The group of each row in order, and the groups: what the headers need.
    row_groups: Rc<RefCell<Vec<usize>>>,
    headers: Rc<RefCell<Vec<GroupHeader>>>,
    ids: RefCell<Vec<String>>,
    shown_columns: RefCell<Vec<ContainerColumn>>,
}

impl ContainerList {
    fn new(on_filter: impl Fn(Filter) + 'static) -> Rc<ContainerList> {
        let summary = dim_label("");
        summary.set_ellipsize(gtk::pango::EllipsizeMode::End);
        summary.add_css_class("numeric");
        let filter = segmented(&Filter::ALL.map(Filter::label), 0, move |i| {
            on_filter(Filter::ALL[i])
        });
        filter.set_valign(gtk::Align::Center);
        let trailing = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        trailing.append(&summary);
        trailing.append(&filter);

        let titles = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        titles.set_margin_start(12);
        titles.set_margin_end(12);
        for column in ContainerColumn::ALL {
            let title = dim_label(column.title());
            title.add_css_class("caption-heading");
            title.set_xalign(
                if matches!(
                    column,
                    ContainerColumn::Now | ContainerColumn::Memory | ContainerColumn::UpFor
                ) {
                    1.0
                } else {
                    0.0
                },
            );
            titles.append(&cell(column, &title));
        }
        let list = gtk::ListBox::new();
        list.set_selection_mode(gtk::SelectionMode::Single);
        list.add_css_class("sy-containers");
        let notice = label("");
        notice.set_wrap(true);
        notice.set_visible(false);
        // The columns are chosen from the width this gets, so it must be able to be narrower than all of them.
        let grid = gtk::Box::new(gtk::Orientation::Vertical, 4);
        grid.append(&titles);
        grid.append(&list);
        let scroller = gtk::ScrolledWindow::new();
        scroller.set_child(Some(&grid));
        scroller.set_policy(gtk::PolicyType::External, gtk::PolicyType::Never);
        scroller.set_propagate_natural_height(true);
        let body = gtk::Box::new(gtk::Orientation::Vertical, 4);
        body.append(&notice);
        body.append(&scroller);
        let root = panel("Containers", Some(trailing.upcast_ref()), &body);
        root.set_visible(false);

        let row_groups: Rc<RefCell<Vec<usize>>> = Rc::default();
        let headers: Rc<RefCell<Vec<GroupHeader>>> = Rc::default();
        list.set_header_func({
            let (row_groups, headers) = (row_groups.clone(), headers.clone());
            move |row, _before| {
                let index = row.index().max(0) as usize;
                let groups = row_groups.borrow();
                let starts = index == 0 || groups.get(index) != groups.get(index - 1);
                let header = groups
                    .get(index)
                    .and_then(|g| headers.borrow().get(*g).map(group_header_widget))
                    .filter(|_| starts);
                row.set_header(header.as_ref());
            }
        });
        Rc::new(ContainerList {
            root,
            trailing,
            summary,
            notice,
            titles,
            scroller,
            list,
            filter: Cell::new(Filter::All),
            row_groups,
            headers,
            ids: RefCell::new(vec![]),
            shown_columns: RefCell::new(vec![]),
        })
    }

    /// Says why there is no list: Docker does not run, may not be used, or has nothing running.
    fn show_notice(&self, text: &str) {
        self.root.set_visible(true);
        self.notice.set_text(text);
        self.notice.set_visible(true);
        self.scroller.set_visible(false);
        self.trailing.set_visible(false);
    }

    /// Shows only the columns that fit, so the list never scrolls sideways.
    fn fit(&self) {
        let width = self.scroller.width();
        if width <= 0 {
            return;
        }
        let wanted = containers::container_columns_for_width(width);
        if *self.shown_columns.borrow() == wanted {
            return;
        }
        *self.shown_columns.borrow_mut() = wanted.clone();
        self.apply_columns(&wanted);
    }

    fn apply_columns(&self, shown: &[ContainerColumn]) {
        let mut rows: Vec<gtk::Widget> = vec![self.titles.clone().upcast()];
        let mut child = self.list.first_child();
        while let Some(row) = child {
            child = row.next_sibling();
            if let Some(inner) = row
                .downcast_ref::<gtk::ListBoxRow>()
                .and_then(|r| r.child())
            {
                rows.push(inner);
            }
        }
        for line in rows {
            let mut cell = line.first_child();
            for column in ContainerColumn::ALL {
                let Some(widget) = cell else { break };
                cell = widget.next_sibling();
                widget.set_visible(shown.contains(&column));
            }
        }
    }

    /// Fills the list from `docker`; `chosen` is the container that stays chosen. Returns nothing: choosing
    /// a row is told through the list's own signal, which the caller silences while this runs.
    fn set(
        &self,
        docker: &DockerStatus,
        chosen: Option<&str>,
        agent_name: impl Fn(&str) -> Option<String>,
    ) {
        let groups = containers::groups(docker, self.filter.get(), agent_name);
        let shown: Vec<&MachineContainer> = groups.iter().flat_map(|g| &g.containers).collect();
        self.root.set_visible(true);
        self.trailing.set_visible(true);
        self.scroller.set_visible(!shown.is_empty());
        self.notice.set_text("No containers in this view.");
        self.notice.set_visible(shown.is_empty());
        self.summary.set_text(&containers::summary(&shown));
        while let Some(row) = self.list.first_child() {
            self.list.remove(&row);
        }
        let top = docker
            .containers
            .iter()
            .flat_map(|c| c.cpu_history.iter().flatten().copied())
            .fold(5.0, f64::max);
        let now = chrono::Utc::now();
        let mut ids = vec![];
        let mut row_groups = vec![];
        let mut headers = vec![];
        let mut selected_row = None;
        for (g, group) in groups.iter().enumerate() {
            headers.push(GroupHeader {
                title: group.title.clone(),
                summary: group.summary.clone(),
                agent: group.session_id.is_some(),
            });
            for c in &group.containers {
                let line = gtk::Box::new(gtk::Orientation::Horizontal, 10);
                line.set_margin_start(12);
                line.set_margin_end(12);
                line.set_margin_top(6);
                line.set_margin_bottom(6);
                let name = gtk::Label::new(Some(&c.name));
                name.set_xalign(0.0);
                name.set_ellipsize(gtk::pango::EllipsizeMode::End);
                name.set_tooltip_text(Some(&c.name));
                line.append(&cell(ContainerColumn::Container, &name));
                line.append(&cell(ContainerColumn::State, &health_line(c.health)));
                let image = dim_label(&c.image);
                image.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
                image.set_tooltip_text(Some(&c.image));
                line.append(&cell(ContainerColumn::Image, &image));
                let graph = sparkline_area();
                set_sparkline_to(
                    &graph,
                    c.cpu_history.clone(),
                    top,
                    &format!("Processor history of {}", c.name),
                );
                line.append(&cell(ContainerColumn::Graph, &graph));
                line.append(&number_cell(
                    ContainerColumn::Now,
                    &containers::percent(c.load.cpu_percent),
                ));
                line.append(&number_cell(
                    ContainerColumn::Memory,
                    &containers::memory(c),
                ));
                line.append(&number_cell(
                    ContainerColumn::Ports,
                    &containers::short_ports(c),
                ));
                line.append(&number_cell(
                    ContainerColumn::UpFor,
                    &containers::up_for(c.started_at, now),
                ));
                let row = gtk::ListBoxRow::new();
                row.set_child(Some(&line));
                self.list.append(&row);
                if chosen == Some(c.id.as_str()) {
                    selected_row = Some(row);
                }
                ids.push(c.id.clone());
                row_groups.push(g);
            }
        }
        *self.row_groups.borrow_mut() = row_groups;
        *self.headers.borrow_mut() = headers;
        *self.ids.borrow_mut() = ids;
        self.list.invalidate_headers();
        match selected_row {
            Some(row) => self.list.select_row(Some(&row)),
            None => self.list.unselect_all(),
        }
        // The new rows start with the columns that fit.
        let shown = self.shown_columns.borrow().clone();
        if !shown.is_empty() {
            self.apply_columns(&shown);
        }
    }
}

fn group_header_widget(header: &GroupHeader) -> gtk::Widget {
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    line.set_margin_start(12);
    line.set_margin_end(12);
    line.set_margin_top(12);
    line.set_margin_bottom(4);
    let icon = gtk::Image::from_icon_name(if header.agent {
        "utilities-terminal-symbolic"
    } else {
        "package-x-generic-symbolic"
    });
    if header.agent {
        icon.add_css_class("accent");
    } else {
        icon.add_css_class("dim-label");
    }
    line.append(&icon);
    let title = label(&header.title);
    title.add_css_class("heading");
    title.set_ellipsize(gtk::pango::EllipsizeMode::End);
    title.set_tooltip_text(Some(&header.title));
    line.append(&title);
    let summary = dim_label(&header.summary);
    summary.add_css_class("numeric");
    summary.add_css_class("caption");
    summary.set_hexpand(true);
    summary.set_ellipsize(gtk::pango::EllipsizeMode::End);
    line.append(&summary);
    line.upcast()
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
            (Column::Containers, "Containers", 100),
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
                    Column::Now
                        | Column::Memory
                        | Column::Disk
                        | Column::Containers
                        | Column::Folder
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
                    Column::Containers if line.containers > 0 => line.containers.to_string(),
                    Column::Containers => "–".to_string(),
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
            with_containers: Cell::new(false),
        }
    }

    fn fit(&self) {
        let width = self.scroller.width();
        if width <= 0 {
            return;
        }
        let shown = columns_for_width(width, self.with_containers.get());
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
        let filter_view: Rc<RefCell<Option<std::rc::Weak<MachineView>>>> = Rc::default();
        let containers = ContainerList::new({
            let filter_view = filter_view.clone();
            move |filter| {
                if let Some(view) = filter_view.borrow().as_ref().and_then(|w| w.upgrade()) {
                    view.containers.filter.set(filter);
                    view.draw_all();
                }
            }
        });
        let main = gtk::Box::new(gtk::Orientation::Vertical, 16);
        main.append(&graphs);
        main.append(&table_panel);
        main.append(&containers.root);
        let others = dim_label(app_core::otherhosts::NOT_MEASURED);
        others.add_css_class("caption");
        others.set_visible(false);
        main.append(&others);
        let running = crate::running_card::RunningCard::new(ctx.clone());
        main.append(&running.root);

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
        let container_detail = gtk::Box::new(gtk::Orientation::Vertical, 0);
        container_detail.set_visible(false);
        let its_containers = gtk::Box::new(gtk::Orientation::Vertical, 2);
        let its_containers_panel = panel("Its containers", None, &its_containers);
        its_containers_panel.set_visible(false);
        let processes_panel = panel("Its processes", None, &processes);
        let docker_engine = dim_label("");
        let docker_body = gtk::Box::new(gtk::Orientation::Vertical, 6);
        let docker_panel = panel("Docker", Some(docker_engine.upcast_ref()), &docker_body);
        docker_panel.set_visible(false);
        let side = gtk::Box::new(gtk::Orientation::Vertical, 16);
        side.append(&container_detail);
        side.append(&agent_card);
        side.append(&its_containers_panel);
        side.append(&processes_panel);
        side.append(&panel("This computer today", None, &today));
        side.append(&docker_panel);

        let page = gtk::Box::new(gtk::Orientation::Vertical, 16);
        page.set_margin_top(16);
        page.set_margin_bottom(16);
        page.set_margin_start(16);
        page.set_margin_end(16);
        let columns = two_columns(&main, &side, 1100.0, 380);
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
            main,
            running,
            status,
            cards,
            table,
            side_title,
            open_agent,
            effect,
            gauges,
            processes,
            today,
            containers,
            container_detail,
            agent_card,
            its_containers,
            its_containers_panel,
            processes_panel,
            docker_panel,
            docker_engine,
            docker_body,
            period: Cell::new(saved_period),
            selected: RefCell::new(None),
            selected_container: RefCell::new(None),
            this: RefCell::new(None),
            shown: RefCell::new(None),
            syncing: Cell::new(false),
            timer: RefCell::new(None),
        });

        *filter_view.borrow_mut() = Some(Rc::downgrade(&view));
        *view.this.borrow_mut() = Some(Rc::downgrade(&view));
        let weak = Rc::downgrade(&view);
        view.containers.list.connect_row_selected(move |_, row| {
            let Some(v) = weak.upgrade() else { return };
            if v.syncing.get() {
                return;
            }
            let Some(row) = row else { return };
            let id = v
                .containers
                .ids
                .borrow()
                .get(row.index().max(0) as usize)
                .cloned();
            if let Some(id) = id {
                v.choose_container(&id);
            }
        });
        let weak = Rc::downgrade(&view);
        view.containers
            .scroller
            .add_tick_callback(move |_, _| match weak.upgrade() {
                Some(v) => {
                    v.containers.fit();
                    glib::ControlFlow::Continue
                }
                None => glib::ControlFlow::Break,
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
                    // Choosing an agent puts its own panel back where the container's was.
                    *v.selected_container.borrow_mut() = None;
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

    pub fn add_card(&self, card: &impl IsA<gtk::Widget>) {
        // At the top: only "Left running" comes above, while it has rows.
        self.main.prepend(card);
    }

    pub fn refresh(self: &Rc<Self>, state: &AppState) {
        self.running.refresh(state);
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
        let docker = status.docker.as_ref();
        let docker_view = containers::docker_view(docker);
        self.table
            .with_containers
            .set(matches!(docker_view, DockerView::Running(_)));
        // A chosen container stays chosen while it runs; its agent's row is chosen along with it.
        let chosen_container =
            containers::keep_selection(docker, self.selected_container.borrow().as_deref());
        *self.selected_container.borrow_mut() = chosen_container.clone();
        if let Some(agent) = chosen_container
            .as_deref()
            .and_then(|id| docker?.containers.iter().find(|c| c.id == id))
            .and_then(|c| c.session_id.clone())
            .filter(|agent| lines.iter().any(|l| l.id == *agent))
        {
            *self.selected.borrow_mut() = Some(agent);
        }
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
        self.draw_containers(
            &state,
            docker_view,
            chosen_container.as_deref(),
            chosen.as_deref(),
        );
    }

    /// The list of containers, the chosen one in the side column, and the Docker panel.
    fn draw_containers(
        &self,
        state: &AppState,
        view: DockerView<'_>,
        chosen_container: Option<&str>,
        chosen_agent: Option<&str>,
    ) {
        let agent_name = |id: &str| state.agents.get(id).map(|a| a.name.clone());
        self.docker_panel.set_visible(false);
        let docker = match view {
            DockerView::Hidden => {
                self.containers.root.set_visible(false);
                None
            }
            DockerView::Notice(text) => {
                self.containers.show_notice(text);
                None
            }
            DockerView::Running(docker) => {
                self.syncing.set(true);
                self.containers.set(docker, chosen_container, agent_name);
                self.syncing.set(false);
                clear_box(&self.docker_body);
                self.docker_engine
                    .set_text(&containers::engine_name(docker).unwrap_or_default());
                for (name, value) in containers::docker_facts(docker) {
                    self.docker_body.append(&fact_line(name, &value));
                }
                self.docker_panel.set_visible(true);
                Some(docker)
            }
        };

        // The chosen container takes the place of the agent in the side column.
        let container =
            chosen_container.and_then(|id| docker?.containers.iter().find(|c| c.id == id));
        self.container_detail.set_visible(container.is_some());
        self.agent_card.set_visible(container.is_none());
        self.processes_panel.set_visible(container.is_none());
        match container {
            Some(c) => self.draw_container_detail(state, c),
            None => self.draw_its_containers(docker, chosen_agent),
        }
        if container.is_some() {
            self.its_containers_panel.set_visible(false);
        }
    }

    fn draw_container_detail(&self, state: &AppState, c: &MachineContainer) {
        clear_box(&self.container_detail);
        let body = gtk::Box::new(gtk::Orientation::Vertical, 8);
        let repository = c
            .session_id
            .as_deref()
            .and_then(|id| state.agents.get(id))
            .and_then(|a| a.repo_path.as_deref())
            .and_then(|path| std::path::Path::new(path.trim_end_matches('/')).file_name())
            .map(|name| name.to_string_lossy().into_owned());
        if let Some(id) = c.session_id.clone() {
            let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            let icon = gtk::Image::from_icon_name("utilities-terminal-symbolic");
            icon.add_css_class("accent");
            line.append(&icon);
            let name = label(
                &state
                    .agents
                    .get(&id)
                    .map_or_else(|| "An agent that is gone".to_string(), |a| a.name.clone()),
            );
            name.set_hexpand(true);
            name.set_wrap(true);
            name.add_css_class("heading");
            line.append(&name);
            if state.agents.contains_key(&id) {
                let show = gtk::Button::with_label("Show agent");
                let weak = self.ctx.clone();
                let _ = weak;
                let view = self.this.borrow().clone();
                show.connect_clicked(move |_| {
                    if let Some(v) = view.as_ref().and_then(|w| w.upgrade()) {
                        v.show_agent(&id);
                    }
                });
                line.append(&show);
            }
            body.append(&line);
        }
        let why = label(&containers::why(c, repository.as_deref()));
        why.set_wrap(true);
        why.add_css_class("dim-label");
        body.append(&why);
        body.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        for (name, value) in containers::facts(c, chrono::Utc::now()) {
            body.append(&fact_line(name, &value));
        }
        body.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        for (name, lines) in containers::details(c) {
            let block = gtk::Box::new(gtk::Orientation::Vertical, 1);
            let heading = dim_label(name);
            heading.add_css_class("caption");
            block.append(&heading);
            for text in lines {
                // Text from Docker and Compose files: plain text, which can be selected.
                let l = gtk::Label::new(Some(&text));
                l.set_xalign(0.0);
                l.set_wrap(true);
                l.set_wrap_mode(gtk::pango::WrapMode::WordChar);
                l.set_selectable(true);
                block.append(&l);
            }
            body.append(&block);
        }
        let state_line = health_line(c.health);
        self.container_detail
            .append(&panel(&c.name, Some(state_line.upcast_ref()), &body));
    }

    /// "Its containers": the chosen agent's, each one a way to choose it.
    fn draw_its_containers(&self, docker: Option<&DockerStatus>, agent: Option<&str>) {
        clear_box(&self.its_containers);
        let mine = agent
            .map(|id| containers::containers_of(docker, id))
            .unwrap_or_default();
        self.its_containers_panel.set_visible(!mine.is_empty());
        for c in mine {
            let row = gtk::Button::new();
            row.add_css_class("flat");
            let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            let (icon, css) = health_icon(c.health);
            let image = gtk::Image::from_icon_name(icon);
            image.add_css_class(css);
            line.append(&image);
            let name = label(&c.name);
            name.set_hexpand(true);
            name.set_ellipsize(gtk::pango::EllipsizeMode::End);
            line.append(&name);
            let figures = dim_label(&format!(
                "{} · {}",
                containers::percent(c.load.cpu_percent),
                containers::memory(c)
            ));
            figures.add_css_class("numeric");
            line.append(&figures);
            let chevron = gtk::Image::from_icon_name("go-next-symbolic");
            chevron.add_css_class("dim-label");
            line.append(&chevron);
            row.set_child(Some(&line));
            row.set_tooltip_text(Some("Shows this container"));
            let (view, id) = (self.this.borrow().clone(), c.id.clone());
            row.connect_clicked(move |_| {
                if let Some(v) = view.as_ref().and_then(|w| w.upgrade()) {
                    v.choose_container(&id);
                }
            });
            self.its_containers.append(&row);
        }
    }

    /// For tests: the chosen container, and the containers listed, in order.
    #[cfg(test)]
    pub(crate) fn containers_for_test(&self) -> (Option<String>, Vec<String>) {
        (
            self.selected_container.borrow().clone(),
            self.containers.ids.borrow().clone(),
        )
    }

    /// For tests: the row of the list that is selected, as the container it shows.
    #[cfg(test)]
    pub(crate) fn selected_row_for_test(&self) -> Option<String> {
        let row = self.containers.list.selected_row()?;
        self.containers
            .ids
            .borrow()
            .get(row.index().max(0) as usize)
            .cloned()
    }

    /// For tests: what a click on the filter does.
    #[cfg(test)]
    pub(crate) fn set_filter_for_test(self: &Rc<Self>, filter: Filter) {
        self.containers.filter.set(filter);
        self.draw_all();
    }

    /// For `--screen`: the container that is chosen when the first answer arrives.
    pub fn preselect_container(&self, id: &str) {
        *self.selected_container.borrow_mut() = Some(id.to_string());
    }

    /// Chooses a container; its agent's row is chosen along with it.
    fn choose_container(self: &Rc<Self>, id: &str) {
        if self.selected_container.borrow().as_deref() == Some(id) {
            return;
        }
        *self.selected_container.borrow_mut() = Some(id.to_string());
        self.draw_all();
        self.show_detail();
    }

    /// In a narrow window the side column is under the list: bring the chosen container into view.
    fn show_detail(&self) {
        let detail = self.container_detail.clone();
        glib::idle_add_local_once(move || {
            let Some(scroller) = detail
                .ancestor(gtk::ScrolledWindow::static_type())
                .and_downcast::<gtk::ScrolledWindow>()
            else {
                return;
            };
            let Some(child) = scroller.child() else {
                return;
            };
            let Some(point) = detail.compute_point(&child, &gtk::graphene::Point::new(0.0, 0.0))
            else {
                return;
            };
            let adjustment = scroller.vadjustment();
            let top = f64::from(point.y());
            if top > adjustment.value() + adjustment.page_size() - 80.0 {
                adjustment.set_value(top - 8.0);
            }
        });
    }

    /// Back from a container to the agent it belongs to.
    fn show_agent(self: &Rc<Self>, id: &str) {
        *self.selected.borrow_mut() = Some(id.to_string());
        *self.selected_container.borrow_mut() = None;
        self.draw_all();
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
