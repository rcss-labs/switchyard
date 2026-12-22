//! The agent page (design 12.1): one compact header row, an optional one-row banner, one row of tabs
//! with branch and source, then the live terminal filling the rest. The other tabs are read-only
//! views loaded from Core when opened.

use crate::ctx::{signature, Ctx, SettingsPage, Tab, UiCommand};
use crate::dialogs;
use crate::terminal::Terminals;
use crate::theme::state_css;
use crate::util::*;
use adw::prelude::*;
use app_core::api_types::{DiffResult, ExportResult, MarkdownResult};
use app_core::controller::RetryChoice;
use app_core::forms::override_choices;
use app_core::markdown::{classify_diff_line, diff_summary, to_pango, DiffLine};
use app_core::state::AppState;
use app_core::terminalhost::{banner_offers_continue, wording};
use app_core::viewmodel::*;
use serde_json::json;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;
use switchyard_proto::*;

struct MarkdownPane {
    root: gtk::ScrolledWindow,
    label: gtk::Label,
}

impl MarkdownPane {
    fn new() -> MarkdownPane {
        let label = gtk::Label::new(None);
        label.set_xalign(0.0);
        label.set_yalign(0.0);
        label.set_wrap(true);
        label.set_selectable(true);
        label.set_use_markup(true);
        label.connect_activate_link(|_, uri| {
            // Markdown comes from third parties: links open only after a click, and only web links.
            open_uri(uri);
            gtk::glib::Propagation::Stop
        });
        let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
        column.append(&label);
        MarkdownPane {
            root: scrolled(&clamped(&column, 900)),
            label,
        }
    }
    fn show(&self, markdown: Option<&str>, placeholder: &str) {
        match markdown.filter(|m| !m.trim().is_empty()) {
            Some(text) => self.label.set_markup(&to_pango(text)),
            None => self.label.set_markup(&format!(
                "<i>{}</i>",
                app_core::markdown::escape(placeholder)
            )),
        }
    }
}

type OverrideRows = Rc<RefCell<Vec<(Capability, RuleMode, Vec<RuleMode>, adw::ComboRow)>>>;

pub struct AgentView {
    pub root: gtk::Box,
    pub header: gtk::Box,
    /// Host and policy: on the Info tab too, so a narrow window may hide them here.
    pub detail_chips: gtk::Box,
    /// The ticket or agent number, which the tab row repeats. The window hides it when it is narrow.
    pub key: gtk::Label,
    pub actions: gtk::Box,
    ctx: Rc<Ctx>,
    terminals: Rc<Terminals>,
    banner: gtk::Box,
    /// One quiet line when other agents already work in this agent's folder. Nothing is blocked.
    folder_note: gtk::Label,
    stack: gtk::Stack,
    source: gtk::Box,
    brief: MarkdownPane,
    plan: MarkdownPane,
    plan_actions: gtk::Box,
    plan_actions_sig: RefCell<(String, bool)>,
    diff_summary: gtk::Label,
    diff_view: gtk::TextView,
    approvals: gtk::Box,
    rules: gtk::Box,
    info: gtk::Box,
    info_scroller: gtk::ScrolledWindow,
    current: RefCell<Option<String>>,
    generation: Cell<u64>,
    header_sig: Cell<u64>,
    banner_sig: Cell<u64>,
    approvals_sig: Cell<u64>,
    info_sig: Cell<u64>,
    data_sig: Cell<u64>,
    notes: RefCell<Vec<Note>>,
    /// None until Core answered; an error is shown as one, never as "None".
    seen_extensions: RefCell<Option<Result<Vec<Extension>, String>>>,
    restoring: Cell<bool>,
}

fn tab_page(content: &impl IsA<gtk::Widget>) -> gtk::Widget {
    content.clone().upcast()
}

