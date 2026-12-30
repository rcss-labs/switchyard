//! Settings (design 12.5 screen 5): General, Sources, Agents, Credentials,
//! Hosts, Finish defaults and Obsidian export. Every page reads and writes through Core's API.

use crate::aws_card::AwsCard;
use crate::boards_setting::BoardsSetting;
use crate::calendar_card::CalendarCard;
use crate::connectors::{field_box, field_entry, jql_test, plain, show_button, CardView};
use crate::ctx::{on_main, signature, Ctx, SettingsPage};
use crate::engine_tabs::on_answer;
use crate::kind_notes::{chosen, names as kind_names, position, with_kind};
use crate::limit_choice::{ChoiceView, Sender};
use crate::programs::ProgramsGroup;
use crate::telemetry_page::TelemetryPage;
use crate::updates::UpdateGroup;
use crate::util::*;
use adw::prelude::*;
use app_core::agent_kinds::{self, Kind};
use app_core::api_types::Credential;
use app_core::connectors::{query_or_default, Service, YUMDRAKE_HELP};
use app_core::forms::*;
use app_core::markdown::escape;
use app_core::state::{AppState, Area, Connection, Connectors};
use app_core::viewmodel::ProgramLine;
use app_core::viewmodel::*;
use app_core::viewstate::Theme;
use app_core::Secret;
use gtk::glib;
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;
use switchyard_proto::*;

pub struct SettingsView {
    pub root: gtk::Box,
    ctx: Rc<Ctx>,
    tab_buttons: Vec<(SettingsPage, gtk::ToggleButton)>,
    dropdown: gtk::DropDown,
    switching: Cell<bool>,
    stack: gtk::Stack,
    current: Cell<SettingsPage>,
    page_signature: Cell<u64>,
    /// General's two columns go by the width of the whole page: the bin around its scroller.
    columns_breakpoint: RefCell<Option<adw::Breakpoint>>,
    /// The updates group of the General page, kept so it follows the updater without a rebuild.
    update_group: RefCell<Option<Rc<UpdateGroup>>>,
    /// The programs group of the Agents page; its lines follow Core without a rebuild, which would
    /// lose what was typed.
    programs_group: RefCell<Option<Rc<ProgramsGroup>>>,
    /// The default choice at a limit, which the agents without their own choice follow.
    limit_choice: RefCell<Option<Rc<ChoiceView>>>,
    taught: RefCell<Option<Taught>>,
    /// The connector cards of the page shown, which follow Core without a rebuild.
    cards: RefCell<Vec<Rc<CardView>>>,
    aws_card: RefCell<Option<Rc<AwsCard>>>,
    // Calendar and held notifications
    calendar_card: RefCell<Option<Rc<CalendarCard>>>,
    telemetry: RefCell<Option<Rc<TelemetryPage>>>,
    sources_live: RefCell<Option<SourcesLive>>,
    limits_live: RefCell<Option<LimitsLive>>,
    /// The Templates page is built once: it has its own two columns and keeps its place.
    templates: Rc<crate::templates_page::TemplatesPage>,
    /// Built once too: it keeps what is open on it.
    disk: Rc<crate::copies::DiskPage>,
    /// The saved connections: the list of an agent's servers, given another owner. Built once.
    connections: Rc<crate::servers_tab::ServersTab>,
    /// The pages the drop-down lists now.
    listed: RefCell<Vec<SettingsPage>>,
}

/// What of the Sources page a connect or disconnect changes too.
struct SourcesLive {
    switches: Vec<(SourceKind, adw::SwitchRow)>,
    jql: adw::EntryRow,
    /// Only for a Core with Jira boards.
    boards: Option<Rc<BoardsSetting>>,
    /// What "Test" found.
    found: adw::PreferencesRow,
    /// Whose failed runs; only for a Core that has the setting.
    everyone: Option<adw::ComboRow>,
    base: Rc<RefCell<Settings>>,
}

impl SourcesLive {
    /// What the query found was found with the login that is gone now.
    fn forget_found(&self, connectors: &Connectors) {
        let gone = matches!(connectors, Connectors::Loaded(list)
            if list.iter().any(|c| c.name == Service::Jira.name() && !c.is_set));
        if gone {
            self.found.set_visible(false);
        }
    }

    /// Takes over what changed elsewhere, where the owner has not changed it here.
    fn follow(&self, now: &Settings) {
        let mut base = self.base.borrow_mut();
        for (kind, row) in &self.switches {
            let (was, is) = (
                base.enabled_sources.contains(kind),
                now.enabled_sources.contains(kind),
            );
            if was != is && row.is_active() == was {
                row.set_active(is);
                base.enabled_sources.retain(|k| k != kind);
                if is {
                    base.enabled_sources.push(*kind);
                }
            }
        }
        if let Some(row) = &self.everyone {
            if base.yumdrake_everyone != now.yumdrake_everyone
                && row.selected() == u32::from(base.yumdrake_everyone)
            {
                row.set_selected(u32::from(now.yumdrake_everyone));
                base.yumdrake_everyone = now.yumdrake_everyone;
            }
        }
        if base.jira_jql != now.jira_jql && self.jql.text() == base.jira_jql {
            self.jql.set_text(&now.jira_jql);
            base.jira_jql = now.jira_jql.clone();
        }
        if let Some(boards) = &self.boards {
            if base.jira_boards != now.jira_boards && boards.chosen() == base.jira_boards {
                boards.set(&now.jira_boards);
                base.jira_boards = now.jira_boards.clone();
            }
        }
    }
}

/// The switches of General that the card of the limits saves too.
struct LimitsLive {
    keep_going: adw::SwitchRow,
    suggest: adw::SwitchRow,
    base: Rc<RefCell<Settings>>,
}

impl LimitsLive {
    /// As `SourcesLive::follow`.
    fn follow(&self, now: &Settings) {
        let mut base = self.base.borrow_mut();
        let follow = |row: &adw::SwitchRow, was: &mut bool, is: bool| {
            if *was != is && row.is_active() == *was {
                row.set_active(is);
                *was = is;
            }
        };
        follow(
            &self.keep_going,
            &mut base.continue_after_limit,
            now.continue_after_limit,
        );
        follow(
            &self.suggest,
            &mut base.suggest_agent_by_limits,
            now.suggest_agent_by_limits,
        );
    }
}

fn names<T>(items: &[T], f: impl Fn(&T) -> String) -> Vec<String> {
    items.iter().map(f).collect()
}

fn refs(items: &[String]) -> Vec<&str> {
    items.iter().map(String::as_str).collect()
}

/// The switches of what a newer Core can do; none for a Core that does not know the setting.
struct LaterSwitches {
    group: Option<adw::PreferencesGroup>,
    steps: Option<adw::SwitchRow>,
    check: Option<adw::SwitchRow>,
    teach: Option<adw::SwitchRow>,
    plan: Option<adw::SwitchRow>,
    open_agents: Option<adw::SwitchRow>,
}

/// The exact text that agents are told, as Core sends it with the plan.
#[derive(Clone)]
struct Taught {
    group: adw::PreferencesGroup,
    text: gtk::Label,
}

impl Taught {
    fn new(state: &AppState) -> Taught {
        let text = gtk::Label::builder()
            .selectable(true)
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .xalign(0.0)
            .margin_top(12)
            .margin_bottom(12)
            .margin_start(12)
            .margin_end(12)
            .build();
        text.set_widget_name("sy-taught-text");
        let card = gtk::Box::new(gtk::Orientation::Vertical, 0);
        card.add_css_class("card");
        card.append(&text);
        let group = group("What agents are told", "");
        group.add(&card);
        let taught = Taught { group, text };
        taught.show(state);
        taught
    }

    fn show(&self, state: &AppState) {
        let told = state.plan.as_ref().map_or("", |p| p.taught_text.as_str());
        self.group.set_visible(!told.is_empty());
        if self.text.text() != told {
            self.text.set_text(told);
        }
    }
}

impl LaterSwitches {
    fn collect(&self, settings: &mut Settings) {
        if let Some(row) = &self.steps {
            settings.step_lists = row.is_active();
        }
        if let Some(row) = &self.check {
            settings.ticket_check = row.is_active();
        }
        if let Some(row) = &self.teach {
            settings.teach_suggestions = row.is_active();
        }
        if let Some(row) = &self.plan {
            settings.plan_reports = row.is_active();
        }
        if let Some(row) = &self.open_agents {
            settings.teach_open_agents = row.is_active();
        }
    }
}

