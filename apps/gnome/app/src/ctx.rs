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
use switchyard_proto::AgentKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Tab {
    Terminal,
    Brief,
    Plan,
    Diff,
    Approvals,
    Rules,
    Info,
}

impl Tab {
    pub const ALL: [Tab; 7] = [
        Tab::Terminal,
        Tab::Brief,
        Tab::Plan,
        Tab::Diff,
        Tab::Approvals,
        Tab::Rules,
        Tab::Info,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Tab::Terminal => "terminal",
            Tab::Brief => "brief",
            Tab::Plan => "plan",
            Tab::Diff => "diff",
            Tab::Approvals => "approvals",
            Tab::Rules => "rules",
            Tab::Info => "info",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Tab::Terminal => "Terminal",
            Tab::Brief => "Brief",
            Tab::Plan => "Plan",
            Tab::Diff => "Diff",
            Tab::Approvals => "Approvals",
            Tab::Rules => "Rules",
            Tab::Info => "Info",
        }
    }
    pub fn from_name(name: &str) -> Option<Tab> {
        Tab::ALL.into_iter().find(|t| t.name() == name)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SettingsPage {
    General,
    Sources,
    Agents,
    Policies,
    Credentials,
    Hosts,
    FinishDefaults,
    Obsidian,
}

impl SettingsPage {
    pub const ALL: [SettingsPage; 8] = [
        SettingsPage::General,
        SettingsPage::Sources,
        SettingsPage::Agents,
        SettingsPage::Policies,
        SettingsPage::Credentials,
        SettingsPage::Hosts,
        SettingsPage::FinishDefaults,
        SettingsPage::Obsidian,
    ];
    pub fn name(self) -> &'static str {
        match self {
            SettingsPage::General => "general",
            SettingsPage::Sources => "sources",
            SettingsPage::Agents => "agents",
            SettingsPage::Policies => "policies",
            SettingsPage::Credentials => "credentials",
            SettingsPage::Hosts => "hosts",
            SettingsPage::FinishDefaults => "finish",
            SettingsPage::Obsidian => "obsidian",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            SettingsPage::General => "General",
            SettingsPage::Sources => "Sources",
            SettingsPage::Agents => "Agents",
            SettingsPage::Policies => "Policies",
            SettingsPage::Credentials => "Credentials",
            SettingsPage::Hosts => "Hosts",
            SettingsPage::FinishDefaults => "Finish defaults",
            SettingsPage::Obsidian => "Obsidian export",
        }
    }
    pub fn from_name(name: &str) -> Option<SettingsPage> {
        SettingsPage::ALL.into_iter().find(|p| p.name() == name)
    }
}

/// Requests from any widget to the main window.
#[derive(Debug, Clone)]
pub enum UiCommand {
    OpenInbox,
    OpenAgent(String, Option<Tab>),
    OpenSettings(SettingsPage),
    OpenExtensions,
    /// Skills & Plugins on its "Global files" tab.
    OpenGlobalFiles,
    OpenUsage,
    OpenMachine,
    UsagePeriod(u32),
    UsageMetric(app_core::usage::Metric),
    UsageSplit(app_core::modelusage::Split),
    MachinePeriod(switchyard_proto::MachinePeriod),
    NewAgent,
    /// Ask, then take these finished agents off the list (files are never deleted).
    RemoveAgents(Vec<String>),
    SendToAgent(String),
    FocusSearch,
    Refresh,
    /// Start the app again, after an update replaced its files.
    RestartApp,
}

pub struct Ctx {
    pub controller: Controller,
    commands: async_channel::Sender<UiCommand>,
    pub toasts: adw::ToastOverlay,
    /// What is remembered between runs (selection, tab per agent, filters, sizes).
    pub view: RefCell<ViewState>,
    view_path: PathBuf,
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
            view: RefCell::new(view),
            view_path,
        }
    }

    pub fn save_view(&self) {
        let _ = self.view.borrow().save(&self.view_path);
    }

    pub fn command(&self, command: UiCommand) {
        let _ = self.commands.try_send(command);
    }

    /// A call that needs no admin token. `then` runs on the main loop.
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

    /// What the sandbox cannot cover for an agent (and host). Empty when Core cannot say.
    pub fn known_gaps(
        &self,
        agent: AgentKind,
        host: Option<String>,
        then: impl FnOnce(Vec<String>) + 'static,
    ) {
        let controller = self.controller.clone();
        on_main(
            move |done| controller.known_gaps(agent, host.as_deref(), move |gaps| done(Ok(gaps))),
            move |result| then(result.unwrap_or_default()),
        );
    }

    /// A call that asks the person to confirm admin access first.
    pub fn call_admin<T: DeserializeOwned + Send + 'static>(
        &self,
        method: &str,
        params: Value,
        then: impl FnOnce(RpcResult<T>) + 'static,
    ) {
        let controller = self.controller.clone();
        let method = method.to_string();
        on_main(
            move |done| controller.request_admin(&method, params, done),
            then,
        );
    }

    pub fn toast(&self, text: &str) {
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
