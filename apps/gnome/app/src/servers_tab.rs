//! The "Servers" panel of an agent: its servers by name, the key that waits to be accepted, and
//! what the owner does with them. The words are in `app_core::servers`. A server's name, address
//! and problem come from Core and are shown as plain text.

use crate::aws_card::wraps_like_a_column;
use crate::ctx::{on_main, Ctx};
use crate::database_form;
use crate::insight_ui::{column, text, while_shown, Rows};
use crate::server_form;
use crate::util::{chip, clamped, scrolled};
use adw::prelude::*;
use app_core::copies::visible;
use app_core::otherhosts;
use app_core::servers::{self, Tone};
use app_core::state::AppState;
use app_core::RpcResult;
use chrono::Utc;
use serde_json::json;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::process::Stdio;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::{Duration, Instant};
use switchyard_proto::*;

/// "Accept key" waits this long after the offered key first showed or changed, so that a click
/// meant for something else does not accept it.
const ACCEPT_WAITS: Duration = Duration::from_secs(1);
/// "Open" waits this long after the program started: a double click must not open two desktops.
const OPEN_WAITS: Duration = Duration::from_secs(3);

pub struct ServersTab {
    pub root: gtk::Box,
    pub ctx: Rc<Ctx>,
    intro: gtk::Label,
    /// The intro and the buttons: below one another where there are two buttons.
    top: gtk::Box,
    add: gtk::Button,
    add_database: gtk::Button,
    note: gtk::Label,
    /// The command that updates Switchyard on a host.
    update: gtk::Box,
    command: gtk::Label,
    error: gtk::Label,
    none: gtk::Box,
    none_title: gtk::Label,
    none_help: gtk::Label,
    rows: Rows,
    agent: RefCell<Option<String>>,
    shown: Cell<bool>,
    /// What is on screen: a button sends what its row showed.
    drawn: RefCell<Option<(String, Arc<Servers>)>>,
    /// The offered keys on screen, by agent and server, and since when.
    offered: RefCell<HashMap<String, (String, Instant)>>,
    /// What takes the dialog of this panel away when the agent goes; it holds what the dialog
    /// needs while it is open.
    leave: RefCell<Option<Box<dyn Fn()>>>,
    /// The servers whose desktop was asked for, by agent and server, while "Open" is held.
    opening: Rc<RefCell<HashSet<String>>>,
}

/// Everything a row shows: it is drawn again when this changes.
#[derive(Debug)]
struct Card {
    server: Server,
    state: (String, Tone),
    busy: bool,
    opening: bool,
    /// The offered key is too new to be accepted.
    accept_waits: bool,
    usable: bool,
    finished: bool,
    rdp_program: bool,
    /// A database of a kind that is offered: it has a row of its own.
    /// Its second line, "through db1 · 30 s, 500 rows".
    database: Option<String>,
}

/// One of the buttons of a row.
#[derive(Debug, Clone, Copy)]
enum Act {
    Accept,
    Open,
    Try,
    Edit,
    Remove,
}