impl AgentView {
    pub fn new(ctx: Rc<Ctx>, terminals: Rc<Terminals>) -> Rc<AgentView> {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let header = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        header.set_halign(gtk::Align::Fill);
        let actions = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let key = label("");
        key.add_css_class("sy-key");

        let banner = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        banner.add_css_class("sy-banner");
        banner.set_visible(false);
        let folder_note = dim_label("");
        folder_note.set_wrap(true);
        folder_note.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        folder_note.set_visible(false);
        folder_note.set_margin_start(12);
        folder_note.set_margin_end(12);
        folder_note.set_margin_top(4);
        folder_note.set_margin_bottom(4);
        root.append(&folder_note);
        root.append(&banner);

        let stack = gtk::Stack::new();
        stack.set_vexpand(true);
        let switcher = gtk::StackSwitcher::new();
        switcher.set_stack(Some(&stack));
        switcher.set_hexpand(false);
        switcher.set_halign(gtk::Align::Start);
        let tabs = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        tabs.add_css_class("sy-tabbar");
        // The tabs need 932 px side by side, which made the whole page and the window 1021 px wide: in a
        // narrower window the strip scrolls instead.
        let switcher_scroll = gtk::ScrolledWindow::new();
        switcher_scroll.set_child(Some(&switcher));
        switcher_scroll.set_policy(gtk::PolicyType::Automatic, gtk::PolicyType::Never);
        switcher_scroll.set_propagate_natural_width(true);
        switcher_scroll.set_propagate_natural_height(true);
        switcher_scroll.set_hexpand(true);
        switcher_scroll.set_halign(gtk::Align::Fill);
        tabs.append(&switcher_scroll);
        let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        spacer.set_hexpand(true);
        tabs.append(&spacer);
        let source = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        tabs.append(&source);
        root.append(&tabs);
        root.append(&gtk::Separator::new(gtk::Orientation::Horizontal));

        let brief = MarkdownPane::new();
        let plan = MarkdownPane::new();
        let plan_column = gtk::Box::new(gtk::Orientation::Vertical, 0);
        plan_column.append(&plan.root);
        let plan_actions = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        plan_actions.set_halign(gtk::Align::End);
        plan_actions.set_margin_top(6);
        plan_actions.set_margin_bottom(8);
        plan_actions.set_margin_end(12);
        plan_column.append(&plan_actions);

        let diff_view = gtk::TextView::new();
        diff_view.set_editable(false);
        diff_view.set_cursor_visible(false);
        diff_view.set_monospace(true);
        diff_view.set_left_margin(12);
        diff_view.set_top_margin(8);
        let buffer = diff_view.buffer();
        let table = buffer.tag_table();
        for (name, color) in [
            ("add", "#2ec27e"),
            ("remove", "#e5484d"),
            ("hunk", "#62a0ea"),
            ("header", "#9a9996"),
        ] {
            let tag = gtk::TextTag::builder().name(name).foreground(color).build();
            table.add(&tag);
        }
        let diff_summary = dim_label("");
        diff_summary.set_margin_start(12);
        diff_summary.set_margin_top(6);
        diff_summary.set_margin_bottom(4);
        let diff_column = gtk::Box::new(gtk::Orientation::Vertical, 0);
        diff_column.append(&diff_summary);
        diff_column.append(&scrolled(&diff_view));

        let approvals = gtk::Box::new(gtk::Orientation::Vertical, 12);
        let rules = gtk::Box::new(gtk::Orientation::Vertical, 12);
        let info = gtk::Box::new(gtk::Orientation::Vertical, 18);

        stack.add_titled(
            &terminals.root,
            Some(Tab::Terminal.name()),
            Tab::Terminal.label(),
        );
        stack.add_titled(
            &tab_page(&brief.root),
            Some(Tab::Brief.name()),
            Tab::Brief.label(),
        );
        stack.add_titled(&plan_column, Some(Tab::Plan.name()), Tab::Plan.label());
        stack.add_titled(&diff_column, Some(Tab::Diff.name()), Tab::Diff.label());
        stack.add_titled(
            &scrolled(&clamped(&approvals, 900)),
            Some(Tab::Approvals.name()),
            Tab::Approvals.label(),
        );
        stack.add_titled(
            &scrolled(&clamped(&rules, 900)),
            Some(Tab::Rules.name()),
            Tab::Rules.label(),
        );
        let info_scroller = scrolled(&clamped(&info, 760));
        stack.add_titled(&info_scroller, Some(Tab::Info.name()), Tab::Info.label());
        root.append(&stack);

        let view = Rc::new(AgentView {
            root,
            header,
            detail_chips: gtk::Box::new(gtk::Orientation::Horizontal, 8),
            key,
            actions,
            ctx,
            terminals,
            banner,
            folder_note,
            stack,
            source,
            brief,
            plan,
            plan_actions,
            plan_actions_sig: RefCell::new((String::new(), false)),
            diff_summary,
            diff_view,
            approvals,
            rules,
            info,
            info_scroller,
            current: RefCell::new(None),
            generation: Cell::new(0),
            header_sig: Cell::new(0),
            banner_sig: Cell::new(0),
            approvals_sig: Cell::new(0),
            info_sig: Cell::new(0),
            data_sig: Cell::new(0),
            notes: RefCell::new(vec![]),
            seen_extensions: RefCell::new(None),
            restoring: Cell::new(false),
        });
        let weak = Rc::downgrade(&view);
        let for_pane = weak.clone();
        view.terminals.set_on_pane_changed(move |id| {
            let Some(view) = for_pane.upgrade() else {
                return;
            };
            if view.current_id().as_deref() != Some(id) {
                return;
            }
            let state = view.ctx.controller.snapshot();
            if let Some(session) = view.session(&state) {
                view.refresh_banner(&state, &session);
            }
        });
        view.stack.connect_visible_child_name_notify(move |_| {
            if let Some(v) = weak.upgrade() {
                v.tab_changed();
            }
        });
        view
    }

    pub fn current_tab(&self) -> Tab {
        self.stack
            .visible_child_name()
            .and_then(|n| Tab::from_name(&n))
            .unwrap_or(Tab::Terminal)
    }

    pub fn current_id(&self) -> Option<String> {
        self.current.borrow().clone()
    }

    pub fn show_tab(&self, tab: Tab) {
        self.stack.set_visible_child_name(tab.name());
    }

    /// Called when the selection moves to `id`. Terminals stay alive; only the shown page changes.
    pub fn select(self: &Rc<Self>, id: &str, tab: Option<Tab>, state: &AppState) {
        let changed = self.current.borrow().as_deref() != Some(id);
        self.restoring.set(true);
        let tab = tab.or_else(|| self.ctx.view.borrow().tab_for(id).and_then(Tab::from_name));
        if changed {
            *self.current.borrow_mut() = Some(id.to_string());
            self.generation.set(self.generation.get() + 1);
            for sig in [
                &self.header_sig,
                &self.banner_sig,
                &self.approvals_sig,
                &self.info_sig,
                &self.data_sig,
            ] {
                sig.set(0);
            }
            self.notes.borrow_mut().clear();
            *self.seen_extensions.borrow_mut() = None;
            self.brief.show(None, "Loading the brief...");
            self.plan.show(None, "Loading the plan...");
            self.stack.set_visible_child_name(Tab::Terminal.name());
        }
        if let Some(tab) = tab {
            self.show_tab(tab);
        }
        self.refresh(state);
        self.restoring.set(false);
        if changed {
            self.tab_changed();
        }
    }

    fn session(&self, state: &AppState) -> Option<Session> {
        let id = self.current.borrow().clone()?;
        state.agents.get(&id).cloned()
    }

    pub fn refresh(self: &Rc<Self>, state: &AppState) {
        let Some(session) = self.session(state) else {
            return;
        };
        let live: Vec<&String> = state.agents.keys().collect();
        self.terminals.prune(&live);
        self.refresh_header(state, &session);
        self.refresh_folder_note(&session);
        self.refresh_banner(state, &session);
        self.refresh_tab_row(state, &session);
        self.refresh_approvals(state, &session);
        self.refresh_plan_actions_if_changed(&session);

        let pending = state.pending_for(&session.id).count();
        if let Some(page) = self.stack.page(&self.approvals_widget()).into() {
            let page: gtk::StackPage = page;
            page.set_title(&if pending > 0 {
                format!("Approvals ({pending})")
            } else {
                "Approvals".into()
            });
            page.set_needs_attention(pending > 0);
        }
        // Reload the read-only tabs when the agent moved to another state: the plan appears, the diff grows.
        let data_sig = signature(&(
            session.state,
            session.waiting_reason,
            &session.pr_url,
            &session.overrides,
        ));
        let usage_sig = signature(&(
            &session.usage,
            state.usage.as_ref().map(|u| &u.unpriced_models),
            &state.policies,
            &state.credentials,
        ));
        if data_sig != self.data_sig.get() {
            let first = self.data_sig.get() == 0;
            self.data_sig.set(data_sig);
            if !first {
                self.load_tab(self.current_tab());
            }
        }
        if usage_sig != self.info_sig.get() {
            self.info_sig.set(usage_sig);
            self.rebuild_info(state, &session);
        }
        if self.current_tab() == Tab::Terminal {
            self.terminals.show(&session, false);
        }
    }

    fn approvals_widget(&self) -> gtk::Widget {
        self.stack
            .child_by_name(Tab::Approvals.name())
            .expect("approvals tab exists")
    }