fn later_switches(state: &AppState, settings: &Settings) -> LaterSwitches {
    let row = |capability: &str, title: &str, note: &str, on: bool, name: &str| {
        state.has(capability).then(|| {
            let row = switch_row(title, note, on);
            row.set_widget_name(name);
            row
        })
    };
    let steps = row(
        CAPABILITY_PROGRESS,
        "Let agents keep a list of their steps",
        "",
        settings.step_lists,
        "sy-setting-steps",
    );
    let check = row(
        CAPABILITY_TICKET_CHECK,
        "Check whether a ticket is ready for an agent",
        "Sends the text of a ticket you open, with its comments, to Claude Code or Codex \
         through your own login.",
        settings.ticket_check,
        "sy-setting-ticket-check",
    );
    let teach = row(
        CAPABILITY_TEACH,
        "Look each week for what agents should know",
        "",
        settings.teach_suggestions,
        "sy-setting-teach",
    );
    let plan = row(
        switchyard_proto::CAPABILITY_PLAN,
        "Let agents state their plan",
        "An agent is told how to state its plan, and the Plan screen shows it.",
        settings.plan_reports,
        "sy-setting-plan",
    );
    let open_agents = row(
        switchyard_proto::CAPABILITY_YUMDRAKE,
        "Tell agents how to open other agents",
        "An agent learns the commands yard new and yard list, to open another agent when you ask it to.",
        settings.teach_open_agents,
        "sy-setting-open-agents",
    );
    let group = [&steps, &check, &teach, &plan, &open_agents]
        .iter()
        .any(|r| r.is_some())
        .then(|| {
            let group = group("Help from agents", "");
            for row in [&steps, &check, &teach, &plan, &open_agents]
                .into_iter()
                .flatten()
            {
                group.add(row);
            }
            group
        });
    LaterSwitches {
        group,
        steps,
        check,
        teach,
        plan,
        open_agents,
    }
}

fn switch_row(title: &str, subtitle: &str, active: bool) -> adw::SwitchRow {
    let row = adw::SwitchRow::new();
    row.set_title(title);
    if !subtitle.is_empty() {
        row.set_subtitle(subtitle);
    }
    row.set_active(active);
    row
}

fn spin_row(
    title: &str,
    subtitle: &str,
    min: f64,
    max: f64,
    step: f64,
    value: f64,
) -> adw::SpinRow {
    let row = adw::SpinRow::with_range(min, max, step);
    row.set_title(title);
    if !subtitle.is_empty() {
        row.set_subtitle(subtitle);
    }
    row.set_value(value);
    row
}

fn status_page(icon: &str, title: &str, description: &str) -> adw::StatusPage {
    let page = adw::StatusPage::new();
    page.set_icon_name(Some(icon));
    page.set_title(title);
    page.set_description(Some(description));
    page
}