impl ServersTab {
    pub fn new(ctx: Rc<Ctx>) -> Rc<ServersTab> {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.set_widget_name("sy-servers");
        let content = gtk::Box::new(gtk::Orientation::Vertical, 8);
        wraps_like_a_column(&content);
        // That layout takes no spacing of the box: the theme gives it.
        content.add_css_class("sy-servers-column");

        let top = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let intro = text(servers::REACHES, "sy-conn-quiet");
        intro.set_widget_name("sy-servers-intro");
        intro.set_hexpand(true);
        top.append(&intro);
        let add = gtk::Button::with_label(servers::ADD);
        add.set_widget_name("sy-servers-add");
        let add_database = gtk::Button::with_label(servers::ADD_DATABASE);
        add_database.set_widget_name("sy-servers-add-database");
        add_database.set_visible(false);
        let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        buttons.set_halign(gtk::Align::End);
        buttons.set_valign(gtk::Align::Start);
        buttons.set_hexpand(true);
        buttons.append(&add);
        buttons.append(&add_database);
        top.append(&buttons);
        content.append(&top);
        let note = text("", "sy-banner sy-servers-note");
        note.set_widget_name("sy-servers-note");
        content.append(&note);
        let update = column(4, []);
        update.append(&text(servers::RUN_HERE, "sy-conn-quiet"));
        let command = text("", "sy-mono caption");
        command.set_widget_name("sy-servers-update");
        command.set_selectable(true);
        update.append(&command);
        let copy = gtk::Button::with_label("Copy command");
        copy.set_widget_name("sy-servers-copy");
        copy.set_halign(gtk::Align::Start);
        let (said, toaster) = (command.clone(), ctx.clone());
        copy.connect_clicked(move |button| {
            button.clipboard().set_text(&said.text());
            toaster.toast("Command copied");
        });
        update.append(&copy);
        content.append(&update);
        let error = text("", "sy-conn-problem");
        error.set_widget_name("sy-servers-error");
        content.append(&error);
        let none = column(4, []);
        none.set_widget_name("sy-servers-none");
        none.set_margin_top(24);
        let title = text(servers::NONE_YET, "heading");
        let none_help = text(servers::NONE_YET_HELP, "sy-conn-quiet");
        for line in [&title, &none_help] {
            line.set_xalign(0.5);
            line.set_justify(gtk::Justification::Center);
            none.append(line);
        }
        content.append(&none);
        let rows = Rows::new(8);
        wraps_like_a_column(&rows.root);
        rows.root.add_css_class("sy-servers-column");
        content.append(&rows.root);
        for hidden in [&note, &error] {
            hidden.set_visible(false);
        }
        none.set_visible(false);
        update.set_visible(false);
        add.set_visible(false);
        root.append(&scrolled(&clamped(&content, 760)));

        let tab = Rc::new(ServersTab {
            root,
            ctx: ctx.clone(),
            intro,
            top,
            add,
            add_database,
            note,
            update,
            command,
            error,
            none,
            none_title: title,
            none_help,
            rows,
            agent: RefCell::default(),
            shown: Cell::new(false),
            drawn: RefCell::default(),
            offered: RefCell::default(),
            leave: RefCell::default(),
            opening: Rc::default(),
        });
        let weak = Rc::downgrade(&tab);
        tab.add.connect_clicked(move |_| {
            if let Some(tab) = weak.upgrade() {
                let drawn = tab.drawn.borrow().clone();
                if let Some((session, list)) = drawn {
                    server_form::present(&tab, &session, &list, None);
                }
            }
        });
        let weak = Rc::downgrade(&tab);
        tab.add_database.connect_clicked(move |_| {
            if let Some(tab) = weak.upgrade() {
                let drawn = tab.drawn.borrow().clone();
                if let Some((session, list)) = drawn {
                    let protocols = tab.databases(&list);
                    database_form::present(&tab, &session, &list, protocols, None);
                }
            }
        });
        let weak = Rc::downgrade(&tab);
        while_shown(
            &tab.root,
            &ctx,
            move |controller, shown| {
                if let Some(tab) = weak.upgrade() {
                    tab.shown.set(shown);
                    let id = tab.agent.borrow().clone();
                    match (shown, id) {
                        (true, id) => controller.show_servers(id),
                        (false, id) => {
                            tab.offered.borrow_mut().clear();
                            if let Some(id) = id {
                                controller.hide_servers(&id);
                            }
                        }
                    }
                }
            },
            None,
        );
        tab
    }

    /// The kinds of database that are offered for `list`.
    fn databases(&self, list: &Servers) -> Vec<String> {
        let state = self.ctx.controller.snapshot();
        servers::database_protocols(list, state.has(CAPABILITY_DATABASES))
    }

    /// Remembers how to take the dialog of this panel away with its agent. One is open at a
    /// time.
    pub fn opened(&self, leave: impl Fn() + 'static) {
        let before = self.leave.replace(Some(Box::new(leave)));
        drop(before);
    }

    pub fn set_agent(&self, id: &str) {
        let before = self.agent.replace(Some(id.to_string()));
        if before.is_some_and(|before| before != id) {
            // A form of the other agent, and the password in it, do not stay.
            let leave = self.leave.take();
            if let Some(leave) = leave {
                leave();
            }
        }
        if self.shown.get() {
            self.ctx.controller.show_servers(Some(id.to_string()));
        }
    }

