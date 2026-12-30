//! Left pane: New agent, search, Inbox, the agents grouped by state, then Hosts and Settings.

use crate::ctx::{signature, Ctx, SettingsPage, UiCommand};
use crate::limits_view::LimitsCard;
use crate::theme::state_css;
use crate::util::*;
use adw::prelude::*;
use app_core::agent_kinds::kind_of;
use app_core::grouping::{
    color_name, project_path, sections, Grouping, Section, SectionKind, COLORS,
};
use app_core::questions::finished_turn;
use app_core::questions::screen::open_questions;
use app_core::state::AppState;
use app_core::viewmodel::agent_title;
use app_core::viewmodel::*;
use app_core::{circles, collisions, limits, progress, teach};
use chrono::Utc;
use gtk::{gio, glib};
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use switchyard_proto::{
    method, ProjectColor, Session, CAPABILITY_ENGINE_SWITCH, CAPABILITY_ROUTINES,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Selection {
    Inbox,
    Questions,
    Agent(String),
    Extensions,
    Usage,
    Machine,
    Plan,
    Boards,
    Routines,
    Timeline,
    Logs,
    Search,
    Branches,
    /// A plain terminal.
    Terminal(String),
    Settings(SettingsPage),
}

/// The least of the screens below the list that stays on show.
const FOOTER_LEAST: i32 = 76;
/// The height of the list in which four agents show with their headings, under the rows above them
/// (Questions, Inbox, Search and one more).
const LIST_WANTED: i32 = 460;

pub struct Sidebar {
    pub root: gtk::Box,
    pub search: gtk::SearchEntry,
    list: gtk::ListBox,
    footer: gtk::ListBox,
    branches_row: gtk::ListBoxRow,
    /// "Limits  Claude 78% · Codex 21%", with the card behind it.
    limits_foot: gtk::MenuButton,
    limits_words: gtk::Label,
    limits: Rc<LimitsCard>,
    /// The files that two agents change: the row stays and is filled in place.
    shared: gtk::Box,
    shared_row: gtk::ListBoxRow,
    shared_signature: Cell<u64>,
    ctx: Rc<Ctx>,
    last_signature: Cell<u64>,
    selection: RefCell<Selection>,
    /// A row's menu is open: the rows are not rebuilt.
    menu_open: Cell<bool>,
    /// Itself, for what has to draw again later.
    me: std::rc::Weak<Sidebar>,
}

fn row_name(selection: &Selection) -> String {
    match selection {
        Selection::Inbox => "inbox".into(),
        Selection::Questions => "questions".into(),
        Selection::Agent(id) => format!("agent:{id}"),
        Selection::Extensions => "extensions".into(),
        Selection::Usage => "usage".into(),
        Selection::Machine => "machine".into(),
        Selection::Plan => "plan".into(),
        Selection::Boards => "boards".into(),
        Selection::Routines => "routines".into(),
        Selection::Timeline => "timeline".into(),
        Selection::Logs => "logs".into(),
        Selection::Search => "search".into(),
        Selection::Branches => "branches".into(),
        Selection::Terminal(id) => format!("terminal:{id}"),
        Selection::Settings(SettingsPage::Hosts) => "hosts".into(),
        Selection::Settings(_) => "settings".into(),
    }
}

fn nav_row(name: &str, icon: &str, title: &str, count: usize) -> gtk::ListBoxRow {
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    line.set_margin_top(6);
    line.set_margin_bottom(6);
    line.set_margin_start(6);
    line.set_margin_end(6);
    line.append(&gtk::Image::from_icon_name(icon));
    let text = label(title);
    text.set_hexpand(true);
    // A long name is cut, never widens the sidebar.
    text.set_ellipsize(gtk::pango::EllipsizeMode::End);
    text.set_xalign(0.0);
    if count > 0 {
        text.add_css_class("heading");
    }
    line.append(&text);
    if count > 0 {
        let badge = gtk::Label::new(Some(&count.to_string()));
        badge.add_css_class("sy-count");
        badge.set_valign(gtk::Align::Center);
        line.append(&badge);
    }
    let row = gtk::ListBoxRow::new();
    row.set_child(Some(&line));
    row.set_widget_name(name);
    row
}

impl Sidebar {
    pub fn new(ctx: Rc<Ctx>) -> Rc<Sidebar> {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);

        let search = gtk::SearchEntry::new();
        search.set_placeholder_text(Some("Search agents"));
        search.set_margin_start(8);
        search.set_margin_end(8);
        search.set_margin_top(8);
        search.set_margin_bottom(4);
        root.append(&search);

        let list = gtk::ListBox::new();
        list.add_css_class("navigation-sidebar");
        list.set_selection_mode(gtk::SelectionMode::Single);
        let scroller = scrolled(&list);
        root.append(&scroller);

        let footer = gtk::ListBox::new();
        footer.add_css_class("navigation-sidebar");
        footer.set_selection_mode(gtk::SelectionMode::Single);
        footer.append(&nav_row(
            "usage",
            "x-office-spreadsheet-symbolic",
            "Usage",
            0,
        ));
        footer.append(&nav_row("machine", "computer-symbolic", "Machine", 0));
        let branches_row = nav_row("branches", "view-continuous-symbolic", "Branches", 0);
        branches_row.set_visible(false);
        footer.append(&branches_row);
        let branches_row_kept = branches_row.clone();
        footer.append(&nav_row(
            "extensions",
            "application-x-addon-symbolic",
            "Skills & Plugins",
            0,
        ));
        footer.append(&nav_row("hosts", "network-server-symbolic", "Hosts", 0));
        footer.append(&nav_row(
            "settings",
            "emblem-system-symbolic",
            "Settings",
            0,
        ));
        let limits = LimitsCard::new(ctx.clone());
        let limits_words = label("");
        limits_words.set_ellipsize(gtk::pango::EllipsizeMode::End);
        limits_words.add_css_class("caption");
        let limits_foot = gtk::MenuButton::new();
        limits_foot.set_widget_name("sy-limits-foot");
        limits_foot.set_child(Some(&limits_words));
        limits_foot.add_css_class("flat");
        limits_foot.set_direction(gtk::ArrowType::Up);
        limits_foot.set_visible(false);
        let behind = gtk::ScrolledWindow::new();
        behind.set_child(Some(&limits.root));
        behind.set_hscrollbar_policy(gtk::PolicyType::Never);
        behind.set_propagate_natural_height(true);
        behind.set_propagate_natural_width(true);
        behind.set_max_content_height(480);
        let popover = gtk::Popover::new();
        popover.set_child(Some(&behind));
        limits_foot.set_popover(Some(&popover));
        root.append(&limits_foot);
        let shared = gtk::Box::new(gtk::Orientation::Vertical, 2);
        let shared_row = fixed_row(&shared);
        shared_row.set_visible(false);

        root.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        // In a low window the screens below scroll, so that the agents keep their room.
        let footer_scroll = gtk::ScrolledWindow::new();
        footer_scroll.set_child(Some(&footer));
        footer_scroll.set_hscrollbar_policy(gtk::PolicyType::Never);
        footer_scroll.set_propagate_natural_height(true);
        footer_scroll.set_min_content_height(FOOTER_LEAST);
        root.append(&footer_scroll);
        // The version of the running app, whether or not Core is there.
        let version = dim_label(&app_core::updates::version_line());
        version.set_widget_name("sy-version");
        version.add_css_class("caption");
        version.set_margin_start(12);
        version.set_margin_top(2);
        version.set_margin_bottom(6);
        root.append(&version);
        // The list's height is told by its adjustment; the two share what is there.
        let (above, below) = (scroller.downgrade(), footer_scroll.downgrade());
        scroller.vadjustment().connect_changed(move |_| {
            let (above, below) = (above.clone(), below.clone());
            glib::idle_add_local_once(move || {
                let (Some(above), Some(below)) = (above.upgrade(), below.upgrade()) else {
                    return;
                };
                let room = above.height() + below.height() - LIST_WANTED;
                let room = room.max(FOOTER_LEAST);
                if below.max_content_height() != room {
                    below.set_max_content_height(room);
                }
            });
        });

        let sidebar = Rc::new_cyclic(|me| Sidebar {
            root,
            search,
            list,
            footer,
            branches_row: branches_row_kept,
            limits_foot,
            limits_words,
            limits,
            shared,
            shared_row,
            shared_signature: Cell::new(0),
            ctx,
            last_signature: Cell::new(0),
            selection: RefCell::new(Selection::Inbox),
            menu_open: Cell::new(false),
            me: me.clone(),
        });

        // How long an agent works on a message is shown, and time passes with nothing else.
        let weak = Rc::downgrade(&sidebar);
        glib::timeout_add_seconds_local(30, move || match weak.upgrade() {
            Some(s) => {
                s.ctx.command(UiCommand::Refresh);
                glib::ControlFlow::Continue
            }
            None => glib::ControlFlow::Break,
        });

        let grouping = gio::SimpleAction::new_stateful(
            "grouping",
            Some(glib::VariantTy::STRING),
            &sidebar.ctx.view.borrow().grouping().name().to_variant(),
        );
        let weak = Rc::downgrade(&sidebar);
        grouping.connect_activate(move |action, parameter| {
            let chosen = parameter.and_then(|p| p.get::<String>());
            let (Some(s), Some(chosen)) = (weak.upgrade(), chosen) else {
                return;
            };
            action.set_state(&chosen.to_variant());
            s.ctx.view.borrow_mut().agent_grouping = Some(chosen);
            s.ctx.save_view();
            s.ctx.command(UiCommand::Refresh);
        });
        let actions = gio::SimpleActionGroup::new();
        actions.add_action(&grouping);
        for (name, command) in [
            ("terminal", UiCommand::NewTerminal),
            ("terminal-in-folder", UiCommand::NewTerminalInFolder),
        ] {
            let action = gio::SimpleAction::new(name, None);
            let weak = Rc::downgrade(&sidebar);
            action.connect_activate(move |_, _| {
                if let Some(s) = weak.upgrade() {
                    s.ctx.command(command.clone());
                }
            });
            actions.add_action(&action);
        }
        sidebar.root.insert_action_group("sidebar", Some(&actions));
        // The menu key opens the menu of the row that has the keyboard, as a right click does.
        let menu_keys = gtk::EventControllerKey::new();
        let weak = Rc::downgrade(&sidebar);
        menu_keys.connect_key_pressed(move |_, key, _, modifiers| {
            let asked = key == gtk::gdk::Key::Menu
                || (key == gtk::gdk::Key::F10
                    && modifiers.contains(gtk::gdk::ModifierType::SHIFT_MASK));
            let row = weak
                .upgrade()
                .and_then(|s| s.list.focus_child())
                .filter(|_| asked);
            match row.and_then(|row| row.activate_action("row.menu", None).ok()) {
                Some(()) => glib::Propagation::Stop,
                None => glib::Propagation::Proceed,
            }
        });
        sidebar.list.add_controller(menu_keys);
        let weak = Rc::downgrade(&sidebar);
        sidebar.list.connect_row_activated(move |_, row| {
            if let Some(s) = weak.upgrade() {
                s.activated(row.widget_name().as_str());
            }
        });
        // The Delete key on the selected finished agent asks to remove it from the list.
        let keys = gtk::EventControllerKey::new();
        let weak = Rc::downgrade(&sidebar);
        keys.connect_key_pressed(move |_, key, _, _| {
            let Some(s) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            let selected = match &*s.selection.borrow() {
                Selection::Agent(id) => Some(id.clone()),
                _ => None,
            };
            match (key, selected) {
                (gtk::gdk::Key::Delete, Some(id)) => {
                    s.ctx.command(UiCommand::RemoveAgents(vec![id]));
                    glib::Propagation::Stop
                }
                _ => glib::Propagation::Proceed,
            }
        });
        sidebar.list.add_controller(keys);
        let weak = Rc::downgrade(&sidebar);
        sidebar.footer.connect_row_activated(move |_, row| {
            if let Some(s) = weak.upgrade() {
                s.activated(row.widget_name().as_str());
            }
        });
        let weak = Rc::downgrade(&sidebar);
        sidebar.search.connect_search_changed(move |_| {
            if let Some(s) = weak.upgrade() {
                s.last_signature.set(0);
                s.ctx.command(UiCommand::Refresh);
            }
        });
        sidebar
    }

    fn activated(&self, name: &str) {
        let command = match name {
            "inbox" => UiCommand::OpenInbox,
            "questions" => UiCommand::OpenQuestions,
            "extensions" => UiCommand::OpenExtensions,
            "usage" => UiCommand::OpenUsage,
            "machine" => UiCommand::OpenMachine,
            "branches" => UiCommand::OpenBranches,
            "plan" => UiCommand::OpenPlan,
            "boards" => UiCommand::OpenBoards,
            "routines" => UiCommand::OpenRoutines,
            "timeline" => UiCommand::OpenTimeline,
            "logs" => UiCommand::OpenLogs,
            "search" => UiCommand::OpenSearch,
            "hosts" => UiCommand::OpenSettings(SettingsPage::Hosts),
            "settings" => UiCommand::OpenSettings(SettingsPage::General),
            other => match (
                other.strip_prefix("agent:"),
                other.strip_prefix("terminal:"),
            ) {
                (Some(id), _) => UiCommand::OpenAgent(id.to_string(), None),
                (_, Some(id)) => UiCommand::OpenTerminal(id.to_string()),
                _ => return,
            },
        };
        self.ctx.command(command);
    }

    pub fn search_text(&self) -> String {
        self.search.text().to_string()
    }

    pub fn set_selection(&self, selection: &Selection) {
        *self.selection.borrow_mut() = selection.clone();
        self.apply_selection();
    }

    fn apply_selection(&self) {
        let wanted = row_name(&self.selection.borrow());
        let mut list_hit = false;
        let mut child = self.list.first_child();
        while let Some(widget) = child {
            if let Ok(row) = widget.clone().downcast::<gtk::ListBoxRow>() {
                if row.widget_name() == wanted {
                    self.list.select_row(Some(&row));
                    list_hit = true;
                }
            }
            child = widget.next_sibling();
        }
        if !list_hit {
            self.list.unselect_all();
        }
        let mut footer_hit = false;
        let mut child = self.footer.first_child();
        while let Some(widget) = child {
            if let Ok(row) = widget.clone().downcast::<gtk::ListBoxRow>() {
                if row.widget_name() == wanted {
                    self.footer.select_row(Some(&row));
                    footer_hit = true;
                }
            }
            child = widget.next_sibling();
        }
        if !footer_hit {
            self.footer.unselect_all();
        }
    }

    fn menu_watch(&self) -> MenuWatch {
        let me = self.me.clone();
        Rc::new(move |open| {
            if let Some(sidebar) = me.upgrade() {
                sidebar.menu_open.set(open);
                if !open {
                    let state = sidebar.ctx.controller.snapshot();
                    sidebar.refresh(&state);
                }
            }
        })
    }

    pub fn refresh(&self, state: &AppState) {
        self.refresh_limits(state);
        self.branches_row
            .set_visible(state.has(switchyard_proto::CAPABILITY_BRANCHES));
        let search = self.search_text();
        let grouping = self.ctx.view.borrow().grouping();
        let groups = sections(state, &search, grouping);
        let questions = open_questions(state).len();
        // Shown while something is open, and while it is the page on show.
        let listed = questions > 0 || *self.selection.borrow() == Selection::Questions;
        // Only what the rows show and their menus offer: agents change all the time.
        let shown: Vec<_> = groups
            .iter()
            .map(|section| {
                let rows: Vec<_> = section
                    .agents
                    .iter()
                    .map(|agent| {
                        (
                            (&agent.id, agent_title(agent, state), row_detail(agent)),
                            (state_css(agent), state_label(agent.state)),
                            state.project_colors.get(project_path(agent)),
                            (
                                agent.pinned,
                                project_path(agent),
                                can_remove(state, agent),
                                agent.running,
                            ),
                        )
                    })
                    .collect();
                let header = header_class(&section.kind, &section.agents);
                (&section.kind, &section.title, header, rows)
            })
            .collect();
        let finished = finished_agent_ids(state, &search);
        let terminals = self.ctx.view.borrow().terminals.clone();
        self.draw_shared_files(state);
        // "Plan" and how many things wait for the owner there.
        let plan = app_core::plan::supported(&state.capabilities)
            .then(|| app_core::plan::waits_mark(state));
        let sig = signature(&(
            (questions, listed, &shown, finished),
            (
                state.inbox_unseen(),
                plan,
                app_core::timeline::supported(&state.capabilities),
                app_core::logs::supported(&state.capabilities),
                state
                    .has(CAPABILITY_ROUTINES)
                    .then(|| state.routines.proposals()),
            ),
            &search,
            &terminals,
            app_core::boards::supported(state),
            state.loaded_once,
            state.remove_supported,
            (state.projects_supported, &state.project_colors, grouping),
            app_core::search::supported(&state.capabilities),
            (
                progress::off_hint(state),
                teach::projects(state),
                &state.teach_open,
            ),
        ));
        // A rebuild would close the menu under the owner's pointer: it waits until that is gone.
        if sig == self.last_signature.get() || self.menu_open.get() {
            self.set_marks(state);
            self.sync_progress(state);
            return;
        }
        self.last_signature.set(sig);
        clear_list(&self.list);
        if let Some(waiting) = plan {
            self.list.append(&nav_row(
                "plan",
                "view-list-bullet-symbolic",
                "Plan",
                waiting,
            ));
        }
        if app_core::timeline::supported(&state.capabilities) {
            self.list.append(&nav_row(
                "timeline",
                "x-office-calendar-symbolic",
                "Timeline",
                0,
            ));
        }
        if app_core::logs::supported(&state.capabilities) {
            self.list
                .append(&nav_row("logs", "text-x-generic-symbolic", "Logs", 0));
        }
        if listed {
            self.list.append(&nav_row(
                "questions",
                "dialog-question-symbolic",
                "Questions",
                questions,
            ));
        }
        self.list.append(&nav_row(
            "inbox",
            "mail-unread-symbolic",
            "Inbox",
            state.inbox_unseen(),
        ));
        if app_core::boards::supported(state) {
            self.list
                .append(&nav_row("boards", "view-grid-symbolic", "Jira boards", 0));
        }
        if state.has(CAPABILITY_ROUTINES) {
            self.list.append(&nav_row(
                "routines",
                "media-playlist-repeat-symbolic",
                "Routines",
                state.routines.proposals(),
            ));
        }
        if app_core::search::supported(&state.capabilities) {
            self.list.append(&nav_row(
                "search",
                "system-search-symbolic",
                "Search old work",
                0,
            ));
        }
        self.list.append(&self.shared_row);
        self.list.append(&agents_heading());

        if groups.is_empty() {
            let text = if search.is_empty() {
                "No agents yet"
            } else {
                "No agents match"
            };
            let empty = dim_label(text);
            empty.set_margin_start(12);
            empty.set_margin_top(4);
            self.list.append(&fixed_row(&empty));
        }
        for section in &groups {
            let header_row = self.header_row(state, &search, section);
            self.list.append(&header_row);
            for &agent in &section.agents {
                let color = state.project_colors.get(project_path(agent)).copied();
                let servers = servers_button(&self.ctx, agent.running);
                let row = agent_row(agent, &agent_title(agent, state), color, servers);
                set_progress(&row, agent);
                let menu = agent_menu(state, agent, color);
                attach_menu(&self.ctx, &row, menu, self.menu_watch());
                self.list.append(&row);
            }
        }
        if progress::off_hint(state) {
            let hint = dim_label("No agent keeps a step list. Turn it on in Settings.");
            hint.set_widget_name("sy-steps-off");
            hint.add_css_class("caption");
            hint.set_wrap(true);
            hint.set_margin_start(12);
            hint.set_margin_end(12);
            hint.set_margin_top(8);
            self.list.append(&fixed_row(&hint));
        }
        self.terminals_section(&terminals);
        self.set_marks(state);
        self.apply_selection();
    }

    /// "Terminals" directly below the agents: always there, with "+" and its menu.
    fn terminals_section(&self, terminals: &[app_core::plainterm::SavedTerminal]) {
        self.list.append(&terminals_heading());
        if terminals.is_empty() {
            let empty = dim_label("No terminals yet.");
            empty.set_widget_name("sy-no-terminals");
            empty.set_margin_start(12);
            empty.set_margin_top(4);
            self.list.append(&fixed_row(&empty));
        }
        for terminal in terminals {
            let row = nav_row(
                &format!("terminal:{}", terminal.id),
                "utilities-terminal-symbolic",
                &terminal.name,
                0,
            );
            row.set_tooltip_text(Some(&format!("{}\n{}", terminal.name, terminal.folder)));
            let menu = Menu {
                terminal: Some(terminal.id.clone()),
                ..Menu::default()
            };
            attach_menu(&self.ctx, &row, menu, self.menu_watch());
            self.list.append(&row);
        }
    }

    /// What is watched about each agent, under its row, set into the rows as they are.
    fn set_marks(&self, state: &AppState) {
        let mut child = self.list.first_child();
        while let Some(widget) = child {
            child = widget.next_sibling();
            let name = widget.widget_name();
            let Some(agent) = name
                .strip_prefix("agent:")
                .and_then(|id| state.agents.get(id))
            else {
                continue;
            };
            let account = agent
                .account
                .as_ref()
                .filter(|_| state.has(switchyard_proto::CAPABILITY_ACCOUNT))
                .and_then(|a| app_core::account::line(a, state.settings.as_ref()));
            if widget.tooltip_text().as_deref() != account.as_deref() {
                widget.set_tooltip_text(account.as_deref());
            }
            let holder = widget
                .downcast_ref::<gtk::ListBoxRow>()
                .and_then(|row| row.child())
                .and_then(|line| line.last_child())
                .and_then(|text| find_named(&text, "sy-marks"))
                .and_downcast::<gtk::Box>();
            if let Some(holder) = holder {
                set_lines(&holder, &chips(state, agent));
            }
        }
    }

    /// How far the agents are changes with every action of theirs: the rows stay, so that the
    /// list does not jump and a click in progress is not lost.
    fn sync_progress(&self, state: &AppState) {
        let mut child = self.list.first_child();
        while let Some(widget) = child {
            child = widget.next_sibling();
            let name = widget.widget_name();
            let agent = name
                .strip_prefix("agent:")
                .and_then(|id| state.agents.get(id));
            if let (Some(agent), Ok(row)) = (agent, widget.downcast::<gtk::ListBoxRow>()) {
                set_progress(&row, agent);
            }
        }
    }

    /// "Two agents, one file": one row that stays, filled when its files change.
    fn draw_shared_files(&self, state: &AppState) {
        let cards = collisions::loud(state);
        let sig = signature(&cards.iter().map(|c| (&c.id, &c.path)).collect::<Vec<_>>());
        if self.shared_signature.replace(sig) == sig {
            return;
        }
        self.shared_row.set_visible(!cards.is_empty());
        clear_box(&self.shared);
        let heading = label("Two agents, one file");
        heading.add_css_class("sy-group-header");
        self.shared.append(&heading);
        for card in cards {
            let button = gtk::Button::new();
            button.set_widget_name("sy-side-collision");
            let path = label(&app_core::pulls::cut(&card.path, 200));
            path.set_ellipsize(gtk::pango::EllipsizeMode::Start);
            button.set_child(Some(&path));
            button.add_css_class("flat");
            let ctx = self.ctx.clone();
            button.connect_clicked(move |_| ctx.command(UiCommand::OpenCollisions));
            self.shared.append(&button);
        }
    }

    /// For screenshots.
    pub fn open_limits(&self) {
        self.limits_foot.popup();
    }

    fn refresh_limits(&self, state: &AppState) {
        let told = state
            .limits
            .as_ref()
            .filter(|l| limits::supported(state) && !l.tools.is_empty());
        self.limits_foot.set_visible(told.is_some());
        if let Some(told) = told {
            let words = format!("Limits  {}", limits::summary(told, chrono::Utc::now()));
            self.limits_words.set_text(&words);
            self.limits.refresh(state);
        }
    }

    fn header_row(&self, state: &AppState, search: &str, section: &Section) -> gtk::ListBoxRow {
        let header = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        header.add_css_class("sy-group-header");
        if let Some(class) = header_class(&section.kind, &section.agents) {
            header.add_css_class(class);
        }
        let mut menu = Menu::default();
        if let SectionKind::Project(path) = &section.kind {
            let color = state.project_colors.get(path).copied();
            if let Some(color) = color {
                let swatch = gtk::Box::new(gtk::Orientation::Horizontal, 0);
                swatch.add_css_class("sy-swatch");
                swatch.add_css_class(&format!("sy-project-{}", color_name(color)));
                swatch.set_valign(gtk::Align::Center);
                header.append(&swatch);
            }
            if state.projects_supported {
                menu.colors = Some((path.clone(), color));
            }
            header.set_tooltip_text(Some(path).filter(|p| !p.is_empty()).map(String::as_str));
        }
        let title = label(&section.title);
        title.set_widget_name("sy-group");
        title.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
        header.append(&title);
        header.append(&label(&format!("({})", section.agents.len())));
        if let SectionKind::Project(path) = &section.kind {
            if teach::projects(state).contains(path) {
                menu.teach = Some(path.clone());
                let open = state.teach_open.get(path).copied().unwrap_or(0);
                if open > 0 {
                    let count = gtk::Button::with_label(&open.to_string());
                    count.set_widget_name("sy-teach-count");
                    count.add_css_class("flat");
                    count.set_tooltip_text(Some("What agents should know"));
                    count.set_halign(gtk::Align::End);
                    count.set_hexpand(true);
                    let (ctx, path) = (self.ctx.clone(), path.clone());
                    count.connect_clicked(move |_| ctx.command(UiCommand::Teach(path.clone())));
                    header.append(&count);
                }
            }
        }
        if section.kind == SectionKind::State(Group::Done) && state.remove_supported != Some(false)
        {
            menu.remove = Some(("Remove all finished", finished_agent_ids(state, search)));
        }
        let row = fixed_row(&header);
        attach_menu(&self.ctx, &row, menu, self.menu_watch());
        row
    }
}