impl SettingsView {
    pub fn new(ctx: Rc<Ctx>) -> Rc<SettingsView> {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        // The categories as tabs along the top. They become a drop-down when the strip would not fit.
        let strip = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        strip.add_css_class("linked");
        strip.set_halign(gtk::Align::Center);
        let mut tab_buttons: Vec<(SettingsPage, gtk::ToggleButton)> = vec![];
        for page in SettingsPage::ALL {
            let button = gtk::ToggleButton::with_label(page.label());
            if let Some((_, first)) = tab_buttons.first() {
                button.set_group(Some(first));
            }
            strip.append(&button);
            tab_buttons.push((page, button));
        }
        let dropdown = gtk::DropDown::from_strings(&[]);
        dropdown.set_halign(gtk::Align::Center);
        dropdown.set_visible(false);
        let tab_bin = adw::BreakpointBin::new();
        tab_bin.set_width_request(200);
        tab_bin.set_height_request(36);
        let tab_holder = gtk::Box::new(gtk::Orientation::Vertical, 0);
        tab_holder.set_margin_top(8);
        tab_holder.set_margin_bottom(8);
        tab_holder.append(&strip);
        tab_holder.append(&dropdown);
        tab_bin.set_child(Some(&tab_holder));
        // All eleven tabs are about 1083 px wide: below 1100 px they become a drop-down.
        let narrow = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
            adw::BreakpointConditionLengthType::MaxWidth,
            1099.0,
            adw::LengthUnit::Px,
        ));
        narrow.add_setter(&strip, "visible", Some(&false.to_value()));
        narrow.add_setter(&dropdown, "visible", Some(&true.to_value()));
        tab_bin.add_breakpoint(narrow);
        root.append(&tab_bin);
        root.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        let stack = gtk::Stack::new();
        stack.set_hexpand(true);
        stack.set_vexpand(true);
        root.append(&stack);

        let templates = crate::templates_page::TemplatesPage::new(ctx.clone());
        stack.add_named(&templates.root, Some("templates"));

        let disk = crate::copies::DiskPage::new(ctx.clone());
        stack.add_named(&disk.root, Some("disk"));

        let connections = crate::servers_tab::ServersTab::new(ctx.clone());
        connections.set_agent(SAVED_OWNER);
        stack.add_named(&connections.root, Some("connections"));

        let view = Rc::new(SettingsView {
            root,
            ctx,
            tab_buttons,
            dropdown,
            switching: Cell::new(false),
            stack,
            current: Cell::new(SettingsPage::General),
            page_signature: Cell::new(0),
            columns_breakpoint: RefCell::new(None),
            update_group: RefCell::new(None),
            programs_group: RefCell::new(None),
            limit_choice: RefCell::new(None),
            taught: Default::default(),
            cards: RefCell::new(vec![]),
            aws_card: RefCell::new(None),
            calendar_card: RefCell::new(None),
            telemetry: RefCell::new(None),
            sources_live: RefCell::new(None),
            limits_live: RefCell::new(None),
            templates,
            disk,
            connections,
            listed: RefCell::default(),
        });
        view.offer(&view.ctx.controller.snapshot());
        for (page, button) in view.tab_buttons.iter() {
            let (weak, page) = (Rc::downgrade(&view), *page);
            button.connect_toggled(move |b| {
                if let Some(v) = weak.upgrade() {
                    if b.is_active() && !v.switching.get() && v.current.get() != page {
                        v.show_page(page);
                    }
                }
            });
        }
        let weak = Rc::downgrade(&view);
        view.dropdown.connect_selected_notify(move |d| {
            if let Some(v) = weak.upgrade() {
                let listed = v.listed.borrow().get(d.selected() as usize).copied();
                let Some(page) = listed else {
                    return;
                };
                if !v.switching.get() && v.current.get() != page {
                    v.show_page(page);
                }
            }
        });
        view
    }

    /// For `--screen disk:…`.
    pub fn disk(&self) -> &Rc<crate::copies::DiskPage> {
        &self.disk
    }

    /// The page with the card of `service`, with the keyboard on it.
    #[cfg(test)]
    pub(crate) fn board_dialog(&self) -> Option<adw::Dialog> {
        let live = self.sources_live.borrow();
        live.as_ref()?.boards.as_ref()?.dialog()
    }

    pub fn show_connector(self: &Rc<Self>, service: Service) {
        self.show_page(connector_page(service));
        let weak = Rc::downgrade(self);
        // Once the page has its size, so that it can scroll there.
        glib::timeout_add_local_once(std::time::Duration::from_millis(150), move || {
            if let Some(view) = weak.upgrade() {
                let cards = view.cards.borrow();
                if let Some(card) = cards.iter().find(|c| c.service() == service) {
                    card.focus();
                }
            }
        });
    }

    /// Lists the pages this Core has something for.
    fn offer(&self, state: &AppState) {
        let offered = SettingsPage::offered(state);
        if *self.listed.borrow() == offered {
            return;
        }
        for (page, button) in &self.tab_buttons {
            button.set_visible(offered.contains(page));
        }
        let labels: Vec<&str> = offered.iter().map(|p| p.label()).collect();
        let before = self.switching.replace(true);
        self.listed.replace(offered.clone());
        self.dropdown
            .set_model(Some(&gtk::StringList::new(&labels)));
        if let Some(index) = offered.iter().position(|p| *p == self.current.get()) {
            self.dropdown.set_selected(index as u32);
        }
        self.switching.set(before);
    }

    pub fn show_page(self: &Rc<Self>, page: SettingsPage) {
        let state = self.ctx.controller.snapshot();
        self.offer(&state);
        let connected = matches!(state.connection, Connection::Connected { .. });
        let page = if page == SettingsPage::Disk && connected && !state.disk.supported {
            SettingsPage::General
        } else {
            page
        };
        let saved = state.has(CAPABILITY_SAVED_SERVERS);
        let page = if page == SettingsPage::Connections && connected && !saved {
            SettingsPage::General
        } else {
            page
        };
        self.current.set(page);
        if page == SettingsPage::Agents {
            self.ctx.controller.load_programs();
        }
        self.switching.set(true);
        if let Some((_, button)) = self.tab_buttons.iter().find(|(p, _)| *p == page) {
            button.set_active(true);
        }
        let index = self.listed.borrow().iter().position(|p| *p == page);
        if let Some(index) = index {
            self.dropdown.set_selected(index as u32);
        }
        self.switching.set(false);
        self.rebuild();
    }

    fn rebuild(self: &Rc<Self>) {
        let state = self.ctx.controller.snapshot();
        let page = self.current.get();
        self.cards.borrow_mut().clear();
        self.aws_card.borrow_mut().take();
        self.calendar_card.borrow_mut().take();
        self.telemetry.borrow_mut().take();
        self.sources_live.borrow_mut().take();
        self.limits_live.borrow_mut().take();
        if page == SettingsPage::Templates {
            self.templates.refresh(&state);
            self.stack.set_visible_child_name("templates");
            return;
        }
        if page == SettingsPage::Disk {
            self.stack.set_visible_child_name("disk");
            self.disk.refresh(&state);
            return;
        }
        if page == SettingsPage::Connections {
            self.stack.set_visible_child_name("connections");
            self.connections.refresh(&state);
            return;
        }
        let content = match page {
            SettingsPage::General => self.general(&state),
            SettingsPage::Sources => self.sources(&state),
            SettingsPage::Agents => self.agents(&state),
            SettingsPage::Credentials => self.credentials(&state),
            SettingsPage::Hosts => self.hosts(&state),
            SettingsPage::FinishDefaults => self.finish_defaults(&state),
            SettingsPage::Obsidian => self.obsidian(&state),
            SettingsPage::Telemetry => self.telemetry(&state),
            SettingsPage::Templates | SettingsPage::Disk | SettingsPage::Connections => return,
        };
        if let Some(old) = self.stack.child_by_name("page") {
            self.stack.remove(&old);
        }
        let holder = scrolled(&clamped(
            &content,
            if page == SettingsPage::General {
                1180
            } else {
                860
            },
        ));
        match self.columns_breakpoint.borrow_mut().take() {
            Some(breakpoint) => self
                .stack
                .add_named(&breakpoint_bin(&holder, breakpoint), Some("page")),
            None => self.stack.add_named(&holder, Some("page")),
        };
        self.stack.set_visible_child_name("page");
        self.page_signature.set(self.live_signature(&state));
    }

    /// Lists that Core can change under us. Forms with typed text are not part of it.
    fn live_signature(&self, state: &AppState) -> u64 {
        match self.current.get() {
            SettingsPage::Hosts => signature(&state.hosts),
            SettingsPage::Agents => signature(&(
                &state.repos,
                state.settings.is_some(),
                &state.capabilities,
                &state.agent_kinds,
                format!("{:?}", state.kind_defaults),
                state.default_agent(),
            )),
            // The connector cards follow Core in place: a rebuild would lose what was typed.
            SettingsPage::Credentials => signature(&state.credentials),
            // The page follows Core in place; this is for the settings arriving.
            SettingsPage::Telemetry => signature(&state.settings.is_some()),
            SettingsPage::Sources => signature(&(
                state.settings.is_some(),
                state.connect_supported,
                state.has(switchyard_proto::CAPABILITY_AWS_INBOX),
                state.has(switchyard_proto::CAPABILITY_CALENDAR),
                state.has(switchyard_proto::CAPABILITY_JIRA_BOARDS),
            )),
            SettingsPage::General if app_core::search::supported(&state.capabilities) => {
                signature(&"search")
            }
            _ => 0,
        }
    }

    pub fn refresh(self: &Rc<Self>, state: &AppState) {
        self.offer(state);
        let choice = self.limit_choice.borrow().clone();
        if let (Some(choice), Some(settings)) = (choice, &state.settings) {
            choice.refresh(
                "settings",
                Some(settings.on_limit.clone()),
                Default::default(),
            );
        }
        if self.current.get() == SettingsPage::Disk {
            if state.disk.supported {
                return self.disk.refresh(state);
            }
            if matches!(state.connection, Connection::Connected { .. }) {
                return self.show_page(SettingsPage::General);
            }
            return;
        }
        if self.current.get() == SettingsPage::Templates {
            return self.templates.refresh(state);
        }
        if self.current.get() == SettingsPage::Connections {
            if matches!(state.connection, Connection::Connected { .. })
                && !state.has(CAPABILITY_SAVED_SERVERS)
            {
                return self.show_page(SettingsPage::General);
            }
            return self.connections.refresh(state);
        }
        // A Core without it has no such page.
        if self.current.get() == SettingsPage::Telemetry
            && matches!(state.connection, Connection::Connected { .. })
            && !app_core::telemetry::supported(&state.capabilities)
        {
            return self.show_page(SettingsPage::General);
        }
        if self.current.get() == SettingsPage::General {
            if let Some(group) = self.update_group.borrow().as_ref() {
                group.refresh(state);
            }
        }
        if self.current.get() == SettingsPage::Agents {
            if let Some(group) = self.programs_group.borrow().as_ref() {
                group.refresh(&state.programs, state.local_check.as_deref());
            }
        }
        if let Some(page) = self.telemetry.borrow().as_ref() {
            page.refresh(state);
        }
        let taught = self.taught.borrow().clone();
        if let Some(taught) = taught {
            taught.show(state);
        }
        for card in self.cards.borrow().iter() {
            card.refresh(state);
        }
        if let Some(card) = self.aws_card.borrow().as_ref() {
            card.refresh(state);
        }
        if let Some(card) = self.calendar_card.borrow().as_ref() {
            card.refresh(state);
        }
        if let Some(live) = self.sources_live.borrow().as_ref() {
            live.forget_found(&state.connectors);
            if let Some(settings) = &state.settings {
                live.follow(settings);
            }
        }
        if let (Some(live), Some(settings)) = (self.limits_live.borrow().as_ref(), &state.settings)
        {
            live.follow(settings);
        }
        let live = self.live_signature(state);
        if live != 0 && live != self.page_signature.get() {
            self.rebuild();
        }
    }

    // ----- helpers -----

    /// The Save bar of a page. `base` is what the page's widgets were filled from: only what was
    /// changed from it is sent, on top of what Core has stored by then.
    fn save_settings_bar(
        self: &Rc<Self>,
        column: &gtk::Box,
        base: Rc<RefCell<Settings>>,
        collect: impl Fn(&mut Settings) + 'static,
    ) {
        self.save_settings_bar_with_agent(column, base, || None, collect);
    }

    /// The same, and `refused` runs when Core refuses the save, so that a choice can show its old value.
    fn save_settings_bar_refusing(
        self: &Rc<Self>,
        column: &gtk::Box,
        base: Rc<RefCell<Settings>>,
        collect: impl Fn(&mut Settings) + 'static,
        refused: impl Fn() + 'static,
    ) {
        self.save_settings_bar_full(column, base, || None, collect, refused);
    }

    /// The same, for a page where a default agent is chosen: `picked` is the choice that changed.
    fn save_settings_bar_with_agent(
        self: &Rc<Self>,
        column: &gtk::Box,
        base: Rc<RefCell<Settings>>,
        picked: impl Fn() -> Option<Kind> + 'static,
        collect: impl Fn(&mut Settings) + 'static,
    ) {
        self.save_settings_bar_full(column, base, picked, collect, || {});
    }

    fn save_settings_bar_full(
        self: &Rc<Self>,
        column: &gtk::Box,
        base: Rc<RefCell<Settings>>,
        picked: impl Fn() -> Option<Kind> + 'static,
        collect: impl Fn(&mut Settings) + 'static,
        refused: impl Fn() + 'static,
    ) {
        let bar = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        bar.set_halign(gtk::Align::End);
        let status = dim_label("");
        status.set_valign(gtk::Align::Center);
        // Core's reason for refusing a value can be a whole sentence.
        status.set_wrap(true);
        status.set_max_width_chars(70);
        status.set_xalign(1.0);
        let save = gtk::Button::with_label("Save");
        save.set_widget_name("sy-settings-save");
        save.add_css_class("suggested-action");
        bar.append(&status);
        bar.append(&save);
        column.append(&bar);
        let ctx = self.ctx.clone();
        let collect = Rc::new(collect);
        let refused = Rc::new(refused);
        let view = Rc::downgrade(self);
        save.connect_clicked(move |button| {
            let aws = view.upgrade().and_then(|v| v.aws_card.borrow().clone());
            let before = base.borrow().clone();
            let mut draft = before.clone();
            collect(&mut draft);
            let kind = picked();
            button.set_sensitive(false);
            status.set_text("");
            let (button, status, base) = (button.clone(), status.clone(), base.clone());
            let refused = refused.clone();
            let ctx = ctx.clone();
            if let Some(card) = &aws {
                let status = status.downgrade();
                card.set_amount_fixed(move || {
                    let Some(status) = status.upgrade() else {
                        return;
                    };
                    if status.text() == app_core::aws::AMOUNT_PROBLEM {
                        status.set_text("");
                    }
                });
            }
            // What the AWS card holds goes first: a bad amount there saves nothing.
            let then = move |aws_saved: app_core::RpcResult<()>| {
                if let Err(e) = aws_saved {
                    button.set_sensitive(true);
                    return status.set_text(&e.user_message());
                }
                let (controller, sent) = (ctx.controller.clone(), draft.clone());
                on_main(
                    move |done| controller.save_settings_with_agent(sent, before, kind, done),
                    move |result: app_core::RpcResult<()>| {
                        button.set_sensitive(true);
                        match result {
                            Ok(()) => {
                                *base.borrow_mut() = draft;
                                status.set_text("Saved");
                            }
                            Err(e) => {
                                refused();
                                status.set_text(&e.user_message());
                            }
                        }
                    },
                );
            };
            match aws {
                Some(card) => card.save(Box::new(then)),
                None => then(Ok(())),
            }
        });
    }

    fn page_column(&self, title: &str) -> gtk::Box {
        let column = gtk::Box::new(gtk::Orientation::Vertical, 18);
        let heading = label(title);
        heading.add_css_class("title-2");
        column.append(&heading);
        column
    }

    fn not_loaded(&self, state: &AppState, column: &gtk::Box) -> bool {
        if state.settings.is_some() {
            return false;
        }
        let message = state
            .load_errors
            .get(&Area::Settings)
            .cloned()
            .unwrap_or_else(|| "Settings are still loading.".into());
        column.append(&status_page(
            "dialog-warning-symbolic",
            "Settings are not available",
            &message,
        ));
        true
    }

    // ----- pages -----

    fn telemetry(&self, state: &AppState) -> gtk::Box {
        let column = self.page_column("Telemetry");
        if self.not_loaded(state, &column) {
            return column;
        }
        let page = TelemetryPage::new(self.ctx.clone(), state);
        column.append(&page.root);
        *self.telemetry.borrow_mut() = Some(page);
        column
    }

    fn search_index(self: &Rc<Self>) -> adw::PreferencesGroup {
        let index = group("Search old work", "");
        let row = adw::ActionRow::new();
        row.set_title("Search index");
        row.set_subtitle("Built from the conversations on this computer, which are only read");
        let delete = gtk::Button::with_label("Delete the index...");
        delete.set_widget_name("sy-settings-delete-index");
        delete.set_valign(gtk::Align::Center);
        let (ctx, root) = (self.ctx.clone(), self.root.clone());
        delete.connect_clicked(move |_| {
            let ctx = ctx.clone();
            crate::search_page::confirm_rebuild(&root, move || {
                let after = ctx.clone();
                ctx.call::<switchyard_proto::SearchStatus>(
                    switchyard_proto::method::SEARCH_REBUILD,
                    serde_json::json!({}),
                    move |answer| match answer {
                        Ok(_) => after.toast("The index is deleted and is being built again"),
                        Err(e) => after.report(&e),
                    },
                );
            });
        });
        row.add_suffix(&delete);
        index.add(&row);
        index
    }

    fn general(self: &Rc<Self>, state: &AppState) -> gtk::Box {
        let column = self.page_column("General");
        if self.not_loaded(state, &column) {
            return column;
        }
        let s = state.settings.clone().unwrap_or_default();
        // Two columns when there is room, one below that.
        let main = gtk::Box::new(gtk::Orientation::Vertical, 18);
        let side = gtk::Box::new(gtk::Orientation::Vertical, 18);
        let appearance = group("Appearance", "");
        let theme_row = combo_row(
            "Theme",
            &Theme::ALL.map(Theme::label),
            Theme::ALL
                .iter()
                .position(|t| *t == self.ctx.view.borrow().theme())
                .unwrap_or(0) as u32,
        );
        let ctx = self.ctx.clone();
        // Kept by this app, not by Core, and applied at once.
        theme_row.connect_selected_notify(move |row| {
            let theme = Theme::ALL[row.selected() as usize % Theme::ALL.len()];
            if ctx.view.borrow().theme() != theme {
                ctx.view.borrow_mut().theme = Some(theme.name().into());
                ctx.save_view();
                crate::theme::apply_choice(theme);
            }
        });
        appearance.add(&theme_row);
        main.append(&appearance);
        let updates = UpdateGroup::new(self.ctx.clone(), s.check_for_updates);
        updates.refresh(state);
        side.append(&updates.group);
        let check_for_updates = updates.switch.clone();
        *self.update_group.borrow_mut() = Some(updates);
        let defaults = group(
            "Defaults",
            "Used for new agents unless the repository says otherwise.",
        );
        let shown = state.default_agent();
        let choices = with_kind(agent_kinds::offered(state), shown);
        let agent = combo_row("Agent", &kind_names(&choices), position(&choices, shown));
        let poll = spin_row(
            "Check sources every",
            if state.has(switchyard_proto::CAPABILITY_YUMDRAKE) {
                "Seconds between polls of Jira, GitHub, Slack and Yumdrake"
            } else {
                "Seconds between polls of Jira, GitHub and Slack"
            },
            30.0,
            3600.0,
            30.0,
            s.poll_interval_seconds as f64,
        );
        defaults.add(&agent);
        defaults.add(&poll);
        main.append(&defaults);
        if app_core::search::supported(&state.capabilities) {
            main.append(&self.search_index());
        }

        // Only for a Core that has the setting: an older one would be sent a field it does not know.
        let remote_control = state.remote_control_known.then(|| {
            let row = switch_row(
                app_core::forms::REMOTE_CONTROL_SETTING,
                app_core::forms::REMOTE_CONTROL_NOTE,
                s.remote_control,
            );
            let remote = group("", "");
            remote.add(&row);
            main.append(&remote);
            row
        });

        let suggestion = group("Repository", "");
        let suggest_workspace = switch_row(
            "Suggest the repository for a new agent",
            app_core::suggest::SUGGEST_SETTING_NOTE,
            s.suggest_workspace,
        );
        suggestion.add(&suggest_workspace);
        main.append(&suggestion);

        // Only for a Core that has the settings.
        let circles = state
            .capabilities
            .iter()
            .any(|c| c == switchyard_proto::CAPABILITY_CIRCLES)
            .then(|| {
                let row = switch_row(
                    "Notify when an agent seems to go in circles",
                    "Off: the bar is shown all the same. Nothing ever stops an agent.",
                    s.notice_circles,
                );
                let watched = group("Watched", "");
                watched.add(&row);
                main.append(&watched);
                row
            });
        let tool_names = state.has(switchyard_proto::CAPABILITY_TOOLBOX).then(|| {
            let row = entry_row("Also list these tools", &s.toolbox_names.join(", "));
            row.set_widget_name("sy-setting-tools");
            let tools = group("Environment of agents", "");
            tools.add(&row);
            main.append(&tools);
            row
        });
        let accounts = state.has(switchyard_proto::CAPABILITY_ACCOUNT).then(|| {
            let ask = switch_row(
                "Ask AWS which account an agent has",
                "Once when an agent starts, with its own credentials.",
                s.ask_aws_identity,
            );
            ask.set_widget_name("sy-setting-ask-aws");
            let marks = crate::account_marks::MarksEditor::new(&s.account_marks);
            let accounts = group("Accounts", "");
            accounts.add(&ask);
            main.append(&accounts);
            main.append(&marks.root);
            (ask, marks)
        });
        let limits = app_core::limits::supported(state).then(|| {
            let notices = switch_row("Notify about the limits of the plans", "", s.limit_notices);
            let keep_going = switch_row(
                app_core::limits::CONTINUE_SWITCH,
                "Types \u{201c}Continue where you stopped.\u{201d} Never into a terminal you typed \
                 in since the agent's last message.",
                s.continue_after_limit,
            );
            let suggest = switch_row(
                app_core::limits::SUGGEST_SWITCH,
                "",
                s.suggest_agent_by_limits,
            );
            let rows = group("Limits of the plans", "");
            rows.add(&notices);
            rows.add(&keep_going);
            rows.add(&suggest);
            main.append(&rows);
            (notices, keep_going, suggest)
        });

        let folders = group("Folders", "");
        let scratch = entry_row("Scratch agents live in", &s.scratch_root);
        add_folder_button(&scratch, &self.root);
        let graduate = entry_row("Graduated repositories go to", &s.graduate_root);
        add_folder_button(&graduate, &self.root);
        folders.add(&scratch);
        folders.add(&graduate);
        side.append(&folders);
        side.append(&crate::desktop_search::group(&self.ctx, state));
        // 900 for the columns, and the margins around them.
        let (columns, breakpoint) = two_columns_box(&main, &side, 924.0, 440);
        column.append(&columns);
        *self.columns_breakpoint.borrow_mut() = Some(breakpoint);

        let base = Rc::new(RefCell::new(s.clone()));
        *self.limits_live.borrow_mut() =
            limits.as_ref().map(|(_, keep_going, suggest)| LimitsLive {
                keep_going: keep_going.clone(),
                suggest: suggest.clone(),
                base: base.clone(),
            });
        let said = self.ctx.clone();
        // Sent only when the owner changed it, against the last saved agent (not the one this page
        // was built with).
        let picked = {
            let (agent, choices, ctx) = (agent.clone(), choices.clone(), self.ctx.clone());
            move || {
                let now = chosen(&choices, agent.selected());
                Some(now).filter(|k| *k != ctx.controller.snapshot().default_agent())
            }
        };
        self.save_settings_bar_with_agent(&column, base, picked, move |s| {
            if let Some(row) = &tool_names {
                s.toolbox_names = row
                    .text()
                    .split([',', ' '])
                    .filter(|name| !name.is_empty())
                    .map(str::to_string)
                    .collect();
            }
            if let Some((ask, marks)) = &accounts {
                s.ask_aws_identity = ask.is_active();
                s.account_marks = marks.marks();
                if marks.incomplete() {
                    said.toast("A name without its account number, context or login is not kept.");
                }
            }
            if let Some(row) = &circles {
                s.notice_circles = row.is_active();
            }
            if let Some((notices, keep_going, suggest)) = &limits {
                s.limit_notices = notices.is_active();
                s.continue_after_limit = keep_going.is_active();
                s.suggest_agent_by_limits = suggest.is_active();
            }
            // A kind the shared types cannot name is sent by its word, beside the settings.
            if let Some(kind) = chosen(&choices, agent.selected()).shared() {
                s.default_agent = kind;
            }
            s.poll_interval_seconds = poll.value() as u64;
            if let Some(row) = &remote_control {
                s.remote_control = row.is_active();
            }
            s.suggest_workspace = suggest_workspace.is_active();
            s.scratch_root = scratch.text().to_string();
            s.graduate_root = graduate.text().to_string();
            s.check_for_updates = check_for_updates.is_active();
        });
        column
    }

    fn sources(self: &Rc<Self>, state: &AppState) -> gtk::Box {
        let column = self.page_column("Sources");
        if self.not_loaded(state, &column) {
            return column;
        }
        let s = state.settings.clone().unwrap_or_default();
        let note = dim_label("Tokens are never shown again. Core keeps them in your secret store.");
        note.set_wrap(true);
        column.append(&note);

        let mut cards = vec![];
        let mut switches = vec![];
        let mut card_of = |service: Service, kind: SourceKind| {
            let group = group(service.title(), "");
            let card = CardView::new(&self.ctx, &self.root, service);
            card.refresh(state);
            group.add(&card.row);
            let shown = switch_row(
                &format!("Show {} in the Inbox", service.title()),
                "",
                s.enabled_sources.contains(&kind),
            );
            shown.set_widget_name(&format!("sy-source-{}", service.name()));
            group.add(&shown);
            column.append(&group);
            cards.push(card);
            switches.push((kind, shown));
            group
        };
        let jira = card_of(Service::Jira, SourceKind::Jira);
        card_of(Service::Github, SourceKind::Github);
        let slack = card_of(Service::Slack, SourceKind::Slack);

        let mut everyone = None;
        // Only for a Core that knows Yumdrake.
        if state.has(switchyard_proto::CAPABILITY_YUMDRAKE) {
            let yumdrake = group(Service::Yumdrake.title(), "");
            for service in [Service::Yumdrake, Service::YumdrakeAgents] {
                let card = CardView::new(&self.ctx, &self.root, service);
                card.refresh(state);
                yumdrake.add(&card.row);
                cards.push(card);
            }
            let runs = switch_row(
                "Failed runs in the Inbox",
                "",
                s.enabled_sources.contains(&SourceKind::Yumdrake),
            );
            runs.set_widget_name("sy-source-yumdrake");
            yumdrake.add(&runs);
            // Only for a Core that has the setting: an older one would be sent a field it does not know.
            if state.yumdrake_everyone_known {
                let row = combo_row(
                    "Whose failed runs",
                    &["Only my failures", "Failures from all users"],
                    u32::from(s.yumdrake_everyone),
                );
                row.set_widget_name("sy-yumdrake-everyone");
                row.set_sensitive(runs.is_active());
                let follow = row.clone();
                runs.connect_active_notify(move |switch| follow.set_sensitive(switch.is_active()));
                yumdrake.add(&row);
                everyone = Some(row);
            }
            let help = dim_label(YUMDRAKE_HELP);
            help.set_wrap(true);
            help.set_margin_top(6);
            help.add_css_class("caption");
            help.set_widget_name("sy-yumdrake-help");
            yumdrake.add(&help);
            column.append(&yumdrake);
            switches.push((SourceKind::Yumdrake, runs));
        }

        // Only for a Core that reads AWS.
        if state.has(switchyard_proto::CAPABILITY_AWS_INBOX) {
            let aws = AwsCard::new(&self.ctx, &self.root);
            aws.refresh(state);
            column.append(&aws.root);
            cards.push(aws.status.clone());
            *self.aws_card.borrow_mut() = Some(aws);
        }

        // Calendar and held notifications
        if state.has(switchyard_proto::CAPABILITY_CALENDAR) {
            let calendar = CalendarCard::new(&self.ctx, &self.root);
            calendar.refresh(state);
            column.append(&calendar.root);
            *self.calendar_card.borrow_mut() = Some(calendar);
        }

        let jql = entry_row("Query (JQL)", &s.jira_jql);
        jql.set_widget_name("sy-jql");
        let (test, found) = jql_test(&self.ctx, &jql);
        test.set_visible(state.connect_supported);
        jql.add_suffix(&test);
        jira.add(&jql);
        jira.add(&found);
        let boards = state
            .has(switchyard_proto::CAPABILITY_JIRA_BOARDS)
            .then(|| BoardsSetting::new(&self.ctx, &self.root, &jira, &s.jira_boards));

        let emoji = entry_row("Trigger emoji", &s.slack_trigger_emoji);
        slack.add(&emoji);
        // Core asks another agent when the default one takes no such question.
        let writer = state.default_agent();
        let writer = match agent_kinds::can(writer, "short_questions") {
            true => agent_kinds::name(writer),
            false => agent_kinds::name(Kind::CLAUDE),
        };
        let marking = dim_label(&format!(
            "React to a Slack message with this emoji and it appears in the Inbox, with a summary of the conversation that {writer} writes. Messages you marked before Slack was connected, or before you changed the emoji, stay out."
        ));
        marking.set_wrap(true);
        marking.set_margin_top(6);
        marking.add_css_class("caption");
        slack.add(&marking);

        let base = Rc::new(RefCell::new(s));
        *self.sources_live.borrow_mut() = Some(SourcesLive {
            switches: switches.clone(),
            jql: jql.clone(),
            boards: boards.clone(),
            found: found.clone(),
            everyone: everyone.clone(),
            base: base.clone(),
        });
        *self.cards.borrow_mut() = cards;
        let refused_row = everyone.clone();
        let refused_base = base.clone();
        let saved_row = everyone.clone();
        self.save_settings_bar_refusing(
            &column,
            base,
            move |s| {
                if let Some(row) = &saved_row {
                    s.yumdrake_everyone = row.selected() == 1;
                }
                // A source that has no switch here stays as it is.
                let on = |kind: &SourceKind| {
                    let switch = switches.iter().find(|(k, _)| k == kind);
                    switch.map_or(s.enabled_sources.contains(kind), |(_, row)| row.is_active())
                };
                s.enabled_sources = SourceKind::ALL.iter().copied().filter(on).collect();
                let query = query_or_default(jql.text().trim());
                jql.set_text(&query);
                s.jira_jql = query;
                if let Some(boards) = &boards {
                    s.jira_boards = boards.chosen();
                }
                s.slack_trigger_emoji = emoji.text().trim().trim_matches(':').to_string();
            },
            move || {
                // Core refused the save: the choice shows the value that Core has.
                if let Some(row) = &refused_row {
                    row.set_selected(u32::from(refused_base.borrow().yumdrake_everyone));
                }
            },
        );
        column
    }

    /// The default choice at a limit. Each change is saved at once, with only that key changed.
    /// One view for as long as the window lives: a change on its way is kept when the page is left.
    fn limit_choice_view(self: &Rc<Self>) -> Rc<ChoiceView> {
        if let Some(view) = self.limit_choice.borrow().clone() {
            if let Some(column) = view.root.parent().and_downcast::<gtk::Box>() {
                column.remove(&view.root);
            }
            return view;
        }
        let ctx = self.ctx.clone();
        let sender: Sender = Rc::new(move |_id: String, value, done| {
            // Settings has no default to go back to.
            let Some(value) = value else {
                return done(false);
            };
            let (controller, report) = (ctx.controller.clone(), ctx.clone());
            on_answer(
                move |sent| controller.save_on_limit(value, sent),
                move |answer: app_core::RpcResult<()>| match answer {
                    Ok(()) => done(true),
                    Err(e) => {
                        report.report(&e);
                        done(false)
                    }
                },
            );
        });
        let view = ChoiceView::new(sender, false, "Default priority");
        *self.limit_choice.borrow_mut() = Some(view.clone());
        view
    }

    fn agents(self: &Rc<Self>, state: &AppState) -> gtk::Box {
        let column = self.page_column("Agents");
        let repos = group(
            "Repositories",
            "Defaults for agents started in each repository.",
        );
        let add = gtk::Button::with_label("Add repository...");
        add.set_valign(gtk::Align::Center);
        let (ctx, root) = (self.ctx.clone(), self.root.clone());
        add.connect_clicked(move |_| repo_dialog(&ctx, &root, None));
        repos.set_header_suffix(Some(&add));
        if state.repos.is_empty() {
            let row = adw::ActionRow::new();
            row.set_title("No repositories configured");
            row.set_subtitle("Agents can still start in any folder. Add a repository to preset its agent and worktree folder.");
            repos.add(&row);
        }
        for repo in &state.repos {
            let row = adw::ActionRow::new();
            row.set_title(&escape(&repo.path));
            row.set_subtitle(&escape(&format!(
                "{} from {}, worktrees in {}",
                agent_kind_label(state.kind_defaults.of_repo(repo)),
                repo.default_base_branch,
                repo.worktree_root
            )));
            let edit = gtk::Button::with_label("Edit...");
            edit.set_valign(gtk::Align::Center);
            let (ctx, root, repo) = (self.ctx.clone(), self.root.clone(), repo.clone());
            edit.connect_clicked(move |_| repo_dialog(&ctx, &root, Some(&repo)));
            row.add_suffix(&edit);
            repos.add(&row);
        }
        column.append(&repos);

        if let Some(settings) = &state.settings {
            let programs = ProgramsGroup::new(state, settings);
            column.append(&programs.group);
            let collected = programs.clone();
            *self.programs_group.borrow_mut() = Some(programs);
            let choice = self.limit_choice_view();
            choice.root.set_visible(state.has(CAPABILITY_ENGINE_SWITCH));
            choice.refresh(
                "settings",
                Some(settings.on_limit.clone()),
                Default::default(),
            );
            column.append(&choice.root);
            let help = later_switches(state, settings);
            let taught = help.plan.is_some().then(|| Taught::new(state));
            self.taught.replace(taught.clone());
            if help.plan.is_some() {
                // The text comes with the plan, which is kept new while this page is on the screen.
                let ctx = self.ctx.clone();
                column.connect_map(move |_| ctx.controller.plan_in_settings(true));
                let ctx = self.ctx.clone();
                column.connect_unmap(move |_| ctx.controller.plan_in_settings(false));
            }
            if let Some(group) = &help.group {
                column.append(group);
            }
            if let Some(taught) = &taught {
                column.append(&taught.group);
            }
            let base = Rc::new(RefCell::new(settings.clone()));
            self.save_settings_bar(&column, base, move |s| {
                collected.collect(s);
                help.collect(s);
            });
        }
        column
    }

    fn credentials(self: &Rc<Self>, state: &AppState) -> gtk::Box {
        let column = self.page_column("Credentials");
        let list = group(
            "Credentials",
            "Every agent can use these, in addition to your normal terminal environment and logins.",
        );
        let add = gtk::Button::with_label("Add credential...");
        add.set_valign(gtk::Align::Center);
        let (ctx, root) = (self.ctx.clone(), self.root.clone());
        add.connect_clicked(move |_| credential_dialog(&ctx, &root, None));
        list.set_header_suffix(Some(&add));
        if state.credentials.is_empty() {
            let row = adw::ActionRow::new();
            row.set_title("No credentials");
            list.add(&row);
        }
        for credential in &state.credentials {
            let row = adw::ActionRow::new();
            row.set_use_markup(false);
            row.set_title(&credential.name);
            row.set_subtitle(&credential_line(credential));
            let edit = gtk::Button::with_label("Edit...");
            edit.set_valign(gtk::Align::Center);
            let (ctx, root, c) = (self.ctx.clone(), self.root.clone(), credential.clone());
            edit.connect_clicked(move |_| credential_dialog(&ctx, &root, Some(&c)));
            let remove = icon_button("user-trash-symbolic", "Delete this credential");
            let (ctx, root, c) = (self.ctx.clone(), self.root.clone(), credential.clone());
            remove.connect_clicked(move |_| confirm_delete_credential(&ctx, &root, &c));
            row.add_suffix(&edit);
            row.add_suffix(&remove);
            list.add(&row);
        }
        column.append(&list);
        let account = group("1Password service account", "");
        let card = CardView::new(&self.ctx, &self.root, Service::Onepassword);
        card.refresh(state);
        account.add(&card.row);
        column.append(&account);
        *self.cards.borrow_mut() = vec![card];
        column
    }

    fn hosts(self: &Rc<Self>, state: &AppState) -> gtk::Box {
        let column = self.page_column("Hosts");
        let list = group(
            "Hosts",
            "Agents run on the local machine or on a host reached over SSH.",
        );
        let add = gtk::Button::with_label("Add host...");
        add.set_valign(gtk::Align::Center);
        let (ctx, root) = (self.ctx.clone(), self.root.clone());
        add.connect_clicked(move |_| host_dialog(&ctx, &root));
        list.set_header_suffix(Some(&add));
        if let Some(error) = state.load_errors.get(&Area::Hosts) {
            list.set_description(Some(&gtk::glib::markup_escape_text(&format!(
                "Could not load hosts: {error}"
            ))));
        }
        if state.hosts.is_empty() {
            let row = adw::ActionRow::new();
            row.set_title("No hosts reported");
            list.add(&row);
        }
        for host in &state.hosts {
            let row = adw::ActionRow::new();
            row.set_title(&escape(&host.name));
            let target = if host.name == LOCAL_HOST {
                "This machine".to_string()
            } else {
                host.ssh_target.clone()
            };
            let version = host
                .daemon_version
                .as_ref()
                .map(|v| format!(" - Core {v}"))
                .unwrap_or_default();
            row.set_subtitle(&escape(&format!("{target}{version}")));
            let css = match host.status {
                HostStatus::Connected => "state-review",
                HostStatus::Connecting => "state-running",
                HostStatus::Disconnected | HostStatus::NeedsUpdate => "state-failed",
            };
            row.add_suffix(&chip(host_status_label(host.status), css));
            // An older Core does not send the paths and could not save them.
            if host.name != LOCAL_HOST && host.claude_path.is_some() {
                let programs = gtk::Button::with_label("Programs...");
                programs.set_valign(gtk::Align::Center);
                let (ctx, root, host) = (self.ctx.clone(), self.root.clone(), host.clone());
                programs.connect_clicked(move |_| {
                    host_programs_dialog(&ctx, &root, &host);
                });
                row.add_suffix(&programs);
            }
            if host.name != LOCAL_HOST {
                let remove = icon_button("user-trash-symbolic", "Remove this host");
                let (ctx, name) = (self.ctx.clone(), host.name.clone());
                remove.connect_clicked(move |_| {
                    let ctx2 = ctx.clone();
                    ctx.call::<Value>(method::HOSTS_REMOVE, json!({"name": name}), move |r| {
                        ctx2.handle(r, |_| ctx2.toast("Host removed"))
                    });
                });
                row.add_suffix(&remove);
            }
            list.add(&row);
            if let Some(text) = host_update_text(host) {
                // The command can be selected and copied as it is.
                let hint = adw::ActionRow::new();
                hint.set_title("Update the Runner on this host");
                hint.set_subtitle(&escape(&text));
                hint.set_subtitle_selectable(true);
                hint.add_css_class("monospace");
                list.add(&hint);
            }
        }
        column.append(&list);
        column
    }

    fn finish_defaults(self: &Rc<Self>, state: &AppState) -> gtk::Box {
        let column = self.page_column("Finish defaults");
        if self.not_loaded(state, &column) {
            return column;
        }
        let f = state.settings.clone().unwrap_or_default().finish_defaults;
        let steps = group(
            "When an agent finishes",
            "Each step can still be changed when you finish an agent.",
        );
        let pr = switch_row(
            "Open a draft pull request",
            "Linked to the source item",
            f.open_draft_pr,
        );
        let comment = switch_row(
            "Comment back on the source",
            "Summary and PR link, tagged as via Switchyard",
            f.comment_back,
        );
        let remove = switch_row(
            "Remove the worktree",
            "Once the work is pushed",
            f.remove_worktree,
        );
        let obsidian = switch_row(
            "Export to Obsidian",
            "Plan, decisions and summary",
            f.export_to_obsidian,
        );
        for row in [&pr, &comment, &remove, &obsidian] {
            steps.add(row);
        }
        column.append(&steps);
        let base = Rc::new(RefCell::new(state.settings.clone().unwrap_or_default()));
        self.save_settings_bar(&column, base, move |s| {
            s.finish_defaults = FinishSteps {
                open_draft_pr: pr.is_active(),
                comment_back: comment.is_active(),
                remove_worktree: remove.is_active(),
                export_to_obsidian: obsidian.is_active(),
            };
        });
        column
    }

    fn obsidian(self: &Rc<Self>, state: &AppState) -> gtk::Box {
        let column = self.page_column("Obsidian export");
        if self.not_loaded(state, &column) {
            return column;
        }
        let s = state.settings.clone().unwrap_or_default();
        let export = group(
            "Export folder",
            "Notes are written as Markdown with frontmatter, for example Second Brain/Switchyard Logs. Leave empty to turn export off.",
        );
        let dir = entry_row("Folder", &s.obsidian_export_dir);
        add_folder_button(&dir, &self.root);
        export.add(&dir);
        column.append(&export);
        let base = Rc::new(RefCell::new(state.settings.clone().unwrap_or_default()));
        self.save_settings_bar(&column, base, move |s| {
            s.obsidian_export_dir = dir.text().trim().to_string()
        });
        column
    }
}

