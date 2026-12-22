//! Usage: what the agents cost and how long they worked, from `usage.history`.
//!
//! Figures, a chart per day, who took the most, what was done and a table of agents. A figure Core
//! does not have reads "Not available"; an empty period says what will appear and when.

use crate::ctx::Ctx;
use crate::graph::BarChart;
use crate::util::*;
use adw::prelude::*;
use app_core::api_types::UsageHistory;
use app_core::state::{AppState, Remote};
use app_core::usage::*;
use gtk::{gio, glib};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use switchyard_proto::AgentKind;

const PERIODS: [(u32, &str); 3] = [(7, "7 days"), (30, "30 days"), (90, "90 days")];
const REFRESH_SECONDS: u32 = 60;

pub struct UsageView {
    pub root: gtk::Box,
    ctx: Rc<Ctx>,
    stack: gtk::Stack,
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
    days: Cell<u32>,
    metric: Cell<Metric>,
    grouping: Cell<Grouping>,
    report: RefCell<Option<(Arc<UsageHistory>, UsageReport)>>,
    timer: RefCell<Option<glib::SourceId>>,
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
        let (saved_days, saved_metric, saved_grouping) = {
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
        figures.set_max_children_per_line(4);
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
            legend.set_halign(gtk::Align::End);
            head.append(&legend);
            body.append(&head);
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

        let main = gtk::Box::new(gtk::Orientation::Vertical, 16);
        main.append(&card);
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
        let side = gtk::Box::new(gtk::Orientation::Vertical, 16);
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
        root.append(&stack);

        let view = Rc::new(UsageView {
            root,
            ctx,
            stack,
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
            days: Cell::new(saved_days),
            metric: Cell::new(saved_metric),
            grouping: Cell::new(saved_grouping),
            report: RefCell::new(None),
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
        let same = self
            .report
            .borrow()
            .as_ref()
            .is_some_and(|(old, _)| Arc::ptr_eq(old, &history));
        if !same {
            let report = UsageReport::new(&history);
            *self.report.borrow_mut() = Some((history.clone(), report));
            // Followed by the period of the answer, which may differ from a click not yet answered.
            self.draw_all();
        }
        let empty = self
            .report
            .borrow()
            .as_ref()
            .is_some_and(|(_, r)| r.is_empty());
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
        let Some((_, report)) = borrowed.as_ref() else {
            return;
        };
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
            (_, None) => format!("last {days} days"),
        });
        let (tokens, tokens_value, tokens_note) = figure("Tokens");
        tokens_value.set_text(&format_figure(
            Metric::Tokens,
            report.totals.value(Metric::Tokens),
        ));
        tokens_note.set_text("in and out");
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
        waited_note.set_text("approvals, plans, questions");
        for card in [cost, tokens, worked, waited] {
            self.figures.append(&card);
        }

        self.chart_title.set_text(match metric {
            Metric::Cost => "Cost per day",
            Metric::Tokens => "Tokens per day",
        });
        let description = format!(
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
        );
        self.chart.set(report.days.clone(), metric, &description);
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
        self.draw_shares();
        self.draw_facts();
        let borrowed = self.report.borrow();
        if let Some((_, report)) = borrowed.as_ref() {
            self.table.set(&report.agents);
        }
    }

    fn draw_legend(&self, hover: Option<usize>) {
        let borrowed = self.report.borrow();
        let Some((_, report)) = borrowed.as_ref() else {
            return;
        };
        let metric = self.metric.get();
        clear_box(&self.legend);
        let shown = hover.and_then(|i| report.days.get(i));
        let lead = dim_label(&shown.map_or("Total".to_string(), |d| {
            d.day.format("%a %-d %b").to_string()
        }));
        self.legend.append(&lead);
        for (tool, css) in [
            (AgentKind::Claude, "sy-claude"),
            (AgentKind::Codex, "sy-codex"),
        ] {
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
        let Some((_, report)) = borrowed.as_ref() else {
            return;
        };
        clear_box(&self.shares);
        let metric = self.metric.get();
        let rows = report.shares(self.grouping.get(), metric);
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
            bar.add_css_class(match share.tool {
                Some(AgentKind::Claude) => "sy-claude",
                Some(AgentKind::Codex) => "sy-codex",
                None => "sy-neutral",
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
        let Some((_, report)) = borrowed.as_ref() else {
            return;
        };
        clear_box(&self.facts);
        let facts = report.facts;
        for (name, value) in [
            ("Agents finished", facts.agents_finished.to_string()),
            ("Pull requests opened", facts.pull_requests.to_string()),
            ("Approvals I answered", facts.approvals_answered.to_string()),
            ("Denied", facts.approvals_denied.to_string()),
        ] {
            let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            let n = label(name);
            n.set_hexpand(true);
            line.append(&n);
            let v = gtk::Label::new(Some(&value));
            v.add_css_class("numeric");
            line.append(&v);
            self.facts.append(&line);
        }
    }
}

fn clear_flow(flow: &gtk::FlowBox) {
    while let Some(child) = flow.first_child() {
        flow.remove(&child);
    }
}
