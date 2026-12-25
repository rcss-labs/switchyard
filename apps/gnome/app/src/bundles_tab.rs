//! The "Bundles" panel: the log bundles an agent was given.

use crate::ctx::{Ctx, UiCommand};
use crate::insight_ui::{button, buttons, column, copy, text, while_shown, Rows};
use crate::util::{clamped, scrolled};
use adw::prelude::*;
use app_core::bundles::{self, Card};
use app_core::state::AppState;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const READS: &str = "The agent can read everything in this bundle.";

pub struct BundlesTab {
    pub root: gtk::Box,
    ctx: Rc<Ctx>,
    status: gtk::Label,
    rows: Rows,
    /// For an agent on another computer: the path of a bundle that is there already.
    there: gtk::Box,
    agent: RefCell<Option<String>>,
    shown: Cell<bool>,
}

impl BundlesTab {
    pub fn new(ctx: Rc<Ctx>) -> Rc<BundlesTab> {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.set_widget_name("sy-bundles");
        let content = gtk::Box::new(gtk::Orientation::Vertical, 8);
        let status = text("", "dim-label");
        content.append(&status);
        let rows = Rows::new(8);
        content.append(&rows.root);
        let there = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let path = gtk::Entry::new();
        path.set_widget_name("sy-bundle-there");
        path.set_width_chars(1);
        path.set_hexpand(true);
        path.set_placeholder_text(Some("Path of a bundle on the host"));
        there.append(&path);
        content.append(&there);
        root.append(&scrolled(&clamped(&content, 760)));
        let tab = Rc::new(BundlesTab {
            root,
            ctx: ctx.clone(),
            status,
            rows,
            there: there.clone(),
            agent: RefCell::default(),
            shown: Cell::new(false),
        });
        let weak = Rc::downgrade(&tab);
        let give = button("Give", "sy-bundle-give-there", move |_| {
            let Some(tab) = weak.upgrade() else { return };
            let typed = path.text().trim().to_string();
            let id = tab.agent.borrow().clone();
            if let (Some(id), false) = (id, typed.is_empty()) {
                tab.ctx.controller.add_bundle(&id, &typed, true);
                path.set_text("");
            }
        });
        there.append(&give);
        let weak = Rc::downgrade(&tab);
        while_shown(
            &tab.root,
            &ctx,
            move |controller, shown| {
                if let Some(tab) = weak.upgrade() {
                    tab.shown.set(shown);
                    let id = tab.agent.borrow().clone().filter(|_| shown);
                    controller.show_bundles(id);
                }
            },
            None,
        );
        tab
    }

    pub fn set_agent(&self, id: &str) {
        self.agent.replace(Some(id.to_string()));
    }

    pub fn refresh(&self, state: &AppState) {
        if !self.shown.get() {
            return;
        }
        let Some(id) = self.agent.borrow().clone() else {
            return;
        };
        let elsewhere = state.agents.get(&id).is_some_and(|s| !s.host.is_empty());
        self.there.set_visible(elsewhere);
        let part = &state.insight.bundles;
        let list = part
            .value
            .as_ref()
            .filter(|_| part.of().is_some_and(|k| k == &id));
        let problem = state.insight.bundle_problem(&id).or(part.error.as_deref());
        let status = match (problem, list) {
            (Some(problem), _) => app_core::copies::visible(problem),
            (None, None) => "Reading\u{2026}".into(),
            (None, Some(list)) if list.is_empty() => {
                "Drop a .zip, .tar, .tar.gz, .tgz, .gz or .log file on the agent's terminal.".into()
            }
            // Said once: Core may say it among a bundle's notes.
            (None, Some(list)) if list.iter().any(|b| b.notes.iter().any(|n| n == READS)) => {
                String::new()
            }
            (None, Some(_)) => READS.into(),
        };
        self.status.set_text(&status);
        self.status.set_visible(!status.is_empty());
        let cards: Vec<(String, Card)> = list
            .into_iter()
            .flatten()
            .map(|b| (format!("{id}/{}", b.id), bundles::card(b)))
            .collect();
        self.rows.set(&cards, |card| self.card(&id, card).upcast());
    }

    fn card(&self, session: &str, card: &Card) -> gtk::Box {
        let held = column(4, []);
        held.set_widget_name(&format!("sy-bundle-{}", card.id));
        held.add_css_class("card");
        held.add_css_class("sy-insight-card");
        held.append(&text(&card.title, "heading"));
        held.append(&text(&card.status, ""));
        // A failed bundle left nothing.
        if !card.path.is_empty() {
            held.append(&text(&card.path, "caption monospace dim-label"));
        }
        if let Some(progress) = card.progress {
            let bar = gtk::ProgressBar::new();
            bar.set_fraction(progress);
            held.append(&bar);
        }
        for (heading, lines) in &card.sections {
            let heading = text(heading, "caption-heading");
            heading.set_margin_top(6);
            held.append(&heading);
            held.append(&text(&lines.join("\n"), "caption"));
        }
        let logs = app_core::logs::supported(&self.ctx.controller.snapshot().capabilities);
        if logs && !card.read.is_empty() {
            let heading = text("Read", "caption-heading");
            heading.set_margin_top(6);
            held.append(&heading);
            let host = self.ctx.controller.agent(session).map(|s| s.host);
            let host = host.filter(|h| app_core::otherhosts::elsewhere(h));
            let mut files = vec![];
            for (name, path) in &card.read {
                let ctx = Rc::downgrade(&self.ctx);
                let (path, host) = (path.clone(), host.clone());
                let read = button(name, "sy-bundle-read", move |_| {
                    if let Some(ctx) = ctx.upgrade() {
                        ctx.command(UiCommand::ReadLog(path.clone(), host.clone()));
                    }
                });
                read.set_tooltip_text(Some(&format!("Read {name}")));
                files.push(read);
            }
            held.append(&buttons(files));
        }
        let (controller, session, id, cancel) = (
            self.ctx.controller.clone(),
            session.to_string(),
            card.id.clone(),
            card.cancel,
        );
        let mut actions = vec![];
        if card.tell {
            let ctx = Rc::downgrade(&self.ctx);
            let (session, id) = (session.clone(), id.clone());
            actions.push(button("Tell the agent", "sy-bundle-tell", move |_| {
                if let Some(ctx) = ctx.upgrade() {
                    ctx.command(UiCommand::TellBundle(session.clone(), id.clone()));
                }
            }));
        }
        let path = card.path.clone();
        let copy_path = button("Copy path", "sy-bundle-copy", move |b| copy(b, &path));
        copy_path.set_tooltip_text(Some(&card.path));
        if !card.path.is_empty() {
            actions.push(copy_path);
        }
        actions.push(button(
            if cancel { "Cancel" } else { "Remove" },
            "sy-bundle-drop",
            move |_| controller.drop_bundle(&session, &id, cancel),
        ));
        held.append(&buttons(actions));
        held
    }
}