fn repo_dialog(ctx: &Rc<Ctx>, parent: &gtk::Box, existing: Option<&RepoConfig>) {
    let content = pref_page_box();
    let g = group("", "");
    let path = entry_row(
        "Repository path",
        existing.map(|r| r.path.as_str()).unwrap_or(""),
    );
    add_folder_button(&path, parent);
    let base = entry_row(
        "Default base branch",
        existing
            .map(|r| r.default_base_branch.as_str())
            .unwrap_or("main"),
    );
    let state = ctx.controller.snapshot();
    let shown = existing.map_or(Kind::CLAUDE, |r| state.kind_defaults.of_repo(r));
    let choices = with_kind(agent_kinds::offered(&state), shown);
    let agent = combo_row(
        "Default agent",
        &kind_names(&choices),
        position(&choices, shown),
    );
    let root = entry_row(
        "Worktree folder",
        existing
            .map(|r| r.worktree_root.as_str())
            .unwrap_or("~/switchyard/worktrees"),
    );
    add_folder_button(&root, parent);
    for row in [&path as &dyn AsRef<gtk::Widget>, &base, &root] {
        g.add(row.as_ref());
    }
    g.add(&agent);
    content.append(&g);
    let dialog = form_dialog("Repository", "Save", &content, 480, 460);
    let (dlg, error, ctx) = (dialog.dialog.clone(), dialog.error.clone(), ctx.clone());
    dialog.primary.connect_clicked(move |button| {
        let repo = RepoConfig {
            path: path.text().trim().to_string(),
            default_base_branch: base.text().trim().to_string(),
            default_agent: AgentKind::Claude,
            worktree_root: root.text().trim().to_string(),
        };
        if let Err(message) = validate_repo(&repo) {
            error.set_text(&message);
            error.set_visible(true);
            return;
        }
        button.set_sensitive(false);
        let (dlg, error, button) = (dlg.clone(), error.clone(), button.clone());
        // By its word, which `RepoConfig` may not be able to name.
        let mut params = json!({"repo": repo});
        params["repo"]["default_agent"] = json!(chosen(&choices, agent.selected()));
        ctx.call::<Value>(method::REPOS_SAVE, params, move |r| {
            button.set_sensitive(true);
            match r {
                Ok(_) => {
                    dlg.close();
                }
                Err(e) => {
                    error.set_text(&e.user_message());
                    error.set_visible(true);
                }
            }
        });
    });
    dialog.dialog.present(Some(parent));
}

