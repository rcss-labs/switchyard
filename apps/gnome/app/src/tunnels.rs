//! Tunnels to what runs elsewhere: a card on the Machine page. Rows are kept by their ids, so an
//! answer changes words and never moves a button from under the pointer.

use crate::answering::Answering;
use crate::ctx::Ctx;
use crate::in_line;
use crate::util::*;
use adw::prelude::*;
use app_core::questions::TerminalStep;
use app_core::tunnels::{self, Read};
use chrono::Local;
use gtk::{gio, glib, pango};
use serde_json::json;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};
use std::time::Duration;
use switchyard_proto::method;
use switchyard_proto::tunnels::{Tunnel, TunnelOpen, TunnelState};

/// The looks, a quarter of a second apart, for a tunnel asked for with "Open here".
const WAITS: u32 = 160;

/// A host, a target there and its port.
type Target = (String, Option<String>, u16);

struct TunnelRow {
    root: gtk::Box,
    name: gtk::Label,
    route: gtk::Label,
    state: gtk::Label,
    /// The buttons that depend on whether it has an address and speaks HTTP.
    open: gtk::Button,
    copy: gtk::Button,
    tell: gtk::MenuButton,
    again: Option<gtk::Button>,
    tunnel: Rc<RefCell<Tunnel>>,
}

pub struct TunnelsCard {
    pub root: gtk::Box,
    ctx: Rc<Ctx>,
    answering: Rc<Answering>,
    open_box: gtk::Box,
    earlier_box: gtk::Box,
    earlier_title: gtk::Label,
    empty: gtk::Label,
    notes: gtk::Label,
    rows: RefCell<HashMap<String, Rc<TunnelRow>>>,
    /// The targets "Open here" is still opening.
    waiting: RefCell<HashSet<Target>>,
    /// What would have gone to the browser.
    #[cfg(test)]
    pub(crate) browsed: RefCell<Vec<String>>,
    me: Weak<TunnelsCard>,
}

fn line(css: &[&str]) -> gtk::Label {
    let label = gtk::Label::new(None);
    label.set_xalign(0.0);
    label.set_wrap(true);
    label.set_wrap_mode(pango::WrapMode::WordChar);
    label.set_max_width_chars(20);
    for class in css {
        label.add_css_class(class);
    }
    label
}

fn small(label: &str, name: &str) -> gtk::Button {
    let button = gtk::Button::with_label(label);
    button.set_widget_name(name);
    button.set_valign(gtk::Align::Center);
    button
}