    pub fn refresh(self: &Rc<Self>, state: &AppState) {
        if !self.shown.get() {
            return;
        }
        let Some(id) = self.agent.borrow().clone() else {
            return;
        };
        let part = &state.servers;
        let list = part.list(&id).cloned();
        self.drawn
            .replace(list.clone().map(|list| (id.clone(), list)));
        let session = state.agents.get(&id);
        let finished = session.is_some_and(|s| s.state == SessionState::Done);

        let problem = part
            .error
            .as_deref()
            .filter(|_| part.shown.as_ref() == Some(&id));
        self.error.set_visible(problem.is_some());
        self.error.set_text(&visible(problem.unwrap_or_default()));
        let note = list
            .as_ref()
            .and_then(|l| l.note.as_deref().filter(|_| !l.usable));
        self.note.set_visible(note.is_some());
        self.note.set_text(&visible(note.unwrap_or_default()));
        let command = list.as_ref().and_then(|l| l.update_command.as_deref());
        self.update.set_visible(command.is_some());
        self.command.set_text(&visible(command.unwrap_or_default()));
        self.intro.set_visible(!finished);
        self.add.set_visible(list.is_some() && !finished);
        let databases = list.as_ref().map(|l| self.databases(l)).unwrap_or_default();
        let two = !databases.is_empty() && !finished;
        self.add_database.set_visible(two);
        let saved = id == SAVED_OWNER;
        self.intro.set_text(match saved {
            true => servers::SAVED_INTRO,
            false => servers::intro_words(list.as_deref(), two),
        });
        self.none_title.set_text(match saved {
            true => servers::SAVED_NONE,
            false => servers::NONE_YET,
        });
        self.top.set_orientation(match two {
            true => gtk::Orientation::Vertical,
            false => gtk::Orientation::Horizontal,
        });
        self.none
            .set_visible(list.as_ref().is_some_and(|l| l.servers.is_empty()));

        self.none_help.set_text(match (saved, finished) {
            (true, _) => servers::SAVED_NONE_HELP,
            (false, true) => servers::NONE_FINISHED,
            (false, false) => servers::NONE_YET_HELP,
        });

        let now = Utc::now();
        let cards: Vec<(String, Card)> = list
            .iter()
            .flat_map(|list| {
                list.servers.iter().map(|server| {
                    let trying = part.is_trying(&id, &server.id);
                    let database = databases
                        .contains(&server.protocol)
                        .then(|| servers::route_words(server, list));
                    let state = match database {
                        Some(_) => servers::database_state_words(server, trying, now),
                        None => servers::state_words(server, trying, now),
                    };
                    let card = Card {
                        state,
                        busy: part.is_busy(&id, &server.id),
                        opening: self
                            .opening
                            .borrow()
                            .contains(&format!("{id}/{}", server.id)),
                        accept_waits: self.accept_waits(&format!("{id}/{}", server.id), server),
                        server: server.clone(),
                        usable: list.usable
                            && (database.is_some()
                                || servers::usable_protocol(list, &server.protocol)),
                        database,
                        finished,
                        rdp_program: list.rdp_program.is_some(),
                    };
                    // A new name is a new row: a screen reader is told it anew.
                    (format!("{id}/{}/{}", server.id, server.name), card)
                })
            })
            .collect();
        self.rows.set(&cards, |card| self.card(card).upcast());
    }

    /// True while the offered key of a server is new on screen; draws again when it no longer is.
    fn accept_waits(self: &Rc<Self>, key: &str, server: &Server) -> bool {
        let mut offered = self.offered.borrow_mut();
        let Some(accept) = servers::key_to_accept(server) else {
            offered.remove(key);
            return false;
        };
        let now = Instant::now();
        match offered.get(key) {
            Some((fingerprint, since)) if *fingerprint == accept.fingerprint => {
                now.duration_since(*since) < ACCEPT_WAITS
            }
            _ => {
                offered.insert(key.to_string(), (accept.fingerprint, now));
                let weak = Rc::downgrade(self);
                gtk::glib::timeout_add_local_once(ACCEPT_WAITS, move || {
                    if let Some(tab) = weak.upgrade() {
                        tab.refresh(&tab.ctx.controller.snapshot());
                    }
                });
                true
            }
        }
    }