fn confirm_delete_credential(ctx: &Rc<Ctx>, parent: &gtk::Box, credential: &Credential) {
    let dialog = adw::AlertDialog::new(
        Some(&format!("Delete {}?", credential.name)),
        Some(&format!(
            "Agents no longer get it. The value stays in {}.",
            credential_store_label(&credential.kind)
        )),
    );
    dialog.add_responses(&[("cancel", "Cancel"), ("delete", "Delete")]);
    dialog.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
    dialog.set_default_response(Some("cancel"));
    dialog.set_close_response("cancel");
    let (ctx, name) = (ctx.clone(), credential.name.clone());
    dialog.connect_response(Some("delete"), move |_, _| {
        let ctx2 = ctx.clone();
        ctx.call::<Value>(
            method::CREDENTIALS_DELETE,
            json!({"name": name}),
            move |r| ctx2.handle(r, |_| ctx2.toast("Credential deleted")),
        );
    });
    dialog.present(Some(parent));
}

pub(crate) fn credential_dialog(
    ctx: &Rc<Ctx>,
    parent: &impl IsA<gtk::Widget>,
    existing: Option<&Credential>,
) {
    let content = gtk::Box::new(gtk::Orientation::Vertical, 16);
    let text = |pick: fn(&Credential) -> Option<&str>| existing.and_then(pick).unwrap_or("");
    let input = |title: &str, id: &str, value: &str| {
        let entry = field_entry();
        entry.set_widget_name(id);
        entry.set_text(value);
        let column = field_box(title, &entry);
        content.append(&column);
        (entry, column)
    };
    let (name, _) = input("Name", "sy-cred-name", text(|c| Some(&c.name)));
    // A store that is not offered stays chosen for the credential that has it.
    let mut kinds: Vec<String> = CREDENTIAL_STORES
        .iter()
        .map(|(k, _)| k.to_string())
        .collect();
    if let Some(c) = existing.filter(|c| !kinds.contains(&c.kind)) {
        kinds.push(c.kind.clone());
    }
    let labels = names(&kinds, |k| credential_store_label(k));
    let store = gtk::DropDown::from_strings(&refs(&labels));
    store.set_selected(
        existing
            .and_then(|c| kinds.iter().position(|k| *k == c.kind))
            .unwrap_or(0) as u32,
    );
    content.append(&field_box("Stored in", &store));
    let (env_var, env_box) = input(
        "Environment variable",
        "sy-cred-env",
        text(|c| c.env_var.as_deref()),
    );
    let value = ValueField::new();
    let value_box = field_box("Value", &value.row);
    let note = plain("Leave empty to use a secret that is already there.");
    note.add_css_class("dim-label");
    value_box.append(&note);
    content.append(&value_box);
    let (reference, reference_box) = input(
        "Reference",
        "sy-cred-reference",
        text(|c| Some(&c.reference)),
    );
    let (profile, profile_box) = input(
        "AWS profile",
        "sy-cred-profile",
        text(|c| c.aws_source_profile.as_deref()),
    );
    let (region, region_box) = input(
        "AWS region",
        "sy-cred-region",
        text(|c| c.aws_region.as_deref()),
    );
    let ttl = gtk::SpinButton::with_range(60.0, 43_200.0, 60.0);
    ttl.set_value(existing.map(|c| c.ttl_seconds as f64).unwrap_or(900.0));
    ttl.set_halign(gtk::Align::Start);
    let ttl_box = field_box("Lifetime in seconds", &ttl);
    content.append(&ttl_box);

    let title_of = |column: &gtk::Box| column.first_child().and_downcast::<gtk::Label>();
    let sync = {
        let (kinds, name, store) = (kinds.clone(), name.clone(), store.clone());
        let (env_title, reference_title_label) = (title_of(&env_box), title_of(&reference_box));
        let (env_box, value_box) = (env_box.clone(), value_box.clone());
        let (profile_box, region_box, ttl_box) =
            (profile_box.clone(), region_box.clone(), ttl_box.clone());
        move || {
            let kind = kinds[store.selected() as usize % kinds.len()].as_str();
            env_box.set_visible(kind != "aws_role");
            if let Some(title) = &env_title {
                title.set_text(if needs_env_var(kind, &name.text()) {
                    "Environment variable"
                } else {
                    "Environment variable (optional)"
                });
            }
            value_box.set_visible(takes_value(kind));
            if let Some(title) = &reference_title_label {
                title.set_text(reference_title(kind));
            }
            profile_box.set_visible(uses_aws_profile(kind));
            region_box.set_visible(uses_aws_profile(kind));
            ttl_box.set_visible(kind == "aws_role");
        }
    };
    sync();
    store.connect_selected_notify({
        let sync = sync.clone();
        move |_| sync()
    });
    name.connect_changed(move |_| sync());

    let dialog = form_dialog(
        if existing.is_some() {
            "Edit credential"
        } else {
            "Add credential"
        },
        "Save",
        &content,
        520,
        640,
    );
    dialog.primary.set_widget_name("sy-cred-save");
    let (dlg, error, ctx) = (dialog.dialog.clone(), dialog.error.clone(), ctx.clone());
    // What was typed goes with the dialog.
    let typed = value.clone();
    dlg.connect_closed(move |_| typed.set_text(""));
    let first = if existing.is_some() {
        reference.clone()
    } else {
        name.clone()
    };
    dialog.primary.connect_clicked(move |button| {
        let kind = kinds[store.selected() as usize % kinds.len()].clone();
        let form = Credential {
            name: name.text().to_string(),
            kind,
            reference: reference.text().to_string(),
            ttl_seconds: ttl.value() as u32,
            env_var: Some(env_var.text().to_string()),
            aws_source_profile: Some(profile.text().to_string()),
            aws_region: Some(region.text().to_string()),
        };
        let credential = match credential_to_save(&form) {
            Ok(credential) => credential,
            Err(message) => {
                error.set_text(&message);
                error.set_visible(true);
                return;
            }
        };
        let secret = takes_value(&credential.kind)
            .then(|| Secret::new(credential_value(&value.text()).to_string()));
        error.set_visible(false);
        button.set_sensitive(false);
        let (dlg, error, button, ctx2) = (dlg.clone(), error.clone(), button.clone(), ctx.clone());
        let controller = ctx.controller.clone();
        on_main(
            move |done| controller.save_credential(&credential, secret, done),
            move |r: app_core::RpcResult<Credential>| {
                button.set_sensitive(true);
                match r {
                    Ok(_) => {
                        dlg.close();
                        ctx2.toast("Agents get it when they are started or resumed.");
                    }
                    Err(e) => {
                        error.set_text(&e.user_message());
                        error.set_visible(true);
                    }
                }
            },
        );
    });
    dialog.dialog.present(Some(parent));
    first.grab_focus_without_selecting();
}

