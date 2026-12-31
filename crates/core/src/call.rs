//! Typed parameters for every method in the contract (`docs/api.md`).
//!
//! `crates/proto` only defines a few request types; the small ones live here. Parsing turns a
//! method name plus raw params into a [`Call`], or a JSON-RPC error with the right code.

use serde::Deserialize;
use serde_json::Value;
use switchyard_proto::{
    error_code, AgentKind, CreateSession, CredentialBinding, FinishSteps, HookEvent, InstallUpdate,
    ProjectColor, RepoConfig, RpcError, Settings,
};
use switchyard_proto::{
    AdoptRun, AnswerQuestion, CirclesQuiet, ClaimRun, CollisionQuiet, HookAnswer, RegisterTerminal,
    RunExited, RunStarted, StatusLineReport, StopAll, TellSession,
};
use switchyard_proto::{
    FieldProblem, ServerInput, AUTH_KEY_FILE, AUTH_PASSWORD, MAX_SECRET, PROTOCOL_RDP,
};
use switchyard_proto::{InboxAct, InboxPeople, SaveTemplate};
use switchyard_proto::{PullsGet, PullsLog, PullsMerge, PullsReady, PullsSend, PullsSetUrl};
use switchyard_proto::{SearchContinue, SearchConversation, SearchQuery};
use switchyard_proto::{LAUNCHER_LIMIT_MOST, LAUNCHER_WORDS_MOST};
use switchyard_secrets::Secret;

#[derive(Debug, Clone, Deserialize)]
pub struct IdParams {
    pub id: String,
}
#[derive(Debug, Clone, Deserialize)]
pub struct WorkerParams {
    pub id: String,
    pub worker: String,
}
#[derive(Debug, Clone, Deserialize)]
pub struct IdsParams {
    pub ids: Vec<String>,
}
#[derive(Debug, Clone, Deserialize)]
pub struct SessionIdParams {
    pub session_id: String,
}
#[derive(Debug, Clone, Deserialize)]
pub struct NameParams {
    pub name: String,
}
#[derive(Debug, Clone, Deserialize)]
pub struct HostsRemoveParams {
    pub name: String,
    /// Also forget the agents of a host that is not connected and does not come back.
    #[serde(default)]
    pub drop_agents: bool,
}
#[derive(Debug, Clone, Deserialize)]
pub struct FinishParams {
    pub id: String,
    #[serde(default)]
    pub steps: Option<FinishSteps>,
}
#[derive(Debug, Clone, Deserialize)]
pub struct GraduateParams {
    pub id: String,
    #[serde(default)]
    pub destination: Option<String>,
}
#[derive(Debug, Clone, Deserialize)]
pub struct LinkSourceParams {
    pub id: String,
    pub source_item_id: String,
}
#[derive(Debug, Clone, Deserialize)]
pub struct CredsAwsParams {
    pub session_id: String,
    pub binding: String,
}
#[derive(Debug, Clone, Deserialize)]
pub struct CredsGitParams {
    pub session_id: String,
    pub operation: String,
    pub input: String,
}
#[derive(Debug, Clone, Deserialize)]
pub struct PinParams {
    pub id: String,
    pub pinned: bool,
}
/// `projects.set_color`; no colour removes it.
#[derive(Debug, Clone, Deserialize)]
pub struct ProjectColorParams {
    pub path: String,
    #[serde(default)]
    pub color: Option<ProjectColor>,
}
/// `workspace.suggest`: an inbox item, or free text, or both.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct WorkspaceSuggestParams {
    #[serde(default)]
    pub source_item_id: Option<String>,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub agent: Option<AgentKind>,
}
#[derive(Debug, Clone, Default, Deserialize)]
pub struct InboxListParams {
    #[serde(default)]
    pub include_dismissed: Option<bool>,
}
/// The settings of a save. A key the request does not have keeps its stored value (an older app
/// does not know the newer settings and must not reset them), so the keys it did send are kept.
#[derive(Debug, Clone)]
pub struct SaveSettingsParams {
    pub settings: Settings,
    pub sent: Vec<String>,
}

impl<'de> Deserialize<'de> for SaveSettingsParams {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Raw {
            settings: Value,
        }
        let raw = Raw::deserialize(d)?;
        let settings: Settings =
            serde_json::from_value(raw.settings.clone()).map_err(serde::de::Error::custom)?;
        let sent = raw
            .settings
            .as_object()
            .map(|o| o.keys().cloned().collect())
            .unwrap_or_default();
        Ok(Self { settings, sent })
    }
}
/// `connectors.connect`. `Secret` never prints the token.
#[derive(Debug, Clone, Deserialize)]
pub struct ConnectParams {
    pub name: String,
    #[serde(default, deserialize_with = "secret_text")]
    pub token: Option<Secret>,
    #[serde(default)]
    pub site: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
    /// Save without asking the service.
    #[serde(default)]
    pub unchecked: bool,
}
#[derive(Debug, Clone, Deserialize)]
pub struct TestQueryParams {
    pub jql: String,
}
#[derive(Debug, Clone, Deserialize)]
pub struct SaveBindingParams {
    pub binding: CredentialBinding,
    /// The value to put into the binding's store. `Secret` never prints it.
    #[serde(default, deserialize_with = "secret_text")]
    pub secret: Option<Secret>,
}

/// serde's own type errors quote the input, so this one does not come from it.
fn secret_text<'de, D: serde::Deserializer<'de>>(input: D) -> Result<Option<Secret>, D::Error> {
    match Value::deserialize(input)? {
        Value::Null => Ok(None),
        Value::String(text) => Ok((!text.is_empty()).then(|| Secret::new(text))),
        _ => Err(serde::de::Error::custom("secret must be text")),
    }
}
#[derive(Clone, Deserialize)]
pub struct HostsAddParams {
    pub name: String,
    pub ssh_target: String,
    /// The key Core presents to the host's Runner (64 hex digits), made by `yard host add`.
    #[serde(default)]
    pub link_key: Option<String>,
    /// The `claude`, `codex` and `opencode` to use there; empty: found automatically. Absent (an older app):
    /// what is stored stays.
    #[serde(default)]
    pub claude_path: Option<String>,
    #[serde(default)]
    pub codex_path: Option<String>,
    #[serde(default)]
    pub opencode_path: Option<String>,
}

impl std::fmt::Debug for HostsAddParams {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HostsAddParams")
            .field("name", &self.name)
            .field("ssh_target", &self.ssh_target)
            .field("link_key", &self.link_key.as_ref().map(|_| "<redacted>"))
            .field("claude_path", &self.claude_path)
            .field("codex_path", &self.codex_path)
            .field("opencode_path", &self.opencode_path)
            .finish()
    }
}
#[derive(Debug, Clone, Deserialize)]
pub struct SaveRepoParams {
    pub repo: RepoConfig,
}
/// `servers.save`. `Secret` never prints the value.
#[derive(Debug, Clone, Deserialize)]
pub struct ServersSaveParams {
    pub session_id: String,
    pub server: ServerInput,
    #[serde(default, deserialize_with = "secret_text")]
    pub secret: Option<Secret>,
    #[serde(default)]
    pub forget_secret: bool,
}
/// `servers.remove`, `servers.try` and `servers.open`.
#[derive(Debug, Clone, Deserialize)]
pub struct ServersRefParams {
    pub session_id: String,
    pub id: String,
}
#[derive(Debug, Clone, Deserialize)]
pub struct ServersAcceptParams {
    pub session_id: String,
    pub id: String,
    pub fingerprint: String,
}
/// `saved_servers.save`. `Secret` never prints the value.
#[derive(Debug, Clone, Deserialize)]
pub struct SavedServersSaveParams {
    pub server: ServerInput,
    #[serde(default, deserialize_with = "secret_text")]
    pub secret: Option<Secret>,
    #[serde(default)]
    pub forget_secret: bool,
}
#[derive(Debug, Clone, Deserialize)]
pub struct SavedServersAcceptParams {
    pub id: String,
    pub fingerprint: String,
}
/// `Debug` leaves the question out: it is never logged.
#[derive(Clone, Deserialize)]
pub struct ServersSecretParams {
    pub session_id: String,
    pub id: String,
    /// The server as `servers.list` showed it to this connection.
    pub revision: u64,
    /// One `yard connect`, check or open.
    pub attempt: String,
    pub prompt: String,
}
impl std::fmt::Debug for ServersSecretParams {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServersSecretParams")
            .field("session_id", &self.session_id)
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}
#[derive(Debug, Clone, Deserialize)]
pub struct ServersHostKeyParams {
    pub session_id: String,
    pub id: String,
    /// The server as `servers.list` showed it to this connection.
    pub revision: u64,
    /// The same as of the `servers.secret` that follows.
    pub attempt: String,
    /// The name the login program looks up.
    pub asked: String,
    #[serde(default)]
    pub key_type: Option<String>,
    /// Base64, as the server offered it.
    #[serde(default)]
    pub key: Option<String>,
    /// Databases only: `authority` or `none`.
    #[serde(default)]
    pub trust: Option<String>,
}
#[derive(Debug, Clone, Deserialize)]
pub struct ServersResultParams {
    pub session_id: String,
    pub id: String,
    /// The connection whose login ended: the same as of its `servers.host_key`.
    pub attempt: String,
    pub revision: u64,
    pub outcome: String,
    #[serde(default)]
    pub detail: Option<String>,
    /// Databases only: what the check of the login found.
    #[serde(default)]
    pub access: Option<switchyard_proto::AccessReport>,
}

fn servers_save_problem(server: &ServerInput, secret: Option<&Secret>) -> Option<FieldProblem> {
    if let Err(problem) = server.validate() {
        return Some(problem);
    }
    let secret = secret?.expose();
    let refused = |message: String| {
        Some(FieldProblem {
            field: "secret",
            message,
        })
    };
    if !matches!(server.auth.as_str(), AUTH_PASSWORD | AUTH_KEY_FILE) {
        return refused("Only a password or a key file takes a secret.".into());
    }
    let fits = secret.len() <= MAX_SECRET && !secret.contains(['\n', '\r', '\0']);
    (!fits)
        .then(|| format!("The secret is one line of at most {MAX_SECRET} bytes."))
        .and_then(refused)
}

