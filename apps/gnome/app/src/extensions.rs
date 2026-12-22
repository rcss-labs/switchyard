//! Skills & Plugins (design 12.6): one list for Claude Code and Codex, a detail view, and the
//! changes Core makes through each CLI's own plugin commands. Every change goes through the admin
//! unlock, and anything that runs code outside the sandbox is called out before it is confirmed.

use crate::ctx::{signature, Ctx};
use crate::files::FilesView;
use crate::util::*;
use adw::prelude::*;
use app_core::extensions::*;
use app_core::markdown::{escape, to_pango};
use app_core::state::{AppState, Area};
use app_core::viewmodel::agent_kind_label;
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use switchyard_proto::*;

const CLI_CHOICES: [Option<AgentKind>; 3] = [None, Some(AgentKind::Claude), Some(AgentKind::Codex)];
const KIND_CHOICES: [Option<ExtensionKind>; 3] = [
    None,
    Some(ExtensionKind::Plugin),
    Some(ExtensionKind::Skill),
];
const SCOPE_CHOICES: [Option<ExtensionScope>; 6] = [
    None,
    Some(ExtensionScope::User),
    Some(ExtensionScope::Project),
    Some(ExtensionScope::Local),
    Some(ExtensionScope::Plugin),
    Some(ExtensionScope::Builtin),
];

type Reload = Rc<RefCell<Option<Rc<dyn Fn()>>>>;

pub struct ExtensionsView {
    pub root: gtk::Box,
    /// "Skills & Plugins | Global files": shown in the header bar while this screen is open.
    pub tabs: gtk::Box,
    tab_buttons: Vec<gtk::ToggleButton>,
    pages: gtk::Stack,
    warnings: gtk::Box,
    warnings_label: gtk::Label,
    /// Said only when there is another host.
    this_computer: gtk::Label,
    pub files: Rc<FilesView>,
    switching: Cell<bool>,
    ctx: Rc<Ctx>,
    list_holder: gtk::Box,
    detail_holder: gtk::Box,
    filter: RefCell<ExtensionFilter>,
    selected: RefCell<Option<String>>,
    list_signature: Cell<u64>,
    detail_signature: Cell<u64>,
    generation: Cell<u64>,
    left: gtk::Box,
    stack: gtk::Stack,
    empty: adw::StatusPage,
}

fn filter_from_view(ctx: &Ctx) -> ExtensionFilter {
    let v = ctx.view.borrow();
    ExtensionFilter {
        agent: CLI_CHOICES
            .iter()
            .flatten()
            .copied()
            .find(|a| Some(format!("{a:?}").to_lowercase()) == v.extension_agent),
        kind: KIND_CHOICES
            .iter()
            .flatten()
            .copied()
            .find(|k| Some(format!("{k:?}").to_lowercase()) == v.extension_kind),
        scope: SCOPE_CHOICES
            .iter()
            .flatten()
            .copied()
            .find(|s| Some(format!("{s:?}").to_lowercase()) == v.extension_scope),
        text: v.extension_text.clone(),
    }
}

fn index_of<T: PartialEq + Copy>(choices: &[Option<T>], value: Option<T>) -> u32 {
    choices.iter().position(|c| *c == value).unwrap_or(0) as u32
}