    fn card(self: &Rc<Self>, card: &Card) -> gtk::Box {
        let server = &card.server;
        let root = column(4, []);
        root.set_widget_name(&format!("sy-server:{}", server.id));
        root.add_css_class("card");
        root.add_css_class("sy-insight-card");

        let head = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        // Only as wide as its words, so that the tag follows it; cut where there is no room.
        let name = gtk::Label::new(Some(&visible(&server.name)));
        name.add_css_class("heading");
        name.set_ellipsize(gtk::pango::EllipsizeMode::End);
        name.set_tooltip_text(Some(&visible(&server.name)));
        name.set_widget_name("sy-server-name");
        head.append(&name);
        let word = match card.database {
            Some(_) => servers::database_word(&server.protocol),
            None => servers::protocol_word(&server.protocol),
        };
        let protocol = chip(&word, "");
        protocol.set_widget_name("sy-server-protocol");
        protocol.set_valign(gtk::Align::Start);
        head.append(&protocol);
        if !card.finished {
            let state = gtk::Label::new(Some(&card.state.0));
            state.add_css_class(tone_class(card.state.1));
            state.set_widget_name("sy-server-state");
            state.add_css_class("heading");
            state.set_hexpand(true);
            state.set_halign(gtk::Align::End);
            head.append(&state);
        }
        root.append(&head);
        let words = match card.database {
            Some(_) => servers::database_target(server),
            None => servers::target(server),
        };
        let target = text(&words, "sy-conn-quiet");
        target.set_widget_name("sy-server-target");
        root.append(&target);
        if card.finished {
            return root;
        }
        if let Some(route) = &card.database {
            let route = text(route, "sy-conn-quiet caption");
            route.set_widget_name("sy-server-route");
            root.append(&route);
        }
        if let Some((words, tone)) = servers::problem_words(server) {
            let problem = text(&words, tone_class(tone));
            problem.set_widget_name("sy-server-problem");
            root.append(&problem);
        }
        // Lent to this agent: its key, its password and the rest belong to Settings.
        if server.saved {
            let words = "Saved in Settings, Connections. Change it there.";
            let lent = text(words, "sy-conn-quiet caption");
            lent.set_widget_name("sy-server-lent");
            root.append(&lent);
            return root;
        }
        let rdp = server.protocol == PROTOCOL_RDP;
        if rdp && !card.rdp_program {
            let none = text(servers::NO_RDP_PROGRAM, "sy-conn-problem");
            none.set_widget_name("sy-server-rdp");
            root.append(&none);
            let install = text(servers::INSTALL_RDP, "sy-mono caption");
            install.set_widget_name("sy-server-install");
            install.set_selectable(true);
            root.append(&install);
        }

        let key = servers::key_to_accept(server);
        if let Some(key) = &key {
            for print in &key.prints {
                let label = text(&print.head(), "sy-conn-quiet caption");
                label.set_margin_top(4);
                root.append(&label);
                let line = print_line(&print.fingerprint);
                line.set_widget_name("sy-server-print");
                line.set_selectable(true);
                root.append(&line);
            }
            let help = text(key.help, "sy-conn-quiet caption");
            help.set_widget_name("sy-server-key-help");
            root.append(&help);
        }

        let actions = crate::util::wrap_box(6, 4);
        actions.set_margin_top(4);
        actions.set_halign(gtk::Align::End);
        let known = card.database.is_some() || servers::known_protocol(&server.protocol);
        let usable = card.usable;
        let mut offered = vec![];
        if let Some(key) = &key {
            offered.push((Act::Accept, key.button, "accept", !card.accept_waits));
        }
        if known && rdp {
            let open = if card.opening {
                "Opening\u{2026}"
            } else {
                "Open"
            };
            offered.push((Act::Open, open, "open", usable && card.rdp_program));
        }
        if known {
            offered.push((Act::Try, "Try", "try", usable));
        }
        offered.push((Act::Edit, "Edit", "edit", true));
        offered.push((Act::Remove, "Remove", "remove", true));
        for (act, label, word, enabled) in offered {
            let button = gtk::Button::with_label(label);
            button.set_widget_name(&format!("sy-server-{word}:{}", server.id));
            // While something is under way the whole row waits.
            button.set_sensitive(enabled && !card.busy);
            // A screen reader hears which server the button is about.
            let of = format!("{label}: {}", visible(&server.name));
            button.update_property(&[gtk::accessible::Property::Label(&of)]);
            let (weak, id) = (Rc::downgrade(self), server.id.clone());
            button.connect_clicked(move |_| Self::act(&weak, act, &id));
            actions.append(&button);
        }
        root.append(&actions);
        root
    }

    fn act(weak: &Weak<ServersTab>, act: Act, id: &str) {
        let Some(tab) = weak.upgrade() else { return };
        let drawn = tab.drawn.borrow().clone();
        let Some((session, list)) = drawn else { return };
        let Some(server) = list.servers.iter().find(|s| s.id == id) else {
            return;
        };
        if tab.ctx.controller.snapshot().servers.is_busy(&session, id) {
            return;
        }
        match act {
            Act::Accept => tab.accept(&session, server),
            Act::Open => tab.open(&session, id),
            Act::Try => tab.try_server(&session, id),
            Act::Edit => {
                let databases = tab.databases(&list);
                match databases.contains(&server.protocol) {
                    true => database_form::present(&tab, &session, &list, databases, Some(server)),
                    false => server_form::present(&tab, &session, &list, Some(server)),
                }
            }
            Act::Remove => tab.remove(&session, server),
        }
    }

