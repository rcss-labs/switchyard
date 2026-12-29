//! The agent page (design 12.1): one compact header row, an optional one-row banner, then the live
//! terminal filling the rest, with a strip of icons beside it. The strip opens read-only views,
//! loaded from Core when opened, in a panel over the terminal.

use crate::answering::Answering;
use crate::bundles_tab::BundlesTab;
use crate::ctx::{signature, Ctx, SettingsPage, UiCommand};
use crate::dialogs;
use crate::engine_tabs::{on_answer, EngineTabs};
use crate::environment_tab::EnvironmentTab;
use crate::files_tab::FilesTab;
use crate::limit_choice::{ChoiceView, Sender};
use crate::panel::PanelHost;
use crate::pull_panel::PullPane;
use crate::question::QuestionView;
use crate::servers_tab::ServersTab;
use crate::steps_view::StepsView;
use crate::switch_offers::SwitchOffers;
use crate::terminal::Terminals;
use crate::theme::state_css;
use crate::util::*;
use crate::watch::Watch;
use crate::workers_panel::WorkersPane;
use adw::prelude::*;
use app_core::agent_kinds::{self, kind_of, Kind, Rows};
use app_core::api_types::{DiffResult, ExportResult, MarkdownResult};
use app_core::markdown::{classify_diff_line, diff_summary, DiffLine};
use app_core::panel::Panel;
use app_core::pulls;
use app_core::state::AppState;
use app_core::terminalhost::{banner_offers_continue, wording};
use app_core::viewmodel::agent_title;
use app_core::viewmodel::*;
use serde_json::json;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use switchyard_proto::*;
use switchyard_proto::{
    CAPABILITY_ACCOUNT, CAPABILITY_BUNDLES, CAPABILITY_FILES_SEEN, CAPABILITY_SERVERS,
    CAPABILITY_TOOLBOX,
};

struct MarkdownPane {
    root: gtk::ScrolledWindow,
    column: gtk::Box,
}

impl MarkdownPane {
    fn new() -> MarkdownPane {
        let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
        MarkdownPane {
            root: scrolled(&clamped(&column, 760)),
            column,
        }
    }
    fn show(&self, markdown: Option<&str>, placeholder: &str) {
        clear_box(&self.column);
        match markdown.filter(|m| !m.trim().is_empty()) {
            Some(text) => self.column.append(&crate::markdown_view::view(text)),
            None => {
                let quiet = dim_label(placeholder);
                quiet.set_wrap(true);
                self.column.append(&quiet);
            }
        }
    }
}

pub struct AgentView {
    pub root: gtk::Box,
    pub header: gtk::Box,
    /// Agent and host: in the Info panel too, so a narrow window may hide them here.
    pub detail_chips: gtk::Box,
    /// The ticket or agent number, which the Info panel repeats. The window hides it when it is narrow.
    pub key: gtk::Label,
    pub actions: gtk::Box,
    ctx: Rc<Ctx>,
    terminals: Rc<Terminals>,
    banner: gtk::Box,
    /// One quiet line when other agents already work in this agent's folder. Nothing is blocked.
    folder_note: gtk::Label,
    /// What the kind does without asking, and who opened this agent when no app did.
    agent_notes: gtk::Label,
    copy_removed: crate::copies::RemovedBar,
    panels: Rc<PanelHost>,
    workers: Rc<WorkersPane>,
    files: Rc<FilesTab>,
    environment: Rc<EnvironmentTab>,
    servers: Rc<ServersTab>,
    bundles: Rc<BundlesTab>,
    marks: gtk::Button,
    pull: Rc<PullPane>,
    /// The address field of the Info panel, while it has one.
    pull_address: RefCell<Option<adw::EntryRow>>,
    question: Rc<QuestionView>,
    /// The tabs of the agent's engines and a paused conversation.
    engines: Rc<EngineTabs>,
    /// The line under the header, which the orange bar takes the place of.
    divider: gtk::Separator,
    brief: MarkdownPane,
    diff_summary: gtk::Label,
    diff_view: gtk::TextView,
    rules: gtk::Box,
    info: gtk::Box,
    /// Above the facts, and drawn apart from them.
    steps: Rc<StepsView>,
    info_scroller: gtk::ScrolledWindow,
    current: RefCell<Option<String>>,
    generation: Cell<u64>,
    header_sig: Cell<u64>,
    banner_sig: Cell<u64>,
    info_sig: Cell<u64>,
    data_sig: Cell<u64>,
    watch: Rc<Watch>,
    /// The switch at the limit line and the bar of a switch that waits.
    offers: Rc<SwitchOffers>,
    /// The choice at a limit of this agent, in the Info tab, and the agent it is for.
    choice: Rc<ChoiceView>,
    limit_id: Rc<RefCell<String>>,
    notes: RefCell<Vec<Note>>,
    /// None until Core answered; an error is shown as one, never as "None".
    seen_extensions: RefCell<Option<Result<Vec<Extension>, String>>>,
}