impl ExtensionsView {
    pub fn new(ctx: Rc<Ctx>) -> Rc<ExtensionsView> {
        let plugins = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        let filter = filter_from_view(&ctx);

        let left = gtk::Box::new(gtk::Orientation::Vertical, 6);
        left.set_width_request(400);
        left.set_margin_top(8);
        left.set_margin_start(8);
        left.set_margin_end(8);
        let search = gtk::SearchEntry::new();
        search.set_placeholder_text(Some("Search skills and plugins"));
        search.set_text(&filter.text);
        left.append(&search);
        let dropdowns = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let cli = gtk::DropDown::from_strings(&["All CLIs", "Claude Code", "Codex"]);
        cli.set_selected(index_of(&CLI_CHOICES, filter.agent));
        let kind = gtk::DropDown::from_strings(&["All kinds", "Plugins", "Skills"]);
        kind.set_selected(index_of(&KIND_CHOICES, filter.kind));
        let scope = gtk::DropDown::from_strings(&[
            "Any scope",
            "User",
            "Project",
            "Local",
            "From a plugin",
            "Built in",
        ]);
        scope.set_selected(index_of(&SCOPE_CHOICES, filter.scope));
        for d in [&cli, &kind, &scope] {
            d.set_hexpand(true);
            dropdowns.append(d);
        }
        left.append(&dropdowns);
        let actions = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let install = gtk::Button::with_label("Install...");
        install.add_css_class("suggested-action");
        let marketplaces = gtk::Button::with_label("Marketplaces...");
        actions.append(&install);
        actions.append(&marketplaces);
        left.append(&actions);
        let list_holder = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let list_scroller = scrolled(&list_holder);
        list_scroller.set_margin_bottom(8);
        left.append(&list_scroller);
        plugins.append(&left);
        plugins.append(&gtk::Separator::new(gtk::Orientation::Vertical));

        let detail_holder = gtk::Box::new(gtk::Orientation::Vertical, 12);
        let stack = gtk::Stack::new();
        stack.set_hexpand(true);
        stack.add_named(&scrolled(&clamped(&detail_holder, 760)), Some("detail"));
        let empty = adw::StatusPage::new();
        stack.add_named(&empty, Some("empty"));
        plugins.append(&stack);

        // What Core could not read when it listed plugins, in its own words, above both tabs.
        let warnings = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        warnings.add_css_class("sy-banner");
        warnings.add_css_class("approval");
        warnings.set_visible(false);
        warnings.append(&gtk::Image::from_icon_name("dialog-warning-symbolic"));
        let warnings_label = label("");
        warnings_label.set_wrap(true);
        warnings_label.set_hexpand(true);
        warnings_label.set_selectable(true);
        warnings.append(&warnings_label);

        let files = FilesView::new(ctx.clone());
        let pages = gtk::Stack::new();
        pages.set_vexpand(true);
        pages.add_named(&plugins, Some("plugins"));
        pages.add_named(&files.root, Some("files"));
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.append(&warnings);
        let this_computer = dim_label("");
        this_computer.add_css_class("caption");
        this_computer.set_wrap(true);
        this_computer.set_margin_top(6);
        this_computer.set_margin_bottom(6);
        this_computer.set_margin_start(12);
        root.append(&this_computer);
        root.append(&pages);

        let tabs = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        tabs.add_css_class("linked");
        let mut tab_buttons: Vec<gtk::ToggleButton> = vec![];
        for text in ["Skills & Plugins", "Global files"] {
            let button = gtk::ToggleButton::with_label(text);
            if let Some(first) = tab_buttons.first() {
                button.set_group(Some(first));
            }
            button.set_active(tab_buttons.is_empty());
            tabs.append(&button);
            tab_buttons.push(button);
        }

        let view = Rc::new(ExtensionsView {
            root,
            tabs,
            tab_buttons,
            pages,
            warnings,
            warnings_label,
            this_computer,
            files,
            switching: Cell::new(false),
            ctx,
            list_holder,
            detail_holder,
            filter: RefCell::new(filter),
            selected: RefCell::new(None),
            list_signature: Cell::new(0),
            detail_signature: Cell::new(0),
            generation: Cell::new(0),
            left: left.clone(),
            stack,
            empty,
        });

        let changed = |view: &Rc<ExtensionsView>| {
            let filter = view.filter.borrow().clone();
            {
                let mut v = view.ctx.view.borrow_mut();
                v.extension_agent = filter.agent.map(|a| format!("{a:?}").to_lowercase());
                v.extension_kind = filter.kind.map(|k| format!("{k:?}").to_lowercase());
                v.extension_scope = filter.scope.map(|s| format!("{s:?}").to_lowercase());
                v.extension_text = filter.text.clone();
            }
            view.ctx.save_view();
            view.list_signature.set(0);
            view.refresh(&view.ctx.controller.snapshot());
        };
        let weak = Rc::downgrade(&view);
        search.connect_search_changed(move |s| {
            if let Some(v) = weak.upgrade() {
                v.filter.borrow_mut().text = s.text().to_string();
                changed(&v);
            }
        });
        let weak = Rc::downgrade(&view);
        cli.connect_selected_notify(move |d| {
            if let Some(v) = weak.upgrade() {
                v.filter.borrow_mut().agent = CLI_CHOICES[d.selected() as usize % 3];
                changed(&v);
            }
        });
        let weak = Rc::downgrade(&view);
        kind.connect_selected_notify(move |d| {
            if let Some(v) = weak.upgrade() {
                v.filter.borrow_mut().kind = KIND_CHOICES[d.selected() as usize % 3];
                changed(&v);
            }
        });
        let weak = Rc::downgrade(&view);
        scope.connect_selected_notify(move |d| {
            if let Some(v) = weak.upgrade() {
                v.filter.borrow_mut().scope = SCOPE_CHOICES[d.selected() as usize % 6];
                changed(&v);
            }
        });
        for (index, button) in view.tab_buttons.iter().enumerate() {
            let weak = Rc::downgrade(&view);
            button.connect_toggled(move |b| {
                if let Some(v) = weak.upgrade() {
                    if b.is_active() && !v.switching.get() {
                        v.switch_tab(index);
                    }
                }
            });
        }
        let ctx = view.ctx.clone();
        let root = view.root.clone();
        install.connect_clicked(move |_| install_dialog(&ctx, &root));
        let ctx = view.ctx.clone();
        let root = view.root.clone();
        marketplaces.connect_clicked(move |_| marketplace_dialog(&ctx, &root));
        view
    }

