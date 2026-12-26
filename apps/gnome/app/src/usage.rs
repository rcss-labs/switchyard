//! Usage: what the agents cost and how long they worked, from `usage.history`.
//!
//! Figures, a chart per day, who took the most, what was done and a table of agents. A figure Core
//! does not have reads "Not available"; an empty period says what will appear and when.

use crate::ctx::Ctx;
use crate::graph::{
    model_css, set_share_bar, set_trend, share_bar, sparkline_area, BarChart, Fill,
};
use crate::limits_view::LimitsCard;
use crate::util::*;
use adw::prelude::*;
use app_core::agent_kinds::Kind;
use app_core::api_types::UsageHistory;
use app_core::modelusage::*;
use app_core::state::{AppState, Remote};
use app_core::usage::*;
use gtk::{gio, glib};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

const PERIODS: [(u32, &str); 3] = [(7, "7 days"), (30, "30 days"), (90, "90 days")];
const REFRESH_SECONDS: u32 = 60;

pub struct UsageView {
    pub root: gtk::Box,
    ctx: Rc<Ctx>,
    stack: gtk::Stack,
    limits: Rc<LimitsCard>,
    alone: Rc<LimitsCard>,
    plans: gtk::ScrolledWindow,
    /// Says the figures shown are old when the newest request failed.
    stale: adw::Banner,
    status: adw::StatusPage,
    figures: gtk::FlowBox,
    chart: Rc<BarChart>,
    chart_title: gtk::Label,
    no_chart: gtk::Label,
    legend: gtk::Box,
    note: gtk::Label,
    shares: gtk::Box,
    facts: gtk::Box,
    table: Table,
    models_table: ModelTable,
    models_panel: gtk::Box,
    detail: ModelDetail,
    days: Cell<u32>,
    metric: Cell<Metric>,
    split: Cell<Split>,
    grouping: Cell<Grouping>,
    /// The answers the report was made from, and the report of the period and of its models.
    report: RefCell<Option<Report>>,
    selected_model: RefCell<Option<String>>,
    syncing: Cell<bool>,
    timer: RefCell<Option<glib::SourceId>>,
}

struct Report {
    history: Arc<UsageHistory>,
    /// The answer for twice the days, when it was usable.
    with_before: Option<Arc<UsageHistory>>,
    usage: UsageReport,
    models: ModelReport,
}

struct Table {
    store: gio::ListStore,
    columns: Vec<(AgentColumn, gtk::ColumnViewColumn)>,
    scroller: gtk::ScrolledWindow,
}

fn row_of(object: &glib::Object) -> AgentRow {
    object
        .downcast_ref::<glib::BoxedAnyObject>()
        .map(|o| o.borrow::<AgentRow>().clone())
        .expect("rows of the table are agent rows")
}

fn cell_text(column: AgentColumn, row: &AgentRow) -> String {
    match column {
        AgentColumn::Agent => row.name.clone(),
        AgentColumn::Tool => row
            .tool
            .map_or(
                app_core::usage::NOT_AVAILABLE,
                app_core::viewmodel::agent_kind_label,
            )
            .to_string(),
        AgentColumn::Repository => row.repository.clone(),
        AgentColumn::Model => row.model_text(),
        AgentColumn::Result => row.result.clone(),
        AgentColumn::Worked => format_hours(row.worked_seconds),
        AgentColumn::Waited => format_hours(row.waited_seconds),
        AgentColumn::Cost => format_figure(Metric::Cost, row.totals.cost_usd),
        AgentColumn::Tokens => format_figure(Metric::Tokens, row.totals.value(Metric::Tokens)),
    }
}

impl Table {
    fn new() -> Table {
        let store = gio::ListStore::new::<glib::BoxedAnyObject>();
        let view = gtk::ColumnView::new(None::<gtk::SelectionModel>);
        view.set_show_row_separators(true);
        view.set_reorderable(false);
        view.add_css_class("sy-table");
        // A figure that is not available comes last whichever way the column is sorted; GTK flips the
        // answer of a sorter when the column is descending, so the sorter needs to know which way it is.
        let descending = Rc::new(Cell::new(false));
        if let Some(sorter) = view.sorter().and_downcast::<gtk::ColumnViewSorter>() {
            let descending = descending.clone();
            sorter.connect_changed(move |sorter, _| {
                descending.set(sorter.primary_sort_order() == gtk::SortType::Descending);
            });
        }
        let sorted = gtk::SortListModel::new(Some(store.clone()), view.sorter());
        view.set_model(Some(&gtk::NoSelection::new(Some(sorted))));

        use AgentColumn::*;
        let mut columns = vec![];
        for (column, width, numeric) in [
            (Agent, 0, false),
            (Tool, 100, false),
            (Repository, 100, false),
            (Model, 110, false),
            (Result, 100, false),
            (Worked, 112, true),
            (Waited, 122, true),
            (Cost, 90, true),
        ] {
            let factory = gtk::SignalListItemFactory::new();
            factory.connect_setup(move |_, item| {
                let item = item.downcast_ref::<gtk::ListItem>().expect("a list item");
                let text = gtk::Label::new(None);
                text.set_xalign(if numeric { 1.0 } else { 0.0 });
                text.set_ellipsize(gtk::pango::EllipsizeMode::End);
                text.set_width_chars(if column == Agent { 8 } else { 0 });
                if numeric {
                    text.add_css_class("numeric");
                }
                item.set_child(Some(&text));
            });
            factory.connect_bind(move |_, item| {
                let item = item.downcast_ref::<gtk::ListItem>().expect("a list item");
                let (Some(text), Some(object)) =
                    (item.child().and_downcast::<gtk::Label>(), item.item())
                else {
                    return;
                };
                let row = row_of(&object);
                let value = cell_text(column, &row);
                text.set_tooltip_text((column == Agent).then_some(value.as_str()));
                if (column == Worked && row.worked_seconds.is_none())
                    || (column == Waited && row.waited_seconds.is_none())
                    || (column == Model && row.models.is_empty())
                    || (column == Cost && row.totals.cost_usd.is_none())
                    || (column == Tokens && row.totals.tokens.is_none())
                {
                    text.add_css_class("dim-label");
                } else {
                    text.remove_css_class("dim-label");
                }
                text.set_text(&value);
            });
            let col = gtk::ColumnViewColumn::new(Some(column.title()), Some(factory));
            let descending = descending.clone();
            col.set_sorter(Some(&gtk::CustomSorter::new(move |a, b| {
                let descending = descending.get();
                let shown = compare_agents(column, !descending, &row_of(a), &row_of(b));
                if descending { shown.reverse() } else { shown }.into()
            })));
            if column == Agent {
                col.set_expand(true);
            } else {
                col.set_fixed_width(width);
            }
            col.set_resizable(false);
            view.append_column(&col);
            columns.push((column, col));
        }
        if let Some((_, cost)) = columns.iter().find(|(c, _)| *c == Cost) {
            view.sort_by_column(Some(cost), gtk::SortType::Descending);
        }
        let scroller = gtk::ScrolledWindow::new();
        scroller.set_child(Some(&view));
        scroller.set_hscrollbar_policy(gtk::PolicyType::Never);
        scroller.set_vscrollbar_policy(gtk::PolicyType::Never);
        scroller.set_propagate_natural_height(true);
        scroller.set_hexpand(true);
        Table {
            store,
            columns,
            scroller,
        }
    }

