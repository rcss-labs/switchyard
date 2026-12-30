//! Shared handle every view gets: the controller, a way to run calls and update the UI from the
//! GTK main loop, toasts for errors, and a command channel to the main window.

use app_core::controller::Controller;
use app_core::viewstate::ViewState;
use app_core::{RpcError, RpcResult};
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::cell::RefCell;
use std::collections::hash_map::DefaultHasher;
use std::fmt::Debug;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::rc::Rc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SettingsPage {
    General,
    Sources,
    Agents,
    Credentials,
    Hosts,
    Connections,
    FinishDefaults,
    Templates,
    Disk,
    Obsidian,
    Telemetry,
}

impl SettingsPage {
    pub const ALL: [SettingsPage; 11] = [
        SettingsPage::General,
        SettingsPage::Sources,
        SettingsPage::Agents,
        SettingsPage::Credentials,
        SettingsPage::Hosts,
        SettingsPage::Connections,
        SettingsPage::FinishDefaults,
        SettingsPage::Templates,
        SettingsPage::Disk,
        SettingsPage::Obsidian,
        SettingsPage::Telemetry,
    ];
    /// As the jump field lists it.
    pub fn title(self) -> &'static str {
        match self {
            SettingsPage::General => "General",
            SettingsPage::Sources => "Sources",
            SettingsPage::Agents => "Agents",
            SettingsPage::Credentials => "Credentials",
            SettingsPage::Hosts => "Hosts",
            SettingsPage::Connections => "Connections",
            SettingsPage::FinishDefaults => "Finish defaults",
            SettingsPage::Templates => "Templates",
            SettingsPage::Disk => "Free disk space",
            SettingsPage::Obsidian => "Obsidian export",
            SettingsPage::Telemetry => "Telemetry",
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            SettingsPage::General => "general",
            SettingsPage::Sources => "sources",
            SettingsPage::Agents => "agents",
            SettingsPage::Credentials => "credentials",
            SettingsPage::Hosts => "hosts",
            SettingsPage::Connections => "connections",
            SettingsPage::FinishDefaults => "finish",
            SettingsPage::Templates => "templates",
            SettingsPage::Disk => "disk",
            SettingsPage::Obsidian => "obsidian",
            SettingsPage::Telemetry => "telemetry",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            SettingsPage::General => "General",
            SettingsPage::Sources => "Sources",
            SettingsPage::Agents => "Agents",
            SettingsPage::Credentials => "Credentials",
            SettingsPage::Hosts => "Hosts",
            SettingsPage::Connections => "Connections",
            SettingsPage::FinishDefaults => "Finish defaults",
            SettingsPage::Templates => "Templates",
            SettingsPage::Disk => "Disk",
            SettingsPage::Obsidian => "Obsidian export",
            SettingsPage::Telemetry => "Telemetry",
        }
    }
    /// The pages this Core has something for.
    pub fn offered(state: &app_core::state::AppState) -> Vec<SettingsPage> {
        let all = SettingsPage::ALL.into_iter();
        all.filter(|p| *p != SettingsPage::Disk || state.disk.supported)
            .filter(|p| {
                *p != SettingsPage::Connections
                    || state.has(switchyard_proto::CAPABILITY_SAVED_SERVERS)
            })
            .filter(|p| {
                *p != SettingsPage::Telemetry || app_core::telemetry::supported(&state.capabilities)
            })
            .collect()
    }
    pub fn from_name(name: &str) -> Option<SettingsPage> {
        SettingsPage::ALL.into_iter().find(|p| p.name() == name)
    }
}