    /// The two tabs. Leaving "Global files" with unsaved edits asks first, and a "no" keeps the tab.
    fn switch_tab(self: &Rc<Self>, index: usize) {
        let (view, target) = (self.clone(), if index == 0 { "plugins" } else { "files" });
        if index == 0 && self.files.has_unsaved_edits() {
            self.set_buttons(1);
        }
        self.files.confirm_leave(move || {
            view.set_buttons(index);
            view.pages.set_visible_child_name(target);
            view.refresh(&view.ctx.controller.snapshot());
        });
    }

    fn set_buttons(&self, index: usize) {
        self.switching.set(true);
        self.tab_buttons[index].set_active(true);
        self.switching.set(false);
    }

    pub fn show_files(self: &Rc<Self>) {
        self.set_buttons(1);
        self.pages.set_visible_child_name("files");
    }

    pub fn refresh(self: &Rc<Self>, state: &AppState) {
        let warnings = state.extension_warnings.join(" ");
        self.warnings_label.set_text(&warnings);
        self.warnings.set_visible(!warnings.is_empty());
        let note = app_core::otherhosts::only_this_computer(&state.hosts);
        self.this_computer.set_visible(note.is_some());
        self.this_computer.set_text(note.unwrap_or_default());
        self.files.refresh(state);
        let filter = self.filter.borrow().clone();
        let selected = self.selected.borrow().clone();
        let load_error = state.load_errors.get(&Area::Extensions).cloned();
        let sig = signature(&(
            &state.extensions,
            &filter,
            &selected,
            state.extensions_unsupported,
            &load_error,
        ));
        if sig != self.list_signature.get() {
            self.list_signature.set(sig);
            self.rebuild_list(state, &filter);
        }
        self.left.set_visible(!state.extensions_unsupported);
        if state.extensions_unsupported {
            self.show_empty("application-x-addon-symbolic", "Skills and plugins are not available", "This version of Switchyard Core cannot manage skills and plugins yet. Update Core to use this page.");
            return;
        }
        if let Some(error) = load_error {
            self.show_empty(
                "dialog-warning-symbolic",
                "Could not load skills and plugins",
                &error,
            );
            return;
        }
        match selected.and_then(|id| state.extensions.iter().find(|e| e.id == id)) {
            None => self.show_empty(
                "application-x-addon-symbolic",
                if state.extensions.is_empty() { "No skills or plugins yet" } else { "Choose a skill or plugin" },
                if state.extensions.is_empty() {
                    "Install a plugin from a marketplace, or add a skill to a CLI's skills folder. They show up here."
                } else {
                    "Its description, files and settings appear here."
                },
            ),
            Some(ext) => {
                let dsig = signature(ext);
                if dsig != self.detail_signature.get() {
                    self.detail_signature.set(dsig);
                    self.load_detail(ext.clone());
                }
                self.stack.set_visible_child_name("detail");
            }
        }
    }

