//! The main window: sidebar, content pages and the loop that applies Core changes to the UI.

use crate::agent::AgentView;
use crate::answering::Answering;
use crate::answering::Outcome;
use crate::boards_page::BoardsPage;
use crate::ctx::*;
use crate::dialogs;
use crate::disconnected::DisconnectedView;
use crate::extensions::ExtensionsView;
use crate::inbox::InboxView;
use crate::jump::Jump;
use crate::leaving::Leaving;
use crate::log_reader::LogReader;
use crate::machine::MachineView;
use crate::notify::{Desktop, Notifications};
use crate::plainterm::PlainTerminals;
use crate::plan::PlanView;
use crate::questions_page::QuestionsPage;
use crate::routines_page::RoutinesPage;
use crate::search_page::SearchPage;
use crate::settings::SettingsView;
use crate::sidebar::{Selection, Sidebar};
use crate::teach_dialog::TeachDialog;
use crate::terminal::Terminals;
use crate::timeline::TimelineView;
use crate::tray::{TrayCommand, TrayHandle};
use crate::tunnels::TunnelsCard;
use crate::updates::UpdateBanner;
use crate::usage::UsageView;
use crate::util::*;
use adw::prelude::*;
use app_core::connectors::{notice_service, source_problems, Service};
use app_core::controller::{Change, Controller};
use app_core::jump::JumpAction;
use app_core::panel::Panel;
use app_core::state::Connectors;
use app_core::state::{AppState, Connection};
use app_core::terminalhost::{
    close_action, quit_dialog, shells_dialog, CloseAction, QuitAnswer, QuitReason, STOP_ALL_LIMIT,
};
use app_core::toolfiles::{QuitGate, QuitStep};
use app_core::viewstate::{self, SavedSelection, ViewState};
use gtk::glib;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Instant;
use switchyard_proto::NoticeKind;

pub struct MainWindow {
    /// The list of the files that two agents change, while it was opened last.
    all_files: RefCell<Option<Rc<crate::collision_views::AllFiles>>>,
    pub window: adw::ApplicationWindow,
    app: adw::Application,
    ctx: Rc<Ctx>,
    /// "What agents should know", while it is open or was last.
    teach: RefCell<Option<Rc<TeachDialog>>>,
    sidebar: Rc<Sidebar>,
    split: adw::NavigationSplitView,
    content_page: adw::NavigationPage,
    stack: gtk::Stack,
    title_stack: gtk::Stack,
    window_title: adw::WindowTitle,
    actions_slot: gtk::Box,
    inbox: Rc<InboxView>,
    questions: Rc<QuestionsPage>,
    plan: Rc<PlanView>,
    boards: Rc<BoardsPage>,
    routines: Rc<RoutinesPage>,
    timeline: Rc<TimelineView>,
    logs: Rc<LogReader>,
    tunnels: Rc<TunnelsCard>,
    answering: Rc<Answering>,
    jump: Rc<Jump>,
    extensions: Rc<ExtensionsView>,
    usage: Rc<UsageView>,
    machine: Rc<MachineView>,
    search: Rc<SearchPage>,
    branches: Rc<crate::branches_page::BranchesPage>,
    sidebar_page: adw::NavigationPage,
    agent: Rc<AgentView>,
    settings: Rc<SettingsView>,
    disconnected: Rc<DisconnectedView>,
    /// Over an open terminal while Core is away: the terminal goes on, and this says what is the matter.
    core_banner: adw::Banner,
    selection: RefCell<Selection>,
    tray: RefCell<Option<TrayHandle>>,
    notifications: Rc<Notifications>,
    /// The number that the icon in the dock shows.
    icon_count: Cell<usize>,
    update_banner: Rc<UpdateBanner>,
    /// The app is already starting itself again: do not do it twice.
    relaunching: Cell<bool>,
    /// The fallback from "restarting" to the normal disconnected page is already scheduled.
    restart_fallback_armed: Cell<bool>,
    hold: RefCell<Option<gtk::gio::ApplicationHoldGuard>>,
    /// Every way of quitting passes it, so the question about unsaved edits is never skipped.
    quit_gate: QuitGate,
    /// The question about typed words that are not sent or saved.
    leaving: Leaving,
    /// The owner let the typed words go, for the window that is being closed.
    discarded: Cell<bool>,
    /// The question about unsaved edits was already asked for the automatic restart after an update.
    restart_asked: Cell<bool>,
    /// The owner said no to the question an update's restart asked: it is not asked again by itself.
    update_declined: Cell<bool>,
    /// A question for the restart that came by itself is open: another is not put over it.
    restart_pending: Cell<bool>,
    /// The terminals of the agents. Core can ask for one while its page is not shown (direct terminal).
    terminals: Rc<Terminals>,
    /// The plain terminals of the sidebar: shells of the owner, no agents.
    plain: Rc<PlainTerminals>,
    /// Agents are being stopped for a quit: the question is answered, nothing else may start a quit.
    stopping: Cell<bool>,
}

/// Minimised, or otherwise nothing of it is drawn.
fn away(state: gtk::gdk::ToplevelState) -> bool {
    state.intersects(gtk::gdk::ToplevelState::MINIMIZED | gtk::gdk::ToplevelState::SUSPENDED)
}

