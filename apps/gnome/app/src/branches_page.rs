//! "Branches": where every agent's branch stands, by repository.

use crate::ctx::{Ctx, UiCommand};
use crate::insight_ui::{button, buttons, column, copy, text, while_shown, Rows};
use crate::util::{clamped, scrolled, wrap_box};
use adw::prelude::*;
use app_core::branches::{self, BranchView, RepoView, Sort};
use app_core::controller::Controller;
use app_core::panel::Panel;
use app_core::state::AppState;
use chrono::Utc;
use std::cell::Cell;
use std::rc::Rc;

#[derive(Debug)]
enum Item {
    Words(String),
    Repo {
        repo: String,
        host: Option<String>,
        title: String,
        fetched: String,
        fetching: bool,
        error: Option<String>,
    },
    /// The row, and whether it takes two lines.
    Agent(BranchView, bool),
}

pub struct BranchesPage {
    pub root: gtk::Box,
    ctx: Rc<Ctx>,
    rows: Rows,
    sort: Cell<Sort>,
    narrow: Cell<bool>,
}

impl BranchesPage {
    pub fn new(ctx: Rc<Ctx>) -> Rc<BranchesPage> {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.set_widget_name("sy-branches");
        let bar = wrap_box(6, 4);
        bar.set_margin_start(12);
        bar.set_margin_end(12);
        bar.set_margin_top(8);
        bar.set_margin_bottom(8);
        let headings: Vec<gtk::ToggleButton> = Sort::ALL
            .iter()
            .map(|sort| {
                let heading = gtk::ToggleButton::with_label(sort.title());
                heading.add_css_class("flat");
                heading.set_widget_name(&format!("sy-sort-{}", sort.title()));
                bar.append(&heading);
                heading
            })
            .collect();
        headings[0].set_active(true);
        root.append(&bar);
        let rows = Rows::new(8);
        // No room for a row on one line: two.
        let bin = adw::BreakpointBin::new();
        bin.set_size_request(280, 200);
        bin.set_vexpand(true);
        bin.set_child(Some(&scrolled(&clamped(&rows.root, 1200))));
        let breakpoint = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
            adw::BreakpointConditionLengthType::MaxWidth,
            860.0,
            adw::LengthUnit::Px,
        ));
        bin.add_breakpoint(breakpoint.clone());
        root.append(&bin);
        let page = Rc::new(BranchesPage {
            root,
            ctx: ctx.clone(),
            rows,
            sort: Cell::default(),
            narrow: Cell::new(false),
        });
        for narrow in [true, false] {
            let weak = Rc::downgrade(&page);
            let turn = move |_: &adw::Breakpoint| {
                let weak = weak.clone();
                // Not while GTK is laying the page out.
                gtk::glib::idle_add_local_once(move || {
                    if let Some(page) = weak.upgrade() {
                        page.narrow.set(narrow);
                        page.refresh(&page.ctx.controller.snapshot());
                    }
                });
            };
            match narrow {
                true => breakpoint.connect_apply(turn),
                false => breakpoint.connect_unapply(turn),
            };
        }
        for (sort, heading) in Sort::ALL.into_iter().zip(&headings) {
            heading.set_group((sort != Sort::NeedsYou).then(|| &headings[0]));
            let weak = Rc::downgrade(&page);
            heading.connect_toggled(move |heading| {
                if let Some(page) = weak.upgrade().filter(|_| heading.is_active()) {
                    page.sort.set(sort);
                    page.refresh(&page.ctx.controller.snapshot());
                }
            });
        }
        while_shown(
            &page.root,
            &ctx,
            Controller::show_branches,
            Some((30, Controller::load_branches)),
        );
        page
    }

    pub fn refresh(&self, state: &AppState) {
        let branches = &state.insight.branches;
        let mut items: Vec<(String, Item)> = vec![];
        let mut words = |key: &str, said: String| items.push((key.into(), Item::Words(said)));
        if let Some(error) = &branches.error {
            words("error", error.clone());
        }
        if let Some(said) = branches::nothing(state) {
            words("nothing", said.into());
        }
        for host in branches.value.iter().flat_map(|b| &b.not_listed) {
            let host = app_core::copies::visible(host);
            words(
                &format!("host {host}"),
                format!("Not listed: {host}. Update Switchyard there."),
            );
        }
        for repo in branches::view(state, Utc::now(), self.sort.get()) {
            let RepoView {
                repo,
                host,
                title,
                fetched,
                fetching,
                error,
                rows,
            } = repo;
            let at = format!("{repo} {}", host.as_deref().unwrap_or(""));
            items.push((
                format!("repo {at}"),
                Item::Repo {
                    repo,
                    host,
                    title,
                    fetched,
                    fetching,
                    error,
                },
            ));
            for row in rows {
                let narrow = self.narrow.get();
                let key = format!("agent {at} {} {narrow}", row.session_id);
                items.push((key, Item::Agent(row, narrow)));
            }
        }
        self.rows.set(&items, |item| self.build(item));
    }

    fn build(&self, item: &Item) -> gtk::Widget {
        match item {
            Item::Words(words) => text(words, "dim-label").upcast(),
            Item::Repo {
                repo,
                host,
                title,
                fetched,
                fetching,
                error,
            } => {
                let (controller, repo, host) =
                    (self.ctx.controller.clone(), repo.clone(), host.clone());
                let fetch = button(
                    if *fetching {
                        "Fetching\u{2026}"
                    } else {
                        "Fetch"
                    },
                    "sy-fetch",
                    move |_| controller.fetch_branches(&repo, host.as_deref()),
                );
                fetch.set_sensitive(!fetching);
                let head = column(
                    2,
                    [
                        text(title, "title-4").upcast(),
                        text(fetched, "caption dim-label").upcast(),
                    ],
                );
                head.set_margin_top(10);
                if let Some(error) = error {
                    head.append(&text(error, "error caption"));
                }
                head.append(&buttons([fetch]));
                head.upcast()
            }
            Item::Agent(row, narrow) => self.row(row, *narrow).upcast(),
        }
    }

    /// The same places in every row: agent, branch, against the base, not pushed, uncommitted,
    /// pull request.
    fn row(&self, row: &BranchView, narrow: bool) -> gtk::Box {
        let card = column(3, []);
        card.set_widget_name(&format!("sy-branch-{}", row.session_id));
        card.add_css_class("card");
        card.add_css_class("sy-insight-card");
        let open = |words: &str, css: &str, name: &str, tip: &str, panel: Option<Panel>| {
            let (ctx, id) = (Rc::downgrade(&self.ctx), row.session_id.clone());
            let open = button("", name, move |_| {
                if let Some(ctx) = ctx.upgrade() {
                    ctx.command(UiCommand::OpenAgent(id.clone(), panel));
                }
            });
            open.set_child(Some(&cell(words, css)));
            open.set_tooltip_text(Some(tip));
            open
        };
        let warns = |yes: bool| if yes { "warning" } else { "" };
        let agent = format!("{} \u{b7} {}", row.agent, row.state);
        let agent = open(&agent, "heading", "sy-branch-open", "Open agent", None);
        let branch = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        let words = cell(&row.branch, "monospace");
        words.set_tooltip_text(Some(&match &row.commit {
            Some(commit) => format!("{}\n{commit}", row.branch),
            None => row.branch.clone(),
        }));
        branch.append(&words);
        if let Some(name) = row.copy.clone() {
            let tip = format!("Copy branch name {name}");
            let copy_name = button("", "sy-branch-copy", move |b| copy(b, &name));
            copy_name.set_icon_name("edit-copy-symbolic");
            copy_name.set_tooltip_text(Some(&tip));
            branch.append(&copy_name);
        }
        let base = cell(&row.base, warns(row.behind));
        base.set_widget_name("sy-branch-base");
        let pull: gtk::Widget = match &row.pull {
            Some(pull) => open(
                pull,
                "accent",
                "sy-branch-pull",
                &format!("Open the pull request {pull}"),
                Some(Panel::PullRequest),
            )
            .upcast(),
            None => cell("", "").upcast(),
        };
        let cells: [gtk::Widget; 6] = [
            agent.upcast(),
            branch.upcast(),
            base.upcast(),
            cell(&row.pushed, warns(row.unpushed)).upcast(),
            cell(&row.uncommitted, "").upcast(),
            pull,
        ];
        let grid = gtk::Grid::new();
        grid.set_column_homogeneous(true);
        grid.set_column_spacing(4);
        let [agent, branch, rest @ ..] = cells;
        // Column and width of each, out of 19.
        grid.attach(&agent, 0, 0, if narrow { 10 } else { 4 }, 1);
        let (at, width) = if narrow { (10, 9) } else { (4, 4) };
        grid.attach(&branch, at, 0, width, 1);
        // Narrow: the rest is a second line of whole words.
        let second = narrow.then(|| wrap_box(10, 2));
        for (widget, (at, width)) in rest.into_iter().zip([(8, 4), (12, 2), (14, 3), (17, 2)]) {
            match &second {
                Some(line) => {
                    line.append(&whole(widget));
                }
                None => grid.attach(&widget, at, 0, width, 1),
            }
        }
        card.append(&grid);
        if let Some(second) = second {
            card.append(&second);
        }
        for warning in &row.warnings {
            card.append(&text(warning, "warning caption"));
        }
        card
    }
}

/// A cell outside the fixed places: as wide as its words.
fn whole(cell: gtk::Widget) -> gtk::Widget {
    let button = cell.downcast_ref::<gtk::Button>();
    let label = button.and_then(|b| b.child()).unwrap_or(cell.clone());
    if let Some(label) = label.downcast_ref::<gtk::Label>() {
        label.set_ellipsize(gtk::pango::EllipsizeMode::None);
        label.set_wrap(true);
        label.set_width_chars(-1);
        label.set_max_width_chars(-1);
        label.set_hexpand(false);
        label.set_visible(!label.text().is_empty());
    }
    cell
}

/// One line in a fixed place; what does not fit is on its tooltip.
fn cell(words: &str, css: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(words));
    label.set_xalign(0.0);
    label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    label.set_width_chars(1);
    label.set_max_width_chars(1);
    label.set_hexpand(true);
    label.set_tooltip_text(Some(words).filter(|w| !w.is_empty()));
    for class in css.split(' ').filter(|c| !c.is_empty()) {
        label.add_css_class(class);
    }
    label
}
