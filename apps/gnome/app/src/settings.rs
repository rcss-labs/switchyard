//! Settings (design 12.5 screen 5): General, Sources, Agents, Credentials,
//! Hosts, Finish defaults and Obsidian export. Every page reads and writes through Core's API.

use crate::ctx::{on_main, signature, Ctx, SettingsPage};
use crate::programs::ProgramsGroup;
use crate::updates::UpdateGroup;
use crate::util::*;
use adw::prelude::*;
use app_core::api_types::{connector_label, Credential};
use app_core::forms::*;
use app_core::markdown::escape;
use app_core::state::{AppState, Area, Connectors};
use app_core::viewmodel::*;
use app_core::viewstate::Theme;
use app_core::Secret;
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;
use switchyard_proto::*;

const AGENTS: [AgentKind; 2] = [AgentKind::Claude, AgentKind::Codex];

pub struct SettingsView {
    pub root: gtk::Box,
    ctx: Rc<Ctx>,
    tab_buttons: Vec<(SettingsPage, gtk::ToggleButton)>,
    dropdown: gtk::DropDown,
    switching: Cell<bool>,
    stack: gtk::Stack,
    current: Cell<SettingsPage>,
    page_signature: Cell<u64>,
    /// The updates group of the General page, kept so it follows the updater without a rebuild.
    update_group: RefCell<Option<Rc<UpdateGroup>>>,
    /// The programs group of the Agents page; its lines follow Core without a rebuild, which would
    /// lose what was typed.
    programs_group: RefCell<Option<Rc<ProgramsGroup>>>,
}

fn names<T>(items: &[T], f: impl Fn(&T) -> String) -> Vec<String> {
    items.iter().map(f).collect()
}

fn refs(items: &[String]) -> Vec<&str> {
    items.iter().map(String::as_str).collect()
}