    fn show_empty(&self, icon: &str, title: &str, description: &str) {
        self.empty.set_icon_name(Some(icon));
        self.empty.set_title(title);
        self.empty
            .set_description(Some(&gtk::glib::markup_escape_text(description)));
        self.stack.set_visible_child_name("empty");
    }

    fn rebuild_list(self: &Rc<Self>, state: &AppState, filter: &ExtensionFilter) {
        clear_box(&self.list_holder);
        let items = filter_extensions(&state.extensions, filter);
        if items.is_empty() {
            let text = if state.extensions.is_empty() {
                "Nothing installed yet"
            } else {
                "Nothing matches these filters"
            };
            let l = dim_label(text);
            l.set_margin_top(12);
            l.set_margin_start(6);
            self.list_holder.append(&l);
            return;
        }
        let list = gtk::ListBox::new();
        list.add_css_class("boxed-list");
        list.set_selection_mode(gtk::SelectionMode::Single);
        let ids: Vec<String> = items.iter().map(|e| e.id.clone()).collect();
        let selected = self.selected.borrow().clone();
        for ext in &items {
            let row = adw::ActionRow::new();
            row.set_title(&escape(&ext.name));
            row.set_subtitle(&escape(&format!(
                "{} - {} - {}{}",
                kind_label(ext.kind),
                agent_kind_label(ext.agent),
                scope_label(ext.scope),
                ext.version
                    .as_ref()
                    .map(|v| format!(" - {v}"))
                    .unwrap_or_default()
            )));
            if !ext.enabled {
                row.add_suffix(&chip("Off", ""));
            }
            if !ext.runs_code.is_empty() {
                let warn = gtk::Image::from_icon_name("dialog-warning-symbolic");
                warn.set_tooltip_text(Some(&format!(
                    "Runs {} outside the sandbox",
                    runs_code_phrase(&ext.runs_code)
                )));
                row.add_suffix(&warn);
            }
            list.append(&row);
            if selected.as_deref() == Some(ext.id.as_str()) {
                list.select_row(Some(&row));
            }
        }
        let weak = Rc::downgrade(self);
        list.connect_row_activated(move |_, row| {
            if let Some(v) = weak.upgrade() {
                if let Some(id) = ids.get(row.index() as usize) {
                    v.select(id);
                }
            }
        });
        self.list_holder.append(&list);
    }

    pub fn select(self: &Rc<Self>, id: &str) {
        *self.selected.borrow_mut() = Some(id.to_string());
        self.detail_signature.set(0);
        self.list_signature.set(0);
        self.refresh(&self.ctx.controller.snapshot());
    }

    fn load_detail(self: &Rc<Self>, ext: Extension) {
        self.generation.set(self.generation.get() + 1);
        let generation = self.generation.get();
        // Show what is known right away; the markdown and files arrive with the detail call.
        self.show_detail(&ext, None);
        let weak = Rc::downgrade(self);
        self.ctx.call::<ExtensionDetail>(
            method::EXTENSIONS_GET,
            json!({"id": ext.id}),
            move |result| {
                let Some(v) = weak.upgrade() else { return };
                if v.generation.get() != generation {
                    return;
                }
                match result {
                    Ok(detail) => v.show_detail(&detail.extension.clone(), Some(&detail)),
                    Err(e) => v.ctx.report(&e),
                }
            },
        );
    }