impl MainWindow {
    pub fn new(app: &adw::Application, controller: Controller) -> Rc<MainWindow> {
        let (command_tx, command_rx) = async_channel::unbounded::<UiCommand>();
        let toasts = adw::ToastOverlay::new();
        let view_path = viewstate::default_path();
        let saved = ViewState::load(&view_path);
        let ctx = Rc::new(Ctx::new(
            controller.clone(),
            command_tx,
            toasts.clone(),
            saved.clone(),
            view_path,
        ));
        controller.set_relaunched_for(saved.relaunched_for.clone());
        crate::theme::apply_choice(saved.theme());

        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title("Switchyard")
            .default_width(saved.window_width.unwrap_or(1360).max(360))
            .default_height(saved.window_height.unwrap_or(860).max(400))
            .maximized(saved.window_maximized)
            .build();
        window.set_size_request(360, 400);

        // Sidebar
        let sidebar = Sidebar::new(ctx.clone());
        let sidebar_header = adw::HeaderBar::new();
        sidebar_header.set_show_title(false);
        let new_agent = gtk::Button::new();
        let new_content = adw::ButtonContent::new();
        new_content.set_icon_name("list-add-symbolic");
        new_content.set_label("New Agent");
        new_agent.set_child(Some(&new_content));
        new_agent.add_css_class("suggested-action");
        new_agent.set_action_name(Some("app.new-agent"));
        new_agent.set_tooltip_text(Some(
            "Start an agent with no ticket behind it (Ctrl+Shift+N)",
        ));
        sidebar_header.pack_start(&new_agent);
        let primary_menu = gtk::MenuButton::new();
        primary_menu.set_icon_name("open-menu-symbolic");
        primary_menu.set_primary(true);
        primary_menu.set_tooltip_text(Some("Main menu"));
        let menu = gtk::gio::Menu::new();
        menu.append(Some("Jump to…"), Some("app.jump"));
        menu.append(Some("Settings"), Some("app.settings"));
        menu.append(Some("About Switchyard"), Some("app.about"));
        menu.append(Some("Quit"), Some("app.quit"));
        primary_menu.set_menu_model(Some(&menu));
        sidebar_header.pack_end(&primary_menu);
        let sidebar_view = adw::ToolbarView::new();
        sidebar_view.add_top_bar(&sidebar_header);
        sidebar_view.set_content(Some(&sidebar.root));
        let sidebar_page = adw::NavigationPage::new(&sidebar_view, "Switchyard");

        // Content
        let terminals = Terminals::new(ctx.clone());
        let plain = PlainTerminals::new(ctx.clone());
        let inbox = InboxView::new(ctx.clone());

        let extensions = ExtensionsView::new(ctx.clone());
        let usage = UsageView::new(ctx.clone());
        let machine = MachineView::new(ctx.clone());
        let search = SearchPage::new(ctx.clone());
        let answering = Answering::new(ctx.clone(), terminals.clone());
        let agent = AgentView::new(ctx.clone(), answering.clone());
        let questions = QuestionsPage::new(ctx.clone(), answering.clone());
        questions.attach_keys(&window);
        let plan = PlanView::new(ctx.clone(), answering.clone());
        let boards = BoardsPage::new(ctx.clone());
        let timeline = TimelineView::new(ctx.clone());
        let routines = RoutinesPage::new(ctx.clone());
        let logs = LogReader::new(ctx.clone(), answering.clone());
        let tunnels = TunnelsCard::new(ctx.clone(), answering.clone());
        machine.add_card(&tunnels.root);
        let settings = SettingsView::new(ctx.clone());
        let disconnected = DisconnectedView::new(controller.socket_path());

        let stack = gtk::Stack::new();
        // Only the page on show sets the minimum width: another page's needs must not widen this one.
        stack.set_hhomogeneous(false);
        stack.set_vhomogeneous(false);
        stack.add_named(&disconnected.root, Some("disconnected"));
        stack.add_named(
            &spinner_page("Connecting to Switchyard Core"),
            Some("loading"),
        );
        let restarting = spinner_page("Switchyard is restarting...");
        restarting.set_description(Some(
            "An update is being installed. Your agents keep running and this window reconnects on its own.",
        ));
        stack.add_named(&restarting, Some("restarting"));
        stack.add_named(&inbox.root, Some("inbox"));
        stack.add_named(&agent.root, Some("agent"));
        stack.add_named(&questions.root, Some("questions"));
        stack.add_named(&plan.root, Some("plan"));
        stack.add_named(&boards.root, Some("boards"));
        stack.add_named(&routines.root, Some("routines"));
        stack.add_named(&timeline.root, Some("timeline"));
        stack.add_named(&logs.root, Some("logs"));
        stack.add_named(&settings.root, Some("settings"));
        stack.add_named(&extensions.root, Some("extensions"));
        stack.add_named(&usage.root, Some("usage"));
        stack.add_named(&machine.root, Some("machine"));
        stack.add_named(&search.root, Some("search"));
        let branches = crate::branches_page::BranchesPage::new(ctx.clone());
        stack.add_named(&branches.root, Some("branches"));
        stack.add_named(&plain.root, Some("terminal"));

        let window_title = adw::WindowTitle::new("Inbox", "");
        let (title, shown) = (window_title.clone(), stack.downgrade());
        plan.on_subtitle(move |subtitle| {
            let shown = shown.upgrade().and_then(|s| s.visible_child_name());
            if shown.as_deref() == Some("plan") {
                title.set_subtitle(subtitle);
            }
        });
        let title_stack = gtk::Stack::new();
        title_stack.set_hhomogeneous(false);
        title_stack.add_named(&window_title, Some("plain"));
        title_stack.add_named(&agent.header, Some("agent"));
        title_stack.add_named(&extensions.tabs, Some("extensions"));
        let content_header = adw::HeaderBar::new();
        content_header.set_title_widget(Some(&title_stack));
        let actions_slot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        actions_slot.append(&agent.actions);
        content_header.pack_end(&actions_slot);
        // With the sidebar folded away there is no other way to start an agent: the same labelled button,
        // which shrinks to the plus only when the window is too narrow for a word.
        let new_agent_compact = gtk::Button::new();
        let compact_content = adw::ButtonContent::new();
        compact_content.set_icon_name("list-add-symbolic");
        compact_content.set_label("New Agent");
        new_agent_compact.set_child(Some(&compact_content));
        new_agent_compact.add_css_class("suggested-action");
        new_agent_compact.set_action_name(Some("app.new-agent"));
        new_agent_compact.set_tooltip_text(Some("Start an agent (Ctrl+Shift+N)"));
        new_agent_compact.set_visible(false);
        content_header.pack_start(&new_agent_compact);
        let content_view = adw::ToolbarView::new();
        content_view.add_top_bar(&content_header);
        content_view.set_content(Some(&stack));
        let content_page = adw::NavigationPage::new(&content_view, "Inbox");

        let split = adw::NavigationSplitView::new();
        split.set_sidebar(Some(&sidebar_page));
        split.set_content(Some(&content_page));
        split.set_min_sidebar_width(250.0);
        split.set_max_sidebar_width(340.0);
        let default_width = saved.window_width.unwrap_or(1360).max(360) as f64;
        let fraction = saved
            .sidebar_width
            .map(|w| (w as f64 / default_width).clamp(0.15, 0.4))
            .unwrap_or(0.2);
        split.set_sidebar_width_fraction(fraction);
        let update_banner = UpdateBanner::new(ctx.clone());
        split.set_vexpand(true);
        let outer = gtk::Box::new(gtk::Orientation::Vertical, 0);
        outer.append(&update_banner.root);
        let core_banner = adw::Banner::new("Switchyard Core is not running. Your terminals go on.");
        core_banner.set_button_label(Some("Start Core"));
        outer.append(&core_banner);
        outer.append(&split);
        // The jump field lies over everything.
        let jumping: Rc<RefCell<std::rc::Weak<MainWindow>>> = Rc::default();
        let owner = jumping.clone();
        let jump = Jump::new(ctx.clone(), answering.clone(), move |action| {
            let window = owner.borrow().upgrade();
            if let Some(window) = window {
                window.run_jump(action);
            }
        });
        let overlay = gtk::Overlay::new();
        overlay.set_child(Some(&outer));
        overlay.add_overlay(&jump.root);
        toasts.set_child(Some(&overlay));
        window.set_content(Some(&toasts));

        // libadwaita applies only the last rule that matches, so the rules go from wide to narrow and each one
        // repeats what the wider ones set.
        for max_width in [1100.0, 1000.0, 880.0, 480.0] {
            let rule = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
                adw::BreakpointConditionLengthType::MaxWidth,
                max_width,
                adw::LengthUnit::Sp,
            ));
            // The agent header keeps the state and drops agent and host, which are still in the Info panel.
            rule.add_setter(&agent.detail_chips, "visible", Some(&false.to_value()));
            if max_width <= 1000.0 {
                // A slim side menu leaves the room to the terminal.
                rule.add_setter(&split, "min-sidebar-width", Some(&200.0.to_value()));
                rule.add_setter(&split, "max-sidebar-width", Some(&200.0.to_value()));
            }
            if max_width <= 880.0 {
                // Beside the side menu there is no room left for an agent, or for two panes inside a page.
                rule.add_setter(&extensions.files.root, "collapsed", Some(&true.to_value()));
                rule.add_setter(&inbox.split, "collapsed", Some(&true.to_value()));
                rule.add_setter(&agent.key, "visible", Some(&false.to_value()));
                rule.add_setter(&split, "collapsed", Some(&true.to_value()));
                rule.add_setter(&new_agent_compact, "visible", Some(&true.to_value()));
            }
            if max_width <= 480.0 {
                // The plus alone.
                rule.add_setter(&compact_content, "label", Some(&"".to_value()));
            }
            window.add_breakpoint(rule);
        }

        let notifications = Notifications::new(
            Rc::new(Desktop(app.clone().upcast())),
            ctx.clone(),
            answering.clone(),
        );
        let win = Rc::new(MainWindow {
            window,
            app: app.clone(),
            ctx: ctx.clone(),
            teach: RefCell::default(),
            sidebar,
            split,
            content_page,
            stack,
            title_stack,
            window_title,
            actions_slot,
            inbox,
            questions,
            plan,
            boards,
            routines,
            timeline,
            logs,
            tunnels,
            answering,
            jump,
            extensions,
            usage,
            machine,
            search,
            branches,
            sidebar_page,
            agent,
            settings,
            disconnected,
            core_banner,
            selection: RefCell::new(Selection::Inbox),
            tray: RefCell::new(None),
            notifications,
            icon_count: Cell::new(0),
            update_banner,
            all_files: RefCell::default(),
            relaunching: Cell::new(false),
            restart_fallback_armed: Cell::new(false),
            hold: RefCell::new(None),
            quit_gate: QuitGate::default(),
            leaving: Leaving::new(),
            discarded: Cell::new(false),
            restart_asked: Cell::new(false),
            update_declined: Cell::new(false),
            restart_pending: Cell::new(false),
            terminals,
            plain,
            stopping: Cell::new(false),
        });

        *jumping.borrow_mut() = Rc::downgrade(&win);
        let disconnected_view = win.disconnected.clone();
        win.core_banner
            .connect_button_clicked(move |_| disconnected_view.start_core());

        // Nothing is read for what the window shows while it is closed away or out of sight; one
        // that comes back reads again.
        let weak = Rc::downgrade(&win);
        win.window.connect_visible_notify(move |window| {
            if let Some(win) = weak.upgrade() {
                win.ctx.controller.set_away(!window.is_visible());
                win.ctx.command(UiCommand::Refresh);
            }
        });
        let weak = Rc::downgrade(&win);
        win.window.connect_realize(move |window| {
            let surface = window.surface();
            let Some(surface) = surface.and_then(|s| s.downcast::<gtk::gdk::Toplevel>().ok())
            else {
                return;
            };
            let weak = weak.clone();
            surface.connect_state_notify(move |surface| {
                if let Some(win) = weak.upgrade() {
                    let away = away(surface.state());
                    win.ctx.controller.set_away(away);
                    win.ctx.controller.plan_pause(away);
                    win.ctx.command(UiCommand::Refresh);
                }
            });
        });

        // Remember the window and sidebar size. Closing the window hides it (see `close_action`): the agents
        // run in the app's terminals, which keep running.
        let weak = Rc::downgrade(&win);
        win.window.connect_close_request(move |window| {
            if let Some(win) = weak.upgrade() {
                win.remember_window(window);
                // With the direct terminal the agents run in this app's terminals: closing the window
                // only hides it. Quitting is the Quit action, and it asks first.
                if close_action(&win.ctx.controller.snapshot()) == CloseAction::Hide {
                    win.keep_running_without_a_window();
                    window.set_visible(false);
                    return gtk::glib::Propagation::Stop;
                }
                // Without the direct terminal the window closing is quitting, and that ends the open shells:
                // the owner is asked, through the same question as Quit.
                if win.plain.open_count() > 0 {
                    win.quit_app();
                    return gtk::glib::Propagation::Stop;
                }
                // Edits of a global file are asked about, not dropped with the window.
                if win.quit_gate.request(win.extensions.files.leaving()) != QuitStep::Quit {
                    let weak = Rc::downgrade(&win);
                    let window = window.clone();
                    win.extensions.files.confirm_leave(move || {
                        if let Some(win) = weak.upgrade() {
                            win.quit_gate.answered();
                        }
                        window.close();
                    });
                    return gtk::glib::Propagation::Stop;
                }
                if !win.discarded.get() && !crate::leaving::unsaved(&win.ctx).is_empty() {
                    let (weak, window) = (Rc::downgrade(&win), window.clone());
                    win.leaving.ask(&win.ctx, &window.clone(), move |discard| {
                        if let Some(win) = weak.upgrade().filter(|_| discard) {
                            win.discarded.set(true);
                            window.close();
                        }
                    });
                    return gtk::glib::Propagation::Stop;
                }
                // The app goes with this window, and the screen is left with it.
                win.plan.set_shown(false);
                win.ctx.controller.close_logs_now();
                win.notifications.withdraw_questions();
            }
            gtk::glib::Propagation::Proceed
        });

        // Commands from widgets.
        let weak = Rc::downgrade(&win);
        glib::spawn_future_local(async move {
            while let Ok(command) = command_rx.recv().await {
                match weak.upgrade() {
                    Some(win) => win.handle(command),
                    None => break,
                }
            }
        });

        // Changes from Core.
        let (change_tx, change_rx) = async_channel::unbounded::<Change>();
        controller.set_listener(Arc::new(move |change| {
            let _ = change_tx.try_send(change);
        }));
        let weak = Rc::downgrade(&win);
        glib::spawn_future_local(async move {
            while let Ok(change) = change_rx.recv().await {
                let Some(win) = weak.upgrade() else { break };
                match change {
                    Change::State => win.refresh(),
                    Change::Notice(notice) => win.on_notice(&notice),
                    Change::TerminalWanted(id) => win.terminals.wanted(&id),
                    Change::TerminalType(request) => {
                        crate::limit_typing::type_after(&win.answering, request)
                    }
                    Change::TellBundle { session_id, id } => {
                        crate::bundle_tell::tell(&win.ctx, &win.terminals, &session_id, &id)
                    }
                }
            }
        });

        // Relative times ("5 min ago") move on without any event.
        let weak = Rc::downgrade(&win);
        glib::timeout_add_seconds_local(30, move || match weak.upgrade() {
            Some(win) => {
                win.refresh();
                glib::ControlFlow::Continue
            }
            None => glib::ControlFlow::Break,
        });

        win.refresh();
        win
    }

    /// Before what a clicked notification opens.
    pub fn notice_clicked(&self) {
        self.plan.leaving_by_notice(self.window.is_active());
    }

    pub fn present(&self) {
        self.window.present();
    }

    fn selected(&self) -> Selection {
        self.selection.borrow().clone()
    }

    fn handle(self: &Rc<Self>, command: UiCommand) {
        match command {
            UiCommand::PullShown(id) => self.notifications.pull_opened(&id),
            UiCommand::OpenCollisions => {
                let all = crate::collision_views::AllFiles::open(self.ctx.clone(), &self.window);
                *self.all_files.borrow_mut() = Some(all);
            }
            UiCommand::OpenInbox => self.select(Selection::Inbox, None),
            UiCommand::OpenQuestions => self.select(Selection::Questions, None),
            UiCommand::AskAgent(id) => self.ask(id, false),
            UiCommand::OpenEngineMenu(id) => self.open_engine_menu(id),
            UiCommand::AskFromSearch(id) => self.ask(id, true),
            UiCommand::OpenAgent(id, panel) => {
                self.window.present();
                self.select(Selection::Agent(id), panel)
            }
            UiCommand::OpenSettings(page) => {
                self.select(Selection::Settings(page), None);
                self.settings.show_page(page);
            }
            UiCommand::OpenConnector(service) => {
                let page = crate::settings::connector_page(service);
                self.select(Selection::Settings(page), None);
                self.settings.show_connector(service);
            }
            UiCommand::OpenExtensions => self.select(Selection::Extensions, None),
            UiCommand::OpenGlobalFiles => {
                self.select(Selection::Extensions, None);
                self.extensions.show_files();
            }
            UiCommand::OpenPlan => self.select(Selection::Plan, None),
            UiCommand::OpenBoards => self.select(Selection::Boards, None),
            UiCommand::OpenRoutines => self.select(Selection::Routines, None),
            UiCommand::OpenRoutine(name) => {
                self.select(Selection::Routines, None);
                self.routines.show_proposal(&name);
            }
            UiCommand::OpenTimeline => self.select(Selection::Timeline, None),
            UiCommand::OpenLogs => self.select(Selection::Logs, None),
            UiCommand::ReadLog(path, host) => {
                self.select(Selection::Logs, None);
                self.logs.open_path(&path, host);
            }
            UiCommand::OpenHere(host, target, port) => self.tunnels.open_here(host, target, port),
            UiCommand::OpenWorker(id, worker) => {
                self.select(Selection::Agent(id), Some(Panel::Workers));
                self.agent.show_worker(&worker);
            }
            UiCommand::OpenUsage => self.select(Selection::Usage, None),
            UiCommand::OpenMachine => self.select(Selection::Machine, None),
            UiCommand::TellBundle(session, id) => {
                crate::bundle_tell::tell(&self.ctx, &self.terminals, &session, &id)
            }
            UiCommand::OpenBranches => self.select(Selection::Branches, None),
            UiCommand::OpenSearch => {
                self.select(Selection::Search, None);
                self.search.focus_words();
            }
            UiCommand::UsagePeriod(days) => self.usage.set_days(days),
            UiCommand::UsageMetric(metric) => self.usage.set_metric(metric),
            UiCommand::UsageSplit(split) => self.usage.set_split(split),
            UiCommand::MachinePeriod(period) => self.machine.set_period(period),
            UiCommand::NewTerminal => self.new_terminal(&crate::plainterm::home_folder()),
            UiCommand::NewTerminalInFolder => {
                let dialog = gtk::FileDialog::new();
                dialog.set_title("Open a terminal in a folder");
                let weak = Rc::downgrade(self);
                dialog.select_folder(Some(&self.window), gtk::gio::Cancellable::NONE, move |r| {
                    let folder = r.ok().and_then(|f| f.path());
                    if let (Some(win), Some(folder)) = (weak.upgrade(), folder) {
                        win.new_terminal(&folder.to_string_lossy());
                    }
                });
            }
            UiCommand::OpenTerminal(id) => self.select(Selection::Terminal(id), None),
            UiCommand::RenameTerminal(id) => {
                crate::plainterm::rename_dialog(&self.ctx, &self.window, &id)
            }
            UiCommand::CloseTerminal(id) => self.plain.close(&id, &self.window),
            UiCommand::NewAgent => {
                dialogs::new_agent(&self.ctx, &self.window, "", None);
            }
            UiCommand::OpenItem(id) => {
                self.select(Selection::Inbox, None);
                self.inbox.show_item(&id);
            }
            UiCommand::NewAgentWith(task) => {
                dialogs::new_agent_held(&self.ctx, &self.window, &task);
            }
            UiCommand::NewAgentFromTemplate(id) => {
                dialogs::new_agent(&self.ctx, &self.window, "", Some(&id));
            }
            UiCommand::SaveAsTemplate(id) => {
                crate::tickets::save_as_template(&self.ctx, &self.window, &id)
            }
            UiCommand::RemoveAgents(ids) => {
                let selected = match self.selected() {
                    Selection::Agent(id) => Some(id),
                    _ => None,
                };
                dialogs::remove_agents(&self.ctx, &self.window, ids, selected)
            }
            UiCommand::SendToAgent(item) => {
                dialogs::send_to_agent(&self.ctx, &self.window, &item);
            }
            UiCommand::FocusSearch => {
                self.split.set_show_content(false);
                self.sidebar.search.grab_focus();
            }
            UiCommand::Refresh => self.refresh(),
            UiCommand::Teach(project) => {
                if let Some(open) = self.teach.borrow_mut().take() {
                    open.dialog.force_close();
                }
                let teach = TeachDialog::open(&self.ctx, &self.window, &project);
                *self.teach.borrow_mut() = Some(teach);
            }
            UiCommand::RestartApp => self.restart_app(None),
        }
    }

    fn remember_window(&self, window: &adw::ApplicationWindow) {
        let mut view = self.ctx.view.borrow_mut();
        view.window_maximized = window.is_maximized();
        if !window.is_maximized() {
            view.window_width = Some(window.width());
            view.window_height = Some(window.height());
        }
        let width = self.sidebar_page.width();
        if width > 0 {
            view.sidebar_width = Some(width);
        }
        drop(view);
        self.ctx.save_view();
    }

    fn remember_selection(&self, selection: &Selection) {
        let saved = match selection {
            Selection::Inbox => SavedSelection::Inbox,
            Selection::Questions => SavedSelection::Questions,
            Selection::Agent(id) => SavedSelection::Agent { id: id.clone() },
            Selection::Extensions => SavedSelection::Extensions,
            Selection::Usage => SavedSelection::Usage,
            Selection::Machine => SavedSelection::Machine,
            Selection::Plan => SavedSelection::Plan,
            Selection::Boards => SavedSelection::Boards,
            Selection::Routines => SavedSelection::Routines,
            Selection::Timeline => SavedSelection::Timeline,
            Selection::Logs => SavedSelection::Logs,
            Selection::Search => SavedSelection::Search,
            Selection::Branches => SavedSelection::Branches,
            Selection::Terminal(id) => SavedSelection::Terminal { id: id.clone() },
            Selection::Settings(page) => SavedSelection::Settings {
                page: page.name().to_string(),
            },
        };
        self.ctx.view.borrow_mut().selection = Some(saved);
        self.ctx.save_view();
    }

    /// A plain terminal in `folder`, opened at once.
    fn new_terminal(self: &Rc<Self>, folder: &str) {
        // Like any other way to leave a screen: unsaved edits are asked about first.
        let folder = folder.to_string();
        self.leave_then(move |win| {
            let added = {
                let mut view = win.ctx.view.borrow_mut();
                let home = crate::plainterm::home_folder();
                app_core::plainterm::add(&mut view.terminals, &folder, &home)
            };
            win.ctx.save_view();
            win.go(Selection::Terminal(added.id), None);
        });
    }

    /// Runs `then` at once, or after the owner let unsaved edits of a global file go.
    fn leave_then(self: &Rc<Self>, then: impl FnOnce(&Rc<Self>) + 'static) {
        if self.selected() == Selection::Extensions && self.extensions.files.has_unsaved_edits() {
            let win = self.clone();
            self.extensions.files.confirm_leave(move || then(&win));
            return;
        }
        then(self);
    }

    /// Ctrl+Shift+K, and the menu.
    pub fn jump(&self) {
        if self.window.visible_dialog().is_none() {
            self.window.present();
            self.jump.open();
        }
    }

    /// What was taken from the jump field. The keyboard is already back where it was.
    fn run_jump(self: &Rc<Self>, action: JumpAction) {
        match action {
            JumpAction::Agent(id) => self.command(UiCommand::OpenAgent(id, None)),
            JumpAction::Inbox(id) => {
                self.select(Selection::Inbox, None);
                self.inbox.show_item(&id);
            }
            JumpAction::NewAgent { task } => {
                dialogs::new_agent(&self.ctx, &self.window, &task, None);
            }
            JumpAction::NewFromTemplate(id) => self.command(UiCommand::NewAgentFromTemplate(id)),
            JumpAction::AnswerYes { session_id, key } => {
                let state = self.ctx.controller.snapshot();
                match app_core::asknotice::jump_yes_refusal(state.agents.get(&session_id), &key) {
                    Some(sentence) => self.ctx.toast(sentence),
                    None => {
                        let ctx = self.ctx.clone();
                        self.answering.answer(
                            &session_id,
                            &key,
                            switchyard_proto::Answer::Yes { mode: None },
                            move |outcome| match outcome {
                                Outcome::Sent => {}
                                Outcome::Over => ctx.toast(app_core::asknotice::ALREADY_ANSWERED),
                                Outcome::Failed(sentence) => ctx.toast(&sentence),
                            },
                        );
                    }
                }
            }
            JumpAction::Teach(project) => self.command(UiCommand::Teach(project)),
            JumpAction::Questions => self.command(UiCommand::OpenQuestions),
            JumpAction::Branches => self.command(UiCommand::OpenBranches),
            JumpAction::RefreshInbox => self.inbox.check_sources(),
            JumpAction::SearchOldWork => {
                // The list, not a conversation that was left open.
                self.search.back();
                self.command(UiCommand::OpenSearch);
            }
            JumpAction::Plan => self.command(UiCommand::OpenPlan),
            JumpAction::Timeline => self.command(UiCommand::OpenTimeline),
            JumpAction::Logs => self.command(UiCommand::OpenLogs),
            JumpAction::CheckUpdates => crate::updates::check_now(&self.ctx, || {}),
            JumpAction::Finish(id) => {
                let state = self.ctx.controller.snapshot();
                if let Some(session) = state.agents.get(&id) {
                    dialogs::finish(&self.ctx, &self.window, session);
                }
            }
            JumpAction::Settings(name) => {
                let page = SettingsPage::ALL.iter().find(|p| p.name() == name);
                if let Some(page) = page {
                    self.command(UiCommand::OpenSettings(*page));
                }
            }
        }
    }

    pub fn select(self: &Rc<Self>, selection: Selection, panel: Option<Panel>) {
        // Leaving Skills & Plugins with unsaved edits in a global file asks first.
        if self.selected() == Selection::Extensions
            && selection != Selection::Extensions
            && self.extensions.files.has_unsaved_edits()
        {
            self.sidebar.set_selection(&Selection::Extensions);
            let win = self.clone();
            self.extensions.files.confirm_leave(move || {
                win.go(selection, panel);
            });
            return;
        }
        self.go(selection, panel);
    }

    fn go(self: &Rc<Self>, selection: Selection, panel: Option<Panel>) {
        let arrives = selection == Selection::Questions && self.selected() != Selection::Questions;
        *self.selection.borrow_mut() = selection.clone();
        self.remember_selection(&selection);
        self.sidebar.set_selection(&selection);
        if let Selection::Agent(id) = &selection {
            self.ctx.view.borrow_mut().looked_at(id);
            self.ctx.save_view();
            let state = self.ctx.controller.snapshot();
            self.agent.select(id, panel, &state);
        }
        self.split.set_show_content(true);
        self.refresh();
        // Back at a terminal from another page: the keyboard is in it.
        if let Selection::Terminal(id) = &selection {
            self.plain.focus(id);
        }
        if arrives {
            self.questions.entered();
        }
    }

    /// Where to land after the agents are known: where the person was, or the first agent waiting on me.
    fn initial_selection(&self, state: &AppState) -> Selection {
        let saved = self.ctx.view.borrow().selection.clone();
        match viewstate::resolve_selection(saved.as_ref(), state) {
            SavedSelection::Inbox => Selection::Inbox,
            SavedSelection::Questions => Selection::Questions,
            SavedSelection::Plan => Selection::Plan,
            SavedSelection::Boards => Selection::Boards,
            SavedSelection::Routines => Selection::Routines,
            SavedSelection::Timeline => Selection::Timeline,
            SavedSelection::Logs => Selection::Logs,
            SavedSelection::Agent { id } => Selection::Agent(id),
            SavedSelection::Extensions => Selection::Extensions,
            SavedSelection::Usage => Selection::Usage,
            SavedSelection::Machine => Selection::Machine,
            SavedSelection::Search => Selection::Search,
            SavedSelection::Branches => Selection::Branches,
            // A terminal that was closed is not come back to.
            SavedSelection::Terminal { id } => {
                let there = self.ctx.view.borrow().terminals.iter().any(|t| t.id == id);
                if there {
                    Selection::Terminal(id)
                } else {
                    Selection::Inbox
                }
            }
            SavedSelection::Settings { page } => {
                Selection::Settings(SettingsPage::from_name(&page).unwrap_or(SettingsPage::General))
            }
        }
    }

    pub fn start_selection(self: &Rc<Self>, screen: Option<&str>) {
        let weak = Rc::downgrade(self);
        let screen = screen.map(str::to_string);
        // Wait for the first load so the default can look at the agents.
        glib::timeout_add_local(std::time::Duration::from_millis(150), move || {
            let Some(win) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            let state = win.ctx.controller.snapshot();
            if !state.loaded_once && state.is_connected() {
                return glib::ControlFlow::Continue;
            }
            match screen.as_deref() {
                Some(spec) => win.apply_screen(spec),
                None if state.is_connected() => {
                    let selection = win.initial_selection(&state);
                    if let Selection::Settings(page) = &selection {
                        win.settings.show_page(*page);
                    }
                    win.select(selection, None);
                }
                // Core is away: a terminal that was open is still there to go on with.
                None => {
                    let saved = win.ctx.view.borrow().selection.clone();
                    if let Some(SavedSelection::Terminal { id }) = saved {
                        let there = win.ctx.view.borrow().terminals.iter().any(|t| t.id == id);
                        if there {
                            win.select(Selection::Terminal(id), None);
                        }
                    }
                }
            }
            glib::ControlFlow::Break
        });
    }

    /// `--screen` for documentation and screenshots: inbox[:ITEM[:PIXELS]], agent:ID[:PANEL], settings[:PAGE], new-agent[:TEMPLATE], send:ITEM,
    /// change:ITEM:comment|status, pick:ITEMS, start:ITEMS[:go].
    fn apply_screen(self: &Rc<Self>, spec: &str) {
        let mut parts = spec.split(':');
        match parts.next() {
            // `inbox:ITEM[:PIXELS]` opens that item, scrolled that far down.
            Some("inbox") => {
                self.select(Selection::Inbox, None);
                if let Some(id) = parts.next() {
                    let scroll = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0.0);
                    self.inbox.show_for_screen(id, scroll);
                }
            }
            Some("agent") => {
                let id = parts.next().unwrap_or_default().to_string();
                let panel = parts.next().and_then(Panel::from_name);
                self.select(Selection::Agent(id), panel);
                if let Some(then) = parts.next().map(str::to_string) {
                    let agent = self.agent.clone();
                    let ctx = self.ctx.clone();
                    gtk::glib::timeout_add_local_once(
                        std::time::Duration::from_secs(3),
                        move || match then.as_str() {
                            "bottom" => agent.scroll_info_to_end(),
                            "ask" => agent.open_question(),
                            "log" => agent.open_first_log(),
                            what @ ("tell" | "second" | "tries") => agent.watch_screen(what),
                            // Only against the fake Core: a command line must not answer a
                            // real agent.
                            "answer" => {
                                agent.open_question();
                                if ctx.controller.snapshot().demo_core() {
                                    agent.answer_question();
                                }
                            }
                            what => agent.workers_screen(what),
                        },
                    );
                }
            }
            // `questions[:finished]`: the page, with the finished turns open.
            Some("questions") => {
                self.select(Selection::Questions, None);
                if parts.next() == Some("finished") {
                    self.questions.show_finished();
                }
            }
            // `jump[:words]`: the jump field, open.
            Some("jump") => {
                self.jump.open();
                if let Some(words) = parts.next() {
                    self.jump.type_words(words);
                }
            }
            Some("usage") => self.select(Selection::Usage, None),
            Some("branches") => self.select(Selection::Branches, None),
            Some("collisions") => self.handle(UiCommand::OpenCollisions),
            Some("limits") => {
                self.select(Selection::Inbox, None);
                let sidebar = self.sidebar.clone();
                glib::timeout_add_local_once(std::time::Duration::from_secs(2), move || {
                    sidebar.open_limits()
                });
            }
            Some("machine") => {
                // `machine:container:ID` opens with that container chosen.
                if parts.next() == Some("container") {
                    self.machine
                        .preselect_container(parts.next().unwrap_or_default());
                }
                self.select(Selection::Machine, None)
            }
            // `search:WORDS[:read:KEY]`
            Some("search") => {
                self.select(Selection::Search, None);
                let rest = spec.strip_prefix("search:").unwrap_or_default();
                let (words, key) = match rest.split_once(":read:") {
                    Some((words, key)) => (words, Some(key)),
                    None => (rest, None),
                };
                self.search.show_for_screen(words, key);
            }
            Some("files") => self.handle(UiCommand::OpenGlobalFiles),
            Some("extensions") => {
                self.select(Selection::Extensions, None);
                // The id itself contains colons, so it is everything after "extensions:".
                if let Some(id) = spec.strip_prefix("extensions:") {
                    self.extensions.select(id);
                }
            }
            Some("update-notes") => {
                self.select(Selection::Inbox, None);
                let window = self.window.clone();
                let ctx = self.ctx.clone();
                glib::timeout_add_local_once(std::time::Duration::from_millis(800), move || {
                    let update = ctx.controller.snapshot().update;
                    if let Some(offer) = update.and_then(|u| u.available) {
                        crate::updates::show_notes(
                            &window,
                            &offer.version,
                            &offer.notes,
                            &offer.url,
                        );
                    }
                });
            }
            Some("quit") => {
                let win = self.clone();
                glib::timeout_add_local_once(std::time::Duration::from_millis(1500), move || {
                    win.quit_app()
                });
            }
            Some("install") => {
                self.select(Selection::Extensions, None);
                crate::extensions::install_dialog(&self.ctx, &self.extensions.root);
            }
            Some("plan") => self.select(Selection::Plan, None),
            Some("timeline") => self.select(Selection::Timeline, None),
            // `logs[:PATH[:WORDS]]`: the reader, with a log opened and searched.
            Some("logs") => {
                self.select(Selection::Logs, None);
                if let Some(path) = parts.next() {
                    self.logs.open_path(path, None);
                }
                if let Some(words) = parts.next().map(str::to_string) {
                    let logs = self.logs.clone();
                    later(1500, move || logs.search(&words));
                }
            }
            Some("settings") => {
                let page = parts
                    .next()
                    .and_then(SettingsPage::from_name)
                    .unwrap_or(SettingsPage::General);
                self.handle(UiCommand::OpenSettings(page));
            }
            // `disk[:WHAT]`: the page, or a step of freeing on it.
            Some("disk") => {
                let what = parts.next().unwrap_or_default().to_string();
                self.handle(UiCommand::OpenSettings(SettingsPage::Disk));
                let win = self.clone();
                later(1500, move || win.disk_screen(&what));
            }
            // `change:ITEM:comment|status`, `pick:ITEM,…` and `start:ITEM,…[:go]`.
            Some(what @ ("change" | "pick" | "start")) => {
                self.select(Selection::Inbox, None);
                let ids = parts.next().unwrap_or_default().to_string();
                let then = parts.next().unwrap_or_default().to_string();
                let (win, what) = (self.clone(), what.to_string());
                // Once the list and the templates have arrived.
                later(1500, move || win.tickets_screen(&what, &ids, &then));
            }
            // `new-agent[:TEMPLATE]`
            // `teach:PATH`: "What agents should know" of a project.
            Some("teach") => {
                self.select(Selection::Inbox, None);
                let project = parts.next().unwrap_or_default().to_string();
                self.handle(UiCommand::Teach(project));
            }
            Some("new-agent") => {
                self.select(Selection::Inbox, None);
                // `new-agent::PATH`: with that file chosen.
                let parts: Vec<&str> = parts.collect();
                if let ["", file] = parts[..] {
                    self.ctx.screen_files.borrow_mut().push(file.into());
                }
                // `new-agent:bottom`: scrolled down to the choice of the tool.
                let bottom = parts.first() == Some(&"bottom");
                if bottom {
                    let window = self.window.clone();
                    glib::timeout_add_local_once(
                        std::time::Duration::from_millis(1500),
                        move || scroll_to(window.upcast_ref(), "sy-new-agent-tool"),
                    );
                }
                let mut parts = parts.into_iter().filter(|p| !p.is_empty()).take(1);
                match parts.next().filter(|p| !p.starts_with('/') && !bottom) {
                    Some(id) => self.handle(UiCommand::NewAgentFromTemplate(id.to_string())),
                    None => self.handle(UiCommand::NewAgent),
                }
            }
            Some("send") => {
                self.select(Selection::Inbox, None);
                self.handle(UiCommand::SendToAgent(
                    parts.next().unwrap_or_default().to_string(),
                ));
            }
            // `connect:SERVICE[:SITE,EMAIL,TOKEN[:submit]]`: the form, filled and sent.
            Some("connect") => {
                let Some(service) = parts.next().and_then(Service::from_name) else {
                    return;
                };
                let filled = parts.next().unwrap_or_default().to_string();
                let submit = parts.next() == Some("submit");
                self.handle(UiCommand::OpenSettings(SettingsPage::Sources));
                let win = self.clone();
                later(1500, move || {
                    crate::connectors::open_form(&win.ctx, &win.settings.root, service);
                    let window = win.window.clone();
                    later(800, move || {
                        let root = window.upcast_ref::<gtk::Widget>().clone();
                        for (name, value) in ["site", "email", "token", "agents-token"]
                            .iter()
                            .zip(filled.split(','))
                        {
                            if let Some(entry) = find(&root, &format!("sy-field-{name}"))
                                .and_downcast::<gtk::Entry>()
                            {
                                entry.set_text(value);
                            }
                        }
                        // Only against the fake Core: a command line must not store a login.
                        if submit && win.ctx.controller.snapshot().demo_core() {
                            later(300, move || click(&root, "sy-connect-submit"));
                        }
                    });
                });
            }
            Some("jql") => {
                let query = spec.strip_prefix("jql:").unwrap_or_default().to_string();
                self.handle(UiCommand::OpenSettings(SettingsPage::Sources));
                let window = self.window.clone();
                later(1500, move || {
                    let root = window.upcast_ref::<gtk::Widget>().clone();
                    if let Some(row) = find(&root, "sy-jql").and_downcast::<adw::EntryRow>() {
                        row.set_text(&query);
                        click(&root, "sy-jql-test");
                    }
                });
            }
            Some("connector") => {
                if let Some(service) = parts.next().and_then(Service::from_name) {
                    let win = self.clone();
                    later(1500, move || win.handle(UiCommand::OpenConnector(service)));
                    // `connector:aws:scroll=N[:TEXT]`: the AWS card N pixels below its top, with
                    // TEXT typed as the amount.
                    let scroll = parts.next().and_then(|p| p.strip_prefix("scroll="));
                    if let Some(below) = scroll.and_then(|n| n.parse::<f64>().ok()) {
                        let amount = parts.next().map(str::to_string);
                        let window = self.window.clone();
                        later(2500, move || {
                            let root = window.upcast_ref::<gtk::Widget>();
                            let Some(card) = find(root, "sy-aws-card") else {
                                return;
                            };
                            if let (Some(amount), Some(from)) = (
                                &amount,
                                find(&card, "sy-aws-from").and_downcast::<adw::EntryRow>(),
                            ) {
                                from.set_text(amount);
                            }
                            let page = card
                                .ancestor(gtk::ScrolledWindow::static_type())
                                .and_downcast::<gtk::ScrolledWindow>();
                            let Some(content) = page.as_ref().and_then(|p| p.child()) else {
                                return;
                            };
                            if let (Some(page), Some(at)) = (page, card.compute_bounds(&content)) {
                                // The child is a viewport: the bounds are of what is on screen.
                                let adjustment = page.vadjustment();
                                adjustment
                                    .set_value(adjustment.value() + f64::from(at.y()) + below);
                            }
                        });
                    }
                }
            }
            // `calendar[:PIXELS|:add|:disconnect]`: the calendar card, scrolled to, or with
            // that button of it pressed.
            Some("calendar") => {
                let what = parts.next().unwrap_or_default().to_string();
                self.handle(UiCommand::OpenSettings(SettingsPage::Sources));
                let win = self.clone();
                later(1500, move || {
                    let root = win.window.upcast_ref::<gtk::Widget>().clone();
                    let Some(card) = find(&root, "sy-calendar-card") else {
                        return;
                    };
                    let page = card
                        .ancestor(gtk::ScrolledWindow::static_type())
                        .and_downcast::<gtk::ScrolledWindow>();
                    let content = page.as_ref().and_then(|p| p.child());
                    if let (Some(page), Some(content)) = (page, content) {
                        if let Some(at) = card.compute_bounds(&content) {
                            let below = what.parse::<f64>().unwrap_or(0.0);
                            let adjustment = page.vadjustment();
                            adjustment.set_value(adjustment.value() + f64::from(at.y()) + below);
                        }
                    }
                    // Only against the fake Core: a command line must not start a sign-in.
                    if win.ctx.controller.snapshot().demo_core() {
                        click(&root, &format!("sy-calendar-{what}"));
                    }
                });
            }
            // `credential:new|aws|hidden|shown`: the dialog of a credential.
            Some("credential") => {
                let which = parts.next().unwrap_or_default().to_string();
                self.handle(UiCommand::OpenSettings(SettingsPage::Credentials));
                let win = self.clone();
                later(1500, move || {
                    let state = win.ctx.controller.snapshot();
                    let aws = state
                        .credentials
                        .first()
                        .cloned()
                        .filter(|_| which == "aws");
                    crate::settings::credential_dialog(&win.ctx, &win.settings.root, aws.as_ref());
                    let window = win.window.clone();
                    later(800, move || {
                        let root = window.upcast_ref::<gtk::Widget>().clone();
                        let type_in = |name: &str, value: &str| {
                            if let Some(entry) = find(&root, name).and_downcast::<gtk::Entry>() {
                                entry.set_text(value);
                            }
                        };
                        if which == "hidden" || which == "shown" {
                            type_in("sy-cred-name", "deploy-key");
                            type_in("sy-cred-env", "DEPLOY_KEY");
                            type_in(
                                "sy-cred-value",
                                "-----BEGIN MADE UP KEY-----\nbm90IGEgcmVhbCBrZXk=\n-----END MADE UP KEY-----",
                            );
                        }
                        if which == "shown" {
                            click(&root, "sy-cred-show");
                        }
                    });
                });
            }
            _ => {}
        }
    }

    fn disk_screen(self: &Rc<Self>, what: &str) {
        let controller = &self.ctx.controller;
        // Only against the fake Core: a command line must not delete folders.
        if !controller.snapshot().demo_core() {
            return;
        }
        let free = || {
            controller.edit_disk(|d| d.ask_free(None));
            controller.free_copies();
        };
        match what {
            "all" => self.settings.disk().show_everything(),
            "confirm" => controller.edit_disk(|d| d.ask_free(None)),
            "one" => controller.edit_disk(|d| d.ask_free(Some("a"))),
            "out" => controller.edit_disk(|d| {
                d.ask_free(None);
                d.toggle("e");
            }),
            "changed" => {
                controller.edit_disk(|d| d.ask_free(None));
                controller.load_copies(true);
            }
            "removing" => free(),
            "result" => {
                free();
                let controller = controller.clone();
                later(1000, move || controller.stop_freeing());
            }
            "unknown" => {
                free();
                let controller = controller.clone();
                later(1000, move || controller.edit_disk(|d| d.connection_lost()));
            }
            "build" => self
                .settings
                .disk()
                .ask_build_output(".idea/", "/home/dev/IdeaProjects/shop-api"),
            _ => {}
        }
    }

    fn tickets_screen(self: &Rc<Self>, what: &str, ids: &str, then: &str) {
        let ids: Vec<&str> = ids.split(',').collect();
        match what {
            "change" => {
                self.inbox.show_for_screen(ids[0], 0.0);
                let (win, then) = (self.clone(), then.to_string());
                later(1500, move || {
                    let root = win.inbox.root.clone().upcast::<gtk::Widget>();
                    if then == "status" {
                        if let Some(menu) = find(&root, "sy-act-status")
                            .and_then(|w| w.downcast::<gtk::MenuButton>().ok())
                        {
                            menu.popup();
                        }
                    } else if let Some(field) =
                        find(&root, "sy-act-text").and_then(|w| w.downcast::<gtk::TextView>().ok())
                    {
                        field
                            .buffer()
                            .set_text("The alarm is in place. I will watch it for a day.");
                        field.grab_focus();
                    }
                });
            }
            "pick" => {
                self.inbox.show_for_screen(ids[0], 0.0);
                self.inbox.pick(&ids);
            }
            _ => {
                let state = self.ctx.controller.snapshot();
                let items = ids
                    .iter()
                    .filter_map(|id| crate::tickets::shown_item(&state, id))
                    .collect();
                let dialog = crate::start_sheet::open(&self.ctx, &self.window, items, |_| {});
                if then == "go" {
                    later(1000, move || {
                        if let Some(button) = find(dialog.upcast_ref(), "sy-start-all")
                            .and_then(|w| w.downcast::<gtk::Button>().ok())
                        {
                            button.emit_clicked();
                        }
                    });
                }
            }
        }
    }

    pub fn refresh(self: &Rc<Self>) {
        let state = self.ctx.controller.snapshot();
        crate::tickets::sync(&self.ctx, &state);
        // Whatever page is on show: the answers and drafts follow the questions.
        self.answering.sync(&state);
        self.notifications.sync();
        self.jump.refresh();
        self.disconnected.refresh(&state);
        self.sidebar.refresh(&state);
        if let Some(all) = self.all_files.borrow().as_ref() {
            all.refresh(&state);
        }
        let teach = self.teach.borrow().clone();
        if let Some(teach) = teach {
            teach.sync(&state);
        }
        self.update_tray(&state);
        self.update_banner.refresh(&state);

        // Core was replaced by the update the owner started here: start the app again, once.
        if let Some(version) = state.relaunch_target() {
            if !self.relaunching.get() {
                self.restart_app(Some(version));
                // Only a restart that really started ends this: after "Cancel" the pages go on.
                if self.relaunching.get() {
                    return;
                }
            }
        }

        // Core does not know the plain terminals: with one in front it stays, and the banner says what is
        // the matter. What starts Core by itself goes on, and so does the button that starts it.
        let core_away = matches!(state.connection, Connection::Disconnected { .. })
            || (matches!(state.connection, Connection::Connecting) && !state.loaded_once);
        let terminal = match self.selected() {
            Selection::Terminal(id) => Some(id),
            _ => None,
        };
        let restarting = matches!(state.connection, Connection::Disconnected { .. })
            && state.core_restarting(Instant::now());
        self.core_banner
            .set_revealed(core_away && terminal.is_some());
        if let (true, Some(id)) = (core_away, terminal) {
            self.core_banner.set_title(if restarting {
                "Switchyard is restarting. Your terminals go on."
            } else {
                "Switchyard Core is not running. Your terminals go on."
            });
            self.core_banner
                .set_button_label((!restarting).then_some("Start Core"));
            if restarting {
                self.arm_restart_fallback();
            }
            self.show_terminal(&id);
            return;
        }

        match &state.connection {
            Connection::Disconnected { .. } if state.core_restarting(Instant::now()) => {
                self.arm_restart_fallback();
                self.show_page("restarting", "Switchyard", "");
                return;
            }
            Connection::Disconnected { .. } => {
                self.show_page("disconnected", "Switchyard", "");
                return;
            }
            Connection::Connecting if !state.loaded_once => {
                self.show_page("loading", "Switchyard", "");
                return;
            }
            _ => {}
        }

        let mut selection = self.selected();
        // The plan is read only while it is what the owner sees.
        self.plan
            .set_shown(selection == Selection::Plan && self.window.is_visible());
        let surface = self.window.surface();
        let surface = surface.and_then(|s| s.downcast::<gtk::gdk::Toplevel>().ok());
        let there = self.window.is_visible() && !surface.is_some_and(|s| away(s.state()));
        self.timeline
            .set_shown(selection == Selection::Timeline && there);
        self.logs.set_shown(selection == Selection::Logs && there);
        self.timeline.refresh(&state);
        // Core resumes the agent the owner is looking at first.
        self.ctx.controller.set_on_screen(match &selection {
            Selection::Agent(id) => Some(id.clone()),
            _ => None,
        });
        if let Selection::Agent(id) = &selection {
            if !state.agents.contains_key(id) && state.loaded_once {
                selection = Selection::Inbox;
                *self.selection.borrow_mut() = selection.clone();
                self.sidebar.set_selection(&selection);
            }
        }
        // The page goes with the last board; settings that are not read yet say nothing.
        let gone = !state.has(switchyard_proto::CAPABILITY_JIRA_BOARDS)
            || (state.settings.is_some() && !app_core::boards::supported(&state));
        if selection == Selection::Boards && state.loaded_once && gone {
            selection = Selection::Inbox;
            *self.selection.borrow_mut() = selection.clone();
            self.sidebar.set_selection(&selection);
        }
        if selection == Selection::Routines
            && state.loaded_once
            && !state.has(switchyard_proto::CAPABILITY_ROUTINES)
        {
            selection = Selection::Inbox;
            *self.selection.borrow_mut() = selection.clone();
            self.sidebar.set_selection(&selection);
        }
        self.boards
            .set_shown(selection == Selection::Boards && there);
        match selection {
            Selection::Boards => {
                self.boards.refresh(&state);
                self.show_page("boards", "Jira boards", "");
            }
            Selection::Routines => {
                self.routines.refresh(&state);
                self.show_page("routines", "Routines", "");
            }
            Selection::Inbox => {
                self.inbox.refresh(&state);
                self.show_page(
                    "inbox",
                    "Inbox",
                    &format!("{} unseen", state.inbox_unseen()),
                );
            }
            Selection::Timeline => {
                self.show_page(
                    "timeline",
                    "Timeline",
                    "When each agent worked, and when it waited for you",
                );
            }
            Selection::Logs => {
                self.logs.refresh(&state);
                self.show_page("logs", "Logs", "");
            }
            Selection::Plan => {
                self.plan.refresh(&state);
                self.show_page("plan", "Plan", self.plan.subtitle());
            }
            Selection::Questions => {
                self.questions.refresh(&state);
                self.show_page("questions", "Questions", "");
            }
            Selection::Extensions => {
                self.extensions.refresh(&state);
                self.show_page(
                    "extensions",
                    "Skills & Plugins",
                    &format!("{} installed", state.extensions.len()),
                );
            }
            Selection::Usage => {
                self.usage.refresh(&state);
                self.show_page("usage", "Usage", "");
            }
            Selection::Machine => {
                self.machine.refresh(&state);
                self.tunnels.refresh(&state);
                self.show_page("machine", "Machine", "");
            }
            Selection::Search => self.show_page("search", "Search old work", ""),
            Selection::Branches => {
                self.branches.refresh(&state);
                self.show_page("branches", "Branches", "");
            }
            Selection::Settings(page) => {
                self.settings.refresh(&state);
                self.show_page("settings", "Settings", page.label());
            }
            Selection::Terminal(id) => self.show_terminal(&id),
            Selection::Agent(id) => {
                if state.agents.contains_key(&id) {
                    self.agent.refresh(&state);
                    self.show_page("agent", "", "");
                } else {
                    self.show_page("loading", "Switchyard", "");
                }
            }
        }
        self.search.refresh(&state);
    }

    /// The page of a plain terminal.
    fn show_terminal(self: &Rc<Self>, id: &str) {
        let saved = self
            .ctx
            .view
            .borrow()
            .terminals
            .iter()
            .find(|t| t.id == id)
            .cloned();
        match saved {
            Some(t) => {
                self.plain.show(id);
                self.show_page("terminal", &t.name, &t.folder);
            }
            // Closed from its row, or by its own page.
            None => self.select(Selection::Inbox, None),
        }
    }

    fn show_page(&self, page: &str, title: &str, subtitle: &str) {
        self.stack.set_visible_child_name(page);
        if page == "agent" {
            self.title_stack.set_visible_child_name("agent");
            self.actions_slot.set_visible(true);
            self.content_page.set_title("Agent");
        } else if page == "extensions" {
            self.title_stack.set_visible_child_name("extensions");
            self.actions_slot.set_visible(false);
            self.content_page.set_title("Skills & Plugins");
        } else {
            self.title_stack.set_visible_child_name("plain");
            self.window_title.set_title(title);
            self.window_title.set_subtitle(subtitle);
            self.actions_slot.set_visible(false);
            self.content_page.set_title(if title.is_empty() {
                "Switchyard"
            } else {
                title
            });
        }
    }

    // ----- notifications and tray -----

    fn on_notice(self: &Rc<Self>, notice: &app_core::state::Notice) {
        // The person is already looking at that agent: the banner says it.
        let mut looking = self.window.is_active()
            && matches!((&self.selected(), &notice.session_id), (Selection::Agent(a), Some(b)) if a == b);
        // The banner does not say what became of its pull request: only the open panel does.
        if matches!(
            notice.kind,
            NoticeKind::PullRequestChecks
                | NoticeKind::PullRequestReview
                | NoticeKind::PullRequestReady
                | NoticeKind::PullRequestMerged
        ) {
            looking &= notice
                .session_id
                .as_ref()
                .is_some_and(|id| self.agent.shows_pull_of(id));
        }
        // A proposal is not said on the agent's page.
        if looking && notice.kind != NoticeKind::RoutineProposed {
            return;
        }
        let connector = (notice.kind == switchyard_proto::NoticeKind::ConnectorRefused)
            .then(|| {
                let state = self.ctx.controller.snapshot();
                let problems = match (&state.connectors, &state.settings) {
                    (Connectors::Loaded(list), Some(settings)) => {
                        source_problems(list, &settings.enabled_sources, &chrono::Local::now())
                    }
                    _ => vec![],
                };
                notice_service(notice, &problems)
            })
            .flatten();
        self.notifications.show(notice, connector);
    }

    /// The action of the buttons of a question's notification.
    pub fn answer_action(&self) -> gtk::gio::SimpleAction {
        self.notifications.action()
    }

    pub fn attach_tray(self: &Rc<Self>, handle: TrayHandle) {
        *self.tray.borrow_mut() = Some(handle);
        self.window.set_hide_on_close(true);
        *self.hold.borrow_mut() = Some(self.app.hold());
        self.refresh();
    }

    fn update_tray(&self, state: &AppState) {
        let waiting = state.waiting_count();
        if self.icon_count.replace(waiting) != waiting {
            crate::icon_count::show(&self.app, waiting);
        }
        if let Some(tray) = self.tray.borrow().as_ref() {
            // Calendar and held notifications
            let hold = app_core::calendar::tray_entry(state);
            tray.update(waiting, state.update_menu_entry(), hold);
        }
    }

    pub fn handle_tray(self: &Rc<Self>, command: TrayCommand) {
        match command {
            TrayCommand::ShowWindow => self.window.present(),
            TrayCommand::ShowUpdate => {
                self.ctx.controller.show_update_again();
                self.window.present();
            }
            TrayCommand::RestartApp => self.restart_app(None),
            TrayCommand::Quit => self.quit_app(),
            // Calendar and held notifications
            TrayCommand::Hold(release) => crate::hold_row::hold(&self.ctx, release),
        }
    }

    /// After about 90 seconds without Core the page stops saying "restarting" and says what is wrong.
    fn arm_restart_fallback(self: &Rc<Self>) {
        if self.restart_fallback_armed.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        let seconds = app_core::updates::RESTART_GRACE.as_secs() as u32 + 1;
        glib::timeout_add_seconds_local_once(seconds, move || {
            if let Some(win) = weak.upgrade() {
                win.restart_fallback_armed.set(false);
                win.refresh();
            }
        });
    }

    /// Quits the app, after asking about unsaved edits of a global file. The quit action, Ctrl+Shift+Q,
    /// the tray and the restart after an update all come through here or through the window's close.
    pub fn quit_app(self: &Rc<Self>) {
        self.when_quit_allowed(None, QuitReason::Quit, |win| {
            win.notifications.withdraw_questions();
            // The screen is left with the app.
            win.plan.set_shown(false);
            win.ctx.controller.close_logs_now();
            win.app.quit()
        });
    }

    /// The app has no window to keep it alive: hold it, so the terminals and their agents run on.
    fn keep_running_without_a_window(&self) {
        if self.hold.borrow().is_none() {
            *self.hold.borrow_mut() = Some(self.app.hold());
        }
    }

    /// Runs `then` once the agents are stopped. With the direct terminal, quitting stops them: when
    /// some are working the owner is asked first (Quit or Cancel), then Core is told to stop every
    /// run and the app goes on after its answer, or after 10 seconds. A Core without the direct
    /// terminal runs no agents: nothing is asked or stopped.
    fn stop_agents_then(
        self: &Rc<Self>,
        reason: QuitReason,
        then: impl FnOnce(&Rc<Self>) + 'static,
    ) {
        let state = self.ctx.controller.snapshot();
        // Quitting closes the shells of the plain terminals, with or without Core.
        let mut shells = self.plain.open_count();
        // "Update Now" asked about them already: the restart that follows does not ask again.
        if reason == QuitReason::Update && shells <= self.ctx.shells_agreed.get() {
            shells = 0;
        }
        if !state.direct_terminal() || !state.is_connected() {
            match shells_dialog(reason, shells) {
                None => then(self),
                Some(dialog) => {
                    self.window.present();
                    let win = self.clone();
                    crate::quit::present(&self.window, &dialog, move |answer| match answer {
                        QuitAnswer::Quit => then(&win),
                        QuitAnswer::Cancel => win.declined(reason),
                    });
                }
            }
            return;
        }
        if self.stopping.get() {
            return;
        }
        let win = self.clone();
        let stop = move || {
            let win_done = win.clone();
            win.stopping.set(true);
            win.ctx.toast("Stopping the agents...");
            let (tx, rx) = async_channel::bounded(1);
            win.ctx
                .controller
                .stop_all_runs(reason, STOP_ALL_LIMIT, move |answer| {
                    let _ = tx.send_blocking(answer);
                });
            glib::spawn_future_local(async move {
                // Whatever Core answered, or did not, the app goes on: the terminals closing
                // stops what is left.
                let _ = rx.recv().await;
                win_done.stopping.set(false);
                then(&win_done);
            });
        };
        match quit_dialog(&state, reason, shells) {
            None => stop(),
            Some(dialog) => {
                self.window.present();
                let win = self.clone();
                crate::quit::present(&self.window, &dialog, move |answer| match answer {
                    QuitAnswer::Quit => stop(),
                    // Not quitting after all: the next quit asks about unsaved edits again.
                    QuitAnswer::Cancel => win.declined(reason),
                });
            }
        }
    }

    /// The owner said no to the question before quitting or updating.
    fn declined(&self, reason: QuitReason) {
        self.quit_gate.reset();
        self.restart_pending.set(false);
        self.update_declined.set(reason == QuitReason::Update);
    }

    /// Runs `then` at once when nothing would be lost, otherwise after the owner has answered the
    /// question about the unsaved edits. `Keep Editing` and a save that fails run nothing.
    fn when_quit_allowed(
        self: &Rc<Self>,
        on_ask: Option<&Cell<bool>>,
        reason: QuitReason,
        then: impl FnOnce(&Rc<Self>) + 'static,
    ) {
        // Whatever the owner answered about the edits, the agents are dealt with before `then`.
        let then = move |win: &Rc<Self>| {
            let weak = Rc::downgrade(win);
            win.leaving.ask(&win.ctx, &win.window, move |discard| {
                let Some(win) = weak.upgrade() else { return };
                match discard {
                    true => win.stop_agents_then(reason, then),
                    false => win.declined(reason),
                }
            });
        };
        let files_free = self.quit_gate.request(self.extensions.files.leaving()) == QuitStep::Quit;
        if let Some(asked) = on_ask {
            let asks = !files_free || !crate::leaving::unsaved(&self.ctx).is_empty();
            if asks && asked.replace(true) {
                return;
            }
        }
        if files_free {
            // The question about typed words needs its window.
            if !crate::leaving::unsaved(&self.ctx).is_empty() {
                self.window.present();
            }
            then(self);
            return;
        }
        let win = self.clone();
        self.window.present();
        self.extensions.files.confirm_leave(move || {
            win.quit_gate.answered();
            then(&win);
        });
    }

    /// Starts the installed app again and quits this one. `version` is the Core version the app is
    /// restarting for on its own; it is remembered so the same version never restarts it twice.
    fn restart_app(self: &Rc<Self>, version: Option<String>) {
        if self.relaunching.get() {
            return;
        }
        // The restart that came by itself was said no to: only the banner's button asks again.
        if version.is_some() && self.update_declined.get() {
            return;
        }
        if version.is_none() {
            self.update_declined.set(false);
        } else if self.restart_pending.replace(true) {
            return;
        }
        // An automatic restart asks only once: after "Keep Editing" the owner restarts it from the banner.
        let asked = version.is_some().then_some(&self.restart_asked);
        self.when_quit_allowed(asked, QuitReason::Update, move |win| {
            win.restart_now(version)
        });
    }

    fn restart_now(self: &Rc<Self>, version: Option<String>) {
        if self.relaunching.replace(true) {
            return;
        }
        let on_its_own = version.is_some();
        // The view state is written to disk before the new process reads them.
        self.remember_window(&self.window);
        if let Some(version) = version {
            self.ctx.view.borrow_mut().relaunched_for = Some(version);
        }
        self.ctx.save_view();
        match crate::updates::start_again_after_exit() {
            Ok(()) => {
                self.plan.set_shown(false);
                self.notifications.withdraw_questions();
                self.app.quit()
            }
            Err(message) => {
                self.quit_gate.reset();
                self.restart_pending.set(false);
                // An automatic restart that failed is not tried again on every refresh.
                self.relaunching.set(on_its_own);
                self.ctx
                    .toast(&format!("Could not restart Switchyard: {message}"));
            }
        }
    }

    /// The agent's page, at its question.
    fn ask(self: &Rc<Self>, id: String, from_search: bool) {
        self.window.present();
        self.select(Selection::Agent(id), None);
        // Once the page is on show.
        let agent = self.agent.clone();
        glib::idle_add_local_once(move || match from_search {
            true => agent.open_question_from_search(),
            false => agent.open_question(),
        });
    }

    /// The agent is shown, and then its menu of the other engines opens, as from "+".
    fn open_engine_menu(self: &Rc<Self>, id: String) {
        self.window.present();
        self.select(Selection::Agent(id.clone()), None);
        let agent = self.agent.clone();
        glib::idle_add_local_once(move || agent.open_engine_menu(&id));
    }

    pub fn command(&self, command: UiCommand) {
        self.ctx.command(command);
    }
}