    fn tab_changed(self: &Rc<Self>) {
        let tab = self.current_tab();
        if !self.restoring.get() {
            if let Some(id) = self.current_id() {
                self.ctx
                    .view
                    .borrow_mut()
                    .tabs
                    .insert(id, tab.name().to_string());
                self.ctx.save_view();
            }
        }
        let state = self.ctx.controller.snapshot();
        if tab == Tab::Terminal {
            if let Some(session) = self.session(&state) {
                self.terminals.show(&session, true);
            }
        }
        // Whether the banner offers Continue depends on the tab.
        if let Some(session) = self.session(&state) {
            self.refresh_banner(&state, &session);
        }
        self.load_tab(tab);
    }

    // ----- header -----

    fn refresh_header(self: &Rc<Self>, state: &AppState, session: &Session) {
        let folder_exists =
            !session.path.is_empty() && std::path::Path::new(&session.path).is_dir();
        let removable = can_remove(state, session);
        let sig = signature(&(session, agent_key(session, state), folder_exists, removable));
        if sig == self.header_sig.get() {
            return;
        }
        self.header_sig.set(sig);
        clear_box(&self.header);
        self.key.set_label(&agent_key(session, state));
        self.header.append(&self.key);
        let title = label(&session.name);
        title.add_css_class("sy-title");
        title.set_ellipsize(gtk::pango::EllipsizeMode::End);
        title.set_max_width_chars(30);
        self.header.append(&title);
        clear_box(&self.detail_chips);
        self.detail_chips
            .append(&chip(agent_kind_label(session.agent), "agent"));
        self.detail_chips.append(&chip(&session.host, ""));
        self.detail_chips.append(&chip(&session.policy, ""));
        self.header.append(&self.detail_chips);
        let state_text = match (session.state, session.waiting_reason) {
            (SessionState::WaitingOnMe, Some(r)) => waiting_reason_label(r).to_string(),
            (s, _) => state_label(s).to_string(),
        };
        let state_chip = chip(&state_text, state_css(session.state));
        state_chip.set_ellipsize(gtk::pango::EllipsizeMode::End);
        state_chip.set_tooltip_text(Some(&state_text));
        self.header.append(&state_chip);

        clear_box(&self.actions);
        let opener = FolderOpener::detect();
        let folder = std::path::PathBuf::from(&session.path);
        let button = folder_button(session, folder_exists, opener.tool());
        let open_folder = gtk::Button::with_label(button.label);
        open_folder.set_sensitive(button.enabled);
        open_folder.set_tooltip_text(Some(button.reason.as_deref().unwrap_or(&session.path)));
        let root = self.root.clone();
        open_folder.connect_clicked(move |_| {
            let window = root.root().and_then(|r| r.downcast::<gtk::Window>().ok());
            opener.open(&folder, window.as_ref());
        });
        open_folder.set_can_shrink(true);
        self.actions.append(&open_folder);
        let finished = matches!(session.state, SessionState::Done);
        if session.workspace_kind == WorkspaceKind::Scratch && !finished {
            let graduate = gtk::Button::with_label("Graduate to repo...");
            let (ctx, s, root) = (self.ctx.clone(), session.clone(), self.root.clone());
            graduate.connect_clicked(move |_| dialogs::graduate(&ctx, &root, &s));
            let discard = gtk::Button::with_label("Finish & discard");
            discard.add_css_class("destructive-action");
            let (ctx, s, root) = (self.ctx.clone(), session.clone(), self.root.clone());
            discard.connect_clicked(move |_| dialogs::discard(&ctx, &root, &s));
            graduate.set_can_shrink(true);
            if let Some(reason) = app_core::otherhosts::not_yet(&session.host) {
                graduate.set_sensitive(false);
                graduate.set_tooltip_text(Some(&reason));
            }
            discard.set_can_shrink(true);
            self.actions.append(&graduate);
            self.actions.append(&discard);
        } else if !finished {
            let finish = gtk::Button::with_label("Finish...");
            let (ctx, s, root) = (self.ctx.clone(), session.clone(), self.root.clone());
            finish.connect_clicked(move |_| dialogs::finish(&ctx, &root, &s));
            self.actions.append(&finish);
        }
        if can_remove(state, session) {
            let remove = gtk::Button::with_label("Remove from list");
            remove.set_tooltip_text(Some(
                "Takes this agent off the list. Its files are not deleted.",
            ));
            remove.set_can_shrink(true);
            let (ctx, id) = (self.ctx.clone(), session.id.clone());
            remove.connect_clicked(move |_| ctx.command(UiCommand::RemoveAgents(vec![id.clone()])));
            self.actions.append(&remove);
        }
    }

    fn refresh_tab_row(self: &Rc<Self>, state: &AppState, session: &Session) {
        // The branch and workspace path live on the Info tab; this row keeps room for the ticket link.
        clear_box(&self.source);
        let source = source_label(session, state);
        let links = agent_links(session, state);
        let text = dim_label(&source);
        text.add_css_class("caption");
        text.set_ellipsize(gtk::pango::EllipsizeMode::End);
        text.set_tooltip_text(Some(&source));
        self.source.append(&text);
        for link in [&links.source, &links.pull_request].into_iter().flatten() {
            let button = gtk::Button::with_label(&link.label);
            button.add_css_class("flat");
            button.add_css_class("caption");
            button.set_tooltip_text(Some(&link.url));
            button.set_can_shrink(true);
            let url = link.url.clone();
            button.connect_clicked(move |_| open_uri(&url));
            self.source.append(&button);
        }
        if session.source_item_id.is_none() {
            let link = gtk::Button::with_label("Link to ticket...");
            link.add_css_class("flat");
            link.add_css_class("caption");
            let (ctx, s, root) = (self.ctx.clone(), session.clone(), self.root.clone());
            link.connect_clicked(move |_| dialogs::link_ticket(&ctx, &root, &s));
            self.source.append(&link);
        }
    }

    // ----- banner -----

    fn refresh_folder_note(&self, session: &Session) {
        let line = session_other_agents_line(&session.other_agents);
        self.folder_note.set_visible(line.is_some());
        self.folder_note.set_text(line.as_deref().unwrap_or(""));
    }