/// A row that is neither selected nor activated.
fn fixed_row(child: &impl IsA<gtk::Widget>) -> gtk::ListBoxRow {
    let row = gtk::ListBoxRow::new();
    row.set_child(Some(child));
    row.set_selectable(false);
    row.set_activatable(false);
    row
}

/// "AI Agents", with the choice of how to group them.
fn agents_heading() -> gtk::ListBoxRow {
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    let heading = label("AI Agents");
    heading.add_css_class("sy-group-header");
    heading.set_hexpand(true);
    line.append(&heading);
    let choices = gio::Menu::new();
    for grouping in Grouping::ALL {
        choices.append(
            Some(grouping.label()),
            Some(&format!("sidebar.grouping::{}", grouping.name())),
        );
    }
    let menu = gio::Menu::new();
    menu.append_section(Some("Group agents by"), &choices);
    let button = gtk::MenuButton::new();
    button.set_widget_name("sy-grouping");
    button.set_icon_name("view-sort-descending-symbolic");
    button.set_menu_model(Some(&menu));
    button.set_tooltip_text(Some("Group agents by"));
    button.add_css_class("flat");
    button.set_valign(gtk::Align::End);
    button.set_margin_end(4);
    line.append(&button);
    fixed_row(&line)
}

/// "Terminals", with "+" for a terminal in the home folder at once and a menu for another folder.
fn terminals_heading() -> gtk::ListBoxRow {
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    let heading = label("Terminals");
    heading.add_css_class("sy-group-header");
    heading.set_hexpand(true);
    line.append(&heading);
    let menu = gio::Menu::new();
    menu.append(
        Some("New terminal in folder\u{2026}"),
        Some("sidebar.terminal-in-folder"),
    );
    let plus = adw::SplitButton::new();
    plus.set_widget_name("sy-new-terminal");
    plus.set_icon_name("list-add-symbolic");
    plus.set_menu_model(Some(&menu));
    plus.set_tooltip_text(Some("New terminal"));
    plus.set_action_name(Some("sidebar.terminal"));
    plus.add_css_class("flat");
    plus.set_valign(gtk::Align::End);
    plus.set_margin_end(4);
    line.append(&plus);
    fixed_row(&line)
}

