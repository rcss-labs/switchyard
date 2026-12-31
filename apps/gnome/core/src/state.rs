//! Everything the UI shows, kept in one place and updated from list results and pushed events.
//! No GTK and no I/O: the controller feeds it, the views read snapshots of it.

use crate::agent_kinds::{CliRow, Defaults, Kind, ProgramRow};
use crate::api_types::Template;
use crate::api_types::{Credential, ToolFile, UsageHistory};
use crate::questions::finished_turn;
use crate::updates::{self, Banner, UpdateMenuEntry, UpdateUi};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Instant;
use switchyard_proto::*;

#[derive(Debug, Clone, PartialEq)]
pub enum Connection {
    Connecting,
    Connected { version: String },
    Disconnected { error: String },
}

/// Which list a load error belongs to, so a screen can say what failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Area {
    Agents,
    Inbox,
    Hosts,
    Settings,
    Repos,
    Credentials,
    Connectors,
    Usage,
    Extensions,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Connectors {
    /// Not asked yet.
    Unknown,
    /// Core predates `connectors.list`; the UI explains instead of offering token entry.
    Unsupported,
    Loaded(Vec<ConnectorStatus>),
}

/// An answer of a method that may be missing from an older Core. Big answers sit behind an `Arc`, so
/// taking a snapshot of the state stays cheap.
#[derive(Debug, Clone, PartialEq)]
pub enum Remote<T> {
    NotAsked,
    Loaded(Arc<T>),
    /// Core predates the method (-32601): the screen says so in a plain sentence.
    Unsupported,
    /// Core answered with an error, in words for the owner.
    Failed(String),
    /// The last answer was good but the newest one failed: the old figures stay, with the reason.
    Stale(Arc<T>, String),
}

impl<T> Remote<T> {
    /// The figures to show: the latest answer, or the last good one when the newest failed.
    pub fn loaded(&self) -> Option<&T> {
        match self {
            Remote::Loaded(value) | Remote::Stale(value, _) => Some(value),
            _ => None,
        }
    }

    /// Why the figures shown are old.
    pub fn stale_reason(&self) -> Option<&str> {
        match self {
            Remote::Stale(_, reason) => Some(reason),
            _ => None,
        }
    }
}

/// Which `claude` and `codex` this computer uses (`agents.programs`). Asked only when Settings opens.
#[derive(Debug, Clone, PartialEq)]
pub enum Programs {
    Unknown,
    /// Asked; the first answer can take seconds.
    Loading,
    /// Core predates `agents.programs`; Settings hides the line, not the path entries.
    Unsupported,
    Failed(String),
    Loaded(Vec<ProgramRow>),
}

/// What only the fake Core says it can do.
pub const CAPABILITY_FAKE: &str = "fake";

/// What was read about one item of the inbox. The list has only the short form of an item.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Reading {
    /// `inbox.open` was asked and has not answered.
    pub opening: bool,
    /// Why the source, or Core, did not answer.
    pub error: Option<String>,
    /// What had changed when the owner opened the item: opening marks it seen, and Core forgets it.
    pub changes: Vec<String>,
    pub detail: Option<ItemDetail>,
    /// The number of the latest question: an earlier answer is dropped.
    pub(crate) asked: u64,
    pub(crate) listed: Option<Listed>,
    /// The list says that the item changed since it was read.
    pub(crate) stale: bool,
}

/// What of an item in the list says that its details are out of date. Seeing it is no such change.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Listed {
    updated_at: chrono::DateTime<chrono::Utc>,
    title: String,
    body: String,
    status: String,
    chips: Vec<ItemChip>,
    digest: Option<Digest>,
}