    fn show_detail(self: &Rc<Self>, ext: &Extension, detail: Option<&ExtensionDetail>) {
        let state = self.ctx.controller.snapshot();
        clear_box(&self.detail_holder);
        let heading = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let title = label(&ext.name);
        title.add_css_class("title-2");
        title.set_hexpand(true);
        heading.append(&title);
        heading.append(&chip(kind_label(ext.kind), ""));
        heading.append(&chip(agent_kind_label(ext.agent), "agent"));
        self.detail_holder.append(&heading);
        let description = label(&ext.description);
        description.set_wrap(true);
        self.detail_holder.append(&description);

        if !ext.runs_code.is_empty() {
            let warn = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            warn.add_css_class("sy-banner");
            warn.add_css_class("approval");
            warn.append(&gtk::Image::from_icon_name("dialog-warning-symbolic"));
            let text = label(&format!(
                "Runs {} outside the agent's sandbox, with your access to this computer.",
                runs_code_phrase(&ext.runs_code)
            ));
            text.set_wrap(true);
            warn.append(&text);
            self.detail_holder.append(&warn);
        }

        let controls = group("", "");
        let switch = adw::SwitchRow::new();
        switch.set_title("Enabled");
        switch.set_active(ext.enabled);
        switch.set_sensitive(ext.can_toggle);
        if let Some(reason) = toggle_blocked_reason(ext) {
            switch.set_subtitle(reason);
        }
        let guard = Rc::new(Cell::new(false));
        let (view, ext_for_switch, guard2) = (self.clone(), ext.clone(), guard.clone());
        switch.connect_active_notify(move |row| {
            if guard2.get() || row.is_active() == ext_for_switch.enabled {
                return;
            }
            view.toggle(&ext_for_switch, row);
        });
        controls.add(&switch);
        self.detail_holder.append(&controls);

        let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        if ext.kind == ExtensionKind::Plugin {
            let update = gtk::Button::with_label("Update");
            let (view, e) = (self.clone(), ext.clone());
            update.connect_clicked(move |_| view.update(&e));
            buttons.append(&update);
        }
        let remove = gtk::Button::with_label("Remove...");
        remove.add_css_class("destructive-action");
        remove.set_sensitive(ext.can_remove);
        if let Some(reason) = remove_blocked_reason(ext) {
            remove.set_tooltip_text(Some(reason));
        }
        let (view, e) = (self.clone(), ext.clone());
        remove.connect_clicked(move |_| view.remove(&e));
        buttons.append(&remove);
        self.detail_holder.append(&buttons);

        let facts = group("Details", "");
        let fact = |title: &str, value: &str| {
            let row = adw::ActionRow::new();
            row.set_title(title);
            row.set_subtitle(&escape(value));
            row.set_subtitle_selectable(true);
            row.add_css_class("property");
            row
        };
        facts.add(&fact("Scope", scope_label(ext.scope)));
        if let Some(v) = &ext.version {
            facts.add(&fact("Version", v));
        }
        if let Some(s) = &ext.source {
            facts.add(&fact("Source", s));
        }
        facts.add(&fact("Path", &ext.path));
        if let Some(parent) = parent_name(ext, &state.extensions) {
            facts.add(&fact("Part of plugin", parent));
        }
        self.detail_holder.append(&facts);

        if let Some(detail) = detail {
            if !detail.skills.is_empty() {
                let skills = group("Skills in this plugin", "");
                for s in &detail.skills {
                    let row = adw::ActionRow::new();
                    row.set_title(&escape(&s.name));
                    row.set_subtitle(&escape(&s.description));
                    row.set_activatable(true);
                    let (view, id) = (self.clone(), s.id.clone());
                    row.connect_activated(move |_| view.select(&id));
                    skills.add(&row);
                }
                self.detail_holder.append(&skills);
            }
            if !detail.files.is_empty() {
                let files = adw::ExpanderRow::new();
                files.set_title(&format!("Files ({})", detail.files.len()));
                for f in &detail.files {
                    let row = adw::ActionRow::new();
                    row.set_title(&escape(f));
                    files.add_row(&row);
                }
                let g = group("", "");
                g.add(&files);
                self.detail_holder.append(&g);
            }
            if !detail.markdown.trim().is_empty() {
                let doc = gtk::Label::new(None);
                doc.set_use_markup(true);
                doc.set_markup(&to_pango(&detail.markdown));
                doc.set_xalign(0.0);
                doc.set_wrap(true);
                doc.set_selectable(true);
                // Third-party text: links open only on a click, and only http and https.
                doc.connect_activate_link(|_, uri| {
                    open_uri(uri);
                    gtk::glib::Propagation::Stop
                });
                let g = group("Documentation", "");
                let frame = gtk::Box::new(gtk::Orientation::Vertical, 0);
                frame.append(&doc);
                g.add(&frame);
                self.detail_holder.append(&g);
            }
        } else {
            self.detail_holder.append(&dim_label("Loading details..."));
        }
    }