/// The value of a credential: hidden in a field, shown with its lines. Both hold the same text.
#[derive(Clone)]
struct ValueField {
    row: gtk::Box,
    hidden: gtk::Entry,
    shown: gtk::TextView,
    stack: gtk::Stack,
}

impl ValueField {
    fn new() -> ValueField {
        let hidden = field_entry();
        hidden.set_widget_name("sy-cred-value");
        hidden.set_valign(gtk::Align::Start);
        let shown = gtk::TextView::new();
        shown.set_widget_name("sy-cred-lines");
        shown.set_monospace(true);
        shown.set_accepts_tab(false);
        shown.set_wrap_mode(gtk::WrapMode::Char);
        let frame = gtk::ScrolledWindow::new();
        frame.set_child(Some(&shown));
        frame.set_min_content_height(80);
        frame.set_max_content_height(160);
        frame.set_propagate_natural_height(true);
        frame.add_css_class("sy-field-box");
        let stack = gtk::Stack::new();
        stack.set_hexpand(true);
        stack.set_vhomogeneous(false);
        stack.add_named(&hidden, Some("hidden"));
        stack.add_named(&frame, Some("shown"));
        let show = show_button(&hidden);
        show.set_widget_name("sy-cred-show");
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        row.append(&stack);
        row.append(&show);
        let (entry, view, pages) = (hidden.clone(), shown.clone(), stack.clone());
        show.connect_clicked(move |button| {
            let reveal = pages.visible_child_name().as_deref() == Some("hidden");
            if reveal {
                view.buffer().set_text(&entry.text());
                pages.set_visible_child_name("shown");
            } else {
                entry.set_text(&text_of(&view));
                pages.set_visible_child_name("hidden");
            }
            button.set_label(if reveal { "Hide" } else { "Show" });
        });
        ValueField {
            row,
            hidden,
            shown,
            stack,
        }
    }