    fn refresh_banner(self: &Rc<Self>, state: &AppState, session: &Session) {
        let banner = banner_for(session, state);
        // The terminal page of an interrupted agent has Continue: the banner then only says what happened.
        let pane = (self.current_tab() == Tab::Terminal)
            .then(|| self.terminals.pane_view(&session.id))
            .flatten();
        let offers_continue = banner_offers_continue(pane.as_ref());
        let sig = signature(&(&banner, session.id.as_str(), offers_continue));
        if sig == self.banner_sig.get() {
            return;
        }
        self.banner_sig.set(sig);
        clear_box(&self.banner);
        for class in ["approval", "info", "error"] {
            self.banner.remove_css_class(class);
        }
        let Some(banner) = banner else {
            self.banner.set_visible(false);
            return;
        };
        self.banner.set_visible(true);
        // Text above its buttons when there are many: a narrow window wraps them instead of cutting them.
        self.banner.set_orientation(gtk::Orientation::Horizontal);
        let text = gtk::Label::new(None);
        text.set_xalign(0.0);
        text.set_hexpand(true);
        // The owner approves what they read, so the text wraps and is selectable instead of being cut.
        text.set_wrap(true);
        text.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        text.set_selectable(true);
        text.add_css_class("heading");
        let button = |label: &str| {
            let b = gtk::Button::with_label(label);
            b.set_valign(gtk::Align::Center);
            b
        };
        let ctx = self.ctx.clone();
        let id = session.id.clone();
        let this = Rc::downgrade(self);
        match banner {
            Banner::Approval {
                approval_id,
                label: what,
                detail,
                more,
                also,
                warning,
                folder,
            } => {
                self.banner.add_css_class("approval");
                self.banner.set_orientation(gtk::Orientation::Vertical);
                // The text and the buttons sit side by side while the row is wide enough and the buttons
                // go under the text when it is not; they never stretch to fill the row.
                let row = gtk::FlowBox::new();
                row.set_selection_mode(gtk::SelectionMode::None);
                row.set_homogeneous(false);
                row.set_column_spacing(12);
                row.set_row_spacing(6);
                row.set_max_children_per_line(2);
                let more_text = if more > 0 {
                    format!(" (+{more} more)")
                } else {
                    String::new()
                };
                // The whole text for the tooltip; the banner keeps to a few lines, the Approvals tab has it all.
                let mut full = detail.clone();
                if !also.is_empty() {
                    full.push_str("\nAllowing this also allows:");
                    for line in also_lines(&also) {
                        full.push_str(&format!("\n  {line}"));
                    }
                }
                let parts_text = if also.is_empty() {
                    String::new()
                } else {
                    format!(
                        " (+{} more {})",
                        also.len(),
                        if also.len() == 1 { "part" } else { "parts" }
                    )
                };
                text.set_text(&format!("Approval needed: {what}{more_text}{parts_text}"));
                text.set_wrap(false);
                text.set_selectable(false);
                text.set_ellipsize(gtk::pango::EllipsizeMode::End);
                text.set_hexpand(false);
                let body = gtk::Label::new(Some(&detail));
                body.set_xalign(0.0);
                body.set_ellipsize(gtk::pango::EllipsizeMode::End);
                body.set_max_width_chars(44);
                let words = gtk::Box::new(gtk::Orientation::Vertical, 2);
                words.set_hexpand(true);
                words.set_valign(gtk::Align::Center);
                words.set_tooltip_text(Some(&full));
                words.append(&text);
                words.append(&body);
                // One line of buttons that the row puts beside the text or under it, never stretched.
                let actions = gtk::Box::new(gtk::Orientation::Horizontal, 6);
                actions.set_halign(gtk::Align::End);
                actions.set_valign(gtk::Align::Center);
                for choice in approval_buttons(folder.as_deref()) {
                    let b = button(&choice.label);
                    // A long name from outside is cut in the middle of the row, never the buttons beside it.
                    if let Some(label) = b.child().and_downcast::<gtk::Label>() {
                        label.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
                        label.set_max_width_chars(44);
                    }
                    if choice.main {
                        b.add_css_class("suggested-action");
                    }
                    if let Some(tip) = choice.tip {
                        b.set_tooltip_text(Some(tip));
                    }
                    let (ctx, approval_id) = (ctx.clone(), approval_id.clone());
                    let (decision, open_folder) = (choice.decision, choice.open_folder);
                    b.connect_clicked(move |_| {
                        dialogs::decide_opening(&ctx, &approval_id, decision, None, open_folder)
                    });
                    actions.append(&b);
                }
                let deny = button("Deny...");
                let (ctx, root) = (ctx.clone(), self.root.clone());
                deny.connect_clicked(move |_| dialogs::deny(&ctx, &root, &approval_id));
                actions.append(&deny);
                row.append(&words);
                row.append(&actions);
                self.banner.append(&row);
                // What approving really opens is read in full, under the buttons it belongs to.
                if let Some(warning) = &warning {
                    let warn = gtk::Label::new(Some(&format!("Warning: {warning}")));
                    warn.set_xalign(0.0);
                    warn.set_wrap(true);
                    warn.set_wrap_mode(gtk::pango::WrapMode::WordChar);
                    self.banner.append(&warn);
                }
                // The folder in one line; every line of it is on the Approvals tab and in the tooltip.
                let folder_lines = approval_folder_lines(folder.as_deref());
                if !folder_lines.is_empty() {
                    let note = gtk::Label::new(Some(&folder_lines.join(" · ")));
                    note.set_xalign(0.0);
                    note.set_ellipsize(gtk::pango::EllipsizeMode::End);
                    note.set_tooltip_text(Some(&folder_lines.join("\n")));
                    self.banner.append(&note);
                }
            }
            Banner::PlanReady => {
                self.banner.add_css_class("info");
                text.set_text("Plan ready for review");
                self.banner.append(&text);
                let view = button("View plan");
                view.connect_clicked(move |_| {
                    if let Some(this) = this.upgrade() {
                        this.show_tab(Tab::Plan);
                    }
                });
                let changes = button("Request changes...");
                let (ctx2, root, id2) = (ctx.clone(), self.root.clone(), id.clone());
                changes.connect_clicked(move |_| dialogs::request_changes(&ctx2, &root, &id2));
                let approve = button("Approve plan");
                approve.add_css_class("suggested-action");
                approve.connect_clicked(move |_| approve_plan(&ctx, &id));
                self.banner.append(&view);
                self.banner.append(&changes);
                self.banner.append(&approve);
            }
            Banner::Credentials => {
                self.banner.add_css_class("error");
                text.set_text("Credentials unavailable: the agent is paused until credentials can be issued again");
                self.banner.append(&text);
                let retry = button("Retry");
                retry.connect_clicked(move |_| retry_agent(&ctx, &id));
                self.banner.append(&retry);
            }
            Banner::Question => {
                self.banner.add_css_class("info");
                text.set_text("The agent has a question. Answer it in the terminal.");
                self.banner.append(&text);
                let open = button("Open terminal");
                open.connect_clicked(move |_| {
                    if let Some(this) = this.upgrade() {
                        this.show_tab(Tab::Terminal);
                    }
                });
                self.banner.append(&open);
            }
            Banner::NeedsConsent {
                settings,
                unreviewable,
            } => {
                self.banner.add_css_class("error");
                text.set_text(&if unreviewable.is_empty() {
                    format!(
                        "This repository has {} project setting{} that run outside the policy. Choose before the agent starts.",
                        settings.len(),
                        if settings.len() == 1 { "" } else { "s" },
                    )
                } else {
                    format!(
                        "{} project file{} cannot be reviewed, so they cannot be trusted. Choose before the agent starts.",
                        unreviewable.len(),
                        if unreviewable.len() == 1 { "" } else { "s" },
                    )
                });
                self.banner.append(&text);
                let review = button("Review and choose...");
                let (ctx, session, root) = (ctx.clone(), session.clone(), self.root.clone());
                review.connect_clicked(move |_| dialogs::project_consent(&ctx, &root, &session));
                self.banner.append(&review);
            }
            Banner::Failed => {
                self.banner.add_css_class("error");
                let reason = session
                    .failure_reason
                    .clone()
                    .unwrap_or_else(|| "Check the terminal output.".into());
                text.set_text(&format!("This agent failed: {reason}"));
                text.set_tooltip_text(Some(&reason));
                self.banner.append(&text);
                let retry = button("Retry");
                let ctx_settings = ctx.clone();
                retry.connect_clicked(move |_| retry_agent(&ctx, &id));
                self.banner.append(&retry);
                if failure_needs_program_setting(&reason) {
                    let settings = button("Open Settings");
                    settings.connect_clicked(move |_| {
                        ctx_settings.command(UiCommand::OpenSettings(SettingsPage::Agents))
                    });
                    self.banner.append(&settings);
                }
            }
            Banner::Preparing => {
                self.banner.add_css_class("info");
                let spinner = gtk::Spinner::new();
                spinner.set_spinning(true);
                self.banner.append(&spinner);
                text.set_text("Preparing the workspace...");
                self.banner.append(&text);
            }
            Banner::Interrupted => {
                self.banner.add_css_class("info");
                text.set_text(wording::INTERRUPTED);
                self.banner.append(&text);
                if offers_continue {
                    let go_on = button(wording::CONTINUE);
                    go_on.add_css_class("suggested-action");
                    go_on.connect_clicked(move |_| continue_agent(&ctx, &id));
                    self.banner.append(&go_on);
                }
            }
            Banner::AskingInTerminal { agent } => {
                self.banner.add_css_class("info");
                text.set_text(&format!(
                    "{agent} is asking something. Answer it in the terminal."
                ));
                self.banner.append(&text);
                let open = button("Open terminal");
                open.connect_clicked(move |_| {
                    if let Some(this) = this.upgrade() {
                        this.show_tab(Tab::Terminal);
                    }
                });
                self.banner.append(&open);
            }
            Banner::Review { pr_url } => {
                self.banner.add_css_class("info");
                text.set_text("Draft pull request is open and waiting for review");
                self.banner.append(&text);
                let open = button("Open PR");
                open.connect_clicked(move |_| open_uri(&pr_url));
                self.banner.append(&open);
            }
        }
    }