    fn changed_toast(&self, what: &str) {
        self.ctx.toast(&format!("{what}. {RESTART_NOTE}"));
    }

    fn confirm(
        &self,
        heading: &str,
        warning: Option<String>,
        action: &str,
        destructive: bool,
        run: impl FnOnce() + 'static,
    ) {
        let body = warning.unwrap_or_else(|| RESTART_NOTE.to_string());
        let dialog = adw::AlertDialog::new(Some(heading), Some(&body));
        dialog.add_responses(&[("cancel", "Cancel"), ("confirm", action)]);
        dialog.set_response_appearance(
            "confirm",
            if destructive {
                adw::ResponseAppearance::Destructive
            } else {
                adw::ResponseAppearance::Suggested
            },
        );
        dialog.set_close_response("cancel");
        dialog.choose(&self.root, gtk::gio::Cancellable::NONE, move |response| {
            if response == "confirm" {
                run();
            }
        });
    }

    fn toggle(self: &Rc<Self>, ext: &Extension, row: &adw::SwitchRow) {
        let enable = row.is_active();
        let warning = if enable {
            confirmation_warning(ExtensionAction::Enable, &ext.runs_code)
        } else {
            None
        };
        let (view, id, name) = (self.clone(), ext.id.clone(), ext.name.clone());
        let revert = row.clone();
        let run = move || {
            let (view2, revert) = (view.clone(), revert.clone());
            let was = !enable;
            view.ctx.call_admin::<Extension>(
                method::EXTENSIONS_SET_ENABLED,
                json!({"id": id, "enabled": enable}),
                move |r| match r {
                    Ok(_) => view2.changed_toast(&format!(
                        "{name} turned {}",
                        if enable { "on" } else { "off" }
                    )),
                    Err(e) => {
                        revert.set_active(was);
                        view2.ctx.report(&e);
                    }
                },
            );
        };
        if warning.is_some() {
            // Put the switch back until the person confirms; the state update flips it for real.
            row.set_active(!enable);
            self.confirm(
                &format!("Turn on {}?", ext.name),
                warning,
                "Turn on",
                false,
                run,
            );
        } else {
            run();
        }
    }

    fn update(self: &Rc<Self>, ext: &Extension) {
        let (view, id, name) = (self.clone(), ext.id.clone(), ext.name.clone());
        self.confirm(
            &format!("Update {}?", ext.name),
            confirmation_warning(ExtensionAction::Update, &ext.runs_code),
            "Update",
            false,
            move || {
                let view2 = view.clone();
                view.ctx.call_admin::<Extension>(
                    method::EXTENSIONS_UPDATE,
                    json!({"id": id}),
                    move |r| {
                        view2
                            .ctx
                            .handle(r, |_| view2.changed_toast(&format!("{name} updated")))
                    },
                );
            },
        );
    }

    fn remove(self: &Rc<Self>, ext: &Extension) {
        let (view, id, name) = (self.clone(), ext.id.clone(), ext.name.clone());
        self.confirm(
            &format!("Remove {}?", ext.name),
            Some(format!(
                "{RESTART_NOTE} It is removed for the CLI itself, not only here."
            )),
            "Remove",
            true,
            move || {
                let view2 = view.clone();
                view.ctx.call_admin::<Value>(
                    method::EXTENSIONS_REMOVE,
                    json!({"id": id}),
                    move |r| {
                        view2.ctx.handle(r, |_| {
                            *view2.selected.borrow_mut() = None;
                            view2.changed_toast(&format!("{name} removed"));
                        })
                    },
                );
            },
        );
    }
}