    fn text(&self) -> String {
        if self.stack.visible_child_name().as_deref() == Some("shown") {
            text_of(&self.shown)
        } else {
            self.hidden.text().to_string()
        }
    }

    fn set_text(&self, text: &str) {
        self.hidden.set_text(text);
        self.shown.buffer().set_text(text);
    }
}

fn host_dialog(ctx: &Rc<Ctx>, parent: &gtk::Box) {
    let content = pref_page_box();
    let g = group("", "Switchyard reaches the host over SSH and runs a Runner there. Nothing is stored on the host.");
    let name = entry_row("Name", "");
    let target = entry_row("SSH target (user@host)", "");
    g.add(&name);
    g.add(&target);
    content.append(&g);
    let dialog = form_dialog("Add host", "Add host", &content, 460, 360);
    let (dlg, error, ctx) = (dialog.dialog.clone(), dialog.error.clone(), ctx.clone());
    dialog.primary.connect_clicked(move |button| {
        let (n, t) = (
            name.text().trim().to_string(),
            target.text().trim().to_string(),
        );
        if let Err(message) = validate_host(&n, &t) {
            error.set_text(&message);
            error.set_visible(true);
            return;
        }
        button.set_sensitive(false);
        let (dlg, error, button) = (dlg.clone(), error.clone(), button.clone());
        ctx.call::<Host>(
            method::HOSTS_ADD,
            json!({"name": n, "ssh_target": t}),
            move |r| {
                button.set_sensitive(true);
                match r {
                    Ok(_) => {
                        dlg.close();
                    }
                    Err(e) => {
                        error.set_text(&e.user_message());
                        error.set_visible(true);
                    }
                }
            },
        );
    });
    dialog.dialog.present(Some(parent));
}