    fn set(&self, rows: &[AgentRow]) {
        let items: Vec<glib::BoxedAnyObject> = rows
            .iter()
            .cloned()
            .map(glib::BoxedAnyObject::new)
            .collect();
        self.store.splice(0, self.store.n_items(), &items);
    }

    /// Hides the columns that do not fit, so the table never scrolls sideways.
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

/// One row of the list of models.
#[derive(Clone)]
struct ModelRow {
    model: ModelUsage,
    colour: Option<u32>,
    total_cost: f64,
    /// The highest day of any model, so the small lines share one scale.
    top: f64,
    metric: Metric,
}

fn model_row_of(object: &glib::Object) -> ModelRow {
    object
        .downcast_ref::<glib::BoxedAnyObject>()
        .map(|o| o.borrow::<ModelRow>().clone())
        .expect("rows of the list are model rows")
}

struct ModelTable {
    store: gio::ListStore,
    selection: gtk::SingleSelection,
    columns: Vec<(ModelColumn, gtk::ColumnViewColumn)>,
    scroller: gtk::ScrolledWindow,
}

fn model_cell_text(column: ModelColumn, row: &ModelRow) -> String {
    let model = &row.model;
    match column {
        ModelColumn::Model | ModelColumn::PerDay => model.name.clone(),
        // "$3.00+" when part of the cost had no price.
        ModelColumn::Cost => model
            .cost_text_short()
            .unwrap_or_else(|| NOT_AVAILABLE.to_string()),
        ModelColumn::Share => model.cost.map_or_else(
            || NOT_AVAILABLE.to_string(),
            |c| {
                percent_text(Some(if row.total_cost > 0.0 {
                    c / row.total_cost
                } else {
                    0.0
                }))
            },
        ),
        ModelColumn::NewInput => app_core::viewmodel::format_tokens(model.input),
        ModelColumn::FromCache => app_core::viewmodel::format_tokens(model.cache_read),
        ModelColumn::ToCache if model.cache_write > 0 => {
            app_core::viewmodel::format_tokens(model.cache_write)
        }
        ModelColumn::ToCache => "–".to_string(),
        ModelColumn::Output => app_core::viewmodel::format_tokens(model.output),
        ModelColumn::Agents => model.agents.len().to_string(),
    }
}

impl ModelTable {
    fn new() -> ModelTable {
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
        let mut columns = vec![];
        for column in [
            ModelColumn::Model,
            ModelColumn::PerDay,
            ModelColumn::Cost,
            ModelColumn::Share,
            ModelColumn::NewInput,
            ModelColumn::FromCache,
            ModelColumn::ToCache,
            ModelColumn::Output,
            ModelColumn::Agents,
        ] {
            let numeric = !matches!(column, ModelColumn::Model | ModelColumn::PerDay);
            let factory = gtk::SignalListItemFactory::new();
            factory.connect_setup(move |_, item| {
                let item = item.downcast_ref::<gtk::ListItem>().expect("a list item");
                match column {
                    ModelColumn::PerDay => item.set_child(Some(&sparkline_area())),
                    ModelColumn::Model => {
                        let line = gtk::Box::new(gtk::Orientation::Horizontal, 6);
                        line.append(&swatch("sy-neutral"));
                        let name = gtk::Label::new(None);
                        name.set_xalign(0.0);
                        name.set_ellipsize(gtk::pango::EllipsizeMode::End);
                        line.append(&name);
                        item.set_child(Some(&line));
                    }
                    _ => {
                        let text = gtk::Label::new(None);
                        text.set_xalign(if numeric { 1.0 } else { 0.0 });
                        text.add_css_class("numeric");
                        item.set_child(Some(&text));
                    }
                }
            });
            factory.connect_bind(move |_, item| {
                let item = item.downcast_ref::<gtk::ListItem>().expect("a list item");
                let (Some(child), Some(object)) = (item.child(), item.item()) else {
                    return;
                };
                let row = model_row_of(&object);
                match column {
                    ModelColumn::PerDay => {
                        if let Some(area) = child.downcast_ref::<gtk::DrawingArea>() {
                            set_trend(
                                area,
                                row.model
                                    .days
                                    .iter()
                                    .map(|d| row.model.day_value(d, row.metric))
                                    .collect(),
                                row.top,
                                row.colour,
                                &format!("{} per day", row.model.name),
                            );
                        }
                    }
                    ModelColumn::Model => {
                        if let Some(line) = child.downcast_ref::<gtk::Box>() {
                            if let Some(dot) = line.first_child().and_downcast::<gtk::Box>() {
                                set_model_swatch(&dot, row.colour);
                            }
                            if let Some(name) = line.last_child().and_downcast::<gtk::Label>() {
                                name.set_text(&row.model.name);
                                name.set_tooltip_text(Some(&row.model.name));
                            }
                        }
                    }
                    _ => {
                        if let Some(text) = child.downcast_ref::<gtk::Label>() {
                            let value = model_cell_text(column, &row);
                            if value == NOT_AVAILABLE {
                                text.add_css_class("dim-label");
                            } else {
                                text.remove_css_class("dim-label");
                            }
                            text.set_text(&value);
                        }
                    }
                }
            });
            let col = gtk::ColumnViewColumn::new(Some(column.title()), Some(factory));
            if column == ModelColumn::Model {
                col.set_expand(true);
            } else {
                col.set_fixed_width(column.width());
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
        ModelTable {
            store,
            selection,
            columns,
            scroller,
        }
    }

    /// Hides the columns that do not fit, so the list never scrolls sideways.
    fn fit(&self) {
        let width = self.scroller.width();
        if width <= 0 {
            return;
        }
        let shown = model_columns_for_width(width);
        for (column, widget) in &self.columns {
            widget.set_visible(shown.contains(column));
        }
    }
}

/// The chosen model: how it compares, what its tokens were, and the agents that used it.
struct ModelDetail {
    root: gtk::Box,
    title: gtk::Label,
    tool: gtk::Label,
    summary: gtk::Label,
    readout_name: gtk::Label,
    readout_value: gtk::Label,
    chart: Rc<BarChart>,
    parts_bar: gtk::DrawingArea,
    parts: gtk::Box,
    facts: gtk::Box,
    agents_title: gtk::Label,
    agents: gtk::Box,
    agents_panel: gtk::Box,
}

/// How strongly the colour of a model is drawn for each of the four kinds of its tokens.
const TOKEN_PARTS: [(&str, f64); 4] = [
    ("Read from cache", 0.3),
    ("Written to cache", 0.55),
    ("New input", 0.78),
    ("Output", 1.0),
];

impl ModelDetail {
    fn new() -> ModelDetail {
        let title = label("");
        title.add_css_class("heading");
        title.set_hexpand(true);
        title.set_wrap(true);
        let tool = dim_label("");
        let summary = label("");
        summary.set_wrap(true);
        summary.add_css_class("dim-label");
        let readout_name = dim_label("");
        let readout_value = gtk::Label::new(None);
        readout_value.add_css_class("numeric");
        let readout = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        readout_name.set_hexpand(true);
        readout.append(&readout_name);
        readout.append(&readout_value);
        let chart = BarChart::without_axis(90);
        chart.set_dates_margin(0);
        let parts_title = label("What its tokens were");
        parts_title.add_css_class("heading");
        let parts_bar = share_bar();
        let parts = gtk::Box::new(gtk::Orientation::Vertical, 4);
        let facts = gtk::Box::new(gtk::Orientation::Vertical, 6);
        let body = gtk::Box::new(gtk::Orientation::Vertical, 10);
        body.append(&summary);
        body.append(&readout);
        body.append(&chart.root);
        body.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        body.append(&parts_title);
        body.append(&parts_bar);
        body.append(&parts);
        body.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        body.append(&facts);
        let card = panel("", Some(tool.upcast_ref()), &body);
        // The heading of the card is the model's name, which changes: swap the placeholder label.
        if let Some(head) = card.first_child().and_downcast::<gtk::Box>() {
            if let Some(old) = head.first_child() {
                head.remove(&old);
                head.prepend(&title);
            }
        }
        let agents_title = label("");
        let agents = gtk::Box::new(gtk::Orientation::Vertical, 10);
        let agents_panel = panel("", None, &agents);
        // The same swap: "Agents that used" and the model's name.
        if let Some(head) = agents_panel.first_child().and_downcast::<gtk::Box>() {
            if let Some(old) = head.first_child() {
                head.remove(&old);
                agents_title.add_css_class("heading");
                agents_title.set_wrap(true);
                head.prepend(&agents_title);
            }
        }
        let root = gtk::Box::new(gtk::Orientation::Vertical, 16);
        root.append(&card);
        root.append(&agents_panel);
        ModelDetail {
            root,
            title,
            tool,
            summary,
            readout_name,
            readout_value,
            chart,
            parts_bar,
            parts,
            facts,
            agents_title,
            agents,
            agents_panel,
        }
    }
}

/// The style class that gives a model's colour to a swatch or a bar.
fn set_model_swatch(dot: &gtk::Box, colour: Option<u32>) {
    for class in crate::graph::MODEL_CSS_CLASSES {
        dot.remove_css_class(class);
    }
    dot.add_css_class(model_css(colour));
}

fn fact_line(name: &str, value: &str) -> gtk::Box {
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let n = label(name);
    n.set_hexpand(true);
    n.set_wrap(true);
    line.append(&n);
    let v = gtk::Label::new(Some(value));
    v.add_css_class("numeric");
    if value == NOT_AVAILABLE {
        v.add_css_class("dim-label");
    }
    line.append(&v);
    line
}

fn figure(label: &str) -> (gtk::Box, gtk::Label, gtk::Label) {
    let card = gtk::Box::new(gtk::Orientation::Vertical, 2);
    card.add_css_class("card");
    card.add_css_class("sy-panel");
    let title = label_dim(label);
    let value = gtk::Label::new(None);
    value.set_xalign(0.0);
    value.add_css_class("title-1");
    value.add_css_class("numeric");
    let note = label_dim("");
    note.add_css_class("caption");
    note.set_wrap(true);
    card.append(&title);
    card.append(&value);
    card.append(&note);
    (card, value, note)
}

fn label_dim(text: &str) -> gtk::Label {
    let l = dim_label(text);
    l.set_wrap(true);
    l
}

impl UsageView {
    pub fn new(ctx: Rc<Ctx>) -> Rc<UsageView> {
        let (saved_days, saved_metric, saved_grouping, saved_split) = {
            let v = ctx.view.borrow();
            (
                v.usage_days
                    .filter(|d| PERIODS.iter().any(|p| p.0 == *d))
                    .unwrap_or(30),
                v.usage_metric
                    .as_deref()
                    .and_then(Metric::from_name)
                    .unwrap_or(Metric::Cost),
                v.usage_grouping
                    .as_deref()
                    .and_then(|n| Grouping::ALL.into_iter().find(|g| g.label() == n))
                    .unwrap_or(Grouping::Agent),
                v.usage_split
                    .as_deref()
                    .and_then(Split::from_name)
                    .unwrap_or(Split::Model),
            )
        };
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);

        // The two choices above everything: the period and what to show.
        let bar = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        bar.set_margin_start(16);
        bar.set_margin_end(16);
        bar.set_margin_top(8);
        bar.set_margin_bottom(8);
        let period_index = PERIODS.iter().position(|p| p.0 == saved_days).unwrap_or(1);
        let period = segmented(&PERIODS.map(|p| p.1), period_index, {
            let ctx = ctx.clone();
            move |i| ctx.command(crate::ctx::UiCommand::UsagePeriod(PERIODS[i].0))
        });
        bar.append(&period);
        let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        spacer.set_hexpand(true);
        bar.append(&spacer);
        let split = segmented(
            &Split::ALL.map(|s| s.label()),
            Split::ALL
                .iter()
                .position(|s| *s == saved_split)
                .unwrap_or(0),
            {
                let ctx = ctx.clone();
                move |i| ctx.command(crate::ctx::UiCommand::UsageSplit(Split::ALL[i]))
            },
        );
        bar.append(&split);
        let metric = segmented(
            &["Cost", "Tokens"],
            usize::from(saved_metric == Metric::Tokens),
            {
                let ctx = ctx.clone();
                move |i| {
                    ctx.command(crate::ctx::UiCommand::UsageMetric(if i == 0 {
                        Metric::Cost
                    } else {
                        Metric::Tokens
                    }))
                }
            },
        );
        bar.append(&metric);
        root.append(&bar);
        root.append(&gtk::Separator::new(gtk::Orientation::Horizontal));

        let status = adw::StatusPage::new();
        status.set_icon_name(Some("x-office-spreadsheet-symbolic"));

        let figures = gtk::FlowBox::new();
        figures.set_selection_mode(gtk::SelectionMode::None);
        figures.set_homogeneous(true);
        figures.set_min_children_per_line(1);
        figures.set_max_children_per_line(5);
        figures.set_column_spacing(12);
        figures.set_row_spacing(12);
        figures.set_activate_on_single_click(false);

        let chart = BarChart::new(240);
        let chart_title = gtk::Label::new(None);
        let legend = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        let chart_card = {
            let body = gtk::Box::new(gtk::Orientation::Vertical, 6);
            let head = gtk::Box::new(gtk::Orientation::Horizontal, 12);
            chart_title.add_css_class("heading");
            chart_title.set_xalign(0.0);
            chart_title.set_hexpand(true);
            head.append(&chart_title);
            // Under the title, and it scrolls sideways instead of squeezing when the names do not fit.
            let legend_scroll = gtk::ScrolledWindow::new();
            legend_scroll.set_child(Some(&legend));
            legend_scroll.set_policy(gtk::PolicyType::Automatic, gtk::PolicyType::Never);
            legend_scroll.set_propagate_natural_height(true);
            body.append(&head);
            body.append(&legend_scroll);
            body.append(&chart.root);
            let no_chart = dim_label(NO_USAGE_RECORDED);
            no_chart.set_xalign(0.0);
            no_chart.set_visible(false);
            body.append(&no_chart);
            let note = gtk::Label::new(None);
            body.append(&note);
            (body, note, no_chart)
        };
        let card = gtk::Box::new(gtk::Orientation::Vertical, 0);
        card.add_css_class("card");
        card.add_css_class("sy-panel");
        card.append(&chart_card.0);
        let note = chart_card.1;
        let no_chart = chart_card.2;
        note.set_xalign(0.0);
        note.set_wrap(true);
        note.add_css_class("caption");
        note.add_css_class("dim-label");

        let table = Table::new();
        let table_panel = panel("Agents", None, &table.scroller);
        table_panel.add_css_class("sy-table-panel");

        let models_table = ModelTable::new();
        let models_panel = panel("Models", None, &models_table.scroller);
        models_panel.add_css_class("sy-table-panel");
        models_panel.set_visible(false);
        let main = gtk::Box::new(gtk::Orientation::Vertical, 16);
        main.append(&card);
        main.append(&models_panel);
        main.append(&table_panel);

        let shares = gtk::Box::new(gtk::Orientation::Vertical, 10);
        let grouping_menu = gtk::DropDown::from_strings(&Grouping::ALL.map(|g| g.label()));
        grouping_menu.set_selected(
            Grouping::ALL
                .iter()
                .position(|g| *g == saved_grouping)
                .unwrap_or(0) as u32,
        );
        let facts = gtk::Box::new(gtk::Orientation::Vertical, 6);
        let detail = ModelDetail::new();
        detail.root.set_visible(false);
        let side = gtk::Box::new(gtk::Orientation::Vertical, 16);
        side.append(&detail.root);
        side.append(&panel(
            "Who took the most",
            Some(grouping_menu.upcast_ref()),
            &shares,
        ));
        side.append(&panel("What was done", None, &facts));

        let page = gtk::Box::new(gtk::Orientation::Vertical, 16);
        page.set_margin_top(16);
        page.set_margin_bottom(16);
        page.set_margin_start(16);
        page.set_margin_end(16);
        let limits = LimitsCard::new(ctx.clone());
        limits.root.set_visible(false);
        page.append(&limits.root);
        page.append(&figures);
        let columns = two_columns(&main, &side, 1100.0, 380);
        page.append(&columns);
        // More room means a taller chart.
        for (min_height, chart_height) in [(760.0, 300i32), (1100.0, 400), (1500.0, 520)] {
            let tall = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
                adw::BreakpointConditionLengthType::MinHeight,
                min_height,
                adw::LengthUnit::Px,
            ));
            tall.add_setter(
                &chart.area,
                "content-height",
                Some(&chart_height.to_value()),
            );
            columns.add_breakpoint(tall);
        }