pub fn install_dialog(ctx: &Rc<Ctx>, parent: &gtk::Box) {
    let content = gtk::Box::new(gtk::Orientation::Vertical, 8);
    let controls = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let cli = gtk::DropDown::from_strings(&["All CLIs", "Claude Code", "Codex"]);
    let query = gtk::SearchEntry::new();
    query.set_hexpand(true);
    query.set_placeholder_text(Some("Search the marketplaces"));
    controls.append(&cli);
    controls.append(&query);
    content.append(&controls);
    let results = gtk::Box::new(gtk::Orientation::Vertical, 0);
    content.append(&results);
    let dialog = form_dialog("Install a plugin", "Done", &content, 560, 560);
    dialog.cancel.set_visible(false);
    let dlg = dialog.dialog.clone();
    dialog.primary.connect_clicked(move |_| {
        dlg.close();
    });

    let load: Rc<dyn Fn()> = {
        let (ctx, cli, query, results, parent, dlg) = (
            ctx.clone(),
            cli.clone(),
            query.clone(),
            results.clone(),
            parent.clone(),
            dialog.dialog.clone(),
        );
        let this: Reload = Rc::default();
        let this2 = this.clone();
        let f: Rc<dyn Fn()> = Rc::new(move || {
            let agent = CLI_CHOICES[cli.selected() as usize % 3];
            let q = query.text().to_string();
            let (ctx, results, parent, dlg, again) = (
                ctx.clone(),
                results.clone(),
                parent.clone(),
                dlg.clone(),
                this2.clone(),
            );
            let params = json!({"agent": agent, "query": (!q.trim().is_empty()).then_some(q)});
            ctx.clone().call::<Vec<AvailablePlugin>>(method::EXTENSIONS_AVAILABLE, params, move |r| {
                clear_box(&results);
                let list = match r {
                    Ok(l) => l,
                    Err(e) => {
                        let msg = if e.is_method_not_found() { "This version of Core cannot list marketplace plugins.".to_string() } else { e.user_message() };
                        results.append(&dim_label(&msg));
                        return;
                    }
                };
                if list.is_empty() {
                    results.append(&dim_label("No plugins found. Add a marketplace first."));
                    return;
                }
                let rows = gtk::ListBox::new();
                rows.add_css_class("boxed-list");
                rows.set_selection_mode(gtk::SelectionMode::None);
                for p in list {
                    let row = adw::ActionRow::new();
                    row.set_title(&escape(&p.name));
                    let mut subtitle = format!("{} - {} - {}", agent_kind_label(p.agent), p.marketplace, p.description);
                    // The warning is shown before the click, not only in the confirmation.
                    if !p.installed {
                        if let Some(warning) = install_warning(p.runs_code.as_deref()) {
                            subtitle.push('\n');
                            subtitle.push_str(&warning);
                            let icon = gtk::Image::from_icon_name("dialog-warning-symbolic");
                            icon.set_tooltip_text(Some("Runs code outside the agent's sandbox"));
                            row.add_prefix(&icon);
                        }
                    }
                    row.set_subtitle(&escape(&subtitle));
                    row.set_subtitle_lines(0);
                    if p.installed {
                        row.add_suffix(&dim_label("Installed"));
                    } else {
                        let button = gtk::Button::with_label("Install");
                        button.set_valign(gtk::Align::Center);
                        let (ctx, parent, dlg, again, p) = (ctx.clone(), parent.clone(), dlg.clone(), again.clone(), p.clone());
                        button.connect_clicked(move |_| {
                            let dialog = adw::AlertDialog::new(
                                Some(&format!("Install {}?", p.name)),
                                install_warning(p.runs_code.as_deref()).as_deref(),
                            );
                            dialog.add_responses(&[("cancel", "Cancel"), ("confirm", "Install")]);
                            dialog.set_response_appearance("confirm", adw::ResponseAppearance::Suggested);
                            dialog.set_close_response("cancel");
                            let (ctx, p, again) = (ctx.clone(), p.clone(), again.clone());
                            let anchor = parent.clone();
                            let _ = &dlg;
                            dialog.choose(&anchor, gtk::gio::Cancellable::NONE, move |response| {
                                if response != "confirm" {
                                    return;
                                }
                                let ctx2 = ctx.clone();
                                let again = again.clone();
                                let name = p.name.clone();
                                ctx.call_admin::<Extension>(
                                    method::EXTENSIONS_INSTALL,
                                    json!({"agent": p.agent, "name": p.name, "marketplace": p.marketplace}),
                                    move |r| match r {
                                        Ok(_) => {
                                            ctx2.toast(&format!("{name} installed. {RESTART_NOTE}"));
                                            if let Some(f) = again.borrow().as_ref() {
                                                f();
                                            }
                                        }
                                        Err(e) => ctx2.report(&e),
                                    },
                                );
                            });
                        });
                        row.add_suffix(&button);
                    }
                    rows.append(&row);
                }
                results.append(&rows);
            });
        });
        *this.borrow_mut() = Some(f.clone());
        f
    };
    let l = load.clone();
    cli.connect_selected_notify(move |_| l());
    let l = load.clone();
    query.connect_search_changed(move |_| l());
    load();
    dialog.dialog.present(Some(parent));
}