impl TunnelsCard {
    pub fn new(ctx: Rc<Ctx>, answering: Rc<Answering>) -> Rc<TunnelsCard> {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 6);
        root.set_widget_name("sy-tunnels");
        root.add_css_class("card");
        root.add_css_class("sy-panel");
        let head = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let title = line(&["heading"]);
        title.set_text("Tunnels");
        title.set_hexpand(true);
        head.append(&title);
        let new = small("New tunnel\u{2026}", "sy-tunnel-new");
        head.append(&new);
        root.append(&head);
        let empty = line(&["dim-label"]);
        empty.set_text("No tunnel is open. A tunnel brings a port of another computer here.");
        root.append(&empty);
        let open_box = gtk::Box::new(gtk::Orientation::Vertical, 8);
        root.append(&open_box);
        let earlier_title = line(&["caption-heading", "dim-label"]);
        earlier_title.set_text("Earlier");
        root.append(&earlier_title);
        let earlier_box = gtk::Box::new(gtk::Orientation::Vertical, 8);
        root.append(&earlier_box);
        let notes = line(&["dim-label", "caption"]);
        root.append(&notes);
        let card = Rc::new_cyclic(|me| TunnelsCard {
            root,
            ctx,
            answering,
            open_box,
            earlier_box,
            earlier_title,
            empty,
            notes,
            rows: RefCell::default(),
            waiting: RefCell::default(),
            #[cfg(test)]
            browsed: RefCell::default(),
            me: me.clone(),
        });
        let me = card.me.clone();
        new.connect_clicked(move |_| {
            if let Some(card) = me.upgrade() {
                card.new_dialog();
            }
        });
        card
    }

    pub fn refresh(&self, state: &app_core::state::AppState) {
        let on = tunnels::supported(&state.capabilities);
        self.root.set_visible(on);
        let Some(read) = state.tunnels.as_deref().filter(|_| on) else {
            return;
        };
        let mut old = self.rows.take();
        let mut new = HashMap::new();
        for (list, parent, earlier) in [
            (&read.open, &self.open_box, false),
            (&read.earlier, &self.earlier_box, true),
        ] {
            let mut before: Option<gtk::Widget> = None;
            for tunnel in list {
                // A tunnel that moved between the lists gets the buttons of its new place.
                let key = format!("{}{}", if earlier { "e:" } else { "" }, tunnel.id);
                let row = old
                    .remove(&key)
                    .unwrap_or_else(|| self.row(tunnel, earlier));
                update_row(&row, read, tunnel, earlier);
                let widget: gtk::Widget = row.root.clone().upcast();
                if widget.parent().is_none() {
                    parent.insert_child_after(&widget, before.as_ref());
                }
                before = Some(widget);
                new.insert(key, row);
            }
        }
        for row in old.values() {
            if let Some(parent) = row.root.parent().and_downcast::<gtk::Box>() {
                parent.remove(&row.root);
            }
        }
        self.rows.replace(new);
        self.empty.set_visible(read.open.is_empty());
        self.earlier_title.set_visible(!read.earlier.is_empty());
        let mut notes: Vec<&String> = vec![];
        for note in &read.notes {
            if !notes.contains(&note) {
                notes.push(note);
            }
        }
        let said: Vec<String> = notes
            .iter()
            .map(|n| app_core::plan::plain(n, 300))
            .collect();
        self.notes.set_visible(!said.is_empty());
        self.notes.set_text(&said.join("\n"));
    }

    /// One of `tunnels.*`, with what went wrong said.
    fn run(&self, method: &'static str, params: serde_json::Value) {
        let controller = self.ctx.controller.clone();
        let ctx = self.ctx.clone();
        crate::ctx::on_main(
            move |done| controller.tunnels_call(method, params, done),
            move |answer| {
                if let Err(e) = answer {
                    ctx.toast(&e.user_message());
                }
            },
        );
    }

    fn row(&self, tunnel: &Tunnel, earlier: bool) -> Rc<TunnelRow> {
        let id = tunnel.id.clone();
        let root = gtk::Box::new(gtk::Orientation::Vertical, 2);
        root.set_widget_name(&format!("sy-tunnel:{id}"));
        let name = line(&["heading"]);
        let route = line(&["sy-mono", "caption"]);
        let state = line(&["dim-label"]);
        state.set_widget_name("sy-tunnel-state");
        let actions = wrap_box(6, 4);
        let open = small("Open", "sy-tunnel-open");
        let copy = small("Copy address", "sy-tunnel-copy");
        let tell = gtk::MenuButton::new();
        tell.set_widget_name("sy-tunnel-tell");
        tell.set_label("Tell an agent");
        for widget in [
            open.upcast_ref::<gtk::Widget>(),
            copy.upcast_ref(),
            tell.upcast_ref(),
        ] {
            actions.append(widget);
        }
        let row_tunnel = Rc::new(RefCell::new(tunnel.clone()));
        let act = |label: &str, name: &str, method: &'static str| {
            let button = small(label, name);
            let (me, tunnel) = (self.me.clone(), row_tunnel.clone());
            button.connect_clicked(move |_| {
                let Some(card) = me.upgrade() else { return };
                let t = tunnel.borrow().clone();
                let params = match method {
                    method::TUNNELS_OPEN => json!({"host": t.host, "target_host": t.target_host,
                        "target_port": t.target_port, "local_port": t.local_port, "name": t.name}),
                    _ => json!({"id": t.id}),
                };
                card.run(method, params);
            });
            actions.append(&button);
            button
        };
        if earlier {
            act("Open again", "sy-tunnel-again", method::TUNNELS_OPEN);
            act("Forget", "sy-tunnel-forget", method::TUNNELS_FORGET);
        } else {
            act("Close", "sy-tunnel-close", method::TUNNELS_CLOSE);
        }
        // Shown only while the row is lost: Core replaces it, and keeps it when that fails.
        let again = (!earlier).then(|| act("Open again", "sy-tunnel-again", method::TUNNELS_OPEN));
        let current = row_tunnel.clone();
        open.connect_clicked(move |button| {
            if let Some(url) = tunnels::web_url(&current.borrow()) {
                let window = button.root().and_downcast::<gtk::Window>();
                gtk::UriLauncher::new(&url).launch(window.as_ref(), gio::Cancellable::NONE, |_| {});
            }
        });
        let (current, ctx) = (row_tunnel.clone(), self.ctx.clone());
        copy.connect_clicked(move |button| {
            if let Some(address) = tunnels::address(&current.borrow()) {
                button.clipboard().set_text(&address);
                ctx.toast(&format!("Copied {address}."));
            }
        });
        let (current, me) = (row_tunnel.clone(), self.me.clone());
        tell.set_create_popup_func(move |button| {
            let Some(card) = me.upgrade() else { return };
            button.set_popover(Some(&card.agents(&current.borrow())));
        });
        root.append(&name);
        root.append(&route);
        root.append(&state);
        root.append(&actions);
        Rc::new(TunnelRow {
            root,
            name,
            route,
            state,
            open,
            copy,
            tell,
            again,
            tunnel: row_tunnel,
        })
    }

    /// The agents that can be told of a tunnel. The words wait in their line.
    fn agents(&self, tunnel: &Tunnel) -> gtk::Popover {
        let popover = gtk::Popover::new();
        let list = gtk::Box::new(gtk::Orientation::Vertical, 2);
        let words = tunnels::telling(tunnel).unwrap_or_default();
        let agents = in_line::agents(&self.answering);
        for (session, title) in &agents {
            let label = gtk::Label::new(Some(title));
            label.set_xalign(0.0);
            label.set_ellipsize(pango::EllipsizeMode::End);
            label.set_max_width_chars(36);
            let pick = gtk::Button::new();
            pick.set_widget_name(&format!("sy-tunnel-to:{session}"));
            pick.set_child(Some(&label));
            pick.add_css_class("flat");
            let (me, id, words) = (self.me.clone(), session.clone(), words.clone());
            let popover = popover.downgrade();
            pick.connect_clicked(move |_| {
                if let Some(popover) = popover.upgrade() {
                    popover.popdown();
                }
                if let Some(card) = me.upgrade() {
                    card.tell(&id, &words);
                }
            });
            list.append(&pick);
        }
        if agents.is_empty() {
            list.append(&dim_label("No agent's terminal is open here."));
        }
        popover.set_child(Some(&list));
        popover
    }

    /// "Open here": a tunnel to that port, and the browser once it is open. A tunnel that is open
    /// already gives no new row, so the row is found by its host and target.
    pub fn open_here(&self, host: String, target: Option<String>, port: u16) {
        let of = (host.clone(), target.clone(), port);
        if !self.waiting.borrow_mut().insert(of.clone()) {
            return;
        }
        let open = TunnelOpen {
            host: host.clone(),
            target_host: target.clone(),
            target_port: port,
            local_port: None,
            name: None,
        };
        let params = serde_json::to_value(open).unwrap_or_default();
        let controller = self.ctx.controller.clone();
        let (ctx, me) = (self.ctx.clone(), self.me.clone());
        crate::ctx::on_main(
            move |done| controller.tunnels_call(method::TUNNELS_OPEN, params, done),
            move |answer| match answer {
                Ok(()) => {
                    ctx.toast(&format!("Opening a tunnel to {host}\u{2026}"));
                    if let Some(card) = me.upgrade() {
                        card.browse_when_open(host, target, port, WAITS);
                    }
                }
                Err(e) => {
                    if let Some(card) = me.upgrade() {
                        card.waiting.borrow_mut().remove(&of);
                    }
                    ctx.toast(&e.user_message());
                }
            },
        );
    }

    fn browse_when_open(&self, host: String, target: Option<String>, port: u16, left: u32) {
        let of = (host.clone(), target.clone(), port);
        let done = || {
            self.waiting.borrow_mut().remove(&of);
        };
        let state = self.ctx.controller.snapshot();
        let Some(read) = state.tunnels.as_deref() else {
            return done();
        };
        let Some(tunnel) = tunnels::find(read, &host, target.as_deref(), port) else {
            return done();
        };
        let open = tunnel.state == TunnelState::Open;
        if let Some(url) = tunnels::web_url(tunnel) {
            #[cfg(test)]
            self.browsed.borrow_mut().push(url.clone());
            #[cfg(not(test))]
            {
                crate::util::open_uri(&url);
            }
            return done();
        }
        // A port without a page: the address is what there is to say.
        if let Some(said) = tunnels::telling(tunnel).filter(|_| open) {
            self.ctx.toast(&said);
            return done();
        }
        if matches!(tunnel.state, TunnelState::Lost | TunnelState::Closed) || left == 0 {
            let now = Local::now().fixed_offset();
            let said = read.state_words(tunnel, now);
            self.ctx
                .toast(&format!("{}: {said}", tunnels::name(tunnel)));
            return done();
        }
        let me = self.me.clone();
        glib::timeout_add_local_once(Duration::from_millis(250), move || {
            if let Some(card) = me.upgrade() {
                card.browse_when_open(host, target, port, left - 1);
            }
        });
    }

    /// Into the agent's line, without Return: the owner sends it.
    fn tell(&self, agent: &str, words: &str) {
        let name = in_line::name_of(&self.answering, agent);
        let done = format!("It is in {name}'s line. Press Return there to send it.");
        let terminal = self.answering.terminals().typable(agent);
        let ctx = self.ctx.clone();
        let steps = vec![TerminalStep::Paste(words.to_string())];
        in_line::put(&self.answering, terminal, agent, steps, done, move |said| {
            ctx.toast(said)
        });
    }

    fn new_dialog(&self) {
        let state = self.ctx.controller.snapshot();
        let hosts: Vec<String> = state
            .hosts
            .iter()
            .filter(|h| app_core::otherhosts::elsewhere(&h.name))
            .map(|h| h.name.clone())
            .collect();
        let content = gtk::Box::new(gtk::Orientation::Vertical, 8);
        content.set_margin_start(18);
        content.set_margin_end(18);
        content.set_margin_top(12);
        content.set_margin_bottom(18);
        let field = |label: &str, name: &str, hint: &str| {
            let title = line(&["caption-heading"]);
            title.set_text(label);
            content.append(&title);
            let entry = gtk::Entry::new();
            entry.set_widget_name(name);
            entry.set_placeholder_text(Some(hint));
            entry.set_activates_default(true);
            entry.update_property(&[gtk::accessible::Property::Label(label)]);
            content.append(&entry);
            entry
        };
        let title = line(&["caption-heading"]);
        title.set_text("Through which host");
        content.append(&title);
        let said: Vec<String> = hosts
            .iter()
            .map(|name| {
                let there = state.hosts.iter().any(|h| {
                    h.name == *name && h.status == switchyard_proto::HostStatus::Connected
                });
                let name = app_core::plan::plain(name, 80);
                match there {
                    true => name,
                    false => format!("{name} (not connected)"),
                }
            })
            .collect();
        let names: Vec<&str> = said.iter().map(String::as_str).collect();
        let host = gtk::DropDown::from_strings(&names);
        host.set_widget_name("sy-tunnel-host");
        host.set_visible(!hosts.is_empty());
        content.append(&host);
        let none = line(&["dim-label"]);
        none.set_widget_name("sy-tunnel-no-host");
        none.set_text("Add one on the Hosts screen.");
        none.set_visible(hosts.is_empty());
        content.append(&none);
        // A host that is not in the list, by the name ssh knows.
        let other = field(
            "Or another SSH host",
            "sy-tunnel-other",
            "name in your SSH configuration",
        );
        let target = field(
            "Target",
            "sy-tunnel-target",
            "127.0.0.1, as the host sees it",
        );
        let port = field("Port", "sy-tunnel-port", "5432");
        let local = field("Local port", "sy-tunnel-local", "the same when it is free");
        let called = field("Name", "sy-tunnel-name", "orders db");
        let problem = line(&["error"]);
        problem.set_widget_name("sy-tunnel-problem");
        problem.set_visible(false);
        content.append(&problem);
        let open = small("Open", "sy-tunnel-open-it");
        open.add_css_class("suggested-action");
        open.set_halign(gtk::Align::End);
        content.append(&open);
        let dialog = adw::Dialog::new();
        dialog.set_title("New tunnel");
        dialog.set_content_width(420);
        let toolbar = adw::ToolbarView::new();
        toolbar.add_top_bar(&adw::HeaderBar::new());
        toolbar.set_content(Some(&scrolled(&content)));
        dialog.set_child(Some(&toolbar));
        dialog.set_default_widget(Some(&open));
        dialog.set_content_height(560);
        let (me, closing) = (self.me.clone(), dialog.clone());
        open.connect_clicked(move |button| {
            let Some(card) = me.upgrade() else { return };
            let typed = other.text().trim().to_string();
            let chosen = match typed.is_empty() {
                true => hosts
                    .get(host.selected() as usize)
                    .cloned()
                    .unwrap_or_default(),
                false => typed,
            };
            match tunnels::check(
                &chosen,
                &target.text(),
                &port.text(),
                &local.text(),
                &called.text(),
            ) {
                Ok(open) => {
                    // The dialog stays with what was typed until Core has answered.
                    problem.set_visible(false);
                    button.set_sensitive(false);
                    let params = serde_json::to_value(open).unwrap_or_default();
                    let controller = card.ctx.controller.clone();
                    let (button, problem, closing) =
                        (button.clone(), problem.clone(), closing.clone());
                    crate::ctx::on_main(
                        move |done| controller.tunnels_call(method::TUNNELS_OPEN, params, done),
                        move |answer| {
                            button.set_sensitive(true);
                            match answer {
                                Ok(()) => {
                                    closing.close();
                                }
                                Err(e) => {
                                    problem.set_text(&e.user_message());
                                    problem.set_visible(true);
                                }
                            }
                        },
                    );
                }
                Err(why) => {
                    problem.set_text(&why);
                    problem.set_visible(true);
                }
            }
        });
        dialog.present(Some(&self.root));
    }
}

fn update_row(row: &TunnelRow, read: &Read, tunnel: &Tunnel, earlier: bool) {
    *row.tunnel.borrow_mut() = tunnel.clone();
    row.name.set_text(&tunnels::name(tunnel));
    row.route.set_text(&tunnels::route(tunnel));
    let now = Local::now().fixed_offset();
    row.state.set_text(&read.state_words(tunnel, now));
    if tunnel.state == TunnelState::Lost && !earlier {
        row.state.add_css_class("error");
    } else {
        row.state.remove_css_class("error");
    }
    row.open
        .set_visible(!earlier && tunnels::web_url(tunnel).is_some());
    let reachable = !earlier && tunnels::address(tunnel).is_some();
    if let Some(again) = &row.again {
        again.set_visible(tunnel.state == TunnelState::Lost);
    }
    row.copy.set_visible(reachable);
    row.tell.set_visible(reachable);
}