/// Requests from any widget to the main window.
#[derive(Debug, Clone)]
pub enum UiCommand {
    OpenInbox,
    OpenSearch,
    /// The pull request panel of this agent was opened.
    PullShown(String),
    OpenQuestions,
    /// The files that two agents change.
    OpenCollisions,
    /// The agent with the dropdown of its question open.
    AskAgent(String),
    /// The agent with the menu of the other engines opened, from the agent's menu.
    OpenEngineMenu(String),
    /// The agent at its terminal, with a panel over it when one is named.
    OpenAgent(String, Option<app_core::panel::Panel>),
    OpenSettings(SettingsPage),
    /// The settings at the card of a connector.
    OpenConnector(app_core::connectors::Service),
    OpenExtensions,
    /// Skills & Plugins on its "Global files" tab.
    OpenGlobalFiles,
    OpenUsage,
    OpenMachine,
    OpenBranches,
    OpenPlan,
    OpenBoards,
    /// The page "Routines" at the routine of this name, which an agent proposes something for.
    OpenRoutine(String),
    OpenRoutines,
    OpenTimeline,
    OpenLogs,
    /// A file, on this computer or a host, in the reader for big logs.
    ReadLog(String, Option<String>),
    /// A tunnel to a port of a host, and the browser: host, target as the host sees it, port.
    OpenHere(String, Option<String>, u16),
    /// The agent with this subagent chosen in its panel.
    OpenWorker(String, String),
    UsagePeriod(u32),
    UsageMetric(app_core::usage::Metric),
    UsageSplit(app_core::modelusage::Split),
    MachinePeriod(switchyard_proto::MachinePeriod),
    NewAgent,
    /// A plain terminal in the home folder, or in a folder the owner chooses first.
    NewTerminal,
    NewTerminalInFolder,
    OpenTerminal(String),
    RenameTerminal(String),
    CloseTerminal(String),
    /// The agent at its question, asked for by the desktop's search: the keys that brought the
    /// app up may still be held.
    AskFromSearch(String),
    /// The Inbox on this item.
    OpenItem(String),
    /// The new agent sheet with these words as its first prompt.
    NewAgentWith(String),
    /// The new agent sheet with this template chosen.
    NewAgentFromTemplate(String),
    /// A template made of this agent, for the owner to name.
    SaveAsTemplate(String),
    /// "What agents should know" of the project at this path.
    Teach(String),
    /// Ask, then take these finished agents off the list (files are never deleted).
    RemoveAgents(Vec<String>),
    SendToAgent(String),
    /// "Tell the agent" on the card of a bundle: the agent, then the bundle.
    TellBundle(String, String),
    FocusSearch,
    Refresh,
    /// Start the app again, after an update replaced its files.
    RestartApp,
}

pub struct Ctx {
    pub controller: Controller,
    commands: async_channel::Sender<UiCommand>,
    pub toasts: adw::ToastOverlay,
    /// The fields that take the address of a pull request: what is typed there is asked about
    /// before the app goes.
    pub addresses: std::cell::RefCell<Vec<gtk::glib::WeakRef<gtk::Editable>>>,
    /// The toasts so far, for the tests.
    #[cfg(test)]
    pub said: std::cell::RefCell<Vec<String>>,
    /// The commands so far, for the tests.
    #[cfg(test)]
    pub commanded: std::cell::RefCell<Vec<String>>,
    /// What is remembered between runs (selection, filters, sizes).
    pub view: RefCell<ViewState>,
    view_path: PathBuf,
    /// A field that was asked for on another page, and gets the keyboard there.
    pub tell_focus: RefCell<Option<String>>,
    /// The words written for agents and not sent.
    pub tells: RefCell<app_core::tell::Tells>,
    /// What is typed on inbox items and what is being sent, by item.
    pub actions: RefCell<app_core::itemactions::ItemActions>,
    /// The templates and what was changed of them and not saved.
    pub templates: RefCell<app_core::templates::Editing>,
    /// The questions to tickets: what was changed of them and what is being sent.
    pub asks: RefCell<app_core::ready::Asks>,
    /// Changed lines of "What agents should know".
    pub teach: RefCell<app_core::teach::Drafts>,
    /// The files of every open form that starts an agent.
    pub files: RefCell<Vec<std::rc::Weak<RefCell<app_core::attach::FileSet>>>>,
    /// Files the next form starts with, for screenshots.
    pub screen_files: RefCell<Vec<PathBuf>>,
    /// Files on their way into running agents.
    pub giving: RefCell<app_core::attach::Giving>,
    /// How many plain terminals have a shell running: what an update or a restart ends.
    pub open_shells: std::cell::Cell<usize>,
    /// How many shells the owner agreed to end with an update: the restart that follows does not ask again
    /// unless more are open by then.
    pub shells_agreed: std::cell::Cell<usize>,
}