use std::sync::Arc;

fn later(ms: u64, then: impl FnOnce() + 'static) {
    glib::timeout_add_local_once(std::time::Duration::from_millis(ms), then);
}

/// The first widget with that name, for the screens that fill in a form.
fn find(root: &gtk::Widget, name: &str) -> Option<gtk::Widget> {
    let mut child = root.first_child();
    while let Some(widget) = child {
        if widget.widget_name() == name {
            return Some(widget);
        }
        if let Some(found) = find(&widget, name) {
            return Some(found);
        }
        child = widget.next_sibling();
    }
    None
}

/// For screenshots: the widget of that name is scrolled into view.
fn scroll_to(root: &gtk::Widget, name: &str) {
    let Some(widget) = find(root, name) else {
        return;
    };
    let scroller = widget
        .ancestor(gtk::ScrolledWindow::static_type())
        .and_downcast::<gtk::ScrolledWindow>();
    if let Some(scroller) = scroller {
        let adjustment = scroller.vadjustment();
        let inside = scroller.child().and_then(|c| widget.compute_bounds(&c));
        if let Some(bounds) = inside {
            let bottom = f64::from(bounds.y() + bounds.height()) + adjustment.value();
            adjustment.set_value(bottom - adjustment.page_size() + 40.0);
        }
    }
}

fn click(root: &gtk::Widget, name: &str) {
    if let Some(button) = find(root, name).and_downcast::<gtk::Button>() {
        button.emit_clicked();
    }
}

#[cfg(test)]
mod away_tests {
    use super::away;
    use gtk::gdk::ToplevelState;

    #[test]
    fn minimised_and_suspended_are_away() {
        assert!(away(ToplevelState::MINIMIZED | ToplevelState::FOCUSED));
        assert!(away(ToplevelState::SUSPENDED));
        assert!(!away(ToplevelState::MAXIMIZED | ToplevelState::FOCUSED));
    }
}