    /// Accepts the fingerprint the row shows; a changed one only after asking.
    fn accept(self: &Rc<Self>, session: &str, server: &Server) {
        let Some(key) = servers::key_to_accept(server) else {
            return;
        };
        let shown = self
            .offered
            .borrow()
            .get(&format!("{session}/{}", server.id))
            .cloned();
        // What is new on screen, or not on it, is not accepted.
        let settled = shown.is_some_and(|(fingerprint, since)| {
            fingerprint == key.fingerprint && since.elapsed() >= ACCEPT_WAITS
        });
        if !settled {
            return;
        }
        let params =
            json!({"session_id": session, "id": server.id, "fingerprint": key.fingerprint});
        let (session, id) = (session.to_string(), server.id.clone());
        if server.host_key.state != HOST_KEY_CHANGED {
            return self.call(method::SERVERS_ACCEPT_KEY, &session, &id, params);
        }
        let (heading, body, prints) = servers::accept_question(server, &key);
        let shown = column(10, []);
        for (head, fingerprint) in prints {
            let lines = column(2, []);
            lines.append(&text(&head, "sy-conn-quiet caption"));
            lines.append(&print_line(&fingerprint));
            shown.append(&lines);
        }
        self.ask(&heading, Some(&body), Some(shown), key.button, move |tab| {
            tab.call(method::SERVERS_ACCEPT_KEY, &session, &id, params.clone());
        });
    }

    /// One of the calls that answer the list, with what went wrong said.
    fn call(&self, method: &'static str, session: &str, id: &str, params: serde_json::Value) {
        let controller = self.ctx.controller.clone();
        if !controller.hold_server(session, id) {
            return;
        }
        let ctx = self.ctx.clone();
        let (session, id) = (session.to_string(), id.to_string());
        let release = controller.clone();
        on_main(
            move |done| controller.servers_call(method, params, done),
            move |result: RpcResult<Servers>| {
                release.release_server(&session, &id);
                if let Err(e) = result {
                    ctx.toast(&visible(&e.to_string()));
                }
            },
        );
    }

    /// A question before something that cannot be taken back.
    fn ask(
        self: &Rc<Self>,
        heading: &str,
        body: Option<&str>,
        extra: Option<gtk::Box>,
        confirm: &str,
        then: impl Fn(&Rc<ServersTab>) + 'static,
    ) {
        let dialog = adw::AlertDialog::new(Some(heading), body);
        dialog.add_responses(&[("cancel", "Cancel"), ("confirm", confirm)]);
        dialog.set_response_appearance("confirm", adw::ResponseAppearance::Destructive);
        dialog.set_default_response(Some("cancel"));
        dialog.set_close_response("cancel");
        dialog.set_extra_child(extra.as_ref());
        let weak = Rc::downgrade(self);
        dialog.connect_response(None, move |_, response| {
            if let Some(tab) = weak.upgrade().filter(|_| response == "confirm") {
                then(&tab);
            }
        });
        let open = dialog.downgrade();
        self.opened(move || {
            if let Some(dialog) = open.upgrade() {
                dialog.force_close();
            }
        });
        dialog.present(Some(&self.root));
    }

    pub fn try_server(&self, session: &str, id: &str) {
        let controller = self.ctx.controller.clone();
        let (ctx, session, id) = (self.ctx.clone(), session.to_string(), id.to_string());
        on_main(
            move |done| controller.try_server(&session, &id, done),
            move |result: RpcResult<Servers>| {
                if let Err(e) = result {
                    ctx.toast(&visible(&e.to_string()));
                }
            },
        );
    }