fn saved_servers_save_problem(p: &SavedServersSaveParams) -> Option<FieldProblem> {
    if p.server.protocol == PROTOCOL_RDP {
        return Some(FieldProblem {
            field: "protocol",
            message: "Only an SSH server or a database can be saved here: an agent cannot work \
                      with RDP."
                .into(),
        });
    }
    servers_save_problem(&p.server, p.secret.as_ref())
}

/// 32 lower-case hex digits.
/// The sizes of a routine, saved or proposed.
fn routine_ok(r: &switchyard_proto::RoutineInput) -> Result<(), &'static str> {
    let id_ok = |id: &String| !id.is_empty() && id.len() <= 256;
    if !(1..=100).contains(&r.name.trim().chars().count()) {
        Err("name must be 1 to 100 characters")
    } else if r.name.chars().any(char::is_control) {
        // It is the title of a notification.
        Err("name must be one line of plain text")
    } else if r.prompt.trim().is_empty() || r.prompt.len() > 32 * 1024 {
        Err("the prompt must be 1 character to 32 KiB")
    } else if r.id.as_deref().is_some_and(|id| id.len() > 256) {
        Err("id must be at most 256 characters")
    } else if r.connections.len() > 100 || !r.connections.iter().all(id_ok) {
        Err("at most 100 connections")
    } else {
        Ok(())
    }
}

fn attempt_ok(attempt: &str) -> bool {
    attempt.len() == 32
        && attempt
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// What `yard` sends goes into known_hosts lines and sentences: none of it may hold more than
/// it says.
fn servers_host_key_ok(p: &ServersHostKeyParams) -> bool {
    let only = |text: &str, most: usize, extra: &str| {
        (1..=most).contains(&text.len())
            && text
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || extra.contains(c))
    };
    let offered = match (&p.key_type, &p.key) {
        (Some(key_type), Some(key)) => only(key_type, 64, "-@._+") && only(key, 16_384, "+/="),
        (None, None) => true,
        _ => false,
    };
    offered && only(&p.asked, 300, ".-_:%[]")
}

/// Never prints the token.
#[derive(Clone, Deserialize)]
pub struct SetTokenParams {
    pub name: String,
    pub token: String,
}

