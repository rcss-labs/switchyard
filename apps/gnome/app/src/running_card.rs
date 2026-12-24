//! "Left running" on the Machine screen: the servers and containers agents started.

use crate::ctx::{Ctx, UiCommand};
use crate::insight_ui::{button, buttons, column, copy, text, while_shown, Rows};
use adw::prelude::*;
use app_core::controller::Controller;
use app_core::running::{self, Row};
use app_core::state::AppState;
use chrono::Utc;
use std::rc::Rc;
use switchyard_proto::CAPABILITY_RUNNING;

#[derive(Debug)]
enum Item {
    Words(String),
    Running(Row, Option<String>),
}

pub struct RunningCard {
    pub root: gtk::Box,
    ctx: Rc<Ctx>,
    rows: Rows,
}

impl RunningCard {
    pub fn new(ctx: Rc<Ctx>) -> Rc<RunningCard> {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 8);
        root.set_widget_name("sy-running");
        root.set_visible(false);
        root.append(&text("Left running", "heading"));
        let rows = Rows::new(8);
        root.append(&rows.root);
        while_shown(
            &root,
            &ctx,
            Controller::show_running,
            Some((10, Controller::load_running)),
        );
        Rc::new(RunningCard { root, ctx, rows })
    }

    pub fn refresh(&self, state: &AppState) {
        self.root.set_visible(state.has(CAPABILITY_RUNNING));
        let part = &state.insight.running;
        let mut items: Vec<(String, Item)> = vec![];
        let mut words = |key: String, said: String| items.push((key, Item::Words(said)));
        if let Some(error) = &part.error {
            words("error".into(), error.clone());
        }
        match &part.value {
            None if part.error.is_none() => words("reading".into(), "Looking\u{2026}".into()),
            Some(list) if list.rows.is_empty() => {
                words("none".into(), "Nothing was left running.".into())
            }
            _ => {}
        }
        if let Some(list) = &part.value {
            for said in running::not_listed(list) {
                words(said.clone(), said);
            }
            let hosts = state.agents.values().any(|s| !s.host.is_empty());
            if hosts {
                words(
                    "containers".into(),
                    "Containers on hosts are not listed.".into(),
                );
            }
            for row in running::rows(list, Utc::now()) {
                let note = state.insight.stop_note(&row.id).map(str::to_string);
                items.push((format!("row {}", row.id), Item::Running(row, note)));
            }
        }
        self.rows.set(&items, |item| match item {
            Item::Words(words) => text(words, "dim-label").upcast(),
            Item::Running(row, note) => self.row(row, note.as_deref()).upcast(),
        });
    }

    fn row(&self, row: &Row, note: Option<&str>) -> gtk::Box {
        let card = column(3, []);
        card.set_widget_name(&format!("sy-running-{}", row.id));
        card.add_css_class("card");
        card.add_css_class("sy-insight-card");
        card.append(&text(&row.title, "heading"));
        card.append(&text(&row.facts, "caption dim-label"));
        card.append(&text(&row.whose, ""));
        if let Some(note) = note {
            card.append(&text(note, "warning"));
        }
        let mut actions = vec![];
        if let Some(url) = row.open.clone() {
            actions.push(button("Open", "sy-running-open", move |_| {
                crate::util::open_uri(&url)
            }));
        }
        if let Some(address) = row.address.clone() {
            actions.push(button("Copy address", "sy-running-copy", move |b| {
                copy(b, &address)
            }));
        }
        if let Some(session) = row.session.clone() {
            let ctx = Rc::downgrade(&self.ctx);
            actions.push(button("Open agent", "sy-running-agent", move |_| {
                if let Some(ctx) = ctx.upgrade() {
                    ctx.command(UiCommand::OpenAgent(session.clone(), None));
                }
            }));
        }
        let (controller, id, force) = (self.ctx.controller.clone(), row.id.clone(), row.force);
        let stop = button(
            if force { "Stop by force" } else { "Stop" },
            "sy-running-stop",
            move |_| controller.stop_running(&id, force),
        );
        // A flat button would draw the white words of this class on the page itself.
        stop.remove_css_class("flat");
        stop.add_css_class("destructive-action");
        actions.push(stop);
        card.append(&buttons(actions));
        card
    }
}