fn marketplace_dialog(ctx: &Rc<Ctx>, parent: &gtk::Box) {
    let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
    let state = ctx.controller.snapshot();
    let list = group(
        "Marketplaces",
        "Where plugins come from. Each CLI keeps its own list.",
    );
    if state.marketplaces.is_empty() {
        let row = adw::ActionRow::new();
        row.set_title("No marketplaces configured");
        list.add(&row);
    }
    let dialog_slot: Rc<RefCell<Option<adw::Dialog>>> = Rc::default();
    for m in &state.marketplaces {
        let row = adw::ActionRow::new();
        row.set_title(&escape(&m.name));
        row.set_subtitle(&escape(&format!(
            "{} - {}",
            agent_kind_label(m.agent),
            m.source
        )));
        let remove = icon_button("user-trash-symbolic", "Remove this marketplace");
        let (ctx, m, slot) = (ctx.clone(), m.clone(), dialog_slot.clone());
        remove.connect_clicked(move |_| {
            let (ctx2, slot) = (ctx.clone(), slot.clone());
            ctx.call_admin::<Value>(
                method::MARKETPLACES_REMOVE,
                json!({"agent": m.agent, "name": m.name}),
                move |r| {
                    ctx2.handle(r, |_| {
                        if let Some(d) = slot.borrow().as_ref() {
                            d.close();
                        }
                        ctx2.toast("Marketplace removed");
                    })
                },
            );
        });
        row.add_suffix(&remove);
        list.add(&row);
    }
    content.append(&list);
    let add = group(
        "Add a marketplace",
        "A GitHub repository such as owner/name, or a git URL.",
    );
    let cli = combo_row("CLI", &["Claude Code", "Codex"], 0);
    let source = entry_row("Source", "");
    add.add(&cli);
    add.add(&source);
    content.append(&add);
    let dialog = form_dialog("Marketplaces", "Add marketplace", &content, 520, 560);
    *dialog_slot.borrow_mut() = Some(dialog.dialog.clone());
    let (ctx, dlg, error) = (ctx.clone(), dialog.dialog.clone(), dialog.error.clone());
    dialog.primary.connect_clicked(move |button| {
        let src = source.text().trim().to_string();
        if src.is_empty() || src.starts_with('-') || src.contains(char::is_whitespace) {
            error.set_text(
                "Enter a GitHub repository such as owner/name, or a git URL, without spaces.",
            );
            error.set_visible(true);
            return;
        }
        let agent = if cli.selected() == 1 {
            AgentKind::Codex
        } else {
            AgentKind::Claude
        };
        button.set_sensitive(false);
        let (ctx2, dlg, error, button) = (ctx.clone(), dlg.clone(), error.clone(), button.clone());
        ctx.call_admin::<Marketplace>(
            method::MARKETPLACES_ADD,
            json!({"agent": agent, "source": src}),
            move |r| {
                button.set_sensitive(true);
                match r {
                    Ok(m) => {
                        dlg.close();
                        ctx2.toast(&format!("Added {}", m.name));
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