impl AgentView {
    pub fn new(ctx: Rc<Ctx>, answering: Rc<Answering>) -> Rc<AgentView> {
        let terminals = answering.terminals.clone();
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
        let agent_notes = dim_label("");
        agent_notes.set_widget_name("sy-agent-notes");
        agent_notes.set_wrap(true);
        agent_notes.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        agent_notes.set_visible(false);
        agent_notes.set_margin_start(12);
        agent_notes.set_margin_end(12);
        agent_notes.set_margin_top(4);
        agent_notes.set_margin_bottom(4);
        root.append(&agent_notes);
        let marks = crate::account_marks::line();
        root.append(&marks);
        let copy_removed = crate::copies::RemovedBar::new(ctx.clone());
        root.append(&copy_removed.root);
        root.append(&banner);
        let question = QuestionView::new(answering.clone());
        root.append(&question.bar);

        let watch_slot = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.append(&watch_slot);
        let divider = gtk::Separator::new(gtk::Orientation::Horizontal);
        root.append(&divider);
        let engines = EngineTabs::new(ctx.clone());
        root.append(&engines.bar);
        // Over the terminal, under the dropdown of a question.
        question.area.add_overlay(&engines.view);
        engines
            .view
            .insert_after(&question.area, Some(&terminals.root));

        let brief = MarkdownPane::new();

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
        // A long line scrolls instead of making the panel as wide as itself.
        let diff_scroller = scrolled(&diff_view);
        diff_scroller.set_hscrollbar_policy(gtk::PolicyType::Automatic);
        diff_column.append(&diff_scroller);

        let rules = gtk::Box::new(gtk::Orientation::Vertical, 12);
        let info = gtk::Box::new(gtk::Orientation::Vertical, 18);

        let steps = StepsView::new(ctx.clone());
        let column = gtk::Box::new(gtk::Orientation::Vertical, 18);
        column.append(&steps.root);
        column.append(&info);
        let info_scroller = scrolled(&clamped(&column, 760));
        let workers = WorkersPane::new(ctx.clone());
        let files = FilesTab::new(ctx.clone());
        let environment = EnvironmentTab::new(ctx.clone());
        let servers = ServersTab::new(ctx.clone());
        let bundles = BundlesTab::new(ctx.clone());
        let watch = Watch::new(ctx.clone(), answering.clone());
        let offers = SwitchOffers::new(ctx.clone(), engines.clone());
        watch.attach_offers(&offers.root);
        // The agent's own choice at a limit; the id is the agent shown.
        let limit_id = Rc::new(RefCell::new(String::new()));
        let sender: Sender = {
            let (ctx, id) = (ctx.clone(), limit_id.clone());
            Rc::new(move |value, done| {
                let id = id.borrow().clone();
                let (controller, report) = (ctx.controller.clone(), ctx.clone());
                on_answer(
                    move |sent| controller.set_on_limit(&id, Some(value), sent),
                    move |answer: app_core::RpcResult<Session>| match answer {
                        Ok(_) => done(true),
                        Err(e) => {
                            report.report(&e);
                            done(false)
                        }
                    },
                );
            })
        };
        let reset: Rc<dyn Fn()> = {
            let (ctx, id) = (ctx.clone(), limit_id.clone());
            Rc::new(move || {
                let id = id.borrow().clone();
                let (controller, report) = (ctx.controller.clone(), ctx.clone());
                on_answer(
                    move |sent| controller.set_on_limit(&id, None, sent),
                    move |answer: app_core::RpcResult<Session>| report.handle(answer, |_| {}),
                );
            })
        };
        let choice = ChoiceView::new(sender, Some(reset), "Priority");
        let pull = PullPane::new(ctx.clone(), answering);
        let panels = PanelHost::new(
            &question.area,
            &[
                (Panel::Brief, brief.root.clone().upcast()),
                (Panel::Diff, diff_column.upcast()),
                (Panel::Rules, scrolled(&clamped(&rules, 900)).upcast()),
                (Panel::Info, info_scroller.clone().upcast()),
                (Panel::Workers, workers.root.clone().upcast()),
                (Panel::PullRequest, pull.root.clone().upcast()),
                (Panel::Files, files.root.clone().upcast()),
                (Panel::Environment, environment.root.clone().upcast()),
                (Panel::Servers, servers.root.clone().upcast()),
                (Panel::Bundles, bundles.root.clone().upcast()),
            ],
        );
        root.append(&panels.root);

        watch_slot.append(&watch.root);
        for panel in [
            Panel::PullRequest,
            Panel::Files,
            Panel::Environment,
            Panel::Servers,
            Panel::Bundles,
        ] {
            panels.set_offered(panel, false);
        }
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
            agent_notes,
            copy_removed,
            panels,
            workers,
            files,
            environment,
            servers,
            bundles,
            marks,
            pull,
            watch,
            offers,
            choice,
            limit_id,
            pull_address: RefCell::default(),
            question,
            engines,
            divider,
            brief,
            diff_summary,
            diff_view,
            rules,
            info,
            steps,
            info_scroller,
            current: RefCell::new(None),
            generation: Cell::new(0),
            header_sig: Cell::new(0),
            banner_sig: Cell::new(0),
            info_sig: Cell::new(0),
            data_sig: Cell::new(0),
            notes: RefCell::new(vec![]),
            seen_extensions: RefCell::new(None),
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
                view.refresh_banner(&session);
                view.question.refresh();
            }
        });
        view.panels.set_on_changed(move |panel| {
            if let Some(v) = weak.upgrade() {
                v.panel_changed(panel);
            }
        });
        let weak = Rc::downgrade(&view);
        view.marks.connect_clicked(move |_| {
            if let Some(v) = weak.upgrade() {
                v.panels.set_open(Some(Panel::Environment));
            }
        });
        let weak = Rc::downgrade(&view);
        view.pull.set_on_close(move || {
            if let Some(v) = weak.upgrade() {
                v.panels.set_open(None);
            }
        });
        let workers = view.workers.clone();
        view.panels
            .set_on_escape(move |panel| panel == Panel::Workers && workers.escape());
        // The keyboard may be in the dropdown as in a panel; the two are never open together.
        let weak = Rc::downgrade(&view);
        view.question.set_on_opened(move || {
            let Some(view) = weak.upgrade() else { return };
            if view.question.is_open() {
                view.panels.set_open(None);
                view.engines.look(None);
            }
            view.cover();
        });
        let weak = Rc::downgrade(&view);
        view.engines.set_on_looked(move |by_itself| {
            if let Some(view) = weak.upgrade() {
                view.looked_at_engine(by_itself);
            }
        });
        let weak = Rc::downgrade(&view);
        view.question.set_on_show_terminal(move || {
            if let Some(view) = weak.upgrade() {
                view.engines.look(None);
            }
        });
        let (terminals, paused) = (view.terminals.clone(), view.engines.view.clone());
        view.panels.set_on_inset(move |inset| {
            terminals.set_inset(inset);
            paused.set_margin_end(inset);
        });
        view
    }

    #[cfg(test)]
    pub(crate) fn watch(&self) -> &Rc<Watch> {
        &self.watch
    }

    pub fn current_id(&self) -> Option<String> {
        self.current.borrow().clone()
    }

    /// Called when the selection moves to `id`, also to the agent already shown: it starts at its
    /// terminal, unless a panel is asked for. Terminals stay alive; only the shown page changes.
    pub fn select(self: &Rc<Self>, id: &str, panel: Option<Panel>, state: &AppState) {
        let changed = self.current.borrow().as_deref() != Some(id);
        if changed {
            *self.current.borrow_mut() = Some(id.to_string());
            self.generation.set(self.generation.get() + 1);
            for sig in [
                &self.header_sig,
                &self.banner_sig,
                &self.info_sig,
                &self.data_sig,
            ] {
                sig.set(0);
            }
            self.notes.borrow_mut().clear();
            *self.seen_extensions.borrow_mut() = None;
            self.brief.show(None, "Loading the brief...");
            self.diff_summary.set_text("");
            set_text(&self.diff_view, "");
            clear_box(&self.rules);
            self.workers.set_agent(id);
            self.files.set_agent(id);
            self.environment.set_agent(id);
            self.servers.set_agent(id);
            self.bundles.set_agent(id);
            self.question.set_agent(id);
            // Whatever was open belonged to the agent before.
            self.panels.set_open(None);
            self.pull.set_agent(id);
            self.watch.set_agent(id);
            self.pull_address.borrow_mut().take();
        }
        self.engines.restart();
        self.panels.set_open(panel);
        self.refresh(state);
        if panel.is_none() {
            if let Some(session) = self.session(state) {
                // A field that has the keyboard keeps it.
                self.terminals.show(&session, !self.watch.typing());
            }
        }
        // A field that was asked for keeps the keyboard over the terminal.
        self.watch.take_focus();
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
        self.refresh_agent_notes(&session);
        crate::account_marks::update(&self.marks, state, &session);
        self.refresh_insight(state);
        self.copy_removed.update(state, &session);
        self.watch.refresh(state);
        self.offers.refresh(state, &session);
        self.refresh_choice(state, &session);
        self.refresh_banner(&session);
        self.question.refresh();
        self.engines.refresh(state, &session);
        self.refresh_pull(state, &session);
        self.workers
            .set_finished(app_core::questions::finished_turn(&session));

        // Reload the open panel when the agent moved to another state: the diff grows.
        let data_sig = signature(&(session.state, session.waiting_reason, &session.pr_url));
        let usage_sig = signature(&(
            &session.usage,
            state.usage.as_ref().map(|u| &u.unpriced_models),
            &state.credentials,
            (&session.branch, &session.path),
            source_label(&session, state),
            agent_links(&session, state),
            (pulls::supported(state), pulls::offered(state, &session)),
        ));
        if data_sig != self.data_sig.get() {
            let first = self.data_sig.get() == 0;
            self.data_sig.set(data_sig);
            if let Some(panel) = self.panels.open().filter(|_| !first) {
                self.load_panel(panel);
            }
        }
        if usage_sig != self.info_sig.get() {
            self.info_sig.set(usage_sig);
            self.rebuild_info(state, &session);
        }
        self.steps.watch(Some(&session));
        self.terminals.show(&session, false);
    }

    /// The panels of the instruments, each only when Core has it.
    fn refresh_insight(&self, state: &AppState) {
        let toolbox = state.has(CAPABILITY_TOOLBOX) || state.has(CAPABILITY_ACCOUNT);
        for (panel, offered) in [
            (Panel::Files, state.has(CAPABILITY_FILES_SEEN)),
            (Panel::Environment, toolbox),
            (Panel::Servers, state.has(CAPABILITY_SERVERS)),
            (Panel::Bundles, state.has(CAPABILITY_BUNDLES)),
        ] {
            self.panels.set_offered(panel, offered);
            if !offered && self.panels.open() == Some(panel) {
                self.panels.set_open(None);
            }
        }
        self.files.refresh(state);
        self.environment.refresh(state);
        self.servers.refresh(state);
        self.bundles.refresh(state);
    }

    /// The strip has "Pull request" once one is known, marked while it waits for the owner.
    fn refresh_pull(&self, state: &AppState, session: &Session) {
        let offered = pulls::offered(state, session);
        let waits = pulls::waits(session, state.pulls.get(&session.id));
        self.panels.set_offered(Panel::PullRequest, offered);
        self.panels.set_marked(Panel::PullRequest, offered && waits);
        if self.panels.open() == Some(Panel::PullRequest) {
            if offered {
                self.pull.render();
            } else {
                self.panels.set_open(None);
            }
        }
    }

    /// Whether the pull request of this agent is what is being looked at.
    pub fn open_first_log(&self) {
        self.pull.open_first_log();
    }

    pub fn shows_pull_of(&self, id: &str) -> bool {
        self.panels.open() == Some(Panel::PullRequest)
            && self.current.borrow().as_deref() == Some(id)
    }

    fn panel_changed(self: &Rc<Self>, panel: Option<Panel>) {
        if panel.is_some() {
            self.question.close(false);
        }
        self.cover();
        self.pull.set_open(panel == Some(Panel::PullRequest));
        if panel == Some(Panel::PullRequest) {
            if let Some(id) = self.current.borrow().clone() {
                self.ctx.command(UiCommand::PullShown(id));
            }
        }
        match panel {
            Some(panel) => self.load_panel(panel),
            // However the panel was closed, typing goes to the agent again.
            None if self.question.is_open() => {}
            None if self.engines.looking() => {
                self.engines.view.grab_focus();
            }
            None => {
                if let Some(session) = self.session(&self.ctx.controller.snapshot()) {
                    self.terminals.show(&session, true);
                }
            }
        }
    }

    /// The keyboard may be in what lies over the terminal: the terminal does not take it from there.
    fn cover(&self) {
        self.terminals.set_covered(
            self.panels.open().is_some() || self.question.is_open() || self.engines.looking(),
        );
    }

    /// A paused engine takes no typing: the keyboard does not stay in the terminal under it.
    fn looked_at_engine(&self, by_itself: bool) {
        let looking = self.engines.looking();
        self.terminals.root.set_can_focus(!looking);
        self.cover();
        if self.panels.open().is_some() || self.question.is_open() {
            return;
        }
        if looking {
            self.engines.view.grab_focus();
        } else if let Some(session) = self.session(&self.ctx.controller.snapshot()) {
            // What happens by itself takes no keyboard from words that are being typed.
            let typing = by_itself
                && self
                    .root
                    .root()
                    .and_then(|window| window.focus())
                    .is_some_and(|f| f.is::<gtk::Text>() || f.is::<gtk::TextView>());
            self.terminals.show(&session, !typing);
        }
    }

    /// For screenshots: `ask`, the orange dropdown.
    pub fn open_question(&self) {
        self.question.open();
    }

    /// The same for the desktop's search, whose Return may still be held.
    pub fn open_question_from_search(&self) {
        self.question.open_from_search();
    }

    /// The menu of the other engines, from the agent's menu.
    pub fn open_engine_menu(&self) {
        self.engines.open_menu();
    }

    /// The agent's choice at a limit: its own, else the one of Settings.
    fn refresh_choice(&self, state: &AppState, session: &Session) {
        self.limit_id.replace(session.id.clone());
        let setting = state
            .settings
            .as_ref()
            .map(|settings| settings.on_limit.clone());
        let saved = session.on_limit.clone().or(setting).unwrap_or_default();
        self.choice
            .root
            .set_visible(state.has(CAPABILITY_ENGINE_SWITCH));
        self.choice.refresh(saved, session.on_limit.is_some());
    }

    /// For screenshots: the first answer of the open dropdown.
    pub fn answer_question(&self) {
        self.question.answer_first();
    }

    /// For screenshots: see `Watch::screen`.
    pub fn watch_screen(&self, what: &str) {
        self.watch.screen(what);
    }

    /// For screenshots: `filled`, `fit` or the id of a box of the Workers panel.
    /// Chooses the subagent in the panel, as soon as Core has told of it.
    pub fn show_worker(&self, worker: &str) {
        self.workers.want(worker);
    }

    pub fn workers_screen(&self, what: &str) {
        match what {
            "filled" => self.panels.toggle_fill(),
            what => self.workers.open_for_screen(what),
        }
    }

    #[cfg(test)]
    pub fn pull_pane(&self) -> Rc<PullPane> {
        self.pull.clone()
    }

    #[cfg(test)]
    pub fn workers_redraws(&self) -> u64 {
        self.workers.redraws()
    }

    #[cfg(test)]
    pub fn set_workers_interval(&self, interval: std::time::Duration) {
        self.workers.set_interval(interval)
    }

    // ----- header -----

    fn refresh_header(self: &Rc<Self>, state: &AppState, session: &Session) {
        let folder_exists =
            !session.path.is_empty() && std::path::Path::new(&session.path).is_dir();
        let removable = can_remove(state, session);
        let name = agent_title(session, state);
        let sig = signature(&(
            session,
            agent_key(session, state),
            &name,
            folder_exists,
            removable,
        ));
        if sig == self.header_sig.get() {
            return;
        }
        self.header_sig.set(sig);
        clear_box(&self.header);
        self.key.set_label(&agent_key(session, state));
        self.header.append(&self.key);
        let title = label(&name);
        title.add_css_class("sy-title");
        title.set_ellipsize(gtk::pango::EllipsizeMode::End);
        title.set_max_width_chars(30);
        self.header.append(&title);
        clear_box(&self.detail_chips);
        self.detail_chips
            .append(&chip(agent_kind_label(kind_of(session)), "agent"));
        self.detail_chips.append(&chip(&session.host, ""));
        self.header.append(&self.detail_chips);
        let state_text = match session.state {
            SessionState::WaitingOnMe => app_core::questions::short_words(session),
            s => state_label(s).to_string(),
        };
        let state_chip = chip(&state_text, state_css(session));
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

    // ----- banner -----

    fn refresh_folder_note(&self, session: &Session) {
        let line = session_other_agents_line(&session.other_agents);
        self.folder_note.set_visible(line.is_some());
        self.folder_note.set_text(line.as_deref().unwrap_or(""));
    }

    fn refresh_agent_notes(&self, session: &Session) {
        let notes = agent_notes(session);
        self.agent_notes.set_visible(notes.is_some());
        self.agent_notes.set_text(notes.as_deref().unwrap_or(""));
    }

    fn refresh_banner(self: &Rc<Self>, session: &Session) {
        // What an agent asks is said by the orange bar, not here.
        let asked = app_core::questions::AgentAsk::of(session).is_some();
        self.divider.set_visible(!asked);
        let banner = banner_for(session).filter(|_| !asked);
        // The terminal page of an interrupted agent has Continue: the banner then only says what happened.
        let pane = self.terminals.pane_view(&session.id);
        let offers_continue = banner_offers_continue(pane.as_ref());
        let sig = signature(&(&banner, session.id.as_str(), offers_continue));
        if sig == self.banner_sig.get() {
            return;
        }
        self.banner_sig.set(sig);
        clear_box(&self.banner);
        for class in ["info", "warning", "error"] {
            self.banner.remove_css_class(class);
        }
        let Some(banner) = banner else {
            self.banner.set_visible(false);
            return;
        };
        self.banner.set_visible(true);
        let text = gtk::Label::new(None);
        text.set_xalign(0.0);
        text.set_hexpand(true);
        // A failure reason is read in full, so the text wraps and is selectable instead of being cut.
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
        match banner {
            Banner::Question => {
                self.banner.add_css_class("info");
                text.set_text("The agent has a question. Answer it in the terminal.");
                self.banner.append(&text);
            }
            // The agent runs on; only Switchyard cannot see it, so there is nothing to retry.
            Banner::Blind(words) => {
                self.banner.add_css_class("warning");
                text.set_text(&words);
                self.banner.append(&text);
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

    // ----- panels that load from Core -----

    fn load_panel(self: &Rc<Self>, panel: Panel) {
        let Some(id) = self.current_id() else { return };
        let generation = self.generation.get();
        let this = Rc::downgrade(self);
        let still_current = move |this: &Weak<AgentView>| -> Option<Rc<AgentView>> {
            let v = this.upgrade()?;
            (v.generation.get() == generation).then_some(v)
        };
        match panel {
            Panel::Brief => self.ctx.call::<MarkdownResult>(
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
            Panel::Diff => {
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
            Panel::Rules => self.ctx.call::<Rows<RuleFile>>(
                method::SESSIONS_RULES,
                json!({"id": id}),
                move |r| {
                    if let Some(v) = still_current(&this) {
                        let state = v.ctx.controller.snapshot();
                        let agent = v.session(&state).map(|s| kind_of(&s));
                        v.show_rules(r.map(|Rows(files)| files), agent);
                    }
                },
            ),
            // These ask Core themselves, for as long as they are on screen.
            // These read for themselves while they are on show.
            Panel::Workers
            | Panel::PullRequest
            | Panel::Files
            | Panel::Environment
            | Panel::Servers
            | Panel::Bundles => {}
            Panel::Info => {
                let (this2, id2) = (this.clone(), id.clone());
                let session = self.session(&self.ctx.controller.snapshot());
                // Core reads the skills of this computer only, so a remote agent is not asked about.
                if session.is_none_or(|s| s.host == LOCAL_HOST && has_skills(kind_of(&s))) {
                    self.ctx.call::<Rows<Extension>>(
                        method::EXTENSIONS_LIST,
                        json!({"session_id": id2}),
                        move |r| {
                            if let Some(v) = still_current(&this2) {
                                *v.seen_extensions.borrow_mut() =
                                    Some(r.map(|Rows(list)| list).map_err(|e| e.user_message()));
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
        }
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

    fn show_rules(&self, result: app_core::RpcResult<Vec<RuleFile>>, agent: Option<Kind>) {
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
            // Two kinds can read one file, so the name of the file says who reads it.
            let read = |f: &RuleFile| agent.is_some_and(|a| reads_file(a, f));
            in_scope.sort_by_key(|f| !read(f));
            let group = group(rule_scope_label(scope), "");
            for file in in_scope {
                let row = adw::ExpanderRow::new();
                row.set_title(&app_core::markdown::escape(&file.path));
                let (by, reads) = match agent {
                    Some(agent) if read(file) => (agent, "read by this agent"),
                    _ => (file.agent.into(), "read by the other tool"),
                };
                row.set_subtitle(&format!("{} - {reads}", agent_kind_label(by)));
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

    // ----- info panel -----

    /// For screenshots: shows the end of the Info panel.
    pub fn scroll_info_to_end(&self) {
        let adjustment = self.info_scroller.vadjustment();
        adjustment.set_value(adjustment.upper() - adjustment.page_size());
    }

    fn rebuild_info(self: &Rc<Self>, state: &AppState, session: &Session) {
        // A field with something typed in it is moved over as it is: it would be lost.
        let typed = self
            .pull_address
            .borrow_mut()
            .take()
            .filter(|row| !row.text().is_empty());
        let focused = typed.as_ref().is_some_and(|row| {
            let focus = row.root().and_then(|root| root.focus());
            focus.is_some_and(|w| w.is_ancestor(row))
        });
        let held = typed.as_ref().and_then(|row| {
            row.ancestor(adw::PreferencesGroup::static_type())
                .and_downcast::<adw::PreferencesGroup>()
        });
        if let (Some(row), Some(group)) = (&typed, held) {
            group.remove(row);
        }
        clear_box(&self.info);
        // Where the work is and what it is for come first.
        let place = group("", "");
        let facts = group("Agent", "");
        let fact = |title: &str, value: &str| {
            let row = adw::ActionRow::new();
            row.set_title(title);
            row.set_subtitle(&app_core::markdown::escape(value));
            row.set_subtitle_selectable(true);
            row.add_css_class("property");
            row
        };
        match &session.branch {
            Some(branch) => {
                let base = session.base_branch.clone().unwrap_or_default();
                place.add(&fact(
                    "Branch",
                    &if base.is_empty() {
                        branch.clone()
                    } else {
                        format!("{branch} from {base}")
                    },
                ));
            }
            None => place.add(&fact("Folder", &session.path)),
        }
        place.add(&self.source_row(state, session));
        if pulls::supported(state) && !pulls::offered(state, session) {
            let weak = Rc::downgrade(self);
            let (id, title) = (session.id.clone(), agent_title(session, state));
            let row = typed.clone().unwrap_or_else(|| {
                crate::pull_panel::address_row(&self.ctx, &session.id, move || {
                    let Some(view) = weak.upgrade() else { return };
                    // The owner may be elsewhere by now: they are told, not taken there.
                    let here = view.current.borrow().as_deref() == Some(id.as_str())
                        && view.panels.open() == Some(Panel::Info)
                        && view.root.is_mapped();
                    if here {
                        view.refresh(&view.ctx.controller.snapshot());
                        view.panels.set_open(Some(Panel::PullRequest));
                    } else {
                        view.ctx
                            .toast(&format!("Following the pull request of {title}."));
                    }
                })
            });
            place.add(&row);
            *self.pull_address.borrow_mut() = Some(row);
        }
        self.info.append(&place);
        let kept = self.pull_address.borrow().clone();
        if let Some(row) = kept.filter(|_| focused) {
            // Where the cursor was, not with everything selected.
            match row.delegate().and_downcast::<gtk::Text>() {
                Some(text) => {
                    text.grab_focus_without_selecting();
                }
                None => {
                    row.grab_focus();
                }
            }
        }

        facts.add(&fact("Agent", agent_kind_label(kind_of(session))));
        facts.add(&fact("Host", &session.host));
        // Not twice: without a branch, the folder above is the path.
        let kind = workspace_kind_label(session.workspace_kind);
        facts.add(&fact(
            "Workspace",
            &match session.branch {
                Some(_) => format!("{} ({kind})", session.path),
                None => kind.to_string(),
            },
        ));
        if let Some(to) = &session.graduated_to {
            facts.add(&fact("Graduated to", to));
        }
        facts.add(&fact(
            "Started",
            &relative_time(session.created_at, chrono::Utc::now()),
        ));
        self.info.append(&facts);
        self.info.append(&self.choice.root);

        let creds = group(
            "Credentials",
            "Every agent can use these, in addition to your normal terminal environment and logins.",
        );
        for credential in &state.credentials {
            let row = adw::ActionRow::new();
            row.set_use_markup(false);
            row.set_title(&credential.name);
            row.set_subtitle(&credential_line(credential));
            creds.add(&row);
        }
        if state.credentials.is_empty() {
            let row = adw::ActionRow::new();
            row.set_title("None");
            creds.add(&row);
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
        if has_skills(kind_of(session)) {
            self.info.append(&skills);
        }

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

    /// Where the agent came from: its ticket and pull request, or the button that links a ticket.
    fn source_row(&self, state: &AppState, session: &Session) -> adw::ActionRow {
        let row = adw::ActionRow::new();
        row.set_use_markup(false);
        row.set_title("Source");
        row.set_subtitle(&source_label(session, state));
        row.set_subtitle_selectable(true);
        row.add_css_class("property");
        let suffix = |button: &gtk::Button| {
            button.add_css_class("flat");
            button.set_valign(gtk::Align::Center);
            button.set_can_shrink(true);
            row.add_suffix(button);
        };
        let links = agent_links(session, state);
        for link in [links.source, links.pull_request].into_iter().flatten() {
            let button = gtk::Button::with_label(&link.label);
            button.set_tooltip_text(Some(&link.url));
            button.connect_clicked(move |_| open_uri(&link.url));
            suffix(&button);
        }
        if session.source_item_id.is_none() {
            let button = gtk::Button::with_label("Link to ticket...");
            let (ctx, s, root) = (self.ctx.clone(), session.clone(), self.root.clone());
            button.connect_clicked(move |_| dialogs::link_ticket(&ctx, &root, &s));
            suffix(&button);
        }
        row
    }
}

use std::rc::Weak;

pub(crate) fn continue_agent(ctx: &Rc<Ctx>, id: &str) {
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
        move |done| controller.retry_agent(&id_owned, done),
        move |r| ctx2.handle(r, |_| ctx2.toast("Retrying")),
    );
}

fn has_skills(kind: Kind) -> bool {
    agent_kinds::can(kind, "skills")
}

/// Whether an agent of `kind` reads `file`: its own, or another kind's of the same name.
fn reads_file(kind: Kind, file: &RuleFile) -> bool {
    let rules = |kind| agent_kinds::row(kind).map(|r| r.rules_file);
    rules(kind).is_some() && rules(kind) == rules(file.agent.into())
}