        let stack = gtk::Stack::new();
        stack.set_vexpand(true);
        stack.add_named(&scrolled(&page), Some("content"));
        stack.add_named(&status, Some("status"));
        // Shown over the old figures when the newest request failed.
        let stale = adw::Banner::new("");
        stale.set_use_markup(false);
        root.append(&stale);
        // Where there are no figures the card stands alone; with them it scrolls with the page.
        let alone = LimitsCard::new(ctx.clone());
        alone.root.set_margin_start(18);
        alone.root.set_margin_end(18);
        alone.root.set_margin_top(12);
        let plans = gtk::ScrolledWindow::new();
        plans.set_child(Some(&clamped(&alone.root, 900)));
        plans.set_hscrollbar_policy(gtk::PolicyType::Never);
        plans.set_propagate_natural_height(true);
        plans.set_max_content_height(480);
        plans.set_visible(false);
        root.append(&plans);
        root.append(&stack);

        let view = Rc::new(UsageView {
            root,
            ctx,
            stack,
            limits,
            alone,
            plans,
            stale,
            status,
            figures,
            chart,
            chart_title,
            no_chart,
            legend,
            note,
            shares,
            facts,
            table,
            models_table,
            models_panel,
            detail,
            days: Cell::new(saved_days),
            metric: Cell::new(saved_metric),
            split: Cell::new(saved_split),
            grouping: Cell::new(saved_grouping),
            report: RefCell::new(None),
            selected_model: RefCell::new(None),
            syncing: Cell::new(false),
            timer: RefCell::new(None),
        });