impl From<&SourceItem> for Listed {
    fn from(item: &SourceItem) -> Self {
        let detail = item.detail.as_ref();
        Listed {
            updated_at: item.updated_at,
            title: item.title.clone(),
            body: item.body.clone(),
            status: item.status.clone(),
            chips: detail.map(|d| d.chips.clone()).unwrap_or_default(),
            digest: detail.and_then(|d| d.digest.clone()),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AppState {
    pub connection: Connection,
    /// How often a connection to Core was made: what failed on an earlier one can be asked again.
    pub connections: u64,
    /// What Core said it can do in `system.ping`; empty for an older Core.
    pub capabilities: Vec<String>,
    /// The six instruments on agents: what is shown of them.
    pub insight: crate::insight::Insight,
    /// The chosen Jira boards, read while their page is shown. `None` before the first answer.
    pub boards: Option<Vec<switchyard_proto::BoardView>>,
    /// Why the boards could not be listed; the older ones stay.
    pub boards_error: Option<String>,
    pub(crate) boards_asked: u64,
    /// Tickets being moved, and those for which the status is still to be chosen.
    pub board_moves: crate::boards::Moves,
    /// What the plan screen shows; read only while it is on screen.
    pub plan: Option<std::sync::Arc<crate::plan::Read>>,
    /// Why the plan could not be read; its screen says it.
    pub plan_error: Option<String>,
    pub tunnels: Option<std::sync::Arc<crate::tunnels::Read>>,
    /// The servers of the agent whose panel is on screen.
    pub servers: crate::servers::Part,
    pub routines: crate::routines::Part,
    /// The logs this app has open, and the search of each.
    pub logs: BTreeMap<String, std::sync::Arc<switchyard_proto::logs::LogFile>>,
    pub log_filters: BTreeMap<String, std::sync::Arc<switchyard_proto::logs::LogFilter>>,
    /// Logs that Core no longer holds: their reader opens them again.
    pub logs_gone: std::collections::BTreeSet<String>,
    pub disk: crate::copies::Disk,
    pub agents: BTreeMap<String, Session>,
    pub inbox: Vec<SourceItem>,
    /// What `inbox.open` answered about the items the owner looked at.
    pub readings: BTreeMap<String, Reading>,
    /// False once this Core said that it cannot open items; asked again after a new connection.
    pub open_supported: bool,
    /// Counts what was changed in the inbox from here: a list asked for before is out of date.
    pub(crate) inbox_edits: u64,
    /// The checks of inbox items, and how many events each had: a later answer of an earlier
    /// question does not go over what an event brought.
    pub ticket_checks: BTreeMap<String, TicketCheck>,
    pub(crate) check_events: BTreeMap<String, u64>,
    /// "What agents should know", by project.
    pub teach: BTreeMap<String, TeachView>,
    /// How many entries of a project wait for the owner.
    pub teach_open: BTreeMap<String, u32>,
    /// Why the last `teach.list` or `teach.look` of a project failed.
    pub teach_problems: BTreeMap<String, String>,
    /// The number of the last call for a project, and of the newest answer taken.
    pub(crate) teach_calls: BTreeMap<String, (u64, u64)>,
    /// The number of the newest list that was taken.
    pub(crate) inbox_list: u64,
    pub hosts: Vec<Host>,
    pub settings: Option<Settings>,
    /// Core's answer to `settings.get` had the field `remote_control`. An older Core has no such setting,
    /// and serde fills in its default, so only the raw answer can tell. Without it no screen offers the
    /// switch.
    pub remote_control_known: bool,
    /// Core's answer to `settings.get` had the field `yumdrake_everyone`. An older Core has no such
    /// setting, and serde fills in its default. Without it no screen offers the choice of whose failed runs.
    pub yumdrake_everyone_known: bool,
    pub repos: Vec<RepoConfig>,
    pub credentials: Vec<Credential>,
    pub connectors: Connectors,
    // Calendar and held notifications
    pub calendar: crate::calendar::CalendarState,
    /// What `aws.profiles` last answered; only a Core with `aws_inbox` is asked.
    pub aws: Option<AwsProfiles>,
    /// Why it could not be read the last time.
    pub aws_error: Option<String>,
    /// The number of the question `aws` answers.
    pub(crate) aws_at: u64,
    /// Of the last answer that could be read, and of the last save of `Settings.aws`.
    pub(crate) aws_ok_at: u64,
    pub(crate) aws_saved_at: u64,
    /// False: a Core without `connectors.connect`, which saves without asking the service.
    pub connect_supported: bool,
    /// The number of the question `connectors` answers.
    pub(crate) connectors_at: u64,
    pub programs: Programs,
    /// What `agents.kinds` said; empty for a Core without OpenCode (see `agent_kinds::offered`).
    pub agent_kinds: Vec<Kind>,
    /// The default agents the shared types cannot name.
    pub kind_defaults: Defaults,
    /// What `hosts.check` said about this computer, asked with `programs` by a Core with OpenCode.
    pub local_check: Option<Vec<CliRow>>,
    pub usage: Option<UsageSummary>,
    pub extensions: Vec<Extension>,
    pub marketplaces: Vec<Marketplace>,
    /// What the last `extensions.list`, `extensions.available` or `marketplaces.list` could not read.
    pub extension_warnings: Vec<String>,
    /// `usage.history` for the Usage screen, asked when it opens or its period changes.
    pub history: Remote<UsageHistory>,
    /// The number of days `history` was asked for.
    pub history_days: u32,
    /// `usage.history` for twice the days (at most 366): the period and the one before it, which is only
    /// compared with. Asked next to `history`, so the figures of the page do not depend on it.
    pub history_with_before: Remote<UsageHistory>,
    /// `templates.list`.
    pub templates: Remote<Vec<Template>>,
    /// The last list asked for, and the changes made from here: a list asked before a change
    /// may be the one from before it.
    pub(crate) templates_asked: u64,
    pub(crate) templates_changes: u64,
    /// `machine.status` for the Machine screen, asked every ten seconds while it is shown.
    pub machine: Remote<MachineStatus>,
    pub machine_period: MachinePeriod,
    /// `tool_files.list` for the Global files tab.
    pub tool_files: Remote<Vec<ToolFile>>,
    /// Core predates the skills and plugins methods: the page explains instead of listing.
    pub extensions_unsupported: bool,
    /// Core knows `sessions.answer`: the orange bar of a waiting agent opens.
    pub answers_supported: bool,
    pub load_errors: BTreeMap<Area, String>,
    /// What the updater says; None until the first answer, and always None when unsupported.
    pub update: Option<UpdateStatus>,
    /// Core predates the update methods: no update UI at all.
    pub updates_unsupported: bool,
    /// What this run of the app did about updates (pressed "Update Now", "Later", restarting).
    pub update_ui: UpdateUi,
    /// Bumped whenever a list is replaced, so a screen can tell a first load from "still empty".
    pub loaded_once: bool,
    /// None until asked; Some(false) when Core predates `sessions.remove`: nothing is offered.
    pub remove_supported: Option<bool>,
    /// Core knows `projects.*` and `sessions.pin`: pin and colour are offered.
    pub projects_supported: bool,
    /// The colour of each project that has one, by `repo_path`; "" is Scratch.
    pub project_colors: BTreeMap<String, ProjectColor>,
    /// What Core said last about the pull request of each agent (`pulls.*`).
    pub pulls: BTreeMap<String, PullView>,
    /// Counts the changes that did not come as the answer to a question, so that an answer asked
    /// before one is dropped.
    pub(crate) pull_versions: BTreeMap<String, u64>,
    pub(crate) search_version: u64,
    /// `collisions.list` and `collisions.notes`, and the number of the call they answer.
    pub collisions: Vec<Collision>,
    pub collision_notes: Vec<String>,
    pub(crate) collisions_at: u64,
    /// `limits.get`, or what `limits_changed` said since.
    pub limits: Option<Limits>,
    pub(crate) limits_version: u64,
    /// How the search index is doing, once Core has said.
    pub search_status: Option<SearchStatus>,
}

/// Something worth a native notification, produced while applying an event.
#[derive(Debug, Clone, PartialEq)]
pub struct Notice {
    pub kind: NoticeKind,
    pub title: String,
    pub body: String,
    pub session_id: Option<String>,
    /// Of `connector_refused`, when Core says which.
    pub connector: Option<String>,
    /// Of `waiting_on_you`, when a question is open.
    pub question_id: Option<String>,
}

impl Default for AppState {
    fn default() -> Self {
        AppState {
            insight: Default::default(),
            connection: Connection::Connecting,
            connections: 0,
            disk: Default::default(),
            capabilities: vec![],
            boards: None,
            boards_error: None,
            board_moves: Default::default(),
            boards_asked: 0,
            plan: None,
            plan_error: None,
            tunnels: None,
            servers: Default::default(),
            routines: Default::default(),
            logs: BTreeMap::new(),
            log_filters: BTreeMap::new(),
            logs_gone: Default::default(),
            agents: BTreeMap::new(),
            inbox: vec![],
            readings: BTreeMap::new(),
            open_supported: true,
            inbox_edits: 0,
            inbox_list: 0,
            ticket_checks: BTreeMap::new(),
            check_events: BTreeMap::new(),
            teach: BTreeMap::new(),
            teach_open: BTreeMap::new(),
            teach_problems: BTreeMap::new(),
            teach_calls: BTreeMap::new(),
            hosts: vec![],
            settings: None,
            repos: vec![],
            credentials: vec![],
            connectors: Connectors::Unknown,
            calendar: Default::default(),
            aws: None,
            aws_error: None,
            aws_at: 0,
            aws_ok_at: 0,
            aws_saved_at: 0,
            connect_supported: true,
            connectors_at: 0,
            programs: Programs::Unknown,
            agent_kinds: Vec::new(),
            kind_defaults: Defaults::default(),
            local_check: None,
            usage: None,
            extensions: vec![],
            marketplaces: vec![],
            extension_warnings: vec![],
            history: Remote::NotAsked,
            history_days: 30,
            history_with_before: Remote::NotAsked,
            remote_control_known: false,
            yumdrake_everyone_known: false,
            machine: Remote::NotAsked,
            machine_period: MachinePeriod::Hour,
            tool_files: Remote::NotAsked,
            templates: Remote::NotAsked,
            templates_asked: 0,
            templates_changes: 0,
            extensions_unsupported: false,
            answers_supported: false,
            load_errors: BTreeMap::new(),
            update: None,
            updates_unsupported: false,
            update_ui: UpdateUi::default(),
            loaded_once: false,
            remove_supported: None,
            projects_supported: false,
            project_colors: BTreeMap::new(),
            pulls: BTreeMap::new(),
            pull_versions: BTreeMap::new(),
            search_version: 0,
            collisions: vec![],
            collision_notes: vec![],
            collisions_at: 0,
            limits: None,
            limits_version: 0,
            search_status: None,
        }
    }
}

impl AppState {
    /// The agent a new one gets unless its repository says otherwise.
    pub fn default_agent(&self) -> Kind {
        let settings = self.settings.clone().unwrap_or_default();
        self.kind_defaults.of_settings(&settings)
    }

    /// Core runs agents in the app's own terminals . Without this the app can only say that the Core is too old.
    pub fn has(&self, capability: &str) -> bool {
        self.capabilities.iter().any(|c| c == capability)
    }

    pub fn direct_terminal(&self) -> bool {
        self.capabilities
            .iter()
            .any(|c| c == switchyard_proto::CAPABILITY_DIRECT_TERMINAL)
    }

    /// Core is the fake one of the tests and screenshots: only then may `--screen` act.
    pub fn demo_core(&self) -> bool {
        self.capabilities.iter().any(|c| c == CAPABILITY_FAKE)
    }

    pub fn is_connected(&self) -> bool {
        matches!(self.connection, Connection::Connected { .. })
    }

    pub fn set_agents(&mut self, sessions: Vec<Session>) {
        self.agents = sessions.into_iter().map(|s| (s.id.clone(), s)).collect();
    }

    /// Every agent that waits for the owner, except finished turns: the number on the app's icon
    /// and on the tray, and the lines of the Questions page.
    pub fn waiting_count(&self) -> usize {
        self.agents
            .values()
            .filter(|s| s.state == SessionState::WaitingOnMe && !finished_turn(s))
            .count()
    }

    pub fn inbox_unseen(&self) -> usize {
        self.inbox
            .iter()
            .filter(|i| !i.seen && !i.dismissed)
            .count()
    }

    /// The item as its page shows it: what the list says now, with everything that was read of it.
    pub fn shown_item(&self, id: &str) -> Option<SourceItem> {
        let mut item = self.inbox.iter().find(|i| i.id == id)?.clone();
        if let Some(detail) = self.readings.get(id).and_then(|r| r.detail.clone()) {
            item.detail = Some(detail);
        }
        Some(item)
    }

    /// An item that was read, and that the list since says is different, such as a summary that is ready.
    pub fn is_stale(&self, id: &str) -> bool {
        self.readings.get(id).is_some_and(|r| r.stale)
    }

    /// Takes a new list of the inbox.
    pub(crate) fn set_inbox(&mut self, items: Vec<SourceItem>) {
        self.inbox = items;
        for item in &self.inbox {
            if let Some(reading) = self.readings.get_mut(&item.id) {
                let listed = Some(Listed::from(item));
                if reading.listed != listed {
                    reading.listed = listed;
                    reading.stale = true;
                }
            }
        }
    }

    /// Puts an answer about one item in its place. It never brings back an item that left the list.
    pub(crate) fn keep_opened(&mut self, mut item: SourceItem) {
        let Some(slot) = self.inbox.iter_mut().find(|i| i.id == item.id) else {
            return;
        };
        item.dismissed |= slot.dismissed;
        if let Some(reading) = self.readings.get_mut(&item.id) {
            // An answer without sections does not throw away what was read before.
            if let Some(detail) = item.detail.clone() {
                if !detail.sections.is_empty()
                    || !detail.actions.is_empty()
                    || reading.detail.is_none()
                {
                    reading.detail = Some(detail);
                } else if let Some(kept) = reading.detail.as_mut() {
                    kept.digest = detail.digest;
                }
            }
        }
        *slot = item;
    }

    /// The item as its source returned it after a change.
    pub(crate) fn keep_acted(&mut self, item: SourceItem, detail_error: Option<String>) {
        let reading = self.readings.entry(item.id.clone()).or_default();
        // An item that was asked for before the change must not come back over it.
        reading.asked += 1;
        reading.opening = false;
        reading.stale = false;
        reading.error = detail_error;
        reading.listed = Some(Listed::from(&item));
        self.keep_opened(item);
    }

    /// Keeps the list in step with what Core just confirmed, without waiting for its event.
    pub(crate) fn change_templates(&mut self, change: impl FnOnce(&mut Vec<Template>)) {
        self.templates_changes += 1;
        if let Some(mut list) = self.templates.loaded().cloned() {
            change(&mut list);
            self.templates = Remote::Loaded(Arc::new(list));
        }
    }

    /// Takes what Core says the projects' colours are.
    pub(crate) fn take_projects(&mut self, list: Vec<Project>) {
        self.projects_supported = true;
        self.project_colors = list.into_iter().map(|p| (p.path, p.color)).collect();
    }

    pub fn upsert_host(&mut self, host: Host) {
        match self.hosts.iter_mut().find(|h| h.name == host.name) {
            Some(existing) => *existing = host,
            None => self.hosts.push(host),
        }
    }

    pub fn update_banner(&self) -> Option<Banner> {
        if self.updates_unsupported {
            return None;
        }
        updates::banner_for(self.update.as_ref()?, &self.update_ui, false)
    }

    /// Settings shows the update even after "Later".
    pub fn update_banner_ignoring_later(&self) -> Option<Banner> {
        if self.updates_unsupported {
            return None;
        }
        updates::banner_for(self.update.as_ref()?, &self.update_ui, true)
    }

    /// The tray offers the update even after "Later".
    pub fn update_menu_entry(&self) -> Option<UpdateMenuEntry> {
        if self.updates_unsupported {
            return None;
        }
        updates::menu_entry_for(self.update.as_ref()?, &self.update_ui)
    }

    /// The connection is gone because Core is installing: the page says "restarting".
    pub fn core_restarting(&self, now: Instant) -> bool {
        !self.is_connected() && updates::is_restarting(&self.update_ui, now)
    }

    /// The owner started an update here, or Core already runs a newer version than this app: the app
    /// is about to be replaced and takes on no new agents.
    pub fn being_replaced(&self) -> bool {
        self.update_ui.pressed_install
            || self
                .update
                .as_ref()
                .is_some_and(|u| self.update_ui.app_is_behind(u))
    }

    /// The Core version this app has to restart for, if any.
    pub fn relaunch_target(&self) -> Option<String> {
        if self.updates_unsupported || !self.is_connected() {
            return None;
        }
        updates::relaunch_target(self.update.as_ref()?, &self.update_ui)
    }

    pub fn apply_update_status(&mut self, status: UpdateStatus) {
        self.updates_unsupported = false;
        // An install that ended without a newer Core (cancelled, failed, or never replaced) must not
        // make the app restart itself later for some other reason.
        let was_running = matches!(
            self.update.as_ref().map(|u| u.phase),
            Some(UpdatePhase::Downloading | UpdatePhase::Installing)
        );
        if was_running
            && status.phase == UpdatePhase::Idle
            && !self.update_ui.app_is_behind(&status)
        {
            self.update_ui.pressed_install = false;
        }
        self.update = Some(status);
    }

    /// Losing the connection while Core installs is a restart, not a failure.
    pub fn connection_lost(&mut self, now: Instant) {
        // A hold that was read before may be over: nothing of the calendar is kept.
        let lost = self.calendar.lost
            || self.calendar.signing_in
            || self.calendar.saving_client
            || self.calendar.edits.iter().any(|e| e.saved_at.is_none());
        self.calendar = Default::default();
        self.calendar.lost = lost;
        let installing = self
            .update
            .as_ref()
            .is_some_and(|u| u.phase == UpdatePhase::Installing);
        if installing && self.update_ui.restarting_since.is_none() {
            self.update_ui.restarting_since = Some(now);
        }
    }

    /// An answer of `pulls.*` or the event: kept unless what is shown was read later.
    /// What an event or a change made here says.
    pub fn take_pull(&mut self, view: PullView) {
        *self
            .pull_versions
            .entry(view.session_id.clone())
            .or_default() += 1;
        self.put_pull(view);
    }

    pub fn pull_version(&self, id: &str) -> u64 {
        self.pull_versions.get(id).copied().unwrap_or_default()
    }

    /// The answer of a `pulls.get` that was sent at version `asked`.
    pub fn take_pull_answer(&mut self, view: PullView, asked: u64) {
        if self.pull_version(&view.session_id) == asked {
            self.put_pull(view);
        }
    }

    fn put_pull(&mut self, view: PullView) {
        if crate::pulls::replaces(self.pulls.get(&view.session_id), &view) {
            self.pulls.insert(view.session_id.clone(), view);
        }
    }

    /// Only `search.status` lists the projects; the others keep the ones that are known.
    pub fn take_search_status(&mut self, mut status: SearchStatus) {
        self.search_version += 1;
        if status.projects.is_empty() {
            if let Some(before) = &mut self.search_status {
                status.projects = std::mem::take(&mut before.projects);
            }
        }
        self.search_status = Some(status);
    }

    pub fn search_version(&self) -> u64 {
        self.search_version
    }

    /// The answer of a `search.status` that was sent at version `asked`: when the index has said
    /// more since, only its projects count.
    pub fn take_search_answer(&mut self, status: SearchStatus, asked: u64) {
        match &mut self.search_status {
            Some(shown) if asked != self.search_version => shown.projects = status.projects,
            _ => self.take_search_status(status),
        }
    }

    /// What `aws` says is from before the last save: no successful answer has come since.
    pub fn aws_is_older_than_the_save(&self) -> bool {
        self.aws_ok_at < self.aws_saved_at
    }

    /// An older answer does not win over a newer one. One that failed leaves what was known.
    pub fn take_aws(&mut self, ticket: u64, result: crate::RpcResult<AwsProfiles>) {
        if ticket <= self.aws_at {
            return;
        }
        self.aws_at = ticket;
        match result {
            Ok(profiles) => {
                self.aws = Some(profiles);
                self.aws_ok_at = ticket;
                self.aws_error = None;
            }
            Err(crate::RpcError::Disconnected) => {}
            Err(e) => self.aws_error = Some(e.user_message()),
        }
    }

    /// The answer to question `ticket`, unless a newer one is shown already.
    pub fn take_connectors(&mut self, ticket: u64, connectors: Connectors) {
        if ticket > self.connectors_at {
            self.connectors_at = ticket;
            self.connectors = connectors;
        }
    }

    /// One entry, newer than every list asked for before `ticket`.
    pub fn take_connector(&mut self, ticket: u64, entry: ConnectorStatus) {
        self.connectors_at = self.connectors_at.max(ticket);
        if let Connectors::Loaded(list) = &mut self.connectors {
            match list.iter_mut().find(|c| c.name == entry.name) {
                Some(slot) => *slot = entry,
                None => list.push(entry),
            }
        }
    }

    /// What an event or an answer says about a log that is open here.
    /// One of an older generation came late and is dropped. A file read anew leaves nothing of
    /// what its search counted.
    pub(crate) fn take_log(&mut self, file: switchyard_proto::logs::LogFile) {
        let Some(kept) = self.logs.get_mut(&file.id) else {
            return;
        };
        // Within one generation a file only grows: what has less of it came late.
        let of = |f: &switchyard_proto::logs::LogFile| (f.generation, f.read_bytes, f.lines);
        if file.generation != 0 && of(&file) < of(kept) {
            return;
        }
        if let Some(filter) = self.log_filters.get_mut(&file.id) {
            if filter.generation != 0 && filter.generation < file.generation {
                crate::logs::outdate(std::sync::Arc::make_mut(filter), file.generation);
            }
        }
        *kept = std::sync::Arc::new(file);
    }

    /// Only of the search that is the present one.
    pub(crate) fn take_log_filter(&mut self, id: &str, filter: switchyard_proto::logs::LogFilter) {
        let of_file = self.logs.get(id).map_or(0, |f| f.generation);
        if filter.generation != 0 && filter.generation < of_file {
            return;
        }
        let kept = self.log_filters.get_mut(id);
        let of =
            |f: &switchyard_proto::logs::LogFilter| (f.generation, f.searched_bytes, f.matches);
        let present = |k: &&mut std::sync::Arc<switchyard_proto::logs::LogFilter>| {
            k.filter_id == filter.filter_id && (filter.generation == 0 || of(&filter) >= of(k))
        };
        if let Some(kept) = kept.filter(present) {
            *kept = std::sync::Arc::new(filter);
        }
    }

    /// Applies a pushed event. Returns a notification when the event deserves one.
    pub fn apply_event(&mut self, event: Event) -> Option<Notice> {
        match event {
            Event::SessionChanged(session) => {
                self.agents.insert(session.id.clone(), session);
                None
            }
            // The controller lists them again.
            Event::ConnectorsChanged {} => None,
            Event::SessionRemoved { id } => {
                self.agents.remove(&id);
                self.pulls.remove(&id);
                None
            }
            // Calendar and held notifications: the controller asks again.
            Event::CalendarChanged {} | Event::HoldChanged {} => None,
            // The controller hands this to the window, which owns the terminals.
            Event::TerminalWanted { .. } => None,
            // The controller re-lists the inbox and the extensions.
            Event::InboxChanged { .. }
            | Event::ExtensionsChanged {}
            | Event::TemplatesChanged {}
            | Event::RoutinesChanged {} => None,
            // The controller hands it to `copies::Disk`.
            Event::CopiesChanged(_) => None,
            // The controller lists them again.
            Event::ProjectsChanged {} | Event::CollisionsChanged {} => None,
            // The controller reads the plan again while it is on screen.
            Event::PlanChanged {} => None,
            Event::BoardsChanged { .. } => None,
            // The controller reads what is shown again.
            Event::BranchesChanged {} | Event::RunningChanged {} | Event::ToolboxChanged { .. } => {
                None
            }
            Event::BundleChanged { session_id, bundle } => {
                self.insight.bundle_event(&session_id, *bundle);
                None
            }
            // The controller lists the tunnels again.
            Event::TunnelsChanged {} => None,
            // The controller lists the servers again.
            Event::ServersChanged { .. } | Event::SavedServersChanged {} => None,
            Event::LogChanged { file } => {
                self.take_log(*file);
                None
            }
            Event::LogFilterChanged { id, filter } => {
                self.take_log_filter(&id, *filter);
                None
            }
            // The controller hands this to the window, which owns the terminals.
            Event::TerminalType { .. } => None,
            Event::LimitsChanged(limits) => {
                self.limits = Some(limits);
                self.limits_version += 1;
                None
            }
            Event::TicketCheckChanged(check) => {
                *self.check_events.entry(check.item_id.clone()).or_default() += 1;
                self.ticket_checks.insert(check.item_id.clone(), *check);
                None
            }
            // The controller lists a project again when it was opened.
            Event::TeachChanged { project, open } => {
                self.teach_open.insert(project, open);
                None
            }
            Event::UpdateChanged(status) => {
                self.apply_update_status(status);
                None
            }
            Event::HostChanged(host) => {
                self.upsert_host(host);
                None
            }
            Event::PullRequestChanged(view) => {
                self.take_pull(*view);
                None
            }
            Event::SearchIndexChanged(status) => {
                self.take_search_status(status);
                None
            }
            Event::Notice {
                kind,
                title,
                body,
                session_id,
                connector,
                question_id,
            } => Some(Notice {
                kind,
                title,
                body,
                session_id,
                connector,
                question_id,
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::questions::screen::open_questions;
    use crate::testing::sample_data;
    use switchyard_proto::WaitingReason;

    fn first_session(state: SessionState) -> Session {
        let mut s = sample_data().sessions.remove(0);
        s.state = state;
        s
    }

    #[test]
    fn session_changed_inserts_then_replaces() {
        let mut state = AppState::default();
        let mut s = first_session(SessionState::Running);
        state.apply_event(Event::SessionChanged(s.clone()));
        s.state = SessionState::WaitingOnMe;
        state.apply_event(Event::SessionChanged(s.clone()));
        assert_eq!(state.agents.len(), 1);
        assert_eq!(state.agents[&s.id].state, SessionState::WaitingOnMe);
        assert_eq!(state.waiting_count(), 1);
    }

    #[test]
    fn a_finished_turn_is_not_counted_until_it_becomes_a_question() {
        let mut state = AppState::default();
        let mut s = first_session(SessionState::WaitingOnMe);
        s.waiting_reason = Some(WaitingReason::Question);
        s.question = None;
        state.apply_event(Event::SessionChanged(s.clone()));
        assert_eq!(state.waiting_count(), 0);

        // Everything else that waits is counted and listed: each of these needs the owner.
        let mut data = sample_data();
        crate::testing::enable_questions(&mut data);
        let asked = data.sessions.into_iter().find_map(|s| s.question);
        for (reason, question) in [
            (Some(WaitingReason::Question), asked),
            (Some(WaitingReason::Terminal), None),
            (Some(WaitingReason::Interrupted), None),
            (None, None),
        ] {
            s.waiting_reason = reason;
            s.question = question;
            state.apply_event(Event::SessionChanged(s.clone()));
            assert_eq!(state.waiting_count(), 1, "{reason:?}");
            assert_eq!(open_questions(&state).len(), 1, "{reason:?}");
        }

        s.waiting_reason = Some(WaitingReason::Question);
        s.question = None;
        state.apply_event(Event::SessionChanged(s));
        assert_eq!(state.waiting_count(), 0);
    }

    #[test]
    fn core_notices_pass_through() {
        let mut state = AppState::default();
        let notice = state
            .apply_event(Event::Notice {
                kind: NoticeKind::AgentFinished,
                title: "Done".into(),
                body: "x".into(),
                session_id: Some("s1".into()),
                connector: None,
                question_id: None,
            })
            .unwrap();
        assert_eq!(notice.kind, NoticeKind::AgentFinished);
    }

    #[test]
    fn session_removed_drops_the_agent() {
        let mut state = AppState::default();
        let session = first_session(SessionState::Running);
        let id = session.id.clone();
        state.apply_event(Event::SessionChanged(session));
        state.apply_event(Event::SessionRemoved { id });
        assert!(state.agents.is_empty());
    }

    #[test]
    fn host_changes_update_by_name() {
        let mut state = AppState::default();
        let mut host = Host {
            name: "dev".into(),
            ssh_target: "me@dev".into(),
            daemon_version: None,
            status: HostStatus::Connecting,
            update_command: None,
            claude_path: None,
            codex_path: None,
            opencode_path: None,
        };
        state.apply_event(Event::HostChanged(host.clone()));
        host.status = HostStatus::Connected;
        state.apply_event(Event::HostChanged(host));
        assert_eq!(state.hosts.len(), 1);
        assert_eq!(state.hosts[0].status, HostStatus::Connected);
    }

    #[test]
    fn inbox_unseen_ignores_seen_and_dismissed_items() {
        let mut state = AppState {
            inbox: sample_data().inbox,
            ..AppState::default()
        };
        let before = state.inbox_unseen();
        assert!(before > 0);
        let unseen = state
            .inbox
            .iter()
            .position(|i| !i.seen && !i.dismissed)
            .unwrap();
        state.inbox[unseen].dismissed = true;
        assert_eq!(state.inbox_unseen(), before - 1);
        let another = state
            .inbox
            .iter()
            .position(|i| !i.seen && !i.dismissed)
            .unwrap();
        state.inbox[another].seen = true;
        assert_eq!(state.inbox_unseen(), before - 2);
    }
}