    // ----- approvals tab -----

    fn refresh_approvals(self: &Rc<Self>, state: &AppState, session: &Session) {
        let mut list: Vec<&Approval> = state
            .approvals
            .iter()
            .filter(|a| a.session_id == session.id)
            .collect();
        list.sort_by(|a, b| b.requested_at.cmp(&a.requested_at));
        let sig = signature(&(&list, session.id.as_str()));
        if sig == self.approvals_sig.get() {
            return;
        }
        self.approvals_sig.set(sig);
        clear_box(&self.approvals);
        if list.is_empty() {
            let page = adw::StatusPage::new();
            page.set_icon_name(Some("emblem-ok-symbolic"));
            page.set_title("No approval requests");
            page.set_description(Some(
                "When this agent needs something its policy gates, it shows up here.",
            ));
            self.approvals.append(&page);
            return;
        }
        let rows = gtk::ListBox::new();
        rows.add_css_class("boxed-list");
        rows.set_selection_mode(gtk::SelectionMode::None);
        let now = chrono::Utc::now();
        for approval in list {
            let row = adw::ActionRow::new();
            row.set_title(&app_core::markdown::escape(capability_label(
                approval.capability,
            )));
            let mut subtitle = approval.detail.clone();
            for line in also_lines(&approval.also) {
                subtitle.push_str(&format!("\nAlso: {line}"));
            }
            if let Some(warning) = &approval.warning {
                subtitle.push_str(&format!("\nWarning: {warning}"));
            }
            for line in approval_folder_lines(approval.folder.as_ref()) {
                subtitle.push_str(&format!("\n{line}"));
            }
            row.set_subtitle(&app_core::markdown::escape(&subtitle));
            row.set_subtitle_lines(0);
            row.set_subtitle_selectable(true);
            let when = relative_time(approval.requested_at, now);
            let mut folder_buttons: Option<gtk::FlowBox> = None;
            match approval.decision {
                None => {
                    row.add_suffix(&chip(&format!("Waiting, {when}"), "state-waiting"));
                    // With a folder the buttons carry a long name, so they get their own wrapping line
                    // under the text; without one they stay beside it as before.
                    let below = approval.folder.is_some().then(|| {
                        let flow = gtk::FlowBox::new();
                        flow.set_selection_mode(gtk::SelectionMode::None);
                        flow.set_homogeneous(false);
                        flow.set_column_spacing(6);
                        flow.set_row_spacing(6);
                        flow.set_max_children_per_line(6);
                        flow.set_margin_start(12);
                        flow.set_margin_end(12);
                        flow.set_margin_bottom(12);
                        flow
                    });
                    let place = |b: &gtk::Button| match &below {
                        Some(flow) => flow.append(b),
                        None => row.add_suffix(b),
                    };
                    for choice in approval_tab_buttons(approval.folder.as_ref()) {
                        let b = gtk::Button::with_label(&choice.label);
                        b.set_valign(gtk::Align::Center);
                        if let Some(label) = b.child().and_downcast::<gtk::Label>() {
                            label.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
                            label.set_max_width_chars(40);
                        }
                        if choice.main {
                            b.add_css_class("suggested-action");
                        }
                        if let Some(tip) = choice.tip {
                            b.set_tooltip_text(Some(tip));
                        }
                        let (ctx, id) = (self.ctx.clone(), approval.id.clone());
                        let (decision, open_folder) = (choice.decision, choice.open_folder);
                        b.connect_clicked(move |_| {
                            dialogs::decide_opening(&ctx, &id, decision, None, open_folder)
                        });
                        place(&b);
                    }
                    let deny = gtk::Button::with_label("Deny...");
                    deny.set_valign(gtk::Align::Center);
                    let (ctx, id, root) =
                        (self.ctx.clone(), approval.id.clone(), self.root.clone());
                    deny.connect_clicked(move |_| dialogs::deny(&ctx, &root, &id));
                    place(&deny);
                    folder_buttons = below;
                }
                Some(decision) => {
                    let from = approval
                        .answered_from
                        .map(|f| format!(" {}", answered_from_label(f)))
                        .unwrap_or_default();
                    row.add_suffix(&dim_label(&format!(
                        "{}{from}, {when}",
                        decision_label(decision)
                    )));
                    if let Some(note) = &approval.note {
                        row.set_tooltip_text(Some(note));
                    }
                }
            }
            rows.append(&row);
            if let Some(flow) = folder_buttons {
                let line = gtk::ListBoxRow::new();
                line.set_activatable(false);
                line.set_selectable(false);
                line.set_child(Some(&flow));
                rows.append(&line);
            }
        }
        self.approvals.append(&rows);
    }

