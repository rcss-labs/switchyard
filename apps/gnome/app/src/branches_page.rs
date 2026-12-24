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
    Agent(BranchView),
}

pub struct BranchesPage {
    pub root: gtk::Box,
    ctx: Rc<Ctx>,
    rows: Rows,
    sort: Cell<Sort>,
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
        root.append(&scrolled(&clamped(&rows.root, 900)));
        let page = Rc::new(BranchesPage {
            root,
            ctx: ctx.clone(),
            rows,
            sort: Cell::default(),
        });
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
        match &branches.value {
            None if branches.error.is_none() => {
                words("reading", "Reading the branches\u{2026}".into())
            }
            Some(list) if list.repos.is_empty() => words("none", "No agent has a branch.".into()),
            _ => {}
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
                items.push((format!("agent {at} {}", row.session_id), Item::Agent(row)));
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
            Item::Agent(row) => self.row(row).upcast(),
        }
    }

    fn row(&self, row: &BranchView) -> gtk::Box {
        let card = column(3, []);
        card.set_widget_name(&format!("sy-branch-{}", row.session_id));
        card.add_css_class("card");
        card.add_css_class("sy-insight-card");
        card.append(&text(
            &format!("{} \u{b7} {}", row.agent, row.state),
            "heading",
        ));
        card.append(&text(&row.branch, "monospace"));
        card.append(&text(
            &row.facts.join(" \u{b7} "),
            if row.needs_you { "" } else { "dim-label" },
        ));
        if let Some(commit) = &row.commit {
            card.append(&text(commit, "caption dim-label"));
        }
        let mut actions = vec![];
        let open = |label: &str, name: &str, panel: Option<Panel>| {
            let (ctx, id) = (Rc::downgrade(&self.ctx), row.session_id.clone());
            button(label, name, move |_| {
                if let Some(ctx) = ctx.upgrade() {
                    ctx.command(UiCommand::OpenAgent(id.clone(), panel));
                }
            })
        };
        actions.push(open("Open agent", "sy-branch-open", None));
        if let Some(name) = row.copy.clone() {
            actions.push(button("Copy branch name", "sy-branch-copy", move |b| {
                copy(b, &name)
            }));
        }
        if let Some(pull) = &row.pull {
            actions.push(open(pull, "sy-branch-pull", Some(Panel::PullRequest)));
        }
        card.append(&buttons(actions));
        card
    }
}