        let weak = Rc::downgrade(&view);
        grouping_menu.connect_selected_notify(move |d| {
            if let Some(v) = weak.upgrade() {
                v.grouping.set(Grouping::ALL[d.selected() as usize % 4]);
                v.ctx.view.borrow_mut().usage_grouping = Some(v.grouping.get().label().into());
                v.ctx.save_view();
                v.draw_shares();
            }
        });
        let weak = Rc::downgrade(&view);
        view.chart.connect_hover(move |index| {
            if let Some(v) = weak.upgrade() {
                v.draw_legend(index);
            }
        });
        let weak = Rc::downgrade(&view);
        view.detail.chart.connect_hover(move |index| {
            if let Some(v) = weak.upgrade() {
                v.draw_detail_readout(index);
            }
        });
        let weak = Rc::downgrade(&view);
        view.models_table
            .selection
            .connect_selected_notify(move |selection| {
                let Some(v) = weak.upgrade() else { return };
                if v.syncing.get() {
                    return;
                }
                if let Some(object) = selection.selected_item() {
                    *v.selected_model.borrow_mut() = Some(model_row_of(&object).model.name);
                    v.draw_detail();
                }
            });
        let weak = Rc::downgrade(&view);
        view.models_table
            .scroller
            .add_tick_callback(move |_, _| match weak.upgrade() {
                Some(v) => {
                    v.models_table.fit();
                    glib::ControlFlow::Continue
                }
                None => glib::ControlFlow::Break,
            });
        // The table fits its width whenever it is laid out.
        let weak = Rc::downgrade(&view);
        view.table.scroller.add_tick_callback(move |_, _| {
            if let Some(v) = weak.upgrade() {
                v.table.fit();
                glib::ControlFlow::Continue
            } else {
                glib::ControlFlow::Break
            }
        });
        // Asked only while this page is on screen.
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
            let id =
                glib::timeout_add_seconds_local(REFRESH_SECONDS, move || match weak.upgrade() {
                    Some(v) if v.root.is_mapped() => {
                        v.fetch();
                        glib::ControlFlow::Continue
                    }
                    Some(_) | None => glib::ControlFlow::Break,
                });
            *self.timer.borrow_mut() = Some(id);
        }
    }

    fn fetch(&self) {
        self.ctx.controller.load_usage_history(self.days.get());
    }

    pub fn set_days(self: &Rc<Self>, days: u32) {
        self.days.set(days);
        self.ctx.view.borrow_mut().usage_days = Some(days);
        self.ctx.save_view();
        self.fetch();
    }

    pub fn set_metric(self: &Rc<Self>, metric: Metric) {
        self.metric.set(metric);
        self.ctx.view.borrow_mut().usage_metric = Some(metric.name().into());
        self.ctx.save_view();
        self.draw_all();
    }

    pub fn set_split(self: &Rc<Self>, split: Split) {
        self.split.set(split);
        self.ctx.view.borrow_mut().usage_split = Some(split.name().into());
        self.ctx.save_view();
        self.draw_all();
    }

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
        self.draw_history(state);
        let told = app_core::limits::supported(state) && state.limits.is_some();
        let figures = self.stack.visible_child_name().as_deref() == Some("content");
        self.limits.root.set_visible(told && figures);
        self.plans.set_visible(told && !figures);
        if told {
            let card = if figures { &self.limits } else { &self.alone };
            card.refresh(state);
        }
    }

    fn draw_history(self: &Rc<Self>, state: &AppState) {
        self.set_stale(state.history.stale_reason());
        let history = match &state.history {
            Remote::NotAsked => {
                self.show_status(
                    "x-office-spreadsheet-symbolic",
                    "Loading usage",
                    "Asking Switchyard Core for the usage history.",
                );
                return;
            }
            Remote::Unsupported => {
                self.show_status("x-office-spreadsheet-symbolic", "Usage history is not available", "This version of Switchyard Core cannot show usage history yet. Update Core to use this page.");
                return;
            }
            Remote::Failed(message) => {
                self.show_status(
                    "dialog-warning-symbolic",
                    "Usage could not be loaded",
                    message,
                );
                return;
            }
            Remote::Loaded(history) | Remote::Stale(history, _) => history.clone(),
        };
        // Twice the days are only compared with: used when they cover just the period and the one before.
        let days = ((history.to - history.from).num_days() + 1) as u32;
        let with_before = match &state.history_with_before {
            Remote::Loaded(wide) | Remote::Stale(wide, _)
                if wide.to == history.to
                    && (wide.to - wide.from).num_days() + 1 == i64::from((days * 2).min(366)) =>
            {
                Some(wide.clone())
            }
            _ => None,
        };
        let same = self.report.borrow().as_ref().is_some_and(|old| {
            Arc::ptr_eq(&old.history, &history)
                && match (&old.with_before, &with_before) {
                    (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                    (None, None) => true,
                    _ => false,
                }
        });
        if !same {
            let usage = UsageReport::new(&history);
            let models = ModelReport::new(with_before.as_ref().unwrap_or(&history), days);
            *self.report.borrow_mut() = Some(Report {
                history: history.clone(),
                with_before,
                usage,
                models,
            });
            // Followed by the period of the answer, which may differ from a click not yet answered.
            self.draw_all();
        }
        let empty = self
            .report
            .borrow()
            .as_ref()
            .is_some_and(|r| r.usage.is_empty());
        if empty {
            let days = (history.to - history.from).num_days() + 1;
            self.show_status(
                "x-office-spreadsheet-symbolic",
                &format!("No usage in the last {days} days"),
                "Cost, tokens and working time of every agent appear here as soon as an agent has done some work. Core records them while the agents run.",
            );
        } else {
            self.stack.set_visible_child_name("content");
        }
    }

    fn draw_all(self: &Rc<Self>) {
        let borrowed = self.report.borrow();
        let Some(shown) = borrowed.as_ref() else {
            return;
        };
        let report = &shown.usage;
        let metric = self.metric.get();
        let days = (report.days.len()).max(1);

        clear_flow(&self.figures);
        let (cost, cost_value, cost_note) = figure("Estimated cost");
        cost_value.set_text(&format_figure(Metric::Cost, report.totals.cost_usd));
        cost_note.set_text(&match (report.totals.cost_usd, report.cost_note()) {
            // Only models without a price: no cost is known, and no figure stands in for it.
            (None, Some(_)) => {
                app_core::viewmodel::unpriced_note(&report.unpriced_models).unwrap_or_default()
            }
            (_, Some(note)) => note,
            // Against the same number of days just before, when Core could say.
            (cost, None) => comparison(
                cost,
                shown.with_before.as_ref().and(shown.models.previous_cost),
            )
            .unwrap_or_else(|| format!("last {days} days")),
        });
        if let Some(counted) = report.counted_note() {
            cost_note.set_text(&format!("{}\n{counted}", cost_note.text()));
            cost_note.set_wrap(true);
        }
        let (tokens, tokens_value, tokens_note) = figure("Tokens");
        tokens_value.set_text(&format_figure(
            Metric::Tokens,
            report.totals.value(Metric::Tokens),
        ));
        tokens_note.set_text("in and out");
        let (cache, cache_value, cache_note) = figure("Read from cache");
        cache_value.set_text(&percent_text(shown.models.cache_share()));
        cache_note.set_text("of what the models read");
        let (worked, worked_value, worked_note) = figure("Agents worked");
        worked_value.set_text(&format_hours(report.worked_seconds));
        worked_note.set_text(&match report.times_since {
            Some(since) => format!(
                "{} agents, counted from {}",
                report.agents.len(),
                since.with_timezone(&chrono::Local).format("%-d %b")
            ),
            None => format!("{} agents", report.agents.len()),
        });
        let (waited, waited_value, waited_note) = figure("Waited for me");
        waited_value.set_text(&format_hours(report.waited_seconds));
        waited_note.set_text("questions and permissions");
        for card in [cost, tokens, cache, worked, waited] {
            self.figures.append(&card);
        }

        self.chart_title.set_text(match metric {
            Metric::Cost => "Cost per day",
            Metric::Tokens => "Tokens per day",
        });
        let by_model = self.split.get() == Split::Model && !shown.models.models.is_empty();
        let description = if by_model {
            format!(
                "{} per day over {} days by model: {}",
                if metric == Metric::Cost {
                    "Cost"
                } else {
                    "Tokens"
                },
                days,
                shown
                    .models
                    .models
                    .iter()
                    .map(|m| format!("{} {}", m.name, model_total_text(m, metric)))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        } else {
            format!(
                "{} per day over {} days: {} in total. {}",
                match metric {
                    Metric::Cost => "Cost",
                    Metric::Tokens => "Tokens",
                },
                days,
                format_figure(metric, report.totals.value(metric)),
                report
                    .days
                    .iter()
                    .rev()
                    .take(3)
                    .map(|d| day_summary(d, metric, report.has_deleted()))
                    .collect::<Vec<_>>()
                    .join(". ")
            )
        };
        if by_model {
            let dates: Vec<chrono::NaiveDate> = report.days.iter().map(|d| d.day).collect();
            let series: Vec<(Fill, Vec<f64>)> = shown
                .models
                .models
                .iter()
                .map(|m| {
                    (
                        Fill::Model(shown.models.colour(&m.name)),
                        m.days.iter().map(|d| m.day_value(d, metric)).collect(),
                    )
                })
                .collect();
            self.chart.set_models(&dates, &series, metric, &description);
        } else {
            self.chart.set(report.days.clone(), metric, &description);
        }
        // Without any entry there is nothing to plot: say so instead of drawing an empty chart.
        self.chart.root.set_visible(report.has_entries());
        self.no_chart.set_visible(!report.has_entries());
        let text = match report.times_since {
            Some(_) => String::new(),
            None => {
                "Worked and waited times appear once Core has recorded state changes.".to_string()
            }
        };
        self.note.set_text(&text);
        self.note.set_visible(!text.is_empty());
        drop(borrowed);
        self.draw_legend(None);
        self.draw_models();
        self.draw_detail();
        self.draw_shares();
        self.draw_facts();
        let borrowed = self.report.borrow();
        if let Some(shown) = borrowed.as_ref() {
            self.table.set(&shown.usage.agents);
        }
    }

    /// The models in their list, the chosen one still chosen.
    fn draw_models(&self) {
        let borrowed = self.report.borrow();
        let Some(shown) = borrowed.as_ref() else {
            return;
        };
        let metric = self.metric.get();
        let models = &shown.models;
        self.models_panel.set_visible(!models.models.is_empty());
        let top = models
            .models
            .iter()
            .flat_map(|m| m.days.iter().map(|d| m.day_value(d, metric)))
            .fold(0.0, f64::max);
        let items: Vec<glib::BoxedAnyObject> = models
            .models
            .iter()
            .map(|model| {
                glib::BoxedAnyObject::new(ModelRow {
                    colour: models.colour(&model.name),
                    model: model.clone(),
                    total_cost: models.total_cost,
                    top,
                    metric,
                })
            })
            .collect();
        let chosen = self.chosen_index();
        self.syncing.set(true);
        self.models_table
            .store
            .splice(0, self.models_table.store.n_items(), &items);
        if let Some(position) = chosen {
            self.models_table.selection.set_selected(position as u32);
        }
        self.syncing.set(false);
    }

    /// The position of the chosen model: the first one while none is chosen or the chosen one is gone.
    fn chosen_index(&self) -> Option<usize> {
        let borrowed = self.report.borrow();
        let shown = borrowed.as_ref()?;
        let chosen = self.selected_model.borrow().clone();
        let found = chosen
            .as_deref()
            .and_then(|name| shown.models.models.iter().position(|m| m.name == name));
        found.or((!shown.models.models.is_empty()).then_some(0))
    }

    fn draw_detail(&self) {
        let borrowed = self.report.borrow();
        let Some(shown) = borrowed.as_ref() else {
            return;
        };
        let index = self.chosen_index();
        let detail = &self.detail;
        let Some(model) = index.and_then(|i| shown.models.models.get(i)) else {
            detail.root.set_visible(false);
            return;
        };
        detail.root.set_visible(true);
        let metric = self.metric.get();
        let days = shown.usage.days.len().max(1);
        let colour = shown.models.colour(&model.name);
        detail.title.set_text(&model.name);
        // Both tools only when both really used it; agents that are gone say nothing about their tool.
        detail.tool.set_text(match model.tool {
            Some(tool) => app_core::viewmodel::agent_kind_label(tool),
            None if model.used_by_both_tools => "Both tools",
            None => "",
        });
        // Its share of the cost against its share of the tokens, and against the days before.
        let tokens_share = if shown.models.total_tokens > 0 {
            model.tokens() as f64 / shown.models.total_tokens as f64
        } else {
            0.0
        };
        let mut summary = match model.cost {
            Some(cost) => format!(
                "{} of the cost with {} of the tokens.",
                percent_text(Some(if shown.models.total_cost > 0.0 {
                    cost / shown.models.total_cost
                } else {
                    0.0
                })),
                percent_text(Some(tokens_share))
            ),
            None => format!(
                "{} of the tokens. No price is known for it, so its cost is not counted.",
                percent_text(Some(tokens_share))
            ),
        };
        if model.cost_is_lower_bound {
            summary.push_str(" Part of it has no price, so the cost is at least this.");
        } else if let Some(c) = comparison(model.cost, model.previous_cost) {
            summary.push_str(&format!(
                " It cost {}.",
                c.replace("before", &format!("the {days} days before"))
            ));
        }
        detail.summary.set_text(&summary);

        let dates: Vec<chrono::NaiveDate> = model.days.iter().map(|d| d.day).collect();
        let values: Vec<f64> = model
            .days
            .iter()
            .map(|d| model.day_value(d, metric))
            .collect();
        detail.chart.set_models(
            &dates,
            &[(Fill::Model(colour), values)],
            metric,
            &format!("{} per day", model.name),
        );
        drop(borrowed);
        self.draw_detail_readout(None);
        let borrowed = self.report.borrow();
        let Some(shown) = borrowed.as_ref() else {
            return;
        };
        let Some(model) = index.and_then(|i| shown.models.models.get(i)) else {
            return;
        };

        // What its tokens were, as one bar and as lines.
        clear_box(&detail.parts);
        let all = model.all_tokens();
        let share_of = |tokens: u64| {
            if all > 0 {
                tokens as f64 / all as f64
            } else {
                0.0
            }
        };
        let amounts = [
            model.cache_read,
            model.cache_write,
            model.input,
            model.output,
        ];
        let parts: Vec<(f64, f64)> = TOKEN_PARTS
            .iter()
            .zip(amounts)
            .filter(|(_, tokens)| *tokens > 0)
            .map(|((_, strength), tokens)| (share_of(tokens), *strength))
            .collect();
        set_share_bar(
            &detail.parts_bar,
            colour,
            parts,
            &format!("What the tokens of {} were", model.name),
        );
        for ((name, strength), tokens) in TOKEN_PARTS.iter().zip(amounts) {
            if tokens == 0 {
                continue;
            }
            let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            let dot = swatch(model_css(colour));
            dot.set_opacity(*strength);
            line.append(&dot);
            let n = label(name);
            n.set_hexpand(true);
            line.append(&n);
            let amount = gtk::Label::new(Some(&app_core::viewmodel::format_tokens(tokens)));
            amount.add_css_class("numeric");
            line.append(&amount);
            let share = share_of(tokens);
            let percent = dim_label(&if share < 0.01 {
                "<1%".to_string()
            } else {
                percent_text(Some(share))
            });
            percent.set_width_chars(4);
            percent.set_xalign(1.0);
            percent.add_css_class("numeric");
            line.append(&percent);
            detail.parts.append(&line);
        }
        clear_box(&detail.facts);
        detail.facts.append(&fact_line(
            "Agents that used it",
            &model.agents.len().to_string(),
        ));
        detail.facts.append(&fact_line(
            "Average cost per agent",
            &model.cost_per_agent().map_or_else(
                || NOT_AVAILABLE.to_string(),
                app_core::viewmodel::format_cost,
            ),
        ));

        // The agents that used it, the most expensive first.
        detail
            .agents_title
            .set_text(&format!("Agents that used {}", model.name));
        clear_box(&detail.agents);
        let value_of = |a: &AgentShare| match metric {
            Metric::Cost => a.cost.unwrap_or(0.0),
            Metric::Tokens => a.tokens as f64,
        };
        let top = model.agents.first().map_or(0.0, value_of);
        for agent in model.agents.iter().take(6) {
            let row = gtk::Box::new(gtk::Orientation::Vertical, 3);
            let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            let name = label(&agent.name);
            name.set_hexpand(true);
            name.set_ellipsize(gtk::pango::EllipsizeMode::End);
            name.set_tooltip_text(Some(&agent.name));
            line.append(&name);
            // An agent whose model has no price shows a dash for its cost, never $0.00.
            let value_text = match (metric, agent.cost) {
                (Metric::Cost, None) => "–".to_string(),
                _ => format_value(metric, value_of(agent)),
            };
            let value = gtk::Label::new(Some(&value_text));
            value.add_css_class("numeric");
            line.append(&value);
            row.append(&line);
            let bar = gtk::ProgressBar::new();
            bar.set_fraction(if top > 0.0 {
                value_of(agent) / top
            } else {
                0.0
            });
            bar.add_css_class("sy-share");
            bar.add_css_class(model_css(colour));
            row.append(&bar);
            detail.agents.append(&row);
        }
        detail.agents_panel.set_visible(!model.agents.is_empty());
    }

    /// Over the small chart of the chosen model: its busiest day, or the day under the pointer.
    fn draw_detail_readout(&self, hover: Option<usize>) {
        let borrowed = self.report.borrow();
        let Some(shown) = borrowed.as_ref() else {
            return;
        };
        let Some(model) = self.chosen_index().and_then(|i| shown.models.models.get(i)) else {
            return;
        };
        let metric = self.metric.get();
        let value = |d: &ModelDay| model.day_value(d, metric);
        // The first of equal days is the busiest, like the Mac app.
        let busiest = model
            .days
            .iter()
            .fold(None::<&ModelDay>, |best, d| match best {
                Some(b) if value(d) <= value(b) => Some(b),
                _ => Some(d),
            });
        let day = hover.and_then(|i| model.days.get(i));
        let shown_day = day.or(busiest);
        self.detail.readout_name.set_text(&match (day, shown_day) {
            (None, Some(d)) => format!("Busiest day  {}", d.day.format("%-d %b")),
            (Some(d), _) => d.day.format("%-d %b").to_string(),
            _ => String::new(),
        });
        self.detail
            .readout_value
            .set_text(&shown_day.map_or_else(String::new, |d| format_value(metric, value(d))));
    }

    fn draw_legend(&self, hover: Option<usize>) {
        let borrowed = self.report.borrow();
        let Some(shown) = borrowed.as_ref() else {
            return;
        };
        let report = &shown.usage;
        let metric = self.metric.get();
        clear_box(&self.legend);
        let day = hover.and_then(|i| report.days.get(i));
        let lead = dim_label(&day.map_or("Total".to_string(), |d| {
            d.day.format("%a %-d %b").to_string()
        }));
        self.legend.append(&lead);
        if self.split.get() == Split::Model && !shown.models.models.is_empty() {
            for model in &shown.models.models {
                let text = match hover.and_then(|i| model.days.get(i)) {
                    Some(d) => format_value(metric, model.day_value(d, metric)),
                    None => model_total_text(model, metric),
                };
                let item = gtk::Box::new(gtk::Orientation::Horizontal, 5);
                item.append(&swatch(model_css(shown.models.colour(&model.name))));
                let label = gtk::Label::new(Some(&format!("{} {text}", model.name)));
                label.add_css_class("numeric");
                item.append(&label);
                item.add_css_class("caption");
                self.legend.append(&item);
            }
            return;
        }
        let shown = day;
        for tool in report.tools() {
            let css = tool_css(tool);
            let value: Option<f64> = match shown {
                Some(day) => Some(day.value(tool, metric)),
                None => report.tool_total(tool, metric),
            };
            let item = gtk::Box::new(gtk::Orientation::Horizontal, 5);
            item.append(&swatch(css));
            let text = gtk::Label::new(Some(&format!(
                "{} {}",
                app_core::viewmodel::agent_kind_label(tool),
                format_figure(metric, value)
            )));
            text.add_css_class("numeric");
            item.append(&text);
            self.legend.append(&item);
        }
        if report.has_deleted() {
            let text = match shown {
                Some(day) => day.deleted.text(metric),
                None => format_figure(metric, report.deleted_total(metric)),
            };
            let item = gtk::Box::new(gtk::Orientation::Horizontal, 5);
            item.append(&swatch("sy-grey"));
            let label = gtk::Label::new(Some(&format!("{} {text}", DELETED_AGENTS)));
            label.add_css_class("numeric");
            item.append(&label);
            self.legend.append(&item);
        }
    }

    fn draw_shares(&self) {
        let borrowed = self.report.borrow();
        let Some(shown) = borrowed.as_ref() else {
            return;
        };
        let report = &shown.usage;
        clear_box(&self.shares);
        let metric = self.metric.get();
        let grouping = self.grouping.get();
        let rows = report.shares(grouping, metric);
        for share in rows.iter().take(12) {
            let row = gtk::Box::new(gtk::Orientation::Vertical, 3);
            let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            let name = label(&share.label);
            name.set_hexpand(true);
            name.set_ellipsize(gtk::pango::EllipsizeMode::End);
            name.set_tooltip_text(Some(&share.label));
            line.append(&name);
            let value = gtk::Label::new(Some(&format_value(metric, share.value)));
            value.add_css_class("numeric");
            line.append(&value);
            let percent = dim_label(&format!("{}%", share.percent));
            percent.set_width_chars(4);
            percent.set_xalign(1.0);
            percent.add_css_class("numeric");
            line.append(&percent);
            row.append(&line);
            let bar = gtk::ProgressBar::new();
            bar.set_fraction(share.relative);
            bar.add_css_class("sy-share");
            bar.add_css_class(if grouping == Grouping::Model {
                // A model keeps its colour wherever it is shown.
                model_css(shown.models.colour(&share.label))
            } else {
                share.tool.map_or("sy-neutral", tool_css)
            });
            row.append(&bar);
            self.shares.append(&row);
        }
        if rows.is_empty() {
            self.shares.append(&dim_label(NO_USAGE_RECORDED));
        }
    }

    fn draw_facts(&self) {
        let borrowed = self.report.borrow();
        let Some(shown) = borrowed.as_ref() else {
            return;
        };
        let report = &shown.usage;
        clear_box(&self.facts);
        let facts = report.facts;
        for (name, value) in [
            ("Agents finished", facts.agents_finished.to_string()),
            ("Pull requests opened", facts.pull_requests.to_string()),
        ] {
            self.facts.append(&fact_line(name, &value));
        }
        let cost_facts = report.cost_facts();
        if !cost_facts.is_empty() {
            self.facts
                .append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        }
        for (name, value) in cost_facts {
            self.facts.append(&fact_line(name, &value));
        }
    }
}

/// What a model used in the whole period, for its legend: the cost, or all its tokens.
fn model_total_text(model: &ModelUsage, metric: Metric) -> String {
    match metric {
        Metric::Cost => model
            .cost_text()
            .unwrap_or_else(|| NOT_AVAILABLE.to_string()),
        Metric::Tokens => app_core::viewmodel::format_tokens(model.tokens()),
    }
}

fn clear_flow(flow: &gtk::FlowBox) {
    while let Some(child) = flow.first_child() {
        flow.remove(&child);
    }
}

/// The colour of a tool; a kind this app has none for is neutral.
fn tool_css(tool: Kind) -> &'static str {
    match tool {
        Kind::CLAUDE => "sy-claude",
        Kind::CODEX => "sy-codex",
        Kind::OPENCODE => "sy-opencode",
        _ => "sy-neutral",
    }
}