    // ----- tabs that load from Core -----

    fn load_tab(self: &Rc<Self>, tab: Tab) {
        let Some(id) = self.current_id() else { return };
        let generation = self.generation.get();
        let this = Rc::downgrade(self);
        let still_current = move |this: &Weak<AgentView>| -> Option<Rc<AgentView>> {
            let v = this.upgrade()?;
            (v.generation.get() == generation).then_some(v)
        };
        match tab {
            Tab::Brief => self.ctx.call::<MarkdownResult>(
                method::SESSIONS_BRIEF,
                json!({"id": id}),
                move |r| {
                    if let Some(v) = still_current(&this) {
                        match r {
                            Ok(m) => v.brief.show(
                                m.markdown.as_deref(),
                                "No brief yet. It is written when the workspace is ready.",
                            ),
                            Err(e) => v.brief.show(None, &e.user_message()),
                        }
                    }
                },
            ),
            Tab::Plan => self.ctx.call::<MarkdownResult>(
                method::SESSIONS_PLAN,
                json!({"id": id}),
                move |r| {
                    if let Some(v) = still_current(&this) {
                        match r {
                            Ok(m) => v.plan.show(
                                m.markdown.as_deref(),
                                "The agent has not written a plan yet.",
                            ),
                            Err(e) => v.plan.show(None, &e.user_message()),
                        }
                        v.refresh_plan_actions();
                    }
                },
            ),
            Tab::Diff => {
                self.ctx
                    .call::<DiffResult>(method::SESSIONS_DIFF, json!({"id": id}), move |r| {
                        if let Some(v) = still_current(&this) {
                            match r {
                                Ok(d) => v.show_diff(&d),
                                Err(e) => {
                                    v.diff_summary.set_text(&e.user_message());
                                    set_text(&v.diff_view, "");
                                }
                            }
                        }
                    })
            }
            Tab::Rules => self.ctx.call::<Vec<RuleFile>>(
                method::SESSIONS_RULES,
                json!({"id": id}),
                move |r| {
                    if let Some(v) = still_current(&this) {
                        let agent = v.session(&v.ctx.controller.snapshot()).map(|s| s.agent);
                        v.show_rules(r, agent);
                    }
                },
            ),
            Tab::Info => {
                let (this2, id2) = (this.clone(), id.clone());
                let session = self.session(&self.ctx.controller.snapshot());
                // Core reads the skills of this computer only, so a remote agent is not asked about.
                if session.is_none_or(|s| s.host == LOCAL_HOST) {
                    self.ctx.call::<Vec<Extension>>(
                        method::EXTENSIONS_LIST,
                        json!({"session_id": id2}),
                        move |r| {
                            if let Some(v) = still_current(&this2) {
                                *v.seen_extensions.borrow_mut() =
                                    Some(r.map_err(|e| e.user_message()));
                                v.info_sig.set(0);
                                v.refresh(&v.ctx.controller.snapshot());
                            }
                        },
                    );
                }
                self.ctx.call::<Vec<Note>>(
                    method::NOTES_LIST,
                    json!({"session_id": id}),
                    move |r| {
                        if let Some(v) = still_current(&this) {
                            if let Ok(notes) = r {
                                *v.notes.borrow_mut() = notes;
                            }
                            v.info_sig.set(0);
                            v.refresh(&v.ctx.controller.snapshot());
                        }
                    },
                )
            }
            Tab::Terminal | Tab::Approvals => {}
        }
    }

    /// Keeps the plan's buttons in step with the agent's state without rebuilding them on every event.
    fn refresh_plan_actions_if_changed(self: &Rc<Self>, session: &Session) {
        let open = app_core::viewmodel::plan_approval_open(session);
        let sig = (session.id.clone(), open);
        if *self.plan_actions_sig.borrow() != sig {
            *self.plan_actions_sig.borrow_mut() = sig;
            self.refresh_plan_actions();
        }
    }

    fn refresh_plan_actions(self: &Rc<Self>) {
        clear_box(&self.plan_actions);
        let state = self.ctx.controller.snapshot();
        let Some(session) = self.session(&state) else {
            return;
        };
        if !app_core::viewmodel::plan_approval_open(&session) {
            return;
        }
        let changes = gtk::Button::with_label("Request changes...");
        let (ctx, id, root) = (self.ctx.clone(), session.id.clone(), self.root.clone());
        changes.connect_clicked(move |_| dialogs::request_changes(&ctx, &root, &id));
        let approve = gtk::Button::with_label("Approve plan");
        approve.add_css_class("suggested-action");
        let (ctx, id) = (self.ctx.clone(), session.id.clone());
        approve.connect_clicked(move |_| approve_plan(&ctx, &id));
        self.plan_actions.append(&changes);
        self.plan_actions.append(&approve);
    }

    fn show_diff(&self, diff: &DiffResult) {
        let buffer = self.diff_view.buffer();
        buffer.set_text("");
        if diff.patch.trim().is_empty() {
            self.diff_summary
                .set_text(&format!("No changes against {}.", diff.base));
            return;
        }
        self.diff_summary.set_text(&format!(
            "Against {}: {}",
            app_core::markdown::short_base(&diff.base),
            diff_summary(&diff.patch)
        ));
        for line in diff.patch.lines() {
            let tag = match classify_diff_line(line) {
                DiffLine::Added => Some("add"),
                DiffLine::Removed => Some("remove"),
                DiffLine::Hunk => Some("hunk"),
                DiffLine::Header => Some("header"),
                DiffLine::Context => None,
            };
            let mut end = buffer.end_iter();
            match tag {
                Some(tag) => {
                    buffer.insert_with_tags_by_name(&mut end, &format!("{line}\n"), &[tag])
                }
                None => buffer.insert(&mut end, &format!("{line}\n")),
            }
        }
    }