fn agent_index(kind: AgentKind) -> u32 {
    AGENTS.iter().position(|a| *a == kind).unwrap_or(0) as u32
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
        let labels: Vec<&str> = SettingsPage::ALL.iter().map(|p| p.label()).collect();
        let dropdown = gtk::DropDown::from_strings(&labels);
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
        let narrow = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
            adw::BreakpointConditionLengthType::MaxWidth,
            760.0,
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

        let view = Rc::new(SettingsView {
            root,
            ctx,
            tab_buttons,
            dropdown,
            switching: Cell::new(false),
            stack,
            current: Cell::new(SettingsPage::General),
            page_signature: Cell::new(0),
            update_group: RefCell::new(None),
            programs_group: RefCell::new(None),
        });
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
                let page = SettingsPage::ALL[d.selected() as usize % SettingsPage::ALL.len()];
                if !v.switching.get() && v.current.get() != page {
                    v.show_page(page);
                }
            }
        });
        view
    }

    pub fn show_page(self: &Rc<Self>, page: SettingsPage) {
        self.current.set(page);
        if page == SettingsPage::Agents {
            self.ctx.controller.load_programs();
        }
        self.switching.set(true);
        if let Some((_, button)) = self.tab_buttons.iter().find(|(p, _)| *p == page) {
            button.set_active(true);
        }
        if let Some(index) = SettingsPage::ALL.iter().position(|p| *p == page) {
            self.dropdown.set_selected(index as u32);
        }
        self.switching.set(false);
        self.rebuild();
    }

    fn rebuild(self: &Rc<Self>) {
        let state = self.ctx.controller.snapshot();
        let page = self.current.get();
        let content = match page {
            SettingsPage::General => self.general(&state),
            SettingsPage::Sources => self.sources(&state),
            SettingsPage::Agents => self.agents(&state),
            SettingsPage::Credentials => self.credentials(&state),
            SettingsPage::Hosts => self.hosts(&state),
            SettingsPage::FinishDefaults => self.finish_defaults(&state),
            SettingsPage::Obsidian => self.obsidian(&state),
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
        self.stack.add_named(&holder, Some("page"));
        self.stack.set_visible_child_name("page");
        self.page_signature.set(self.live_signature(&state));
    }

    /// Lists that Core can change under us. Forms with typed text are not part of it.
    fn live_signature(&self, state: &AppState) -> u64 {
        match self.current.get() {
            SettingsPage::Hosts => signature(&state.hosts),
            SettingsPage::Agents => signature(&(&state.repos, state.settings.is_some())),
            SettingsPage::Credentials => signature(&(&state.credentials, &state.connectors)),
            SettingsPage::Sources => {
                signature(&(&state.connectors, &state.load_errors.get(&Area::Connectors)))
            }
            _ => 0,
        }
    }

    pub fn refresh(self: &Rc<Self>, state: &AppState) {
        if self.current.get() == SettingsPage::General {
            if let Some(group) = self.update_group.borrow().as_ref() {
                group.refresh(state);
            }
        }
        if self.current.get() == SettingsPage::Agents {
            if let Some(group) = self.programs_group.borrow().as_ref() {
                group.refresh(&state.programs);
            }
        }
        let live = self.live_signature(state);
        if live != 0 && live != self.page_signature.get() {
            self.rebuild();
        }
    }

    // ----- helpers -----

    fn save_settings_bar(
        self: &Rc<Self>,
        column: &gtk::Box,
        collect: impl Fn(&mut Settings) + 'static,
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
        save.add_css_class("suggested-action");
        bar.append(&status);
        bar.append(&save);
        column.append(&bar);
        let ctx = self.ctx.clone();
        save.connect_clicked(move |button| {
            let Some(mut settings) = ctx.controller.snapshot().settings else {
                status.set_text("Settings have not loaded yet.");
                return;
            };
            collect(&mut settings);
            // A Core without `remote_control` is not sent it: decoding filled in a value it never had.
            let mut settings_json = json!(settings);
            if !ctx.controller.snapshot().remote_control_known {
                if let Some(map) = settings_json.as_object_mut() {
                    map.remove("remote_control");
                }
            }
            button.set_sensitive(false);
            status.set_text("");
            let (button, status) = (button.clone(), status.clone());
            ctx.call::<Settings>(
                method::SETTINGS_SAVE,
                json!({"settings": settings_json}),
                move |result| {
                    button.set_sensitive(true);
                    match result {
                        Ok(_) => status.set_text("Saved"),
                        Err(e) => status.set_text(&e.user_message()),
                    }
                },
            );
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
        let agent = combo_row(
            "Agent",
            &AGENTS.map(agent_kind_label),
            agent_index(s.default_agent),
        );
        let poll = spin_row(
            "Check sources every",
            "Seconds between polls of Jira, GitHub and Slack",
            30.0,
            3600.0,
            30.0,
            s.poll_interval_seconds as f64,
        );
        defaults.add(&agent);
        defaults.add(&poll);
        main.append(&defaults);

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

        let folders = group("Folders", "");
        let scratch = entry_row("Scratch agents live in", &s.scratch_root);
        add_folder_button(&scratch, &self.root);
        let graduate = entry_row("Graduated repositories go to", &s.graduate_root);
        add_folder_button(&graduate, &self.root);
        folders.add(&scratch);
        folders.add(&graduate);
        side.append(&folders);
        column.append(&two_columns(&main, &side, 900.0, 440));

        self.save_settings_bar(&column, move |s| {
            s.default_agent = AGENTS[agent.selected() as usize % 2];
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
        let enabled = group("Sources", "Where Switchyard looks for work.");
        let switches: Vec<(SourceKind, adw::SwitchRow)> =
            [SourceKind::Jira, SourceKind::Github, SourceKind::Slack]
                .into_iter()
                .map(|kind| {
                    let row = switch_row(
                        source_kind_label(kind),
                        "",
                        s.enabled_sources.contains(&kind),
                    );
                    enabled.add(&row);
                    (kind, row)
                })
                .collect();
        column.append(&enabled);

        let jira = group("Jira", "");
        let url = entry_row("Base URL", &s.jira_base_url);
        let email = entry_row("Account email", &s.jira_email);
        let jql = entry_row("Query (JQL)", &s.jira_jql);
        jira.add(&url);
        jira.add(&email);
        jira.add(&jql);
        column.append(&jira);

        let slack = group("Slack", "");
        let emoji = entry_row("Trigger emoji", &s.slack_trigger_emoji);
        slack.add(&emoji);
        let mentions = switch_row("Mentions", "", s.slack_mentions);
        let mention_days = spin_row(
            "Mentions from the last",
            "0 means no limit.",
            0.0,
            365.0,
            1.0,
            f64::from(s.slack_mention_days),
        );
        mention_days.add_suffix(&dim_label("days"));
        mentions
            .bind_property("active", &mention_days, "sensitive")
            .sync_create()
            .build();
        let saved = switch_row("Saved items", "", s.slack_saved);
        let reactions = switch_row("Reactions", "", s.slack_reactions);
        slack.add(&mentions);
        slack.add(&mention_days);
        slack.add(&saved);
        slack.add(&reactions);
        column.append(&slack);

        self.save_settings_bar(&column, move |s| {
            s.enabled_sources = switches
                .iter()
                .filter(|(_, r)| r.is_active())
                .map(|(k, _)| *k)
                .collect();
            s.jira_base_url = url.text().trim().to_string();
            s.jira_email = email.text().trim().to_string();
            s.jira_jql = jql.text().trim().to_string();
            s.slack_trigger_emoji = emoji.text().trim().trim_matches(':').to_string();
            s.slack_mentions = mentions.is_active();
            s.slack_mention_days = mention_days.value() as u32;
            s.slack_saved = saved.is_active();
            s.slack_reactions = reactions.is_active();
        });
        column.append(&self.connector_group(state, &["jira", "github", "slack"], "Source tokens"));
        column
    }

    /// Token entry for the connectors Core stores. Values are never echoed, shown or logged.
    fn connector_group(
        self: &Rc<Self>,
        state: &AppState,
        which: &[&str],
        title: &str,
    ) -> adw::PreferencesGroup {
        let group = group(
            title,
            "Core stores these. This app only sends them and never keeps or shows them.",
        );
        match &state.connectors {
            Connectors::Unsupported => {
                group.set_description(Some("This version of Switchyard Core cannot store connector tokens yet. Update Core to enter them here."));
            }
            Connectors::Unknown => {
                let row = adw::ActionRow::new();
                row.set_title("Loading...");
                group.add(&row);
            }
            Connectors::Loaded(list) => {
                for name in which {
                    let configured = list
                        .iter()
                        .find(|c| c.name == *name)
                        .is_some_and(|c| c.is_set);
                    let row = adw::PasswordEntryRow::new();
                    row.set_title(connector_label(name));
                    row.set_show_apply_button(true);
                    row.add_suffix(&chip(
                        if configured { "Configured" } else { "Not set" },
                        if configured { "state-review" } else { "" },
                    ));
                    let (ctx, connector) = (self.ctx.clone(), name.to_string());
                    row.connect_apply(move |row| {
                        let token = Secret::new(row.text().to_string());
                        row.set_text("");
                        row.set_sensitive(false);
                        let (ctx2, row) = (ctx.clone(), row.clone());
                        crate::ctx::on_main(
                            |done| ctx.controller.set_connector_token(&connector, token, done),
                            move |result| {
                                row.set_sensitive(true);
                                match result {
                                    Ok(()) => ctx2.toast("Token saved"),
                                    Err(e) => ctx2.report(&e),
                                }
                            },
                        );
                    });
                    group.add(&row);
                }
            }
        }
        if let Some(error) = state.load_errors.get(&Area::Connectors) {
            group.set_description(Some(&gtk::glib::markup_escape_text(&format!(
                "Could not read the connector list: {error}"
            ))));
        }
        group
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
                agent_kind_label(repo.default_agent),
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
            let programs = ProgramsGroup::new(settings, &state.programs, &state.hosts);
            column.append(&programs.group);
            let collected = programs.clone();
            *self.programs_group.borrow_mut() = Some(programs);
            self.save_settings_bar(&column, move |s| collected.collect(s));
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
        column.append(&self.connector_group(state, &["onepassword"], "1Password service account"));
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
                programs.connect_clicked(move |_| host_programs_dialog(&ctx, &root, &host));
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
        self.save_settings_bar(&column, move |s| {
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
        self.save_settings_bar(&column, move |s| {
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
    let agent = combo_row(
        "Default agent",
        &AGENTS.map(agent_kind_label),
        existing.map(|r| agent_index(r.default_agent)).unwrap_or(0),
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
            default_agent: AGENTS[agent.selected() as usize % 2],
            default_policy: String::new(),
            worktree_root: root.text().trim().to_string(),
        };
        if let Err(message) = validate_repo(&repo) {
            error.set_text(&message);
            error.set_visible(true);
            return;
        }
        button.set_sensitive(false);
        let (dlg, error, button) = (dlg.clone(), error.clone(), button.clone());
        ctx.call::<RepoConfig>(method::REPOS_SAVE, json!({"repo": repo}), move |r| {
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

fn credential_dialog(ctx: &Rc<Ctx>, parent: &gtk::Box, existing: Option<&Credential>) {
    let content = pref_page_box();
    let g = group("", "");
    let text = |pick: fn(&Credential) -> Option<&str>| existing.and_then(pick).unwrap_or("");
    let name = entry_row("Name", text(|c| Some(&c.name)));
    // A store that is not offered stays chosen for the credential that has it.
    let mut kinds: Vec<String> = CREDENTIAL_STORES
        .iter()
        .map(|(k, _)| k.to_string())
        .collect();
    if let Some(c) = existing.filter(|c| !kinds.contains(&c.kind)) {
        kinds.push(c.kind.clone());
    }
    let labels = names(&kinds, |k| credential_store_label(k));
    let store = combo_row(
        "Stored in",
        &refs(&labels),
        existing
            .and_then(|c| kinds.iter().position(|k| *k == c.kind))
            .unwrap_or(0) as u32,
    );
    let env_var = entry_row("Environment variable", text(|c| c.env_var.as_deref()));
    let value = adw::PasswordEntryRow::new();
    value.set_title("Value");
    let reference = entry_row("Reference", text(|c| Some(&c.reference)));
    let profile = entry_row("AWS profile", text(|c| c.aws_source_profile.as_deref()));
    let region = entry_row("AWS region", text(|c| c.aws_region.as_deref()));
    let ttl = spin_row(
        "Lifetime",
        "Seconds",
        60.0,
        43_200.0,
        60.0,
        existing.map(|c| c.ttl_seconds as f64).unwrap_or(900.0),
    );
    g.add(&name);
    g.add(&store);
    g.add(&env_var);
    g.add(&value);
    g.add(&reference);
    g.add(&profile);
    g.add(&region);
    g.add(&ttl);
    content.append(&g);
    let value_note = dim_label("Leave empty to use a secret that is already there.");
    value_note.set_wrap(true);
    value_note.set_xalign(0.0);
    content.append(&value_note);

    let sync = {
        let (kinds, name, store, env_var) =
            (kinds.clone(), name.clone(), store.clone(), env_var.clone());
        let (value, value_note, reference) = (value.clone(), value_note.clone(), reference.clone());
        let (profile, region, ttl) = (profile.clone(), region.clone(), ttl.clone());
        move || {
            let kind = kinds[store.selected() as usize % kinds.len()].as_str();
            env_var.set_visible(kind != "aws_role");
            env_var.set_title(if needs_env_var(kind, &name.text()) {
                "Environment variable"
            } else {
                "Environment variable (optional)"
            });
            value.set_visible(takes_value(kind));
            value_note.set_visible(takes_value(kind));
            reference.set_title(reference_title(kind));
            profile.set_visible(uses_aws_profile(kind));
            region.set_visible(uses_aws_profile(kind));
            ttl.set_visible(kind == "aws_role");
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
    let (dlg, error, ctx) = (dialog.dialog.clone(), dialog.error.clone(), ctx.clone());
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
        let secret = takes_value(&credential.kind).then(|| Secret::new(value.text().to_string()));
        error.set_visible(false);
        button.set_sensitive(false);
        let (dlg, error, button, ctx2) = (dlg.clone(), error.clone(), button.clone(), ctx.clone());
        let (controller, value) = (ctx.controller.clone(), value.clone());
        on_main(
            move |done| controller.save_credential(&credential, secret, done),
            move |r: app_core::RpcResult<Credential>| {
                button.set_sensitive(true);
                match r {
                    Ok(_) => {
                        value.set_text("");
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

/// Which `claude` and `codex` start on another computer. Core asks that computer before it saves.
fn host_programs_dialog(ctx: &Rc<Ctx>, parent: &gtk::Box, host: &Host) {
    let content = pref_page_box();
    let g = group(
        "",
        "Full paths on that computer. Leave a path empty to find it automatically. Used from the \
         next start of an agent.",
    );
    let claude = entry_row("Claude Code", host.claude_path.as_deref().unwrap_or(""));
    let codex = entry_row("Codex", host.codex_path.as_deref().unwrap_or(""));
    g.add(&claude);
    g.add(&codex);
    content.append(&g);
    let title = format!("Programs on {}", host.name);
    let dialog = form_dialog(&title, "Save", &content, 460, 360);
    let (dlg, error) = (dialog.dialog.clone(), dialog.error.clone());
    let (ctx, host) = (ctx.clone(), host.clone());
    dialog.primary.connect_clicked(move |button| {
        let Some(params) = host_programs(&host, &claude.text(), &codex.text()) else {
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
}

#[allow(dead_code)]
fn unused(_: BTreeMap<u8, u8>) {}