/// Which programs start on another computer, and what a check of that computer finds. Core asks
/// that computer before it saves.
pub(crate) fn host_programs_dialog(ctx: &Rc<Ctx>, parent: &gtk::Box, host: &Host) -> adw::Dialog {
    let content = pref_page_box();
    let g = group(
        "",
        "Full paths on that computer. Leave a path empty to find it automatically. Used from the \
         next start of an agent.",
    );
    let state = ctx.controller.snapshot();
    let claude = entry_row("Claude Code", host.claude_path.as_deref().unwrap_or(""));
    let codex = entry_row("Codex", host.codex_path.as_deref().unwrap_or(""));
    g.add(&claude);
    g.add(&codex);
    let kinds = agent_kinds::offered(&state);
    let opencode = kinds.contains(&Kind::OPENCODE).then(|| {
        let path = host.opencode_path.as_deref().unwrap_or("");
        let row = entry_row(agent_kinds::name(Kind::OPENCODE), path);
        row.set_widget_name("sy-host-opencode");
        g.add(&row);
        row
    });
    content.append(&g);
    // Only a Core with OpenCode says versions and providers.
    if state.has(switchyard_proto::CAPABILITY_AGENT_OPENCODE) {
        content.append(&host_check(ctx, &host.name, kinds));
    }
    let title = format!("Programs on {}", host.name);
    let dialog = form_dialog(&title, "Save", &content, 460, 560);
    let (dlg, error) = (dialog.dialog.clone(), dialog.error.clone());
    let (ctx, host) = (ctx.clone(), host.clone());
    dialog.primary.connect_clicked(move |button| {
        let open = opencode.as_ref().map(|row| row.text());
        let Some(params) = host_programs(&host, &claude.text(), &codex.text(), open.as_deref())
        else {
            return;
        };
        button.set_sensitive(false);
        let (dlg, error, button) = (dlg.clone(), error.clone(), button.clone());
        ctx.call::<Host>(method::HOSTS_ADD, params, move |r| {
            button.set_sensitive(true);
            match r {
                Ok(_) => {
                    dlg.close();
                }
                Err(e) => {
                    error.set_text(&e.user_message());
                    error.set_visible(true);
                }
            }
        });
    });
    dialog.dialog.present(Some(parent));
    dialog.dialog
}

/// One row for each kind with what `hosts.check` found there.
fn host_check(ctx: &Rc<Ctx>, host: &str, kinds: Vec<Kind>) -> adw::PreferencesGroup {
    let found = group("Found there", "");
    found.set_widget_name("sy-host-check");
    let rows: Vec<(Kind, adw::ActionRow)> = kinds
        .into_iter()
        .map(|kind| {
            let row = adw::ActionRow::new();
            row.set_use_markup(false);
            row.set_title(agent_kinds::name(kind));
            row.set_subtitle("Looking for it...");
            row.set_subtitle_selectable(true);
            row.add_css_class("sy-kind-line");
            row.set_widget_name(&format!("sy-host-check-{}", kind.word()));
            found.add(&row);
            (kind, row)
        })
        .collect();
    let (controller, name) = (ctx.controller.clone(), host.to_string());
    on_main(
        move |done| controller.check_host(&name, done),
        move |result| {
            for (kind, row) in &rows {
                let words = match &result {
                    Err(e) => e.user_message(),
                    Ok(check) if !check.connected && check.clis.is_empty() => {
                        "Not connected.".into()
                    }
                    Ok(check) => {
                        let cli = agent_kinds::check_row(Some(&check.clis), *kind);
                        match agent_kinds::check_line(*kind, cli) {
                            Some(ProgramLine::Fine(words) | ProgramLine::Problem(words)) => words,
                            _ => "Found.".into(),
                        }
                    }
                };
                row.set_subtitle(&words);
            }
        },
    );
    found
}

#[allow(dead_code)]
fn unused(_: BTreeMap<u8, u8>) {}

pub fn connector_page(service: Service) -> SettingsPage {
    match service {
        Service::Onepassword => SettingsPage::Credentials,
        _ => SettingsPage::Sources,
    }
}