    fn show_rules(&self, result: app_core::RpcResult<Vec<RuleFile>>, agent: Option<AgentKind>) {
        clear_box(&self.rules);
        let files = match result {
            Ok(files) => files,
            Err(e) => {
                let page = adw::StatusPage::new();
                page.set_icon_name(Some("dialog-warning-symbolic"));
                page.set_title("Could not load the rules");
                page.set_description(Some(&gtk::glib::markup_escape_text(&e.user_message())));
                self.rules.append(&page);
                return;
            }
        };
        if files.is_empty() {
            let page = adw::StatusPage::new();
            page.set_icon_name(Some("text-x-generic-symbolic"));
            page.set_title("No rule files found");
            page.set_description(Some("CLAUDE.md and AGENTS.md files from the global, repository and folder levels show up here."));
            self.rules.append(&page);
            return;
        }
        let intro = dim_label("Global, then repository, then folder. The file this agent's CLI reads comes first; the other tool's file is shown alongside so drift is easy to see. Switchyard shows these files; it does not enforce them.");
        intro.set_wrap(true);
        self.rules.append(&intro);
        for scope in [RuleScope::Global, RuleScope::Repo, RuleScope::Folder] {
            let mut in_scope: Vec<&RuleFile> = files.iter().filter(|f| f.scope == scope).collect();
            if in_scope.is_empty() {
                continue;
            }
            in_scope.sort_by_key(|f| Some(f.agent) != agent);
            let group = group(rule_scope_label(scope), "");
            for file in in_scope {
                let row = adw::ExpanderRow::new();
                row.set_title(&app_core::markdown::escape(&file.path));
                let reads = if Some(file.agent) == agent {
                    "read by this agent"
                } else {
                    "read by the other tool"
                };
                row.set_subtitle(&format!("{} - {reads}", agent_kind_label(file.agent)));
                let text = gtk::Label::new(None);
                text.set_markup(&format!(
                    "<tt>{}</tt>",
                    app_core::markdown::escape(&file.content)
                ));
                text.set_xalign(0.0);
                text.set_wrap(true);
                text.set_selectable(true);
                text.set_margin_start(12);
                text.set_margin_end(12);
                text.set_margin_top(8);
                text.set_margin_bottom(8);
                let holder = adw::ActionRow::new();
                holder.set_child(Some(&text));
                row.add_row(&holder);
                group.add(&row);
            }
            self.rules.append(&group);
        }
    }

    // ----- info tab -----

    /// For screenshots: shows the end of the Info tab.
    pub fn scroll_info_to_end(&self) {
        let adjustment = self.info_scroller.vadjustment();
        adjustment.set_value(adjustment.upper() - adjustment.page_size());
    }

    fn rebuild_info(self: &Rc<Self>, state: &AppState, session: &Session) {
        clear_box(&self.info);
        let facts = group("Agent", "");
        let fact = |title: &str, value: &str| {
            let row = adw::ActionRow::new();
            row.set_title(title);
            row.set_subtitle(&app_core::markdown::escape(value));
            row.set_subtitle_selectable(true);
            row.add_css_class("property");
            row
        };
        facts.add(&fact("Agent", agent_kind_label(session.agent)));
        facts.add(&fact("Host", &session.host));
        facts.add(&fact(
            "Workspace",
            &format!(
                "{} ({})",
                session.path,
                workspace_kind_label(session.workspace_kind)
            ),
        ));
        if let Some(branch) = &session.branch {
            let base = session.base_branch.clone().unwrap_or_default();
            facts.add(&fact(
                "Branch",
                &if base.is_empty() {
                    branch.clone()
                } else {
                    format!("{branch} from {base}")
                },
            ));
        }
        if let Some(to) = &session.graduated_to {
            facts.add(&fact("Graduated to", to));
        }
        for folder in &session.extra_folders {
            facts.add(&fact("Also allowed", folder));
        }
        facts.add(&fact("Source", &source_label(session, state)));
        facts.add(&fact("Policy", &session.policy));
        facts.add(&fact(
            "Started",
            &relative_time(session.created_at, chrono::Utc::now()),
        ));
        self.info.append(&facts);
        // Each note is hidden when there is nothing to say.
        let gaps_note = KnownGapsNote::new();
        gaps_note.set(&session.known_gaps);
        self.info.append(&gaps_note.root);
        if !session.outside_policy.is_empty() {
            let outside = group(
                "Runs outside the policy",
                "Project settings that run with your access, not inside the sandbox: hooks, MCP servers and other risky settings.",
            );
            for item in &session.outside_policy {
                let row = adw::ActionRow::new();
                row.set_title(&app_core::markdown::escape(item));
                row.set_title_lines(0);
                row.set_title_selectable(true);
                outside.add(&row);
            }
            self.info.append(&outside);
        }
        if session.uses_lfs {
            let note = dim_label(
                "This repository uses Git LFS. Large files are placeholders in this workspace.",
            );
            note.set_wrap(true);
            note.set_xalign(0.0);
            note.add_css_class("sy-secondary");
            self.info.append(&note);
        }

        self.info.append(&self.overrides_group(state, session));

        let profile = state.policies.iter().find(|p| p.name == session.policy);
        let creds = group(
            "Credentials in use",
            "Granted by the policy. Agents only ever hold what the policy binds.",
        );
        match profile.map(|p| &p.credential_bindings) {
            Some(names) if !names.is_empty() => {
                for name in names {
                    let row = adw::ActionRow::new();
                    row.set_title(&app_core::markdown::escape(name));
                    if let Some(binding) = state.credentials.iter().find(|c| &c.name == name) {
                        row.set_subtitle(&format!(
                            "{}, {} s, {}",
                            credential_kind_label(binding.kind),
                            binding.ttl_seconds,
                            if binding.visibility == CredentialVisibility::HelperOnly {
                                "helper only"
                            } else {
                                "visible as an environment variable"
                            }
                        ));
                    }
                    creds.add(&row);
                }
            }
            _ => {
                let row = adw::ActionRow::new();
                row.set_title("None");
                creds.add(&row);
            }
        }
        self.info.append(&creds);

        let usage = group("Tokens and cost", "");
        usage.add(&fact(
            "This agent",
            &format!(
                "{} in, {} out, {} cached - {}",
                format_tokens(session.usage.input_tokens),
                format_tokens(session.usage.output_tokens),
                format_tokens(session.usage.cache_read_tokens),
                agent_cost_label(&session.usage, &session.usage.unpriced_models)
            ),
        ));
        if let Some(summary) = &state.usage {
            usage.add(&fact(
                "All agents today",
                &format!(
                    "{} tokens - {}",
                    format_tokens(total_tokens(&summary.total)),
                    total_cost_label(&summary.total, &summary.unpriced_models)
                ),
            ));
        }
        self.info.append(&usage);

        let skills = group(
            "Skills and plugins this agent sees",
            "Changes apply to a running agent after it restarts.",
        );
        let manage = gtk::Button::with_label("Manage...");
        manage.set_valign(gtk::Align::Center);
        let ctx = self.ctx.clone();
        manage.connect_clicked(move |_| ctx.command(UiCommand::OpenExtensions));
        skills.set_header_suffix(Some(&manage));
        let seen = self.seen_extensions.borrow().clone();
        let line = match (app_core::otherhosts::not_yet(&session.host), &seen) {
            (Some(reason), _) => Some(reason),
            (None, None) => Some("Loading...".into()),
            (None, Some(Err(message))) => Some(format!("Could not load them: {message}")),
            (None, Some(Ok(list))) => list.is_empty().then(|| "None".into()),
        };
        if let Some(line) = line {
            let row = adw::ActionRow::new();
            row.set_use_markup(false);
            row.set_title(&line);
            row.add_css_class("dim-label");
            skills.add(&row);
        }
        let list = seen.and_then(Result::ok).unwrap_or_default();
        for e in list.iter().filter(|_| session.host == LOCAL_HOST) {
            let row = adw::ActionRow::new();
            row.set_title(&app_core::markdown::escape(&e.name));
            row.set_subtitle(&format!(
                "{} - {}",
                app_core::extensions::kind_label(e.kind),
                app_core::extensions::scope_label(e.scope)
            ));
            row.add_suffix(&dim_label(if e.enabled { "on" } else { "off" }));
            skills.add(&row);
        }
        self.info.append(&skills);

        let notes = group("Notes", "Plan, decisions and summary kept by Switchyard.");
        let saved = self.notes.borrow().clone();
        if saved.is_empty() {
            let row = adw::ActionRow::new();
            row.set_title("No notes yet");
            notes.add(&row);
        }
        for note in &saved {
            let row = adw::ActionRow::new();
            row.set_title(match note.kind {
                NoteKind::Plan => "Plan",
                NoteKind::Decision => "Decision",
                NoteKind::Summary => "Summary",
            });
            row.set_subtitle(&app_core::markdown::escape(
                note.body.lines().next().unwrap_or(""),
            ));
            if note.exported {
                row.add_suffix(&dim_label("exported"));
            }
            notes.add(&row);
        }
        let export = gtk::Button::with_label("Export to Obsidian");
        export.set_valign(gtk::Align::Center);
        let (ctx, id) = (self.ctx.clone(), session.id.clone());
        export.connect_clicked(move |_| {
            let ctx2 = ctx.clone();
            ctx.call::<ExportResult>(method::NOTES_EXPORT, json!({"session_id": id}), move |r| {
                ctx2.handle(r, |e| ctx2.toast(&format!("Exported to {}", e.path)))
            });
        });
        notes.set_header_suffix(Some(&export));
        self.info.append(&notes);
    }