/// The colour of a group's header: not orange when nobody under it asks anything.
fn header_class(kind: &SectionKind, agents: &[&Session]) -> Option<&'static str> {
    match kind {
        SectionKind::State(Group::WaitingOnMe) if agents.iter().all(|s| finished_turn(s)) => {
            Some("finished")
        }
        SectionKind::State(Group::WaitingOnMe) => Some("waiting"),
        SectionKind::State(Group::Failed) => Some("failed"),
        _ => None,
    }
}

/// Told when a row's menu opens and when it is gone.
type MenuWatch = Rc<dyn Fn(bool)>;

/// What a right click on a row offers.
#[derive(Default)]
struct Menu {
    /// The plain terminal that Rename and Close are for.
    terminal: Option<String>,
    /// The agent, and whether it is pinned.
    pin: Option<(String, bool)>,
    /// The project whose colour is chosen, and the one it has.
    colors: Option<(String, Option<ProjectColor>)>,
    remove: Option<(&'static str, Vec<String>)>,
    /// The agent a template can be made of.
    template: Option<String>,
    /// The project whose "What agents should know" is opened.
    teach: Option<String>,
    /// The agent that "Watch for circles again" is offered for, once its sign was called fine.
    watch: Option<String>,
    /// The agent that "Continue with another engine" is offered for.
    switch: Option<String>,
}

impl Menu {
    fn is_empty(&self) -> bool {
        self.terminal.is_none()
            && self.pin.is_none()
            && self.colors.is_none()
            && self.remove.is_none()
            && self.template.is_none()
            && self.watch.is_none()
            && self.switch.is_none()
            && self.teach.is_none()
    }
}

fn agent_menu(state: &AppState, agent: &Session, color: Option<ProjectColor>) -> Menu {
    Menu {
        terminal: None,
        pin: state
            .projects_supported
            .then(|| (agent.id.clone(), agent.pinned)),
        colors: state
            .projects_supported
            .then(|| (project_path(agent).to_string(), color)),
        remove: can_remove(state, agent).then(|| ("Remove from list", vec![agent.id.clone()])),
        template: crate::tickets::offered(state).then(|| agent.id.clone()),
        teach: Some(project_path(agent).to_string())
            .filter(|path| teach::projects(state).contains(path)),
        watch: circles_offered(state).then(|| agent.id.clone()),
        switch: (state.has(CAPABILITY_ENGINE_SWITCH)
            && app_core::switch_offers::menu_offers_engines(agent))
        .then(|| agent.id.clone()),
    }
}

fn menu_button(name: &str, text: &str) -> gtk::Button {
    let button = gtk::Button::new();
    let words = label(text);
    button.set_child(Some(&words));
    button.set_widget_name(name);
    button.add_css_class("flat");
    button
}

/// Sends a change to Core; the list follows what it answers.
fn tell(ctx: &Rc<Ctx>, method: &'static str, params: Value) {
    let report = ctx.clone();
    ctx.call::<Value>(method, params, move |result| report.handle(result, |_| {}));
}

/// The eight colours and none, as round swatches; the chosen one is marked.
fn swatches(
    ctx: &Rc<Ctx>,
    popover: &gtk::Popover,
    path: &str,
    chosen: Option<ProjectColor>,
) -> gtk::Grid {
    let grid = gtk::Grid::new();
    grid.set_column_spacing(2);
    grid.set_row_spacing(2);
    let choices = std::iter::once((None, "none"))
        .chain(COLORS.iter().map(|(color, name, ..)| (Some(*color), *name)));
    for (at, (color, name)) in choices.enumerate() {
        let swatch = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        swatch.add_css_class("sy-swatch");
        swatch.add_css_class("sy-swatch-large");
        swatch.add_css_class(&format!("sy-project-{name}"));
        swatch.set_halign(gtk::Align::Center);
        swatch.set_valign(gtk::Align::Center);
        let button = gtk::Button::new();
        button.set_widget_name(&format!("sy-color-{name}"));
        button.set_child(Some(&swatch));
        button.add_css_class("flat");
        button.add_css_class("sy-swatch-button");
        if color == chosen {
            button.add_css_class("chosen");
        }
        let words = capitalized(name);
        button.set_tooltip_text(Some(&words));
        button.update_property(&[gtk::accessible::Property::Label(&words)]);
        let (ctx, menu, path) = (ctx.clone(), popover.downgrade(), path.to_string());
        button.connect_clicked(move |_| {
            if let Some(menu) = menu.upgrade() {
                menu.popdown();
            }
            let color = (name != "none").then_some(name);
            tell(
                &ctx,
                method::PROJECTS_SET_COLOR,
                json!({"path": path, "color": color}),
            );
        });
        grid.attach(&button, at as i32 % 5, at as i32 / 5, 1, 1);
    }
    grid
}

fn capitalized(word: &str) -> String {
    let mut letters = word.chars();
    letters
        .next()
        .map(|first| first.to_uppercase().chain(letters).collect())
        .unwrap_or_default()
}

fn menu_popover(ctx: &Rc<Ctx>, menu: &Menu) -> gtk::Popover {
    let popover = gtk::Popover::new();
    popover.set_has_arrow(false);
    popover.set_halign(gtk::Align::Start);
    let column = gtk::Box::new(gtk::Orientation::Vertical, 4);
    if let Some(id) = &menu.terminal {
        for (name, text, command) in [
            (
                "sy-term-rename",
                "Rename\u{2026}",
                UiCommand::RenameTerminal(id.clone()),
            ),
            (
                "sy-term-menu-close",
                "Close",
                UiCommand::CloseTerminal(id.clone()),
            ),
        ] {
            let button = menu_button(name, text);
            let (ctx, weak) = (ctx.clone(), popover.downgrade());
            button.connect_clicked(move |_| {
                if let Some(popover) = weak.upgrade() {
                    popover.popdown();
                }
                ctx.command(command.clone());
            });
            column.append(&button);
        }
    }
    if let Some((id, pinned)) = &menu.pin {
        let button = menu_button("sy-pin", if *pinned { "Unpin" } else { "Pin" });
        let (ctx, weak, id, pinned) = (ctx.clone(), popover.downgrade(), id.clone(), *pinned);
        button.connect_clicked(move |_| {
            if let Some(popover) = weak.upgrade() {
                popover.popdown();
            }
            tell(
                &ctx,
                method::SESSIONS_PIN,
                json!({"id": id, "pinned": !pinned}),
            );
        });
        column.append(&button);
    }
    if let Some((path, chosen)) = &menu.colors {
        let heading = dim_label("Project colour");
        heading.add_css_class("caption");
        heading.set_margin_start(6);
        column.append(&heading);
        column.append(&swatches(ctx, &popover, path, *chosen));
    }
    if let Some(id) = &menu.template {
        let button = menu_button("sy-save-as-template", "Save as template\u{2026}");
        let (ctx, weak, id) = (ctx.clone(), popover.downgrade(), id.clone());
        button.connect_clicked(move |_| {
            if let Some(popover) = weak.upgrade() {
                popover.popdown();
            }
            ctx.command(UiCommand::SaveAsTemplate(id.clone()));
        });
        column.append(&button);
    }
    if let Some(path) = &menu.teach {
        let button = menu_button("sy-teach", "What agents should know");
        let (ctx, weak, path) = (ctx.clone(), popover.downgrade(), path.clone());
        button.connect_clicked(move |_| {
            if let Some(popover) = weak.upgrade() {
                popover.popdown();
            }
            ctx.command(UiCommand::Teach(path.clone()));
        });
        column.append(&button);
    }
    if let Some(id) = &menu.switch {
        let button = menu_button("sy-agent-switch", "Continue with another engine");
        let (ctx, weak, id) = (ctx.clone(), popover.downgrade(), id.clone());
        button.connect_clicked(move |_| {
            if let Some(popover) = weak.upgrade() {
                popover.popdown();
            }
            ctx.command(UiCommand::OpenEngineMenu(id.clone()));
        });
        column.append(&button);
    }
    if let Some(id) = &menu.watch {
        let button = menu_button("sy-watch-circles", "Watch for circles again");
        let (ctx, weak, id) = (ctx.clone(), popover.downgrade(), id.clone());
        button.connect_clicked(move |_| {
            if let Some(popover) = weak.upgrade() {
                popover.popdown();
            }
            crate::watch::Watch::watch_again(&ctx, &id);
        });
        column.append(&button);
    }
    if let Some((text, ids)) = &menu.remove {
        if column.first_child().is_some() {
            column.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        }
        let button = menu_button("sy-remove", text);
        let (ctx, weak, ids) = (ctx.clone(), popover.downgrade(), ids.clone());
        button.connect_clicked(move |_| {
            if let Some(popover) = weak.upgrade() {
                popover.popdown();
            }
            ctx.command(UiCommand::RemoveAgents(ids.clone()));
        });
        column.append(&button);
    }
    popover.set_child(Some(&column));
    popover
}

/// A right click on the row, or the menu key, offers what can be done with it. The menu is made
/// when it is asked for.
fn attach_menu(ctx: &Rc<Ctx>, row: &gtk::ListBoxRow, menu: Menu, watch: MenuWatch) {
    if menu.is_empty() {
        return;
    }
    let (ctx, menu) = (ctx.clone(), Rc::new(menu));
    let open = Rc::new(move |row: &gtk::ListBoxRow, x: f64, y: f64| {
        let popover = menu_popover(&ctx, &menu);
        popover.set_parent(row);
        popover.set_pointing_to(Some(&gtk::gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
        // Freed once it is closed, and with its row.
        watch(true);
        let closed = watch.clone();
        popover.connect_closed(move |popover| {
            let (popover, closed) = (popover.clone(), closed.clone());
            glib::idle_add_local_once(move || {
                if popover.parent().is_some() {
                    popover.unparent();
                }
                closed(false);
            });
        });
        let weak = popover.downgrade();
        row.connect_destroy(move |_| {
            if let Some(popover) = weak.upgrade().filter(|p| p.parent().is_some()) {
                popover.unparent();
            }
        });
        popover.popup();
    });
    let click = gtk::GestureClick::new();
    click.set_button(gtk::gdk::BUTTON_SECONDARY);
    let (weak, show) = (row.downgrade(), open.clone());
    click.connect_pressed(move |_, _, x, y| {
        if let Some(row) = weak.upgrade() {
            show(&row, x, y);
        }
    });
    row.add_controller(click);
    let action = gio::SimpleAction::new("menu", None);
    let weak = row.downgrade();
    action.connect_activate(move |_, _| {
        if let Some(row) = weak.upgrade() {
            open(&row, 12.0, 12.0);
        }
    });
    let actions = gio::SimpleActionGroup::new();
    actions.add_action(&action);
    row.insert_action_group("row", Some(&actions));
}

/// The second line of an agent's row.
fn row_detail(agent: &Session) -> String {
    let what = match agent.state {
        // One line: a question may have several.
        switchyard_proto::SessionState::WaitingOnMe => {
            app_core::questions::words(agent).replace('\n', " ")
        }
        _ => state_label(agent.state).to_string(),
    };
    let kind = agent_kind_label(kind_of(agent));
    match &agent.routine {
        Some(routine) => {
            let routine = app_core::copies::visible(&routine.name);
            format!("{kind} · Routine: {routine} · {what}")
        }
        None => format!("{kind} · {what}"),
    }
}

fn circles_offered(state: &AppState) -> bool {
    state.has(switchyard_proto::CAPABILITY_CIRCLES)
}

/// What is watched about the agent.
fn chips(state: &AppState, agent: &Session) -> Vec<String> {
    let mut chips = vec![];
    if circles::shown(state, agent).is_some() {
        chips.push("Seems to go in circles".to_string());
    }
    if let Some(stop) = &agent.limit_stop {
        chips.push(limits::stop_line(stop, chrono::Utc::now()));
    }
    chips
}

/// The child of `root`, one level down, with that name.
fn find_named(root: &gtk::Widget, name: &str) -> Option<gtk::Widget> {
    let mut child = root.first_child();
    while let Some(widget) = child {
        if widget.widget_name() == name {
            return Some(widget);
        }
        child = widget.next_sibling();
    }
    None
}

/// The labels of `holder`, made to say `lines`; the ones that are there are kept.
fn set_lines(holder: &gtk::Box, lines: &[String]) {
    let mut child = holder.first_child();
    for line in lines {
        let words = match child.and_downcast::<gtk::Label>() {
            Some(words) => words,
            None => {
                let words = label("");
                words.add_css_class("caption");
                words.add_css_class("warning");
                words.set_ellipsize(gtk::pango::EllipsizeMode::End);
                holder.append(&words);
                words
            }
        };
        if words.text() != *line {
            words.set_text(line);
        }
        child = words.next_sibling();
    }
    while let Some(extra) = child {
        child = extra.next_sibling();
        holder.remove(&extra);
    }
}

/// "2 servers" on a row leads to where they are listed.
fn servers_button(ctx: &Rc<Ctx>, running: u32) -> Option<gtk::Button> {
    let words = app_core::running::count(running)?;
    let ctx = Rc::downgrade(ctx);
    let button = crate::insight_ui::button(&words, "sy-row-servers", move |_| {
        if let Some(ctx) = ctx.upgrade() {
            ctx.command(UiCommand::OpenMachine);
        }
    });
    button.add_css_class("caption");
    button.add_css_class("sy-row-servers");
    Some(button)
}

fn agent_row(
    agent: &Session,
    name: &str,
    color: Option<ProjectColor>,
    servers: Option<gtk::Button>,
) -> gtk::ListBoxRow {
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    line.set_margin_top(6);
    line.set_margin_bottom(6);
    line.set_margin_end(6);
    // Its place is kept without a colour, so that the dots stand in one column.
    let bar = gtk::Box::new(gtk::Orientation::Vertical, 0);
    bar.add_css_class("sy-project-bar");
    if let Some(color) = color {
        bar.add_css_class(&format!("sy-project-{}", color_name(color)));
    }
    bar.set_margin_end(-4);
    line.append(&bar);
    let dot = gtk::Box::new(gtk::Orientation::Vertical, 0);
    dot.add_css_class("sy-dot");
    dot.add_css_class(state_css(agent));
    dot.set_valign(gtk::Align::Center);
    line.append(&dot);

    let text = gtk::Box::new(gtk::Orientation::Vertical, 1);
    text.set_hexpand(true);
    let title = label(name);
    title.set_ellipsize(gtk::pango::EllipsizeMode::End);
    text.append(&title);
    let detail = row_detail(agent);
    let sub = dim_label(&detail);
    sub.add_css_class("caption");
    sub.add_css_class("sy-secondary");
    sub.set_ellipsize(gtk::pango::EllipsizeMode::End);
    match servers {
        None => text.append(&sub),
        Some(servers) => {
            let line = gtk::Box::new(gtk::Orientation::Horizontal, 4);
            sub.set_hexpand(true);
            sub.set_xalign(0.0);
            line.append(&sub);
            line.append(&servers);
            text.append(&line);
        }
    }
    let marks = gtk::Box::new(gtk::Orientation::Vertical, 1);
    marks.set_widget_name("sy-marks");
    text.append(&marks);
    add_progress_places(&text);
    line.append(&text);

    let row = gtk::ListBoxRow::new();
    row.set_child(Some(&line));
    row.set_widget_name(&format!("agent:{}", agent.id));
    row.update_property(&[gtk::accessible::Property::Label(&format!(
        "{}, {}, {}",
        name,
        agent_kind_label(kind_of(agent)),
        state_label(agent.state)
    ))]);
    row
}

/// The places below the two lines of a row for how long it works, what it does now and how far it
/// is. Hidden until there is something to say.
fn add_progress_places(text: &gtk::Box) {
    let small = |name: &str| {
        let l = dim_label("");
        l.set_widget_name(name);
        l.add_css_class("caption");
        l
    };
    let line = small("sy-progress-line");
    line.set_ellipsize(gtk::pango::EllipsizeMode::End);
    line.set_visible(false);
    text.append(&line);
    let count = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    count.append(&small("sy-progress-count"));
    let bar = gtk::ProgressBar::new();
    bar.set_hexpand(true);
    bar.set_valign(gtk::Align::Center);
    count.append(&bar);
    count.set_visible(false);
    text.append(&count);
}

/// Writes what is known of the agent's progress into its row.
fn set_progress(row: &gtk::ListBoxRow, agent: &Session) {
    let Some(text) = row.child().and_then(|line| line.last_child()) else {
        return;
    };
    let Some(count) = text.last_child() else {
        return;
    };
    let Some(line) = count.prev_sibling().and_downcast::<gtk::Label>() else {
        return;
    };
    let words = progress::row(agent);
    let now: Vec<String> = words
        .iter()
        .flat_map(|words| {
            let how_long = words
                .since
                .map(|since| progress::elapsed(since, Utc::now()));
            [how_long, words.line.clone()]
        })
        .flatten()
        .map(|words| words.replace(char::is_control, " "))
        .collect();
    line.set_label(&now.join(" \u{b7} "));
    line.set_visible(!now.is_empty());
    let done_of = words.and_then(|words| words.bar);
    count.set_visible(done_of.is_some());
    let Some((done, total)) = done_of else {
        return;
    };
    if let Some(label) = count.first_child().and_downcast::<gtk::Label>() {
        label.set_label(&format!("{done} of {total}"));
    }
    if let Some(bar) = count.last_child().and_downcast::<gtk::ProgressBar>() {
        bar.set_fraction(f64::from(done.min(total)) / f64::from(total));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use switchyard_proto::{SessionState, WaitingReason};

    #[test]
    fn a_header_over_finished_turns_only_is_not_orange() {
        let session = |reason| {
            let mut s = app_core::testing::sample_data().sessions.remove(0);
            s.state = SessionState::WaitingOnMe;
            s.waiting_reason = Some(reason);
            s.question = None;
            s
        };
        let done: Session = session(WaitingReason::Question);
        let asks = session(WaitingReason::Terminal);
        let class =
            |agents: &[&Session]| header_class(&SectionKind::State(Group::WaitingOnMe), agents);
        assert_eq!(class(&[&done, &done]), Some("finished"));
        assert_eq!(class(&[&asks, &done]), Some("waiting"));
    }
}