impl Ctx {
    pub fn new(
        controller: Controller,
        commands: async_channel::Sender<UiCommand>,
        toasts: adw::ToastOverlay,
        view: ViewState,
        view_path: PathBuf,
    ) -> Self {
        Ctx {
            controller,
            commands,
            toasts,
            addresses: Default::default(),
            #[cfg(test)]
            said: Default::default(),
            #[cfg(test)]
            commanded: Default::default(),
            view: RefCell::new(view),
            view_path,
            tell_focus: RefCell::default(),
            tells: RefCell::default(),
            actions: RefCell::default(),
            templates: RefCell::default(),
            asks: RefCell::default(),
            teach: RefCell::default(),
            files: RefCell::default(),
            screen_files: RefCell::default(),
            giving: RefCell::default(),
            open_shells: Default::default(),
            shells_agreed: Default::default(),
        }
    }

    /// An empty set of files for one form; while it holds any, quitting asks first.
    pub fn new_files(&self) -> Rc<RefCell<app_core::attach::FileSet>> {
        let files = Rc::default();
        let mut all = self.files.borrow_mut();
        all.retain(|set| set.strong_count() > 0);
        all.push(Rc::downgrade(&files));
        files
    }

    pub fn save_view(&self) {
        let _ = self.view.borrow().save(&self.view_path);
    }

    pub fn command(&self, command: UiCommand) {
        #[cfg(test)]
        self.commanded.borrow_mut().push(format!("{command:?}"));
        let _ = self.commands.try_send(command);
    }

    /// A call to Core. `then` runs on the main loop.
    pub fn call<T: DeserializeOwned + Send + 'static>(
        &self,
        method: &str,
        params: Value,
        then: impl FnOnce(RpcResult<T>) + 'static,
    ) {
        let controller = self.controller.clone();
        let method = method.to_string();
        on_main(move |done| controller.request(&method, params, done), then);
    }

    pub fn toast(&self, text: &str) {
        #[cfg(test)]
        self.said.borrow_mut().push(text.to_string());
        let toast = adw::Toast::new(text);
        // Names and error texts come from outside: plain text, never markup.
        toast.set_use_markup(false);
        toast.set_timeout(5);
        self.toasts.add_toast(toast);
    }

    pub fn report(&self, error: &RpcError) {
        self.toast(&error.user_message());
    }

    /// Runs `then` with the value, or shows the error as a toast.
    pub fn handle<T>(&self, result: RpcResult<T>, then: impl FnOnce(T)) {
        match result {
            Ok(value) => then(value),
            Err(e) => self.report(&e),
        }
    }
}

/// Starts work that finishes on another thread and runs `then` on the GTK main loop.
pub fn on_main<T: Send + 'static>(
    start: impl FnOnce(Box<dyn FnOnce(RpcResult<T>) + Send>),
    then: impl FnOnce(RpcResult<T>) + 'static,
) {
    let (tx, rx) = async_channel::bounded(1);
    start(Box::new(move |result| {
        let _ = tx.send_blocking(result);
    }));
    gtk::glib::spawn_future_local(async move {
        if let Ok(result) = rx.recv().await {
            then(result);
        }
    });
}

/// Hash of anything printable, used to skip rebuilding a widget whose data did not change.
pub fn signature<T: Debug>(value: &T) -> u64 {
    let mut hasher = DefaultHasher::new();
    format!("{value:?}").hash(&mut hasher);
    hasher.finish()
}