    fn overrides_group(
        self: &Rc<Self>,
        state: &AppState,
        session: &Session,
    ) -> adw::PreferencesGroup {
        let group = group(
            "Overrides for this agent",
            "An override can only loosen what the policy marks as approvable. Everything else stays as the policy sets it.",
        );
        let Some(profile) = state.policies.iter().find(|p| p.name == session.policy) else {
            let row = adw::ActionRow::new();
            row.set_title("The policy of this agent is not loaded");
            group.add(&row);
            return group;
        };
        let rows: OverrideRows = Rc::default();
        let mut any = false;
        for (capability, rule) in &profile.rules {
            if !rule.approvable {
                continue;
            }
            any = true;
            let choices = override_choices(rule);
            let names: Vec<&str> = choices.iter().map(|m| rule_mode_label(*m)).collect();
            let current = session
                .overrides
                .get(capability)
                .copied()
                .unwrap_or(rule.mode);
            let selected = choices
                .iter()
                .position(|m| *m == current)
                .unwrap_or(choices.len() - 1) as u32;
            let row = combo_row(capability_label(*capability), &names, selected);
            row.set_subtitle(&format!("Policy default: {}", rule_mode_label(rule.mode)));
            rows.borrow_mut()
                .push((*capability, rule.mode, choices, row.clone()));
            group.add(&row);
        }
        if !any {
            let row = adw::ActionRow::new();
            row.set_title("This policy has no approvable rules");
            group.add(&row);
            return group;
        }
        let ctx = self.ctx.clone();
        let id = session.id.clone();
        let save = move |rows: &OverrideRows| {
            let mut overrides: BTreeMap<Capability, RuleMode> = BTreeMap::new();
            for (capability, default, choices, row) in rows.borrow().iter() {
                if let Some(mode) = choices.get(row.selected() as usize) {
                    if mode != default {
                        overrides.insert(*capability, *mode);
                    }
                }
            }
            let ctx2 = ctx.clone();
            ctx.call::<Session>(
                method::SESSIONS_SET_OVERRIDES,
                json!({"id": id, "overrides": overrides}),
                move |r| ctx2.handle(r, |_| ctx2.toast("Overrides saved")),
            );
        };
        let save = Rc::new(save);
        let loaded = Rc::new(Cell::new(false));
        for (_, _, _, row) in rows.borrow().iter() {
            let (rows, save, loaded) = (rows.clone(), save.clone(), loaded.clone());
            row.connect_selected_notify(move |_| {
                if loaded.get() {
                    save(&rows);
                }
            });
        }
        loaded.set(true);
        group
    }
}

use std::rc::Weak;

fn approve_plan(ctx: &Rc<Ctx>, id: &str) {
    let ctx2 = ctx.clone();
    ctx.call::<Session>(method::SESSIONS_APPROVE_PLAN, json!({"id": id}), move |r| {
        ctx2.handle(r, |_| ctx2.toast("Plan approved"))
    });
}

fn continue_agent(ctx: &Rc<Ctx>, id: &str) {
    let ctx2 = ctx.clone();
    let controller = ctx.controller.clone();
    let id_owned = id.to_string();
    crate::ctx::on_main(
        move |done| controller.continue_agent(&id_owned, done),
        move |r| ctx2.handle(r, |_| ctx2.toast("Continuing")),
    );
}

fn retry_agent(ctx: &Rc<Ctx>, id: &str) {
    let ctx2 = ctx.clone();
    let controller = ctx.controller.clone();
    let id_owned = id.to_string();
    crate::ctx::on_main(
        move |done| controller.retry_agent(&id_owned, RetryChoice::Plain, done),
        move |r| ctx2.handle(r, |_| ctx2.toast("Retrying")),
    );
}

#[allow(dead_code)]
fn open_tab_command(id: &str, tab: Tab) -> UiCommand {
    UiCommand::OpenAgent(id.to_string(), Some(tab))
}
