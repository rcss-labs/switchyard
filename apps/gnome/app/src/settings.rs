//! Settings (design 12.5 screen 5): General, Sources, Agents, Policies (admin), Credentials (admin),
//! Hosts, Finish defaults and Obsidian export. Every page reads and writes through Core's API. Pages that
//! change admin data ask the person to confirm with polkit before the first save.

use crate::ctx::{signature, Ctx, SettingsPage};
use crate::programs::ProgramsGroup;
use crate::updates::UpdateGroup;
use crate::util::*;
use adw::prelude::*;
use app_core::api_types::connector_label;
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
const MODES: [RuleMode; 3] = [RuleMode::Allow, RuleMode::Ask, RuleMode::Block];

pub struct SettingsView {
    pub root: gtk::Box,
    ctx: Rc<Ctx>,
    tab_buttons: Vec<(SettingsPage, gtk::ToggleButton)>,
    dropdown: gtk::DropDown,
    switching: Cell<bool>,
    stack: gtk::Stack,
    current: Cell<SettingsPage>,
    page_signature: Cell<u64>,
    selected_policy: RefCell<Option<String>>,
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

fn admin_note(ctx: &Ctx) -> gtk::Box {
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    line.append(&gtk::Image::from_icon_name("system-lock-screen-symbolic"));
    let text = if ctx.controller.admin_unlocked() {
        "Admin access is unlocked for a few minutes."
    } else {
        "Saving changes here asks you to confirm it is you."
    };
    let l = dim_label(text);
    l.add_css_class("caption");
    line.append(&l);
    line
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
            selected_policy: RefCell::new(None),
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
            SettingsPage::Policies => self.policies(&state),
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
            SettingsPage::Agents => {
                signature(&(&state.repos, &state.policies, state.settings.is_some()))
            }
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
        column.append(&admin_note(&self.ctx));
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
            ctx.call_admin::<Settings>(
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
        let policies = policy_choices(state);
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
        let policy = combo_row("Policy", &refs(&policies), 0);
        select_by_string(&policy, &s.default_policy);
        let poll = spin_row(
            "Check sources every",
            "Seconds between polls of Jira, GitHub and Slack",
            30.0,
            3600.0,
            30.0,
            s.poll_interval_seconds as f64,
        );
        defaults.add(&agent);
        defaults.add(&policy);
        defaults.add(&poll);
        main.append(&defaults);

        let plan = group(
            "Plan first",
            "The agent writes a plan and waits for approval before changing anything.",
        );
        let sourced = switch_row(
            "For agents started from an inbox item",
            "",
            s.plan_first_sourced,
        );
        let blank = switch_row(
            "For blank agents with a first prompt",
            "",
            s.plan_first_blank,
        );
        plan.add(&sourced);
        plan.add(&blank);
        main.append(&plan);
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
            if let Some(p) = selected_string(&policy) {
                s.default_policy = p;
            }
            s.poll_interval_seconds = poll.value() as u64;
            s.plan_first_sourced = sourced.is_active();
            s.plan_first_blank = blank.is_active();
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
            row.set_subtitle("Agents can still start in any folder. Add a repository to preset its agent, policy and worktree folder.");
            repos.add(&row);
        }
        for repo in &state.repos {
            let row = adw::ActionRow::new();
            row.set_title(&escape(&repo.path));
            row.set_subtitle(&escape(&format!(
                "{} from {}, policy {}, worktrees in {}",
                agent_kind_label(repo.default_agent),
                repo.default_base_branch,
                repo.default_policy,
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

    fn policies(self: &Rc<Self>, state: &AppState) -> gtk::Box {
        let column = self.page_column("Policies");
        column.append(&admin_note(&self.ctx));
        if state.policies.is_empty() {
            let message = state
                .load_errors
                .get(&Area::Policies)
                .cloned()
                .unwrap_or_else(|| "Core has no policy profiles yet.".into());
            column.append(&status_page(
                "security-high-symbolic",
                "No policies",
                &message,
            ));
            return column;
        }
        let names: Vec<String> = state.policies.iter().map(|p| p.name.clone()).collect();
        let wanted = self
            .selected_policy
            .borrow()
            .clone()
            .filter(|n| names.contains(n))
            .unwrap_or_else(|| names[0].clone());
        let picker_group = group("", "A policy decides what an agent may do. Rules marked approvable can be loosened for one agent.");
        let picker = combo_row("Profile", &refs(&names), 0);
        select_by_string(&picker, &wanted);
        picker_group.add(&picker);
        let new = gtk::Button::with_label("New profile...");
        new.set_valign(gtk::Align::Center);
        picker_group.set_header_suffix(Some(&new));
        column.append(&picker_group);

        let profile = state
            .policies
            .iter()
            .find(|p| p.name == wanted)
            .cloned()
            .expect("selected policy exists");
        let editor = Rc::new(RefCell::new(profile.clone()));
        let rules = group("Capabilities", "");
        for capability in Capability::ALL {
            let rule = profile
                .rules
                .get(capability)
                .cloned()
                .unwrap_or(CapabilityRule {
                    mode: RuleMode::Ask,
                    approvable: true,
                });
            let row = combo_row(
                capability_label(*capability),
                &MODES.map(rule_mode_label),
                MODES.iter().position(|m| *m == rule.mode).unwrap_or(1) as u32,
            );
            let approvable = gtk::Switch::new();
            approvable.set_valign(gtk::Align::Center);
            approvable.set_active(rule.approvable && rule.mode != RuleMode::Block);
            approvable.set_sensitive(rule.mode != RuleMode::Block);
            approvable.set_tooltip_text(Some(
                "Approvable: an approval or an agent override may loosen this rule",
            ));
            let tag = dim_label("Approvable");
            tag.add_css_class("caption");
            tag.set_valign(gtk::Align::Center);
            row.add_suffix(&tag);
            row.add_suffix(&approvable);
            let apply = {
                let (editor, row, approvable) = (editor.clone(), row.clone(), approvable.clone());
                let capability = *capability;
                Rc::new(move || {
                    let mode = MODES[row.selected() as usize % 3];
                    if mode == RuleMode::Block {
                        approvable.set_active(false);
                    }
                    approvable.set_sensitive(mode != RuleMode::Block);
                    set_policy_rule(
                        &mut editor.borrow_mut(),
                        capability,
                        mode,
                        approvable.is_active(),
                    );
                })
            };
            let a1 = apply.clone();
            row.connect_selected_notify(move |_| a1());
            approvable.connect_active_notify(move |_| apply());
            rules.add(&row);
        }
        column.append(&rules);

        let lists = group("Lists", "One entry per line.");
        let mk = |title: &str, values: &[String]| {
            let row = adw::EntryRow::new();
            row.set_title(title);
            row.set_text(&values.join(", "));
            lists.add(&row);
            row
        };
        let allowlist = mk(
            "Network allowlist (comma separated)",
            &profile.network_allowlist,
        );
        let protected = mk("Protected branches", &profile.protected_branches);
        let prod = mk("Production AWS profiles", &profile.prod_aws_profiles);
        let bindings = mk("Credential bindings granted", &profile.credential_bindings);
        // Exact MCP tool names, or a server prefix ending in *.
        let mcp = mk(
            "MCP tools allowed (names, or a prefix ending in *)",
            &profile.mcp_allowlist,
        );
        column.append(&lists);

        let bar = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        bar.set_halign(gtk::Align::End);
        let status = dim_label("");
        status.set_valign(gtk::Align::Center);
        let delete = gtk::Button::with_label("Delete profile...");
        delete.add_css_class("destructive-action");
        let save = gtk::Button::with_label("Save profile");
        save.add_css_class("suggested-action");
        bar.append(&status);
        bar.append(&delete);
        bar.append(&save);
        column.append(&bar);

        let this = Rc::downgrade(self);
        picker.connect_selected_notify(move |p| {
            if let (Some(v), Some(name)) = (this.upgrade(), selected_string(p)) {
                *v.selected_policy.borrow_mut() = Some(name);
                v.rebuild();
            }
        });
        let (ctx, status2) = (self.ctx.clone(), status.clone());
        let editor2 = editor.clone();
        save.connect_clicked(move |button| {
            let mut profile = editor2.borrow().clone();
            let split = |entry: &adw::EntryRow| -> Vec<String> {
                entry
                    .text()
                    .split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect()
            };
            profile.network_allowlist = split(&allowlist);
            profile.protected_branches = split(&protected);
            profile.prod_aws_profiles = split(&prod);
            profile.credential_bindings = split(&bindings);
            profile.mcp_allowlist = split(&mcp);
            button.set_sensitive(false);
            let (button, status) = (button.clone(), status2.clone());
            ctx.call_admin::<PolicyProfile>(
                method::POLICIES_SAVE,
                json!({"profile": profile}),
                move |r| {
                    button.set_sensitive(true);
                    match r {
                        Ok(_) => status.set_text("Saved"),
                        Err(e) => status.set_text(&e.user_message()),
                    }
                },
            );
        });
        let (ctx, root, name) = (self.ctx.clone(), self.root.clone(), wanted.clone());
        let this = Rc::downgrade(self);
        delete.connect_clicked(move |_| {
            let dialog = adw::AlertDialog::new(
                Some("Delete this policy?"),
                Some(&format!(
                    "Agents already using {name} keep running, but no new agent can pick it."
                )),
            );
            dialog.add_responses(&[("cancel", "Cancel"), ("delete", "Delete")]);
            dialog.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
            dialog.set_close_response("cancel");
            let (ctx, name, this) = (ctx.clone(), name.clone(), this.clone());
            dialog.choose(&root, gtk::gio::Cancellable::NONE, move |response| {
                if response != "delete" {
                    return;
                }
                let ctx2 = ctx.clone();
                ctx.call_admin::<Value>(method::POLICIES_DELETE, json!({"name": name}), move |r| {
                    if let Some(v) = this.upgrade() {
                        *v.selected_policy.borrow_mut() = None;
                        ctx2.handle(r, |_| v.rebuild());
                    }
                });
            });
        });
        let (ctx, root, this, base) = (
            self.ctx.clone(),
            self.root.clone(),
            Rc::downgrade(self),
            profile.clone(),
        );
        new.connect_clicked(move |_| {
            let dialog = adw::AlertDialog::new(
                Some("New policy profile"),
                Some("The new profile starts as a copy of the one you are editing."),
            );
            dialog.add_responses(&[("cancel", "Cancel"), ("create", "Create")]);
            dialog.set_response_appearance("create", adw::ResponseAppearance::Suggested);
            dialog.set_close_response("cancel");
            let name = gtk::Entry::new();
            name.set_placeholder_text(Some("name-with-hyphens"));
            dialog.set_extra_child(Some(&name));
            let (ctx, this, base) = (ctx.clone(), this.clone(), base.clone());
            dialog.choose(&root, gtk::gio::Cancellable::NONE, move |response| {
                let new_name = name.text().trim().to_lowercase().replace(' ', "-");
                if response != "create" || new_name.is_empty() {
                    return;
                }
                let mut copy = base.clone();
                copy.name = new_name.clone();
                let ctx2 = ctx.clone();
                let this = this.clone();
                ctx.call_admin::<PolicyProfile>(
                    method::POLICIES_SAVE,
                    json!({"profile": copy}),
                    move |r| {
                        if let Some(v) = this.upgrade() {
                            ctx2.handle(r, |_| {
                                *v.selected_policy.borrow_mut() = Some(new_name);
                                v.rebuild();
                            });
                        }
                    },
                );
            });
        });
        column
    }

    fn credentials(self: &Rc<Self>, state: &AppState) -> gtk::Box {
        let column = self.page_column("Credentials");
        column.append(&admin_note(&self.ctx));
        let list = group(
            "Credential bindings",
            "A binding names where a credential lives. It never holds the secret itself. Policies grant bindings to agents.",
        );
        let add = gtk::Button::with_label("Add binding...");
        add.set_valign(gtk::Align::Center);
        let (ctx, root) = (self.ctx.clone(), self.root.clone());
        add.connect_clicked(move |_| binding_dialog(&ctx, &root, None));
        list.set_header_suffix(Some(&add));
        if state.credentials.is_empty() {
            let row = adw::ActionRow::new();
            row.set_title("No credential bindings");
            row.set_subtitle(
                "Agents run without credentials until a binding is added and granted by a policy.",
            );
            list.add(&row);
        }
        for binding in &state.credentials {
            let row = adw::ActionRow::new();
            row.set_title(&escape(&binding.name));
            row.set_subtitle(&escape(&format!(
                "{} - {} - {} s - {}",
                credential_kind_label(binding.kind),
                binding.reference,
                binding.ttl_seconds,
                if binding.visibility == CredentialVisibility::HelperOnly {
                    "helper only"
                } else {
                    "environment variable"
                }
            )));
            let edit = gtk::Button::with_label("Edit...");
            edit.set_valign(gtk::Align::Center);
            let (ctx, root, b) = (self.ctx.clone(), self.root.clone(), binding.clone());
            edit.connect_clicked(move |_| binding_dialog(&ctx, &root, Some(&b)));
            let remove = icon_button("user-trash-symbolic", "Delete this binding");
            let (ctx, name) = (self.ctx.clone(), binding.name.clone());
            remove.connect_clicked(move |_| {
                let ctx2 = ctx.clone();
                ctx.call_admin::<Value>(
                    method::CREDENTIALS_DELETE,
                    json!({"name": name}),
                    move |r| ctx2.handle(r, |_| ctx2.toast("Binding deleted")),
                );
            });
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
        column.append(&admin_note(&self.ctx));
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
                    ctx.call_admin::<Value>(
                        method::HOSTS_REMOVE,
                        json!({"name": name}),
                        move |r| ctx2.handle(r, |_| ctx2.toast("Host removed")),
                    );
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

fn policy_choices(state: &AppState) -> Vec<String> {
    let mut names = names(&state.policies, |p| p.name.clone());
    if names.is_empty() {
        names.push(state.settings.clone().unwrap_or_default().default_policy);
    }
    names
}

fn repo_dialog(ctx: &Rc<Ctx>, parent: &gtk::Box, existing: Option<&RepoConfig>) {
    let state = ctx.controller.snapshot();
    let policies = policy_choices(&state);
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
    let policy = combo_row("Default policy", &refs(&policies), 0);
    if let Some(r) = existing {
        select_by_string(&policy, &r.default_policy);
    }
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
    g.add(&policy);
    content.append(&g);
    let dialog = form_dialog("Repository", "Save", &content, 480, 460);
    let (dlg, error, ctx) = (dialog.dialog.clone(), dialog.error.clone(), ctx.clone());
    dialog.primary.connect_clicked(move |button| {
        let repo = RepoConfig {
            path: path.text().trim().to_string(),
            default_base_branch: base.text().trim().to_string(),
            default_agent: AGENTS[agent.selected() as usize % 2],
            default_policy: selected_string(&policy).unwrap_or_default(),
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

const KINDS: [CredentialKind; 6] = [
    CredentialKind::AwsRole,
    CredentialKind::OnePassword,
    CredentialKind::Keychain,
    CredentialKind::Kwallet,
    CredentialKind::SecretService,
    CredentialKind::Env,
];

fn binding_dialog(ctx: &Rc<Ctx>, parent: &gtk::Box, existing: Option<&CredentialBinding>) {
    let content = pref_page_box();
    let g = group(
        "",
        "A reference such as a role ARN or an op:// path. Never paste a secret here.",
    );
    let name = entry_row("Name", existing.map(|b| b.name.as_str()).unwrap_or(""));
    let kind_names = KINDS.map(credential_kind_label);
    let kind = combo_row(
        "Kind",
        &kind_names,
        existing
            .and_then(|b| KINDS.iter().position(|k| *k == b.kind))
            .unwrap_or(0) as u32,
    );
    let reference = entry_row(
        "Reference",
        existing.map(|b| b.reference.as_str()).unwrap_or(""),
    );
    let ttl = spin_row(
        "Lifetime",
        "Seconds",
        60.0,
        43_200.0,
        60.0,
        existing.map(|b| b.ttl_seconds as f64).unwrap_or(900.0),
    );
    let visibility = combo_row(
        "Visible to the agent as",
        &["Helper only", "Environment variable"],
        existing
            .map(|b| (b.visibility == CredentialVisibility::EnvVisible) as u32)
            .unwrap_or(0),
    );
    let env_var = entry_row(
        "Environment variable name",
        existing.and_then(|b| b.env_var.as_deref()).unwrap_or(""),
    );
    let source_profile = entry_row(
        "AWS source profile (AWS roles)",
        existing
            .and_then(|b| b.aws_source_profile.as_deref())
            .unwrap_or(""),
    );
    let region = entry_row(
        "AWS region (AWS roles)",
        existing.and_then(|b| b.aws_region.as_deref()).unwrap_or(""),
    );
    for row in [
        &name as &dyn AsRef<gtk::Widget>,
        &kind,
        &reference,
        &visibility,
        &env_var,
        &source_profile,
        &region,
    ] {
        g.add(row.as_ref());
    }
    g.add(&ttl);
    content.append(&g);
    let sync = {
        let (visibility, env_var) = (visibility.clone(), env_var.clone());
        move || env_var.set_visible(visibility.selected() == 1)
    };
    sync();
    visibility.connect_selected_notify(move |_| sync());
    let dialog = form_dialog("Credential binding", "Save", &content, 500, 640);
    let (dlg, error, ctx) = (dialog.dialog.clone(), dialog.error.clone(), ctx.clone());
    dialog.primary.connect_clicked(move |button| {
        let optional = |row: &adw::EntryRow| {
            let t = row.text().trim().to_string();
            (!t.is_empty()).then_some(t)
        };
        let binding = CredentialBinding {
            name: name.text().trim().to_string(),
            kind: KINDS[kind.selected() as usize % 6],
            reference: reference.text().trim().to_string(),
            ttl_seconds: ttl.value() as u32,
            visibility: if visibility.selected() == 1 {
                CredentialVisibility::EnvVisible
            } else {
                CredentialVisibility::HelperOnly
            },
            env_var: optional(&env_var),
            aws_source_profile: optional(&source_profile),
            aws_region: optional(&region),
        };
        if let Err(message) = validate_binding(&binding) {
            error.set_text(&message);
            error.set_visible(true);
            return;
        }
        button.set_sensitive(false);
        let (dlg, error, button) = (dlg.clone(), error.clone(), button.clone());
        ctx.call_admin::<CredentialBinding>(
            method::CREDENTIALS_SAVE,
            json!({"binding": binding}),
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
        ctx.call_admin::<Host>(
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
        ctx.call_admin::<Host>(method::HOSTS_ADD, params, move |r| {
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
