//! "Left running" on the Machine screen: the servers and containers agents started.

use crate::ctx::{Ctx, UiCommand};
use crate::insight_ui::{button, buttons, column, copy, text, while_shown, Rows};
use adw::prelude::*;
use app_core::controller::Controller;
use app_core::running::{self, Row};
use app_core::state::AppState;
use chrono::Utc;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use switchyard_proto::CAPABILITY_RUNNING;

#[derive(Debug)]
enum Item {
    Words(String),
    /// The row, what a stop said, and whether it is gone and only holds its place.
    Running(Box<Row>, Option<String>, bool),
}

/// The lines above the rows, and the rows.
type Shown = (Vec<(String, String)>, Vec<Row>);

pub struct RunningCard {
    pub root: gtk::Box,
    ctx: Rc<Ctx>,
    rows: Rows,
    /// The pointer is over the rows: none of them moves.
    held: Cell<bool>,
    /// The lines and the rows on screen.
    shown: RefCell<Shown>,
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
        let card = Rc::new(RunningCard {
            root,
            ctx,
            rows,
            held: Cell::new(false),
            shown: RefCell::default(),
        });
        let pointer = gtk::EventControllerMotion::new();
        let weak = Rc::downgrade(&card);
        pointer.connect_enter(move |_, _, _| {
            if let Some(card) = weak.upgrade() {
                card.hold(true);
            }
        });
        let weak = Rc::downgrade(&card);
        pointer.connect_leave(move |_| {
            if let Some(card) = weak.upgrade() {
                card.hold(false);
            }
        });
        card.rows.root.add_controller(pointer);
        card
    }

    pub fn hold(&self, held: bool) {
        self.held.set(held);
        if !held {
            self.refresh(&self.ctx.controller.snapshot());
        }
    }

    pub fn refresh(&self, state: &AppState) {
        self.root.set_visible(state.has(CAPABILITY_RUNNING));
        let part = &state.insight.running;
        let mut lines: Vec<(String, String)> = vec![];
        let mut words = |key: String, said: String| lines.push((key, said));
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
            let hosts = state
                .agents
                .values()
                .any(|s| app_core::otherhosts::elsewhere(&s.host));
            if hosts {
                words(
                    "containers".into(),
                    "Containers on hosts are not listed.".into(),
                );
            }
        }
        let held = self.held.get();
        let (before_lines, before) = self.shown.take();
        let now = part
            .value
            .as_ref()
            .map(|list| running::rows(list, Utc::now()));
        let rows = match now {
            Some(now) if held => running::held(&before, now),
            now => now.into_iter().flatten().map(|r| (r, false)).collect(),
        };
        // A line that came above the rows would move them too.
        if held && !before.is_empty() {
            lines = before_lines;
        }
        let mut items: Vec<(String, Item)> = lines
            .iter()
            .map(|(key, said)| (key.clone(), Item::Words(said.clone())))
            .collect();
        self.shown
            .replace((lines, rows.iter().map(|r| r.0.clone()).collect()));
        for (row, gone) in rows {
            let note = match gone {
                true => Some("No longer running.".to_string()),
                false => state.insight.stop_note(&row.id).map(str::to_string),
            };
            items.push((
                format!("row {}", row.id),
                Item::Running(Box::new(row), note, gone),
            ));
        }
        self.rows.set(&items, |item| match item {
            Item::Words(words) => text(words, "dim-label").upcast(),
            Item::Running(row, note, gone) => self.row(row, note.as_deref(), *gone).upcast(),
        });
        let rows = items.iter().any(|i| matches!(i.1, Item::Running(..)));
        if !held {
            self.place(rows);
        }
    }

    /// While something runs it comes before all else on its page.
    fn place(&self, first: bool) {
        let Some(page) = self.root.parent().and_downcast::<gtk::Box>() else {
            return;
        };
        let after = match first {
            true => None,
            false => page
                .last_child()
                .filter(|last| last != self.root.upcast_ref::<gtk::Widget>()),
        };
        let moves = first || after.is_some();
        if moves && self.root.prev_sibling() != after {
            page.reorder_child_after(&self.root, after.as_ref());
        }
    }

    fn row(&self, row: &Row, note: Option<&str>, gone: bool) -> gtk::Box {
        let card = column(3, []);
        card.set_widget_name(&format!("sy-running-{}", row.id));
        card.add_css_class("card");
        card.add_css_class("sy-insight-card");
        card.append(&text(&row.title, "heading"));
        card.append(&text(&row.facts, "caption dim-label"));
        card.append(&text(&row.whose, ""));
        let mut actions = vec![];
        for (words, url) in row.open.clone() {
            let target = url.clone();
            let open = button(&words, "sy-running-open", move |_| {
                crate::util::open_uri(&target)
            });
            open.set_tooltip_text(Some(&url));
            actions.push(open);
        }
        let tunnels = app_core::tunnels::supported(&self.ctx.controller.snapshot().capabilities);
        if let Some((host, target, port)) = row.here.clone().filter(|_| tunnels) {
            let ctx = Rc::downgrade(&self.ctx);
            actions.push(button("Open here", "sy-running-here", move |_| {
                if let Some(ctx) = ctx.upgrade() {
                    ctx.command(UiCommand::OpenHere(host.clone(), target.clone(), port));
                }
            }));
        }
        if let Some(address) = row.address.clone() {
            let target = address.clone();
            let copied = button("Copy address", "sy-running-copy", move |b| copy(b, &target));
            copied.set_tooltip_text(Some(&address));
            actions.push(copied);
        }
        if let Some(session) = row.session.clone() {
            let ctx = Rc::downgrade(&self.ctx);
            let which = session.clone();
            let agent = button("Open agent", "sy-running-agent", move |_| {
                if let Some(ctx) = ctx.upgrade() {
                    ctx.command(UiCommand::OpenAgent(which.clone(), None));
                }
            });
            agent.set_tooltip_text(Some(&session));
            actions.push(agent);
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
        let actions = buttons(actions);
        actions.set_sensitive(!gone);
        card.append(&actions);
        // Under the buttons: what a stop said does not move them.
        if let Some(note) = note {
            card.append(&text(note, "warning"));
        }
        card
    }
}