impl std::fmt::Debug for SetTokenParams {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SetTokenParams")
            .field("name", &self.name)
            .field("token", &"<redacted>")
            .finish()
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct RetryParams {
    pub id: String,
    /// Run the original first prompt again in a fresh agent, giving up the old conversation.
    #[serde(default)]
    pub start_over: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ExtensionsListParams {
    #[serde(default)]
    pub agent: Option<switchyard_proto::AgentKind>,
    #[serde(default)]
    pub repo_path: Option<String>,
    /// List what this session's agent sees (its workspace's project skills included).
    #[serde(default)]
    pub session_id: Option<String>,
}
#[derive(Debug, Clone, Deserialize)]
pub struct ExtensionEnableParams {
    pub id: String,
    pub enabled: bool,
}
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ExtensionsAvailableParams {
    #[serde(default)]
    pub agent: Option<switchyard_proto::AgentKind>,
    #[serde(default)]
    pub query: Option<String>,
}
#[derive(Debug, Clone, Deserialize)]
pub struct ExtensionInstallParams {
    pub agent: switchyard_proto::AgentKind,
    pub name: String,
    pub marketplace: String,
}
#[derive(Debug, Clone, Deserialize)]
pub struct MarketplaceAddParams {
    pub agent: switchyard_proto::AgentKind,
    pub source: String,
}
#[derive(Debug, Clone, Deserialize)]
pub struct MarketplaceRemoveParams {
    pub agent: switchyard_proto::AgentKind,
    pub name: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct UsageParams {
    #[serde(default)]
    pub day: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct UsageHistoryParams {
    pub days: u32,
}
#[derive(Debug, Clone, Deserialize)]
pub struct MachineStatusParams {
    pub period: switchyard_proto::MachinePeriod,
}
/// `Debug` leaves the content out: these files can hold secrets.
#[derive(Clone, Deserialize)]
pub struct ToolFileSaveParams {
    pub id: String,
    pub content: String,
    #[serde(default)]
    pub revision: Option<String>,
}
impl std::fmt::Debug for ToolFileSaveParams {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ToolFileSaveParams")
            .field("id", &self.id)
            .field("bytes", &self.content.len())
            .finish_non_exhaustive()
    }
}

macro_rules! calls {
    (
        none { $($nv:ident = $nn:literal),* $(,)? }
        typed { $($tv:ident($ty:ty) = $tn:literal),* $(,)? }
    ) => {
        #[derive(Debug, Clone)]
        pub enum Call {
            $($nv,)*
            $($tv($ty),)*
        }

        /// Every method of the contract.
        pub const METHODS: &[&str] = &[$($nn,)* $($tn,)*];

        impl Call {
            pub fn parse(method: &str, params: &Value) -> Result<Call, RpcError> {
                match method {
                    $($nn => Ok(Call::$nv),)*
                    $($tn => Ok(Call::$tv(parse_params(params)?)),)*
                    other => Err(err(error_code::METHOD_NOT_FOUND, format!("unknown method {other}"))),
                }
            }

            pub fn method(&self) -> &'static str {
                match self {
                    $(Call::$nv => $nn,)*
                    $(Call::$tv(_) => $tn,)*
                }
            }
        }
    };
}

calls! {
    none {
        SystemPing = "system.ping",
        EventsSubscribe = "events.subscribe",
        SessionsList = "sessions.list",
        BranchesList = "branches.list",
        RunningList = "running.list",
        InboxRefresh = "inbox.refresh",
        SavedServersList = "saved_servers.list",
        AwsProfiles = "aws.profiles",
        RoutinesList = "routines.list",
        RoutinesConnections = "routines.connections",
        RoutinesProblem = "routines.problem",
        BoardsList = "boards.list",
        TemplatesList = "templates.list",
        SettingsGet = "settings.get",
        CredentialsList = "credentials.list",
        HostsList = "hosts.list",
        ReposList = "repos.list",
        ConnectorsList = "connectors.list",
        MarketplacesList = "marketplaces.list",
        UpdatesStatus = "updates.status",
        UpdatesCheck = "updates.check",
        SearchStatus = "search.status",
        SearchRebuild = "search.rebuild",
        AgentsPrograms = "agents.programs",
        AgentsKinds = "agents.kinds",
        ExtensionsWarnings = "extensions.warnings",
        ProjectsList = "projects.list",
        CopiesStop = "copies.stop",
        LimitsGet = "limits.get",
        PlanSeen = "plan.seen",
        CollisionsList = "collisions.list",
        CollisionsNotes = "collisions.notes",
        ToolFilesList = "tool_files.list",

        TunnelsList = "tunnels.list",

        // Calendar and held notifications
        CalendarSignIn = "calendar.sign_in",
        CalendarAccounts = "calendar.accounts",
        CalendarNow = "calendar.now",
        HoldGet = "hold.get",
        HoldRelease = "hold.release",
        TelemetryStatus = "telemetry.status",
        TelemetryPreview = "telemetry.preview",
        TelemetryTest = "telemetry.test",
    }
    typed {
        SessionsGet(IdParams) = "sessions.get",
        SessionsCreate(CreateSession) = "sessions.create",
        AgentsOpen(switchyard_proto::OpenAgent) = "agents.open",
        AgentsList(switchyard_proto::ListAgents) = "agents.list",
        SessionsAttachCommand(IdParams) = "sessions.attach_command",
        SessionsRetry(RetryParams) = "sessions.retry",
        SessionsFinish(FinishParams) = "sessions.finish",
        SessionsGraduate(GraduateParams) = "sessions.graduate",
        SessionsDiscard(IdParams) = "sessions.discard",
        SessionsRemove(IdsParams) = "sessions.remove",
        SessionsLinkSource(LinkSourceParams) = "sessions.link_source",
        SessionsPin(PinParams) = "sessions.pin",
        ProjectsSetColor(ProjectColorParams) = "projects.set_color",
        SessionsBrief(IdParams) = "sessions.brief",
        SessionsProgress(IdParams) = "sessions.progress",
        SessionsDiff(IdParams) = "sessions.diff",
        SessionsRules(IdParams) = "sessions.rules",
        SessionsWorkers(IdParams) = "sessions.workers",
        SessionsWorker(WorkerParams) = "sessions.worker",
        HookEvent(HookEvent) = "hook.event",
        HookAnswer(HookAnswer) = "hook.answer",
        SessionsAnswer(AnswerQuestion) = "sessions.answer",
        SessionsContinue(IdParams) = "sessions.continue",
        SessionsTell(TellSession) = "sessions.tell",
        SessionsSwitchOptions(IdParams) = "sessions.switch_options",
        SessionsSwitchEngine(switchyard_proto::SwitchEngine) = "sessions.switch_engine",
        SessionsSwitchCancel(IdParams) = "sessions.switch_cancel",
        SessionsConversation(switchyard_proto::AgentConversation) = "sessions.conversation",
        SessionsOnLimit(switchyard_proto::SetOnLimit) = "sessions.on_limit",
        SessionsCircles(IdParams) = "sessions.circles",
        HookStatusLine(StatusLineReport) = "hook.status_line",
        CollisionsDiff(IdParams) = "collisions.diff",
        CollisionsQuiet(CollisionQuiet) = "collisions.quiet",
        SessionsCirclesQuiet(CirclesQuiet) = "sessions.circles_quiet",
        RunsClaim(ClaimRun) = "runs.claim",
        RunsStarted(RunStarted) = "runs.started",
        RunsExited(RunExited) = "runs.exited",
        RunsAdopt(AdoptRun) = "runs.adopt",
        RunsStopAll(StopAll) = "runs.stop_all",
        TerminalsRegister(RegisterTerminal) = "terminals.register",
        TerminalsTyped(switchyard_proto::TerminalTyped) = "terminals.typed",
        CredsAws(CredsAwsParams) = "creds.aws",
        CredsGit(CredsGitParams) = "creds.git",
        InboxList(InboxListParams) = "inbox.list",
        InboxDigest(IdParams) = "inbox.digest",
        InboxOpen(IdParams) = "inbox.open",
        InboxAct(InboxAct) = "inbox.act",
        InboxReady(switchyard_proto::InboxReady) = "inbox.ready",
        CopiesList(switchyard_proto::CopiesList) = "copies.list",
        CopiesFree(switchyard_proto::CopyIds) = "copies.free",
        CopiesRestore(switchyard_proto::CopyRef) = "copies.restore",
        CopiesBuildNames(switchyard_proto::BuildNames) = "copies.build_names",
        SessionsAccount(switchyard_proto::SessionAccount) = "sessions.account",
        AccountsPreview(switchyard_proto::AccountsPreview) = "accounts.preview",
        SessionsToolbox(switchyard_proto::SessionToolbox) = "sessions.toolbox",
        AgentsRefreshPath(switchyard_proto::RefreshPath) = "agents.refresh_path",
        BranchesFetch(switchyard_proto::BranchesFetch) = "branches.fetch",
        SessionsFiles(switchyard_proto::SessionFiles) = "sessions.files",
        RunningStop(switchyard_proto::RunningStop) = "running.stop",
        TeachList(switchyard_proto::TeachProject) = "teach.list",
        TeachLook(switchyard_proto::TeachProject) = "teach.look",
        TeachAdd(switchyard_proto::TeachAdd) = "teach.add",
        TeachRefuse(switchyard_proto::TeachRefuse) = "teach.refuse",
        SessionsAttach(switchyard_proto::AttachFiles) = "sessions.attach",
        BundlesAdd(switchyard_proto::BundlesAdd) = "bundles.add",
        BundlesFromTicket(switchyard_proto::BundlesFromTicket) = "bundles.from_ticket",
        BundlesList(switchyard_proto::BundlesOf) = "bundles.list",
        BundlesCancel(switchyard_proto::BundleRef) = "bundles.cancel",
        BundlesRemove(switchyard_proto::BundleRef) = "bundles.remove",
        BundlesTold(switchyard_proto::BundleRef) = "bundles.told",
        LogsOpen(switchyard_proto::LogsOpen) = "logs.open",
        LogsGet(switchyard_proto::LogsGet) = "logs.get",
        LogsLines(switchyard_proto::LogsLines) = "logs.lines",
        LogsFilter(switchyard_proto::LogsFilter) = "logs.filter",
        LogsAt(switchyard_proto::LogsAt) = "logs.at",
        LogsGive(switchyard_proto::LogsGive) = "logs.give",
        LogsClose(switchyard_proto::LogRef) = "logs.close",
        InboxPeople(InboxPeople) = "inbox.people",
        InboxDraftComment(IdParams) = "inbox.draft_comment",
        RoutinesSave(switchyard_proto::SaveRoutine) = "routines.save",
        RoutinesDelete(IdParams) = "routines.delete",
        RoutinesEnable(switchyard_proto::EnableRoutine) = "routines.enable",
        RoutinesRunNow(IdParams) = "routines.run_now",
        RoutinesRuns(IdParams) = "routines.runs",
        RoutinesPropose(switchyard_proto::ProposeRoutine) = "routines.propose",
        RoutinesApprove(switchyard_proto::ProposalAnswer) = "routines.approve",
        RoutinesReject(switchyard_proto::ProposalAnswer) = "routines.reject",
        BoardsAvailable(switchyard_proto::AvailableBoards) = "boards.available",
        BoardsRefresh(switchyard_proto::BoardId) = "boards.refresh",
        BoardsStatuses(switchyard_proto::BoardId) = "boards.statuses",
        BoardsSend(switchyard_proto::SendTicket) = "boards.send",
        BoardsRetry(switchyard_proto::BoardKey) = "boards.retry",
        BoardsRemove(switchyard_proto::BoardKey) = "boards.remove",
        BoardsMove(switchyard_proto::MoveTicket) = "boards.move",
        TemplatesSave(SaveTemplate) = "templates.save",
        TemplatesDelete(IdParams) = "templates.delete",
        TemplatesSort(IdsParams) = "templates.sort",
        TemplatesFromSession(IdParams) = "templates.from_session",
        InboxMarkSeen(IdParams) = "inbox.mark_seen",
        InboxDismiss(IdParams) = "inbox.dismiss",
        InboxDismissMany(IdsParams) = "inbox.dismiss_many",
        SettingsSave(Box<SaveSettingsParams>) = "settings.save",
        CredentialsSave(SaveBindingParams) = "credentials.save",
        CredentialsDelete(NameParams) = "credentials.delete",
        HostsAdd(HostsAddParams) = "hosts.add",
        HostsRemove(HostsRemoveParams) = "hosts.remove",
        HostsCheck(NameParams) = "hosts.check",
        ReposSave(SaveRepoParams) = "repos.save",
        NotesList(SessionIdParams) = "notes.list",
        NotesExport(SessionIdParams) = "notes.export",
        UsageSummary(UsageParams) = "usage.summary",
        UsageHistory(UsageHistoryParams) = "usage.history",
        MachineStatus(MachineStatusParams) = "machine.status",
        ToolFilesRead(IdParams) = "tool_files.read",
        ToolFilesSave(ToolFileSaveParams) = "tool_files.save",
        ConnectorsSetToken(SetTokenParams) = "connectors.set_token",
        ConnectorsConnect(ConnectParams) = "connectors.connect",
        ConnectorsCheck(NameParams) = "connectors.check",
        ConnectorsDisconnect(NameParams) = "connectors.disconnect",
        ConnectorsTestQuery(TestQueryParams) = "connectors.test_query",
        ExtensionsList(ExtensionsListParams) = "extensions.list",
        ExtensionsGet(IdParams) = "extensions.get",
        ExtensionsSetEnabled(ExtensionEnableParams) = "extensions.set_enabled",
        ExtensionsAvailable(ExtensionsAvailableParams) = "extensions.available",
        ExtensionsInstall(ExtensionInstallParams) = "extensions.install",
        ExtensionsUpdate(IdParams) = "extensions.update",
        ExtensionsRemove(IdParams) = "extensions.remove",
        MarketplacesAdd(MarketplaceAddParams) = "marketplaces.add",
        MarketplacesRemove(MarketplaceRemoveParams) = "marketplaces.remove",
        UpdatesInstall(InstallUpdate) = "updates.install",
        WorkspaceSuggest(WorkspaceSuggestParams) = "workspace.suggest",
        PullsGet(PullsGet) = "pulls.get",
        PullsSetUrl(PullsSetUrl) = "pulls.set_url",
        PullsLog(PullsLog) = "pulls.log",
        PullsSend(PullsSend) = "pulls.send",
        PullsReady(PullsReady) = "pulls.ready",
        PullsMerge(PullsMerge) = "pulls.merge",
        SearchQuery(SearchQuery) = "search.query",
        SearchConversation(SearchConversation) = "search.conversation",
        SearchContinue(SearchContinue) = "search.continue",
        LauncherQuery(switchyard_proto::LauncherQuery) = "launcher.query",
        PlanGet(switchyard_proto::PlanGet) = "plan.get",
        PlanReport(switchyard_proto::PlanReport) = "plan.report",
        TimelineGet(switchyard_proto::TimelineGet) = "timeline.get",
        PlanStep(switchyard_proto::PlanStepSet) = "plan.step",
        PlanShow(switchyard_proto::PlanShow) = "plan.show",
        PlanAsk(switchyard_proto::PlanAsk) = "plan.ask",
        PlanEdit(switchyard_proto::PlanEdit) = "plan.edit",

        TunnelsOpen(switchyard_proto::TunnelOpen) = "tunnels.open",
        TunnelsClose(switchyard_proto::TunnelRef) = "tunnels.close",
        TunnelsForget(switchyard_proto::TunnelRef) = "tunnels.forget",

        ServersList(SessionIdParams) = "servers.list",
        ServersSave(ServersSaveParams) = "servers.save",
        ServersRemove(ServersRefParams) = "servers.remove",
        ServersAccept(ServersAcceptParams) = "servers.accept_key",
        ServersTry(ServersRefParams) = "servers.try",
        ServersOpen(ServersRefParams) = "servers.open",
        ServersSecret(ServersSecretParams) = "servers.secret",
        ServersHostKey(ServersHostKeyParams) = "servers.host_key",
        ServersResult(ServersResultParams) = "servers.result",

        SavedServersSave(SavedServersSaveParams) = "saved_servers.save",
        SavedServersRemove(IdParams) = "saved_servers.remove",
        SavedServersAccept(SavedServersAcceptParams) = "saved_servers.accept_key",
        SavedServersTry(IdParams) = "saved_servers.try",

        // Calendar and held notifications
        CalendarSetClient(switchyard_proto::SetClientParams) = "calendar.set_client",
        CalendarRemoveAccount(switchyard_proto::RemoveAccountParams) = "calendar.remove_account",
        HoldStart(switchyard_proto::HoldStartParams) = "hold.start",
    }
}

fn err(code: i64, message: impl Into<String>) -> RpcError {
    RpcError {
        code,
        message: message.into(),
        data: None,
    }
}

/// Parses params; an absent or null `params` is treated as an empty object so that types with
/// all-optional fields work without them.
fn parse_params<T: serde::de::DeserializeOwned>(params: &Value) -> Result<T, RpcError> {
    let value = if params.is_null() {
        Value::Object(Default::default())
    } else {
        params.clone()
    };
    serde_json::from_value(value)
        .map_err(|e| err(error_code::INVALID_PARAMS, format!("invalid params: {e}")))
}

impl Call {
    /// Calls whose meaning depends on the connection they arrive on.
    pub fn belongs_to_connection(&self) -> bool {
        matches!(
            self,
            Call::RunsClaim(_)
                | Call::RunsStarted(_)
                | Call::RunsExited(_)
                | Call::RunsAdopt(_)
                | Call::RunsStopAll(_)
                | Call::TerminalsRegister(_)
                // It saves nothing when its connection closes during the check.
                | Call::ConnectorsConnect(_)
                // Calendar and held notifications: closing the connection cancels.
                | Call::CalendarSignIn
        )
    }

    /// The session a call acts on behalf of, for host scoping.
    pub fn session_id(&self) -> Option<&str> {
        match self {
            Call::HookEvent(h) => Some(&h.session_id),
            Call::HookAnswer(h) => Some(&h.session_id),
            Call::HookStatusLine(s) => Some(&s.session_id),
            Call::PlanReport(p) => Some(&p.session_id),
            Call::PlanStep(p) => Some(&p.session_id),
            Call::PlanShow(p) => Some(&p.session_id),
            Call::AgentsOpen(p) => Some(&p.opener),
            Call::AgentsList(p) => Some(&p.opener),
            Call::RunsExited(r) => Some(&r.session_id),
            Call::RunsAdopt(a) => Some(&a.session_id),
            Call::CredsAws(c) => Some(&c.session_id),
            Call::CredsGit(c) => Some(&c.session_id),
            Call::ServersList(p) => Some(&p.session_id),
            Call::ServersSave(p) => Some(&p.session_id),
            Call::ServersRemove(p) | Call::ServersTry(p) | Call::ServersOpen(p) => {
                Some(&p.session_id)
            }
            Call::ServersAccept(p) => Some(&p.session_id),
            Call::ServersSecret(p) => Some(&p.session_id),
            Call::ServersHostKey(p) => Some(&p.session_id),
            Call::ServersResult(p) => Some(&p.session_id),
            _ => None,
        }
    }

    /// Semantic checks beyond what serde enforces.
    pub fn validate(&self) -> Result<(), RpcError> {
        let bad = |m: &str| Err(err(error_code::INVALID_PARAMS, m.to_string()));
        let id_ok = |s: &str| !s.is_empty() && s.len() <= 256;
        let of_field = |problem: Option<FieldProblem>| match problem {
            Some(problem) => Err(RpcError {
                data: Some(serde_json::json!({ "field": problem.field })),
                ..err(error_code::INVALID_PARAMS, problem.message)
            }),
            None => Ok(()),
        };
        if let Some(session_id) = self.session_id() {
            if self.method().starts_with("servers.") && !id_ok(session_id) {
                return bad("session_id must be 1 to 256 characters");
            }
        }
        match self {
            Call::LauncherQuery(q)
                if q.words.chars().count() > LAUNCHER_WORDS_MOST
                    || q.limit
                        .is_some_and(|n| !(1..=LAUNCHER_LIMIT_MOST).contains(&n)) =>
            {
                bad("words is at most 200 characters and limit 1 to 20")
            }
            Call::ServersRemove(p) | Call::ServersTry(p) | Call::ServersOpen(p)
                if !id_ok(&p.id) =>
            {
                bad("id must be 1 to 256 characters")
            }
            Call::ServersSave(p) if p.server.id.as_deref().is_some_and(|id| !id_ok(id)) => {
                bad("id must be 1 to 256 characters")
            }
            Call::ServersSave(p) => of_field(servers_save_problem(&p.server, p.secret.as_ref())),
            Call::ServersAccept(p) if !id_ok(&p.id) || !id_ok(&p.fingerprint) => {
                bad("id and fingerprint must be 1 to 256 characters")
            }
            Call::SavedServersRemove(p) | Call::SavedServersTry(p) if !id_ok(&p.id) => {
                bad("id must be 1 to 256 characters")
            }
            Call::SavedServersSave(p) if p.server.id.as_deref().is_some_and(|id| !id_ok(id)) => {
                bad("id must be 1 to 256 characters")
            }
            Call::SavedServersSave(p) => of_field(saved_servers_save_problem(p)),
            Call::SavedServersAccept(p) if !id_ok(&p.id) || !id_ok(&p.fingerprint) => {
                bad("id and fingerprint must be 1 to 256 characters")
            }
            Call::ServersSecret(p) if !attempt_ok(&p.attempt) => {
                bad("attempt must be 32 lower-case hex digits")
            }
            Call::ServersHostKey(p) if !attempt_ok(&p.attempt) => {
                bad("attempt must be 32 lower-case hex digits")
            }
            Call::ServersResult(p) if !attempt_ok(&p.attempt) => {
                bad("attempt must be 32 lower-case hex digits")
            }
            Call::ServersSecret(p) if !id_ok(&p.id) || p.prompt.chars().count() > 300 => {
                bad("id must be 1 to 256 characters and the prompt at most 300")
            }
            Call::ServersHostKey(p) if !id_ok(&p.id) || !servers_host_key_ok(p) => {
                bad("id, asked, key_type or key do not fit")
            }
            Call::ServersResult(p)
                if !id_ok(&p.id)
                    || p.outcome.len() > 64
                    || p.detail.as_ref().is_some_and(|d| {
                        d.chars().count() > 200 || d.chars().any(char::is_control)
                    }) =>
            {
                bad("id, outcome or detail do not fit")
            }
            // Calendar and held notifications
            Call::CalendarSetClient(p)
                if !(p.client_id.is_empty()
                    || p.client_id.len() <= 200
                        && p.client_id.ends_with(".apps.googleusercontent.com")) =>
            {
                bad("the client ID ends in .apps.googleusercontent.com, at most 200 characters")
            }
            Call::CalendarSetClient(p) if p.secret.as_ref().is_some_and(|s| s.len() > 200) => {
                bad("the client secret is at most 200 characters")
            }
            Call::CalendarRemoveAccount(p) if p.account.is_empty() || p.account.len() > 320 => {
                bad("account must be 1 to 320 characters")
            }
            Call::HoldStart(p) if !(1..=240).contains(&p.minutes) => {
                bad("minutes must be 1 to 240")
            }
            Call::SessionsGet(p)
            | Call::SessionsAttachCommand(p)
            | Call::SessionsDiscard(p)
            | Call::SessionsBrief(p)
            | Call::SessionsProgress(p)
            | Call::SessionsDiff(p)
            | Call::SessionsRules(p)
            | Call::SessionsWorkers(p)
            | Call::SessionsCircles(p)
            | Call::CollisionsDiff(p)
            | Call::InboxOpen(p)
            | Call::InboxDraftComment(p)
            | Call::RoutinesDelete(p)
            | Call::RoutinesRunNow(p)
            | Call::RoutinesRuns(p)
            | Call::TemplatesDelete(p)
            | Call::TemplatesFromSession(p)
            | Call::InboxMarkSeen(p)
            | Call::InboxDismiss(p)
            | Call::ExtensionsGet(p)
            | Call::ExtensionsUpdate(p)
            | Call::ExtensionsRemove(p)
            | Call::ToolFilesRead(p)
                if !id_ok(&p.id) =>
            {
                bad("id must be 1 to 256 characters")
            }
            Call::InboxReady(r) if !id_ok(&r.id) => bad("id must be 1 to 256 characters"),
            Call::CopiesRestore(r) if !id_ok(&r.id) => bad("id must be 1 to 256 characters"),
            Call::InboxAct(a) if !id_ok(&a.id) || !id_ok(&a.action) => {
                bad("id and action must be 1 to 256 characters")
            }
            Call::InboxAct(a) if a.value.as_ref().is_some_and(|v| v.len() > 32 * 1024) => {
                bad("the text is longer than 32 KiB")
            }
            Call::InboxPeople(p) if !id_ok(&p.id) || p.query.len() > 256 => {
                bad("id must be 1 to 256 characters and the query at most 256")
            }
            Call::RoutinesEnable(p) if !id_ok(&p.id) => bad("id must be 1 to 256 characters"),
            Call::RoutinesSave(p) => routine_ok(&p.routine).or_else(&bad),
            Call::RoutinesPropose(p) if p.id.as_deref().is_some_and(|id| id.len() > 256) => {
                bad("id must be at most 256 characters")
            }
            Call::RoutinesPropose(p) => routine_ok(&p.routine).or_else(&bad),
            Call::RoutinesApprove(p) | Call::RoutinesReject(p) if !id_ok(&p.id) => {
                bad("id must be 1 to 256 characters")
            }
            Call::TemplatesSave(p) => {
                let t = &p.template;
                let color = Value::from(t.color.as_str());
                if !(1..=100).contains(&t.name.trim().chars().count()) {
                    bad("name must be 1 to 100 characters")
                } else if t.first_prompt.len() > 32 * 1024 {
                    bad("the first message is longer than 32 KiB")
                } else if !t.color.is_empty()
                    && serde_json::from_value::<ProjectColor>(color).is_err()
                {
                    bad("color must be a project colour")
                } else if t.id.len() > 256 {
                    bad("id must be at most 256 characters")
                } else {
                    Ok(())
                }
            }
            Call::TemplatesSort(p) if p.ids.len() > 1000 => bad("too many ids"),
            Call::BoardsAvailable(p) if p.query.as_ref().is_some_and(|q| q.len() > 256) => {
                bad("the query is at most 256 characters")
            }
            Call::BoardsSend(p)
                if !id_ok(&p.key)
                    || p.repo_path
                        .as_ref()
                        .is_some_and(|r| r.is_empty() || r.len() > 4096)
                    || p.base_branch.as_ref().is_some_and(|b| !id_ok(b)) =>
            {
                bad("key, repo_path or base_branch is empty or too long")
            }
            Call::BoardsRetry(p) | Call::BoardsRemove(p) if !id_ok(&p.key) => {
                bad("key must be 1 to 256 characters")
            }
            Call::BoardsMove(p)
                if !id_ok(&p.key)
                    || p.to.is_empty()
                    || p.to.len() > 100
                    || !p.to.iter().all(|id| id_ok(id)) =>
            {
                bad("key must be 1 to 256 characters and to 1 to 100 status ids")
            }
            Call::SessionsContinue(p) if !id_ok(&p.id) => bad("id must be 1 to 256 characters"),
            Call::SessionsPin(p) if !id_ok(&p.id) => bad("id must be 1 to 256 characters"),
            Call::SessionsWorker(p) if !id_ok(&p.id) || !id_ok(&p.worker) => {
                bad("id and worker must be 1 to 256 characters")
            }
            Call::HookAnswer(h) if !id_ok(&h.session_id) || !id_ok(&h.question_id) => {
                bad("session_id and question_id are required")
            }
            Call::SessionsAnswer(a) if !id_ok(&a.id) => bad("id must be 1 to 256 characters"),
            Call::HookStatusLine(s) if !id_ok(&s.session_id) => bad("session_id is required"),
            Call::CollisionsQuiet(q) if !id_ok(&q.id) => bad("id must be 1 to 256 characters"),
            Call::SessionsCirclesQuiet(q) if !id_ok(&q.id) => bad("id must be 1 to 256 characters"),
            Call::SessionsTell(t) if !id_ok(&t.id) || t.text.len() > 16 * 1024 => {
                bad("id must be 1 to 256 characters and the text at most 16 KB")
            }
            Call::SessionsSwitchEngine(s)
                if !id_ok(&s.id) || s.remark.as_ref().is_some_and(|r| r.len() > 16 * 1024) =>
            {
                bad("id must be 1 to 256 characters and the remark at most 16 KB")
            }
            Call::SessionsSwitchOptions(p) | Call::SessionsSwitchCancel(p) if !id_ok(&p.id) => {
                bad("id must be 1 to 256 characters")
            }
            Call::SessionsConversation(c) if !id_ok(&c.id) => bad("id must be 1 to 256 characters"),
            Call::SessionsOnLimit(p) if !id_ok(&p.id) => bad("id must be 1 to 256 characters"),
            Call::RunsClaim(c)
                if !id_ok(&c.session_id) || c.client_id.as_deref().is_some_and(|id| !id_ok(id)) =>
            {
                bad("session_id and client_id must be 1 to 256 characters")
            }
            Call::TerminalsRegister(r) if !id_ok(&r.client_id) => {
                bad("client_id must be 1 to 256 characters")
            }
            Call::RunsAdopt(a) if !id_ok(&a.session_id) || !id_ok(&a.run_id) => {
                bad("session_id and run_id are required")
            }
            Call::RunsExited(r) if !id_ok(&r.session_id) || !id_ok(&r.run_id) => {
                bad("session_id and run_id are required")
            }
            Call::InboxDismissMany(p) if p.ids.iter().any(|id| !id_ok(id)) => {
                bad("each id must be 1 to 256 characters")
            }
            Call::SessionsRetry(p) if !id_ok(&p.id) => bad("id must be 1 to 256 characters"),
            Call::SessionsRemove(p) if p.ids.is_empty() || p.ids.len() > 1000 => {
                bad("ids must hold 1 to 1000 session ids")
            }
            Call::SessionsRemove(p) if p.ids.iter().any(|id| !id_ok(id)) => {
                bad("each id must be 1 to 256 characters")
            }
            Call::WorkspaceSuggest(p)
                if p.source_item_id.as_deref().is_some_and(|id| !id_ok(id)) =>
            {
                bad("source_item_id must be 1 to 256 characters")
            }
            Call::WorkspaceSuggest(p)
                if p.source_item_id.is_none()
                    && p.text.as_deref().is_none_or(|t| t.trim().is_empty()) =>
            {
                bad("source_item_id or text is required")
            }
            Call::HookEvent(h) if !id_ok(&h.session_id) || h.event.is_empty() => {
                bad("session_id and event are required")
            }
            Call::CredsAws(c) if !id_ok(&c.session_id) || c.binding.is_empty() => {
                bad("session_id and binding are required")
            }
            Call::CredsGit(c) if !id_ok(&c.session_id) => bad("session_id is required"),
            Call::CredsGit(c) if !matches!(c.operation.as_str(), "get" | "store" | "erase") => {
                bad("operation must be get, store or erase")
            }
            Call::HostsAdd(h) => {
                if !valid_host_name(&h.name) {
                    return bad("host name must be lowercase letters, digits and hyphens (max 63)");
                }
                if h.name == switchyard_proto::LOCAL_HOST {
                    return bad("'local' is reserved");
                }
                let paths = [&h.claude_path, &h.codex_path, &h.opencode_path];
                let mut paths = paths.into_iter().flatten();
                if paths.any(|p| p.len() > 4096 || p.chars().any(char::is_control)) {
                    return bad("a program path is one line of at most 4096 characters");
                }
                switchyard_runner::ssh::validate_target(&h.ssh_target)
                    .map_err(|e| err(error_code::INVALID_PARAMS, e.to_string()))
            }
            Call::ConnectorsCheck(p) | Call::ConnectorsDisconnect(p) if !is_connector(&p.name) => {
                bad(CONNECTOR_NAMES)
            }
            Call::ConnectorsConnect(c) => {
                if !is_connector(&c.name) {
                    return bad(CONNECTOR_NAMES);
                }
                if c.name == "aws" && c.token.is_some() {
                    return bad(AWS_TAKES_NO_TOKEN);
                }
                if c.token
                    .as_ref()
                    .is_some_and(|t| bare_token(t.expose()).len() > 8192)
                {
                    return bad("the token is longer than 8192 characters");
                }
                let mut typed = c.site.iter().chain(&c.email);
                if typed.any(|v| v.len() > 2048) {
                    return bad("the site and the email are at most 2048 characters");
                }
                Ok(())
            }
            Call::ConnectorsTestQuery(q) if q.jql.len() > 8192 => {
                bad("the query is longer than 8192 characters")
            }
            Call::ConnectorsSetToken(t) => {
                if t.name == "aws" {
                    return bad(AWS_TAKES_NO_TOKEN);
                }
                if !is_connector(&t.name) {
                    return bad(CONNECTOR_NAMES);
                }
                let length = bare_token(&t.token).len();
                if length == 0 {
                    return bad("the token is empty");
                }
                if length > 8192 {
                    return bad("the token is longer than 8192 characters");
                }
                Ok(())
            }
            Call::ToolFilesSave(p) if !id_ok(&p.id) => bad("id must be 1 to 256 characters"),
            Call::UsageHistory(u) if !(1..=366).contains(&u.days) => bad("days must be 1 to 366"),
            Call::UsageSummary(u) => match &u.day {
                Some(day) if chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d").is_err() => {
                    bad("day must be YYYY-MM-DD")
                }
                _ => Ok(()),
            },
            Call::SessionsCreate(c) if c.name.as_deref().is_some_and(|n| n.len() > 256) => {
                bad("name is too long")
            }
            Call::AgentsOpen(p) if p.session.name.as_deref().is_some_and(|n| n.len() > 256) => {
                bad("name is too long")
            }
            Call::AgentsOpen(p) if !id_ok(&p.opener) => bad("opener must be 1 to 256 characters"),
            Call::AgentsList(p) if !id_ok(&p.opener) => bad("opener must be 1 to 256 characters"),
            _ => Ok(()),
        }
    }
}

pub fn valid_host_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 63
        && !name.starts_with('-')
        && !name.ends_with('-')
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

const CONNECTOR_NAMES: &str =
    "name must be jira, github, slack, onepassword, yumdrake, yumdrake_agents or aws";
const AWS_TAKES_NO_TOKEN: &str = "AWS takes no token";

fn is_connector(name: &str) -> bool {
    matches!(
        name,
        "jira" | "github" | "slack" | "onepassword" | "yumdrake" | "yumdrake_agents" | "aws"
    )
}

/// A token holds no white space: what a paste brought along is left out.
pub(crate) fn bare_token(pasted: &str) -> String {
    let invisible = |c: char| {
        c.is_whitespace()
            || c.is_control()
            || matches!(c, '\u{200b}'..='\u{200d}' | '\u{2060}' | '\u{feff}')
    };
    pasted.chars().filter(|c| !invisible(*c)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn every_contract_method_parses() {
        // Params that satisfy each typed method; none-methods accept null.
        let id = json!({"id": "s1"});
        let cases: Vec<(&str, Value)> = vec![
            ("system.ping", Value::Null),
            ("events.subscribe", Value::Null),
            ("sessions.list", Value::Null),
            ("agents.kinds", json!({})),
            ("aws.profiles", json!({})),
            // Calendar and held notifications
            ("calendar.set_client", json!({"client_id": ""})),
            ("calendar.sign_in", json!({})),
            ("calendar.accounts", json!({})),
            (
                "calendar.remove_account",
                json!({"account": "dana@example.com"}),
            ),
            ("calendar.now", json!({})),
            ("hold.get", json!({})),
            ("hold.start", json!({"minutes": 60})),
            ("hold.release", json!({})),
            ("sessions.get", id.clone()),
            ("sessions.switch_options", id.clone()),
            (
                "sessions.switch_engine",
                json!({"id": "s", "agent": "codex"}),
            ),
            ("sessions.switch_cancel", id.clone()),
            (
                "sessions.conversation",
                json!({"id": "s", "agent": "claude"}),
            ),
            ("sessions.on_limit", id.clone()),
            ("sessions.create", json!({"workspace": {"kind": "scratch"}})),
            (
                "agents.open",
                json!({"opener": "s", "workspace": {"kind": "scratch"}}),
            ),
            ("agents.list", json!({"opener": "s"})),
            ("bundles.add", json!({"session_id": "s", "path": "/a.zip"})),
            (
                "bundles.from_ticket",
                json!({"session_id": "s", "item_id": "i", "attachment_id": "1"}),
            ),
            ("bundles.list", json!({"session_id": "s"})),
            ("bundles.cancel", json!({"session_id": "s", "id": "b"})),
            ("bundles.remove", json!({"session_id": "s", "id": "b"})),
            ("bundles.told", json!({"session_id": "s", "id": "b"})),
            ("logs.open", json!({"path": "/a.log"})),
            ("logs.get", json!({"id": "l"})),
            ("logs.lines", json!({"id": "l", "from_line": 1, "count": 1})),
            ("logs.filter", json!({"id": "l"})),
            (
                "logs.at",
                json!({"id": "l", "time": "2026-12-24T00:00:00Z"}),
            ),
            ("logs.give", json!({"id": "l", "session_id": "s"})),
            ("logs.close", json!({"id": "l"})),
            ("sessions.attach_command", id.clone()),
            ("sessions.retry", id.clone()),
            ("sessions.finish", id.clone()),
            ("sessions.graduate", id.clone()),
            ("sessions.discard", id.clone()),
            ("sessions.remove", json!({"ids": ["s"]})),
            (
                "sessions.link_source",
                json!({"id": "s", "source_item_id": "i"}),
            ),
            ("sessions.brief", id.clone()),
            ("sessions.diff", id.clone()),
            ("sessions.rules", id.clone()),
            ("sessions.workers", id.clone()),
            ("sessions.worker", json!({"id": "s", "worker": "main"})),
            ("hook.event", json!({"session_id": "s", "event": "Stop"})),
            (
                "hook.answer",
                json!({"session_id": "s", "question_id": "q"}),
            ),
            ("sessions.tell", json!({"id": "s", "text": "t"})),
            ("tunnels.list", Value::Null),
            ("telemetry.status", json!({})),
            ("telemetry.preview", json!({})),
            ("telemetry.test", json!({})),
            ("tunnels.open", json!({"host": "h", "target_port": 80})),
            ("tunnels.close", id.clone()),
            ("tunnels.forget", id.clone()),
            ("sessions.circles", id.clone()),
            (
                "timeline.get",
                json!({"from": "2026-12-23T08:00:00Z", "to": "2026-12-24T08:00:00Z"}),
            ),
            ("limits.get", Value::Null),
            (
                "hook.status_line",
                json!({"session_id": "s", "auto_continue": true}),
            ),
            ("collisions.list", Value::Null),
            ("collisions.notes", Value::Null),
            ("collisions.diff", id.clone()),
            ("collisions.quiet", json!({"id": "s", "scope": "pair"})),
            ("sessions.circles_quiet", json!({"id": "s", "quiet": true})),
            (
                "sessions.answer",
                json!({"id": "s", "question_id": null, "answer": {"in_terminal": {}}}),
            ),
            ("creds.aws", json!({"session_id": "s", "binding": "b"})),
            (
                "creds.git",
                json!({"session_id": "s", "operation": "get", "input": ""}),
            ),
            ("inbox.list", Value::Null),
            ("inbox.refresh", Value::Null),
            ("inbox.mark_seen", id.clone()),
            ("inbox.dismiss", id.clone()),
            ("inbox.dismiss_many", json!({"ids": []})),
            ("settings.get", Value::Null),
            ("credentials.list", Value::Null),
            ("credentials.delete", json!({"name": "n"})),
            ("hosts.list", Value::Null),
            ("hosts.add", json!({"name": "box", "ssh_target": "u@box"})),
            ("hosts.remove", json!({"name": "box"})),
            ("repos.list", Value::Null),
            ("notes.list", json!({"session_id": "s"})),
            ("notes.export", json!({"session_id": "s"})),
            ("usage.summary", Value::Null),
            ("usage.history", json!({"days": 30})),
            ("machine.status", json!({"period": "hour"})),
            ("tool_files.list", Value::Null),
            ("tool_files.read", json!({"id": "claude-memory"})),
            (
                "tool_files.save",
                json!({"id": "x", "content": "", "revision": null}),
            ),
            ("agents.programs", Value::Null),
            ("updates.status", Value::Null),
            ("updates.check", Value::Null),
            ("updates.install", json!({"version": "0.2.0"})),
            ("extensions.list", json!({})),
            ("extensions.get", id.clone()),
            ("extensions.available", json!({"query": "q"})),
            ("extensions.warnings", Value::Null),
            (
                "extensions.set_enabled",
                json!({"id": "x", "enabled": true}),
            ),
            (
                "extensions.install",
                json!({"agent": "claude", "name": "p", "marketplace": "m"}),
            ),
            ("extensions.update", id.clone()),
            ("extensions.remove", id.clone()),
            ("marketplaces.list", Value::Null),
            (
                "marketplaces.add",
                json!({"agent": "claude", "source": "o/r"}),
            ),
            (
                "marketplaces.remove",
                json!({"agent": "claude", "name": "m"}),
            ),
            (
                "inbox.act",
                json!({"id": "x", "action": "comment", "value": "v"}),
            ),
            ("inbox.people", json!({"id": "x", "query": "q"})),
            ("inbox.draft_comment", id.clone()),
            ("routines.list", Value::Null),
            (
                "routines.save",
                json!({"routine": {"name": "n", "prompt": "p",
                    "schedule": {"kind": "once", "at": "2027-01-04T09:00"},
                    "workspace": {"kind": "own"}}}),
            ),
            ("routines.delete", id.clone()),
            ("routines.enable", json!({"id": "x", "on": true})),
            ("routines.run_now", id.clone()),
            ("routines.runs", id.clone()),
            (
                "routines.propose",
                json!({"routine": {"name": "n", "prompt": "p",
                    "schedule": {"kind": "once", "at": "2027-01-04T09:00"},
                    "workspace": {"kind": "own"}}}),
            ),
            (
                "routines.approve",
                json!({"id": "x", "at": "2027-01-04T09:00:00Z"}),
            ),
            (
                "routines.reject",
                json!({"id": "x", "at": "2027-01-04T09:00:00Z"}),
            ),
            ("routines.connections", Value::Null),
            ("routines.problem", Value::Null),
            ("templates.list", Value::Null),
            (
                "templates.save",
                json!({"template": {"name": "n", "workspace": "scratch"}}),
            ),
            ("templates.delete", id.clone()),
            ("templates.sort", json!({"ids": ["x"]})),
            ("templates.from_session", id.clone()),
            ("connectors.list", Value::Null),
            (
                "connectors.connect",
                json!({"name": "github", "token": "t"}),
            ),
            ("connectors.check", json!({"name": "github"})),
            ("connectors.disconnect", json!({"name": "github"})),
            ("connectors.test_query", json!({"jql": "project = X"})),
            (
                "connectors.set_token",
                json!({"name": "github", "token": "t"}),
            ),
            ("pulls.get", id.clone()),
            ("pulls.set_url", id.clone()),
            ("pulls.log", json!({"id": "s", "check_id": "job:1"})),
            ("pulls.send", json!({"id": "s", "all": true})),
            ("pulls.ready", id.clone()),
            (
                "pulls.merge",
                json!({"id": "s", "method": "squash", "head_sha": "a"}),
            ),
            ("search.query", json!({"words": "w"})),
            ("search.conversation", json!({"key": "claude:a"})),
            ("search.continue", json!({"key": "claude:a"})),
            ("search.status", Value::Null),
            ("search.rebuild", Value::Null),
            ("launcher.query", json!({"words": "w"})),
            ("saved_servers.list", Value::Null),
            (
                "saved_servers.save",
                json!({"server": {"name": "db1", "protocol": "ssh", "address": "h", "auth": "own"}}),
            ),
            ("saved_servers.remove", id.clone()),
            (
                "saved_servers.accept_key",
                json!({"id": "x", "fingerprint": "SHA256:x"}),
            ),
            ("saved_servers.try", id.clone()),
        ];
        let server = json!({"name": "db1", "protocol": "ssh", "address": "h", "auth": "own"});
        let mut cases = cases;
        cases.extend(servers_cases(server));
        for (method, params) in cases {
            let call = Call::parse(method, &params).unwrap_or_else(|e| panic!("{method}: {e:?}"));
            assert_eq!(call.method(), method);
            call.validate()
                .unwrap_or_else(|e| panic!("{method}: {e:?}"));
        }
    }

    #[test]
    fn contract_methods_are_all_covered() {
        // Guards against a method added to proto::method without a typed Call.
        use switchyard_proto::method::*;
        for m in [
            PULLS_GET,
            PULLS_SET_URL,
            SESSIONS_SWITCH_OPTIONS,
            SESSIONS_SWITCH_ENGINE,
            SESSIONS_SWITCH_CANCEL,
            SESSIONS_CONVERSATION,
            SESSIONS_ON_LIMIT,
            PULLS_LOG,
            PULLS_SEND,
            PULLS_READY,
            PULLS_MERGE,
            SEARCH_QUERY,
            SEARCH_CONVERSATION,
            SEARCH_CONTINUE,
            SEARCH_STATUS,
            SEARCH_REBUILD,
            SESSIONS_PROGRESS,
            INBOX_READY,
            TEACH_LIST,
            TEACH_LOOK,
            TEACH_ADD,
            TEACH_REFUSE,
            SESSIONS_ATTACH,
            BUNDLES_ADD,
            BUNDLES_FROM_TICKET,
            BUNDLES_LIST,
            BUNDLES_CANCEL,
            BUNDLES_REMOVE,
            BUNDLES_TOLD,
            SYSTEM_PING,
            EVENTS_SUBSCRIBE,
            SESSIONS_LIST,
            SESSIONS_GET,
            SESSIONS_CREATE,
            AGENTS_OPEN,
            AGENTS_LIST,
            SESSIONS_ATTACH_COMMAND,
            SESSIONS_RETRY,
            SESSIONS_FINISH,
            SESSIONS_GRADUATE,
            SESSIONS_DISCARD,
            SESSIONS_LINK_SOURCE,
            SESSIONS_BRIEF,
            SESSIONS_DIFF,
            SESSIONS_RULES,
            SESSIONS_WORKERS,
            SESSIONS_WORKER,
            HOOK_EVENT,
            SESSIONS_TELL,
            SESSIONS_CIRCLES,
            COLLISIONS_LIST,
            LIMITS_GET,
            PLAN_GET,
            PLAN_SEEN,
            TIMELINE_GET,
            PLAN_REPORT,
            PLAN_STEP,
            PLAN_SHOW,
            PLAN_EDIT,
            PLAN_ASK,
            HOOK_STATUS_LINE,
            COLLISIONS_NOTES,
            COLLISIONS_DIFF,
            COLLISIONS_QUIET,
            SESSIONS_CIRCLES_QUIET,
            CREDS_AWS,
            CREDS_GIT,
            AWS_PROFILES,
            INBOX_LIST,
            INBOX_OPEN,
            INBOX_ACT,
            INBOX_PEOPLE,
            INBOX_DRAFT_COMMENT,
            TEMPLATES_LIST,
            TEMPLATES_SAVE,
            TEMPLATES_DELETE,
            TEMPLATES_SORT,
            TEMPLATES_FROM_SESSION,
            BOARDS_AVAILABLE,
            BOARDS_LIST,
            BOARDS_REFRESH,
            BOARDS_STATUSES,
            BOARDS_SEND,
            BOARDS_RETRY,
            BOARDS_REMOVE,
            BOARDS_MOVE,
            INBOX_REFRESH,
            INBOX_DIGEST,
            INBOX_MARK_SEEN,
            INBOX_DISMISS,
            INBOX_DISMISS_MANY,
            SETTINGS_GET,
            SETTINGS_SAVE,
            CREDENTIALS_LIST,
            CREDENTIALS_SAVE,
            CREDENTIALS_DELETE,
            HOSTS_LIST,
            HOSTS_ADD,
            HOSTS_REMOVE,
            REPOS_LIST,
            REPOS_SAVE,
            NOTES_LIST,
            NOTES_EXPORT,
            USAGE_SUMMARY,
            SERVERS_LIST,
            SERVERS_SAVE,
            SERVERS_REMOVE,
            SERVERS_ACCEPT_KEY,
            SERVERS_TRY,
            SERVERS_OPEN,
            SERVERS_SECRET,
            SERVERS_HOST_KEY,
            SERVERS_RESULT,
            SAVED_SERVERS_LIST,
            SAVED_SERVERS_SAVE,
            SAVED_SERVERS_REMOVE,
            SAVED_SERVERS_ACCEPT_KEY,
            SAVED_SERVERS_TRY,
            TELEMETRY_STATUS,
            TELEMETRY_PREVIEW,
            TELEMETRY_TEST,
        ] {
            let err = Call::parse(m, &json!({})).err();
            // Either parses or fails on params, never "unknown method".
            assert!(
                err.is_none_or(|e| e.code != error_code::METHOD_NOT_FOUND),
                "{m} is not routed"
            );
        }
    }

    #[test]
    fn a_switch_remark_is_bounded_and_kept_out_of_debug_output() {
        let params = json!({"id": "s", "agent": "codex", "remark": "private-remark-text"});
        let call = Call::parse("sessions.switch_engine", &params).unwrap();
        call.validate().unwrap();
        assert!(!format!("{call:?}").contains("private-remark-text"));
        let at_limit = json!({"id": "s", "agent": "codex", "remark": "x".repeat(16 * 1024)});
        Call::parse("sessions.switch_engine", &at_limit)
            .unwrap()
            .validate()
            .unwrap();
        let too_long = json!({"id": "s", "agent": "codex", "remark": "x".repeat(16 * 1024 + 1)});
        let refused = Call::parse("sessions.switch_engine", &too_long)
            .unwrap()
            .validate()
            .unwrap_err();
        assert_eq!(refused.code, error_code::INVALID_PARAMS);
    }

    #[test]
    fn a_switch_call_refuses_an_empty_or_long_id() {
        let long = "x".repeat(257);
        let calls = [
            ("sessions.switch_options", json!({})),
            ("sessions.switch_engine", json!({"agent": "codex"})),
            ("sessions.switch_cancel", json!({})),
            ("sessions.conversation", json!({"agent": "claude"})),
            ("sessions.on_limit", json!({})),
        ];
        for (method, params) in calls {
            for id in ["", long.as_str()] {
                let mut with_id = params.clone();
                with_id["id"] = json!(id);
                let refused = Call::parse(method, &with_id)
                    .unwrap()
                    .validate()
                    .unwrap_err();
                assert_eq!(refused.code, error_code::INVALID_PARAMS, "{method}");
            }
        }
    }

    const ATTEMPT: &str = "0123456789abcdef0123456789abcdef";

    /// Every method of the servers with params that fit; `server` is what is saved.
    fn servers_cases(server: Value) -> Vec<(&'static str, Value)> {
        let of = json!({"session_id": "s", "id": "v"});
        let with = |more: Value| {
            let mut params = of.clone();
            let all = params.as_object_mut().unwrap();
            all.extend(more.as_object().unwrap().clone());
            params
        };
        vec![
            ("servers.list", json!({"session_id": "s"})),
            ("servers.save", json!({"session_id": "s", "server": server})),
            ("servers.remove", of.clone()),
            (
                "servers.accept_key",
                with(json!({"fingerprint": "SHA256:x"})),
            ),
            ("servers.try", of.clone()),
            ("servers.open", of.clone()),
            (
                "servers.secret",
                with(json!({"attempt": ATTEMPT, "revision": 1, "prompt": "u@h's password: "})),
            ),
            (
                "servers.host_key",
                with(
                    json!({"attempt": ATTEMPT, "revision": 1, "asked": "[h]:2222", "key_type": "ssh-ed25519", "key": "AAAA"}),
                ),
            ),
            (
                "servers.result",
                with(json!({"attempt": ATTEMPT, "revision": 1, "outcome": "ok"})),
            ),
        ]
    }

    #[test]
    fn a_secret_is_not_in_debug_output() {
        let server = json!({"name": "db1", "protocol": "ssh", "address": "h", "auth": "password"});
        let params = json!({"session_id": "s", "server": server, "secret": "hunter2-value"});
        let call = Call::parse("servers.save", &params).unwrap();
        call.validate().unwrap();
        assert!(!format!("{call:?}").contains("hunter2-value"));
        let call = Call::parse("saved_servers.save", &params).unwrap();
        call.validate().unwrap();
        assert!(!format!("{call:?}").contains("hunter2-value"));
        let params = json!({"session_id": "s", "server": server, "secret": 918273645});
        let refused = Call::parse("servers.save", &params).unwrap_err();
        assert!(
            !refused.message.contains("918273645"),
            "{}",
            refused.message
        );
        // Nor is the question of a login program shown.
        let params = json!({"session_id": "s", "id": "v", "attempt": ATTEMPT, "revision": 1, "prompt": "hunter2-value"});
        let call = Call::parse("servers.secret", &params).unwrap();
        assert!(!format!("{call:?}").contains("hunter2-value"));
    }

    #[test]
    fn every_servers_call_names_its_session() {
        let server = json!({"name": "db1", "protocol": "ssh", "address": "h", "auth": "own"});
        for (method, params) in servers_cases(server) {
            let call = Call::parse(method, &params).unwrap();
            assert_eq!(call.session_id(), Some("s"), "{method}");
        }
    }

    #[test]
    fn a_host_link_knows_four_of_the_methods() {
        let server = json!({"name": "db1", "protocol": "ssh", "address": "h", "auth": "own"});
        let known: Vec<&str> = servers_cases(server)
            .into_iter()
            .map(|(method, _)| method)
            .filter(|method| switchyard_runner::is_link_method(method))
            .collect();
        assert_eq!(
            known,
            [
                "servers.list",
                "servers.secret",
                "servers.host_key",
                "servers.result"
            ]
        );
    }

    #[test]
    fn what_a_servers_call_carries_is_checked() {
        let server =
            |auth: &str| json!({"name": "db1", "protocol": "ssh", "address": "h", "auth": auth});
        let save = |auth: &str, secret: String| json!({"session_id": "s", "server": server(auth), "secret": secret});
        let host_key = |asked: &str, key_type: &str, key: &str| json!({"session_id": "s", "id": "v", "revision": 1, "attempt": ATTEMPT, "asked": asked, "key_type": key_type, "key": key});
        let prompt = |text: String| json!({"session_id": "s", "id": "v", "revision": 1, "attempt": ATTEMPT, "prompt": text});
        let good = [
            ("servers.save", save("password", "x".repeat(8192))),
            ("servers.save", save("key_file", String::new())),
            ("servers.save", save("own", String::new())),
            (
                "servers.host_key",
                host_key("fe80::1%eth0", "ecdsa-sha2-nistp256", "AA+/x="),
            ),
            (
                "servers.host_key",
                json!({"session_id": "s", "id": "v", "revision": 1, "attempt": ATTEMPT, "asked": "h"}),
            ),
            ("servers.secret", prompt("ä".repeat(300))),
        ];
        for (method, params) in good {
            let mut params = params;
            if params["server"]["auth"] == "key_file" {
                params["server"]["key_file"] = json!("~/k");
            }
            let call = Call::parse(method, &params).unwrap();
            assert_eq!(call.validate(), Ok(()), "{method} {params}");
        }
        let bad = [
            ("servers.save", save("password", "x".repeat(8193))),
            ("servers.save", save("password", "a\nb".into())),
            ("servers.save", save("own", "x".into())),
            ("servers.save", save("token", String::new())),
            ("servers.host_key", host_key("a b", "ssh-rsa", "AAAA")),
            ("servers.host_key", host_key("", "ssh-rsa", "AAAA")),
            (
                "servers.host_key",
                host_key(&"h".repeat(301), "ssh-rsa", "AAAA"),
            ),
            ("servers.host_key", host_key("h", "ssh rsa", "AAAA")),
            (
                "servers.host_key",
                host_key("h", "ssh-rsa", "AAAA\nh ssh-rsa BBBB"),
            ),
            (
                "servers.host_key",
                host_key("h", "ssh-rsa", &"A".repeat(16385)),
            ),
            (
                "servers.host_key",
                json!({"session_id": "s", "id": "v", "revision": 1, "attempt": ATTEMPT, "asked": "h", "key": "AAAA"}),
            ),
            ("servers.secret", prompt("p".repeat(301))),
            ("servers.list", json!({"session_id": ""})),
            ("servers.remove", json!({"session_id": "s", "id": ""})),
        ];
        for (method, params) in bad {
            let call = Call::parse(method, &params).unwrap();
            assert_eq!(
                call.validate().unwrap_err().code,
                error_code::INVALID_PARAMS,
                "{method} {params}"
            );
        }
    }

    #[test]
    fn an_attempt_is_32_lower_case_hex_digits() {
        let calls = [
            (
                "servers.secret",
                json!({"session_id": "s", "id": "v", "revision": 1, "prompt": "Password:"}),
            ),
            (
                "servers.host_key",
                json!({"session_id": "s", "id": "v", "revision": 1, "asked": "h"}),
            ),
            (
                "servers.result",
                json!({"session_id": "s", "id": "v", "revision": 1, "outcome": "ok"}),
            ),
        ];
        for (method, params) in calls {
            let missing = Call::parse(method, &params).unwrap_err();
            assert_eq!(missing.code, error_code::INVALID_PARAMS, "{method}");
            let longer = format!("{ATTEMPT}0");
            let upper = ATTEMPT.to_uppercase();
            for attempt in ["", &ATTEMPT[1..], &longer, &upper, &"g".repeat(32)] {
                let mut params = params.clone();
                params["attempt"] = json!(attempt);
                let call = Call::parse(method, &params).unwrap();
                assert!(call.validate().is_err(), "{method} {attempt:?}");
            }
        }
    }

    #[test]
    fn a_refused_save_names_its_field() {
        let cases = [
            ("name", json!({"name": "-x"})),
            ("protocol", json!({"protocol": "winrm"})),
            ("address", json!({"address": "u@h"})),
            ("address", json!({"address": "-x"})),
            ("port", json!({"port": 0})),
            ("user", json!({"user": "-l root"})),
            ("auth", json!({"auth": "token"})),
            ("key_file", json!({"auth": "key_file"})),
            ("key_file", json!({"key_file": "/k"})),
        ];
        let save = |changed: &Value, secret: &str| {
            let mut server =
                json!({"name": "db1", "protocol": "ssh", "address": "h", "auth": "own"});
            let all = server.as_object_mut().unwrap();
            all.extend(changed.as_object().unwrap().clone());
            let params = json!({"session_id": "s", "server": server, "secret": secret});
            Call::parse("servers.save", &params)
                .unwrap()
                .validate()
                .unwrap_err()
        };
        for (field, changed) in cases {
            let refused = save(&changed, "");
            assert_eq!(refused.data, Some(json!({"field": field})), "{changed}");
        }
        let password = json!({"auth": "password"});
        for (changed, secret) in [(&json!({}), "x"), (&password, "a\nb")] {
            assert_eq!(save(changed, secret).data, Some(json!({"field": "secret"})));
        }
    }

    // Calendar and held notifications
    const CLIENT: &str = "123-abc.apps.googleusercontent.com";

    fn calendar_cases() -> [(&'static str, Value); 8] {
        [
            (
                "calendar.set_client",
                json!({"client_id": CLIENT, "secret": "s"}),
            ),
            ("calendar.sign_in", json!({})),
            ("calendar.accounts", json!({})),
            (
                "calendar.remove_account",
                json!({"account": "dana@example.com"}),
            ),
            ("calendar.now", json!({})),
            ("hold.get", json!({})),
            ("hold.start", json!({"minutes": 60})),
            ("hold.release", json!({})),
        ]
    }

    fn checked(method: &str, params: Value) -> Option<i64> {
        let call = Call::parse(method, &params).unwrap();
        call.validate().err().map(|e| e.code)
    }

    #[test]
    fn a_client_id_is_empty_or_googles() {
        let longest = format!("{}.apps.googleusercontent.com", "c".repeat(173));
        for good in ["", CLIENT, &longest] {
            let params = json!({"client_id": good});
            assert_eq!(checked("calendar.set_client", params), None, "{good}");
        }
        let longer = format!("c{longest}");
        for bad in ["abc", "x.apps.googleusercontent.com.evil.example", &longer] {
            let params = json!({"client_id": bad});
            assert_eq!(
                checked("calendar.set_client", params),
                Some(error_code::INVALID_PARAMS),
                "{bad}"
            );
        }
        let secret = |n: usize| json!({"client_id": CLIENT, "secret": "s".repeat(n)});
        assert_eq!(checked("calendar.set_client", secret(200)), None);
        assert_eq!(
            checked("calendar.set_client", secret(201)),
            Some(error_code::INVALID_PARAMS)
        );
        let account = |n: usize| json!({"account": "a".repeat(n)});
        assert_eq!(checked("calendar.remove_account", account(320)), None);
        for n in [0, 321] {
            assert_eq!(
                checked("calendar.remove_account", account(n)),
                Some(error_code::INVALID_PARAMS)
            );
        }
        let params = json!({"client_id": CLIENT, "secret": "hunter2-value"});
        let call = Call::parse("calendar.set_client", &params).unwrap();
        assert!(!format!("{call:?}").contains("hunter2-value"));
    }

    #[test]
    fn minutes_are_one_to_240() {
        for good in [1, 60, 240] {
            assert_eq!(checked("hold.start", json!({"minutes": good})), None);
        }
        for bad in [0, 241] {
            assert_eq!(
                checked("hold.start", json!({"minutes": bad})),
                Some(error_code::INVALID_PARAMS),
                "{bad}"
            );
        }
        for wrong in [json!({}), json!({"minutes": -1})] {
            let refused = Call::parse("hold.start", &wrong).unwrap_err();
            assert_eq!(refused.code, error_code::INVALID_PARAMS);
        }
    }

    #[test]
    fn a_host_reaches_no_calendar_call() {
        for (method, _) in calendar_cases() {
            assert!(!switchyard_runner::is_link_method(method), "{method}");
        }
        let sign_in = Call::parse("calendar.sign_in", &json!({})).unwrap();
        assert!(sign_in.belongs_to_connection());
    }

    #[test]
    fn wrong_param_types_are_invalid_params() {
        let err = Call::parse("sessions.get", &json!({"id": 5})).unwrap_err();
        assert_eq!(err.code, error_code::INVALID_PARAMS);
        let err = Call::parse("sessions.get", &json!({})).unwrap_err();
        assert_eq!(err.code, error_code::INVALID_PARAMS);
        let err = Call::parse("nope.nothing", &json!({})).unwrap_err();
        assert_eq!(err.code, error_code::METHOD_NOT_FOUND);
    }

    #[test]
    fn semantic_validation_rejects_bad_values() {
        let bad = [
            ("sessions.get", json!({"id": ""})),
            ("hosts.add", json!({"name": "Box", "ssh_target": "h"})),
            ("hosts.add", json!({"name": "local", "ssh_target": "h"})),
            (
                "hosts.add",
                json!({"name": "box", "ssh_target": "-oProxyCommand=x"}),
            ),
            (
                "creds.git",
                json!({"session_id": "s", "operation": "rm", "input": ""}),
            ),
            ("usage.summary", json!({"day": "yesterday"})),
            ("usage.history", json!({"days": 0})),
            ("usage.history", json!({"days": 367})),
            (
                "connectors.set_token",
                json!({"name": "dropbox", "token": "t"}),
            ),
            (
                "connectors.set_token",
                json!({"name": "github", "token": " "}),
            ),
        ];
        for (m, p) in bad {
            let call = Call::parse(m, &p).unwrap();
            assert_eq!(
                call.validate().unwrap_err().code,
                error_code::INVALID_PARAMS,
                "{m} {p}"
            );
        }
    }

    /// Copied from a page or a terminal, a token often brings line breaks along.
    #[test]
    fn what_is_invisible_in_a_pasted_token_is_left_out() {
        let pasted = "\u{feff} ATATT-abc\n\tdef=12\u{200b}\r\n";
        let params = json!({"name": "jira", "token": pasted});
        let call = Call::parse("connectors.set_token", &params).unwrap();
        call.validate().unwrap();
        assert_eq!(bare_token(pasted), "ATATT-abcdef=12");
    }

    #[test]
    fn words_and_limit_have_bounds() {
        let check = |params: Value| {
            Call::parse("launcher.query", &params)
                .unwrap()
                .validate()
                .map_err(|e| e.code)
        };
        assert_eq!(check(json!({"words": "é".repeat(200), "limit": 1})), Ok(()));
        assert_eq!(check(json!({"words": "", "limit": 20})), Ok(()));
        let refused = Err(error_code::INVALID_PARAMS);
        assert_eq!(check(json!({"words": "é".repeat(201)})), refused);
        assert_eq!(check(json!({"words": "w", "limit": 0})), refused);
        assert_eq!(check(json!({"words": "w", "limit": 21})), refused);
    }

    #[test]
    fn connector_tokens_never_appear_in_debug_output() {
        let call = Call::parse(
            "connectors.set_token",
            &json!({"name": "github", "token": "ghp_supersecret"}),
        )
        .unwrap();
        assert!(!format!("{call:?}").contains("ghp_supersecret"));
        let call = Call::parse(
            "tool_files.save",
            &json!({"id": "x", "content": "ghp_supersecret"}),
        )
        .unwrap();
        assert!(!format!("{call:?}").contains("ghp_supersecret"));
    }

    #[test]
    fn credential_values_never_appear_in_debug_output_or_errors() {
        let binding = json!({"name": "n", "kind": "aws_secrets_manager", "reference": "",
            "ttl_seconds": 900});
        let params = json!({"binding": binding, "secret": "hunter2-value"});
        let call = Call::parse("credentials.save", &params).unwrap();
        assert!(!format!("{call:?}").contains("hunter2-value"));
        let params = json!({"binding": binding, "secret": 918273645});
        let refused = Call::parse("credentials.save", &params).unwrap_err();
        assert_eq!(refused.code, error_code::INVALID_PARAMS);
        assert!(
            !refused.message.contains("918273645"),
            "{}",
            refused.message
        );
    }
}