    /// Runs what Core answers, on this computer, and says the line it writes when it fails.
    fn open(&self, session: &str, id: &str) {
        let controller = self.ctx.controller.clone();
        let (opening, key) = (self.opening.clone(), format!("{session}/{id}"));
        opening.borrow_mut().insert(key.clone());
        if !controller.hold_server(session, id) {
            opening.borrow_mut().remove(&key);
            return;
        }
        let (ctx, session, id) = (self.ctx.clone(), session.to_string(), id.to_string());
        let release = {
            let (controller, session, id) = (controller.clone(), session.clone(), id.clone());
            move || {
                opening.borrow_mut().remove(&key);
                controller.release_server(&session, &id)
            }
        };
        on_main(
            move |done| controller.open_server(&session, &id, done),
            move |result: RpcResult<Vec<String>>| {
                let started = result.map_err(|e| e.to_string()).and_then(|argv| {
                    let ctx = ctx.clone();
                    run_apart(&argv, move |line| ctx.toast(&visible(&line)))
                });
                match started {
                    Ok(()) => {
                        gtk::glib::timeout_add_local_once(OPEN_WAITS, release);
                    }
                    Err(why) => {
                        release();
                        ctx.toast(&visible(&why));
                    }
                }
            },
        );
    }

    fn remove(self: &Rc<Self>, session: &str, server: &Server) {
        let params = json!({"session_id": session, "id": server.id});
        let (session, id) = (session.to_string(), server.id.clone());
        let question = match session == SAVED_OWNER {
            true => {
                let routines = self.ctx.controller.snapshot().routines;
                servers::saved_remove_question(server, &routines.using(&server.id))
            }
            false => servers::remove_question(server),
        };
        let heading = match is_database(&server.protocol) {
            true => "Remove database",
            false => "Remove server",
        };
        self.ask(heading, Some(&question), None, "Remove", move |tab| {
            tab.call(method::SERVERS_REMOVE, &session, &id, params.clone());
        });
    }

    /// Whether the agent's computer is another one, where a key file cannot be chosen from here.
    pub fn elsewhere(&self, session: &str) -> bool {
        self.ctx
            .controller
            .agent(session)
            .is_some_and(|s| otherhosts::elsewhere(&s.host))
    }
}

/// A fingerprint, broken where it has to be and never with a hyphen that is not part of it.
fn print_line(fingerprint: &str) -> gtk::Label {
    let line = text(fingerprint, "sy-mono caption");
    let attributes = gtk::pango::AttrList::new();
    attributes.insert(gtk::pango::AttrInt::new_insert_hyphens(false));
    line.set_attributes(Some(&attributes));
    line.set_selectable(true);
    line
}

fn tone_class(tone: Tone) -> &'static str {
    match tone {
        Tone::Plain => "sy-plain",
        Tone::Quiet => "sy-conn-quiet",
        Tone::Good => "sy-conn-ok",
        Tone::Attention => "sy-conn-problem",
        Tone::Problem => "sy-bad-text",
    }
}

/// A file without a name, for what a program writes while this app may be gone.
fn nameless_file() -> std::io::Result<std::fs::File> {
    let folder = std::env::var_os("XDG_RUNTIME_DIR").map(std::path::PathBuf::from);
    let folder = folder.unwrap_or_else(std::env::temp_dir);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    let path = folder.join(format!(
        "switchyard-open-{}-{}",
        std::process::id(),
        now.unwrap_or_default().as_nanos()
    ));
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)?;
    std::fs::remove_file(&path)?;
    Ok(file)
}

/// Starts `argv` on its own, without a shell: in a process group of its own, and with no pipe to
/// this app, so that the desktop it opens stays when the app goes. `failed` is told the first line
/// of its stderr when it ends with a code other than 0.
pub fn run_apart(argv: &[String], failed: impl FnOnce(String) + 'static) -> Result<(), String> {
    let Some((program, arguments)) = argv.split_first() else {
        return Err("Core answered nothing to run.".into());
    };
    let start = || -> std::io::Result<_> {
        let mut said = nameless_file()?;
        let mut child = std::process::Command::new(program)
            .args(arguments)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(said.try_clone()?)
            .process_group(0)
            .spawn()?;
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let ended_well = child.wait().is_ok_and(|status| status.success());
            let mut written = vec![];
            if !ended_well && said.rewind().is_ok() {
                let _ = said.take(4096).read_to_end(&mut written);
            }
            let written = String::from_utf8_lossy(&written);
            let line = written.lines().next().unwrap_or("The command failed.");
            let _ = tx.send_blocking((!ended_well).then(|| line.to_string()));
        });
        Ok(rx)
    };
    let ended = start().map_err(|e| format!("{program}: {e}"))?;
    gtk::glib::spawn_future_local(async move {
        if let Ok(Some(line)) = ended.recv().await {
            failed(line);
        }
    });
    Ok(())
}
