//! Typed parameters for every method in the contract (`docs/api.md`).
//!
//! `crates/proto` only defines a few request types; the small ones live here. Parsing turns a
//! method name plus raw params into a [`Call`], or a JSON-RPC error with the right code.

use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;
use switchyard_proto::{
    error_code, AgentKind, Capability, CreateSession, CredentialBinding, DecideApproval,
    FinishSteps, HookCheck, HookEvent, HookPermission, InstallUpdate, PolicyProfile, RepoConfig,
    RpcError, RuleMode, Settings,
};
use switchyard_proto::{AdoptRun, ClaimRun, RegisterTerminal, RunExited, RunStarted, StopAll};
use switchyard_secrets::Secret;

#[derive(Debug, Clone, Deserialize)]
pub struct IdParams {
    pub id: String,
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
pub struct PlanChangesParams {
    pub id: String,
    pub note: String,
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
pub struct SetOverridesParams {
    pub id: String,
    pub overrides: BTreeMap<Capability, RuleMode>,
}
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ApprovalsListParams {
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub pending_only: Option<bool>,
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
#[derive(Debug, Clone, Deserialize)]
pub struct SaveProfileParams {
    pub profile: PolicyProfile,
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
    /// The `claude` and `codex` to use there; empty: found automatically. Absent (an older app):
    /// what is stored stays.
    #[serde(default)]
    pub claude_path: Option<String>,
    #[serde(default)]
    pub codex_path: Option<String>,
}

impl std::fmt::Debug for HostsAddParams {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HostsAddParams")
            .field("name", &self.name)
            .field("ssh_target", &self.ssh_target)
            .field("link_key", &self.link_key.as_ref().map(|_| "<redacted>"))
            .field("claude_path", &self.claude_path)
            .field("codex_path", &self.codex_path)
            .finish()
    }
}
#[derive(Debug, Clone, Deserialize)]
pub struct SaveRepoParams {
    pub repo: RepoConfig,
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
    /// As in `sessions.create`; stored for later resumes too.
    #[serde(default)]
    pub trust_project_hooks: Option<bool>,
    #[serde(default)]
    pub isolate_project: Option<bool>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct KnownGapsParams {
    pub agent: switchyard_proto::AgentKind,
    /// `local` (default) or a host name.
    #[serde(default)]
    pub host: Option<String>,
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
        AdminUnlock = "admin.unlock",
        SessionsList = "sessions.list",
        InboxRefresh = "inbox.refresh",
        PoliciesList = "policies.list",
        SettingsGet = "settings.get",
        CredentialsList = "credentials.list",
        HostsList = "hosts.list",
        ReposList = "repos.list",
        ConnectorsList = "connectors.list",
        MarketplacesList = "marketplaces.list",
        UpdatesStatus = "updates.status",
        UpdatesCheck = "updates.check",
        AgentsPrograms = "agents.programs",
        ExtensionsWarnings = "extensions.warnings",
        ToolFilesList = "tool_files.list",
    }
    typed {
        SessionsGet(IdParams) = "sessions.get",
        SessionsCreate(CreateSession) = "sessions.create",
        SessionsAttachCommand(IdParams) = "sessions.attach_command",
        SessionsApprovePlan(IdParams) = "sessions.approve_plan",
        SessionsRequestPlanChanges(PlanChangesParams) = "sessions.request_plan_changes",
        SessionsRetry(RetryParams) = "sessions.retry",
        SessionsFinish(FinishParams) = "sessions.finish",
        SessionsGraduate(GraduateParams) = "sessions.graduate",
        SessionsDiscard(IdParams) = "sessions.discard",
        SessionsRemove(IdsParams) = "sessions.remove",
        SessionsLinkSource(LinkSourceParams) = "sessions.link_source",
        SessionsSetOverrides(SetOverridesParams) = "sessions.set_overrides",
        SessionsBrief(IdParams) = "sessions.brief",
        SessionsPlan(IdParams) = "sessions.plan",
        SessionsDiff(IdParams) = "sessions.diff",
        SessionsRules(IdParams) = "sessions.rules",
        ApprovalsList(ApprovalsListParams) = "approvals.list",
        ApprovalsDecide(DecideApproval) = "approvals.decide",
        HookCheck(HookCheck) = "hook.check",
        HookEvent(HookEvent) = "hook.event",
        SessionsContinue(IdParams) = "sessions.continue",
        RunsClaim(ClaimRun) = "runs.claim",
        RunsStarted(RunStarted) = "runs.started",
        RunsExited(RunExited) = "runs.exited",
        RunsAdopt(AdoptRun) = "runs.adopt",
        RunsStopAll(StopAll) = "runs.stop_all",
        TerminalsRegister(RegisterTerminal) = "terminals.register",
        HookPermission(HookPermission) = "hook.permission",
        CredsAws(CredsAwsParams) = "creds.aws",
        CredsGit(CredsGitParams) = "creds.git",
        InboxList(InboxListParams) = "inbox.list",
        InboxMarkSeen(IdParams) = "inbox.mark_seen",
        InboxDismiss(IdParams) = "inbox.dismiss",
        InboxDismissMany(IdsParams) = "inbox.dismiss_many",
        PoliciesSave(SaveProfileParams) = "policies.save",
        PoliciesDelete(NameParams) = "policies.delete",
        SettingsSave(SaveSettingsParams) = "settings.save",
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
        ExtensionsList(ExtensionsListParams) = "extensions.list",
        PoliciesKnownGaps(KnownGapsParams) = "policies.known_gaps",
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
    }
}

/// What an agent may still ask on the owner's socket: calls that decide and change nothing. What
/// it needs beyond that is on its own socket. Everything not named here is the owner's alone, so a
/// new method is refused until someone has thought about it.
pub const OPEN_TO_AGENTS: &[&str] = &[
    "agents.programs",
    "connectors.list",
    "extensions.available",
    "extensions.get",
    "extensions.list",
    "extensions.warnings",
    "hosts.list",
    "machine.status",
    "marketplaces.list",
    "policies.known_gaps",
    "policies.list",
    "repos.list",
    "sessions.attach_command",
    "sessions.brief",
    "sessions.get",
    "sessions.list",
    "sessions.plan",
    "sessions.rules",
    "settings.get",
    "system.ping",
    "tool_files.list",
    "tool_files.read",
];

fn err(code: i64, message: impl Into<String>) -> RpcError {
    RpcError {
        code,
        message: message.into(),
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
    /// Methods that need an admin token (`docs/api.md`). `approvals.decide` needs one only for
    /// `always`.
    pub fn requires_admin(&self) -> bool {
        match self {
            Call::PoliciesSave(_)
            | Call::PoliciesDelete(_)
            | Call::SettingsSave(_)
            | Call::CredentialsSave(_)
            | Call::CredentialsDelete(_)
            | Call::HostsAdd(_)
            | Call::HostsRemove(_)
            | Call::ConnectorsSetToken(_)
            | Call::ExtensionsSetEnabled(_)
            | Call::ExtensionsInstall(_)
            | Call::ExtensionsUpdate(_)
            | Call::ExtensionsRemove(_)
            | Call::MarketplacesAdd(_)
            | Call::ToolFilesSave(_)
            | Call::MarketplacesRemove(_) => true,
            Call::ApprovalsDecide(d) => d.decision == switchyard_proto::ApprovalDecision::Always,
            _ => false,
        }
    }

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
        )
    }

    /// The session a call acts on behalf of, for host scoping.
    pub fn session_id(&self) -> Option<&str> {
        match self {
            Call::HookCheck(h) => Some(&h.session_id),
            Call::HookEvent(h) => Some(&h.session_id),
            Call::RunsExited(r) => Some(&r.session_id),
            Call::RunsAdopt(a) => Some(&a.session_id),
            Call::HookPermission(h) => Some(&h.session_id),
            Call::CredsAws(c) => Some(&c.session_id),
            Call::CredsGit(c) => Some(&c.session_id),
            _ => None,
        }
    }

    /// Semantic checks beyond what serde enforces.
    pub fn validate(&self) -> Result<(), RpcError> {
        let bad = |m: &str| Err(err(error_code::INVALID_PARAMS, m.to_string()));
        let id_ok = |s: &str| !s.is_empty() && s.len() <= 256;
        match self {
            Call::SessionsGet(p)
            | Call::SessionsAttachCommand(p)
            | Call::SessionsApprovePlan(p)
            | Call::SessionsDiscard(p)
            | Call::SessionsBrief(p)
            | Call::SessionsPlan(p)
            | Call::SessionsDiff(p)
            | Call::SessionsRules(p)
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
            Call::SessionsContinue(p) if !id_ok(&p.id) => bad("id must be 1 to 256 characters"),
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
            Call::HookCheck(h) if !id_ok(&h.session_id) || h.tool_name.is_empty() => {
                bad("session_id and tool_name are required")
            }
            Call::HookEvent(h) if !id_ok(&h.session_id) || h.event.is_empty() => {
                bad("session_id and event are required")
            }
            Call::HookPermission(h) if !id_ok(&h.session_id) || h.tool_name.is_empty() => {
                bad("session_id and tool_name are required")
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
                let mut paths = h.claude_path.iter().chain(&h.codex_path);
                if paths.any(|p| p.len() > 4096 || p.chars().any(char::is_control)) {
                    return bad("a program path is one line of at most 4096 characters");
                }
                switchyard_runner::ssh::validate_target(&h.ssh_target)
                    .map_err(|e| err(error_code::INVALID_PARAMS, e.to_string()))
            }
            Call::ConnectorsSetToken(t) => {
                if !matches!(t.name.as_str(), "jira" | "github" | "slack" | "onepassword") {
                    return bad("name must be jira, github, slack or onepassword");
                }
                if t.token.trim().is_empty()
                    || t.token.len() > 8192
                    || t.token.chars().any(char::is_control)
                {
                    return bad("token must be 1 to 8192 printable characters");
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn extension_methods_parse_and_the_changing_ones_need_admin() {
        let agent = json!({"agent": "claude"});
        let reads = [
            ("extensions.list", json!({})),
            ("extensions.get", json!({"id": "x"})),
            ("extensions.available", json!({"query": "q"})),
            ("marketplaces.list", Value::Null),
            ("updates.status", Value::Null),
            ("updates.check", Value::Null),
            ("agents.programs", Value::Null),
            ("extensions.warnings", Value::Null),
            ("updates.install", json!({"version": "0.2.0"})),
        ];
        for (method, params) in reads {
            let call = Call::parse(method, &params).unwrap_or_else(|e| panic!("{method}: {e:?}"));
            assert!(!call.requires_admin(), "{method}");
        }
        let writes = [
            (
                "extensions.set_enabled",
                json!({"id": "x", "enabled": true}),
            ),
            (
                "extensions.install",
                json!({"agent": "claude", "name": "p", "marketplace": "m"}),
            ),
            ("extensions.update", json!({"id": "x"})),
            ("extensions.remove", json!({"id": "x"})),
            (
                "marketplaces.add",
                json!({"agent": "claude", "source": "o/r"}),
            ),
            (
                "marketplaces.remove",
                json!({"agent": "claude", "name": "m"}),
            ),
        ];
        for (method, params) in writes {
            let call = Call::parse(method, &params).unwrap_or_else(|e| panic!("{method}: {e:?}"));
            assert!(call.requires_admin(), "{method}");
        }
        let _ = agent;
    }

    #[test]
    fn every_contract_method_parses() {
        // Params that satisfy each typed method; none-methods accept null.
        let id = json!({"id": "s1"});
        let cases: Vec<(&str, Value)> = vec![
            ("system.ping", Value::Null),
            ("events.subscribe", Value::Null),
            ("admin.unlock", Value::Null),
            ("sessions.list", Value::Null),
            ("sessions.get", id.clone()),
            ("sessions.create", json!({"workspace": {"kind": "scratch"}})),
            ("sessions.attach_command", id.clone()),
            ("sessions.approve_plan", id.clone()),
            (
                "sessions.request_plan_changes",
                json!({"id": "s", "note": "n"}),
            ),
            ("sessions.retry", id.clone()),
            ("sessions.finish", id.clone()),
            ("sessions.graduate", id.clone()),
            ("sessions.discard", id.clone()),
            ("sessions.remove", json!({"ids": ["s"]})),
            (
                "sessions.link_source",
                json!({"id": "s", "source_item_id": "i"}),
            ),
            (
                "sessions.set_overrides",
                json!({"id": "s", "overrides": {"aws_read": "allow"}}),
            ),
            ("sessions.brief", id.clone()),
            ("sessions.plan", id.clone()),
            ("sessions.diff", id.clone()),
            ("sessions.rules", id.clone()),
            ("approvals.list", Value::Null),
            (
                "approvals.decide",
                json!({"id": "a", "decision": "once", "answered_from": "terminal"}),
            ),
            (
                "hook.check",
                json!({"session_id": "s", "tool_name": "Bash", "tool_input": {}}),
            ),
            ("hook.event", json!({"session_id": "s", "event": "Stop"})),
            (
                "hook.permission",
                json!({"session_id": "s", "tool_name": "Bash", "tool_input": {}}),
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
            ("policies.list", Value::Null),
            ("policies.delete", json!({"name": "n"})),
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
            ("connectors.list", Value::Null),
            (
                "connectors.set_token",
                json!({"name": "github", "token": "t"}),
            ),
        ];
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
            SYSTEM_PING,
            EVENTS_SUBSCRIBE,
            ADMIN_UNLOCK,
            SESSIONS_LIST,
            SESSIONS_GET,
            SESSIONS_CREATE,
            SESSIONS_ATTACH_COMMAND,
            SESSIONS_APPROVE_PLAN,
            SESSIONS_REQUEST_PLAN_CHANGES,
            SESSIONS_RETRY,
            SESSIONS_FINISH,
            SESSIONS_GRADUATE,
            SESSIONS_DISCARD,
            SESSIONS_LINK_SOURCE,
            SESSIONS_SET_OVERRIDES,
            SESSIONS_BRIEF,
            SESSIONS_PLAN,
            SESSIONS_DIFF,
            SESSIONS_RULES,
            APPROVALS_LIST,
            APPROVALS_DECIDE,
            HOOK_CHECK,
            HOOK_EVENT,
            HOOK_PERMISSION,
            CREDS_AWS,
            CREDS_GIT,
            INBOX_LIST,
            INBOX_REFRESH,
            INBOX_MARK_SEEN,
            INBOX_DISMISS,
            INBOX_DISMISS_MANY,
            POLICIES_LIST,
            POLICIES_SAVE,
            POLICIES_DELETE,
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
            "ttl_seconds": 900, "visibility": "env_visible"});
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

    #[test]
    fn admin_requirement_matches_the_contract() {
        let admin = [
            ("policies.delete", json!({"name": "n"})),
            ("credentials.delete", json!({"name": "n"})),
            ("tool_files.save", json!({"id": "x", "content": "c"})),
            ("hosts.remove", json!({"name": "n"})),
            (
                "approvals.decide",
                json!({"id": "a", "decision": "always", "answered_from": "app"}),
            ),
        ];
        for (m, p) in admin {
            assert!(Call::parse(m, &p).unwrap().requires_admin(), "{m}");
        }
        let open = Call::parse(
            "approvals.decide",
            &json!({"id": "a", "decision": "once", "answered_from": "app"}),
        )
        .unwrap();
        assert!(!open.requires_admin());
        assert!(!Call::parse("sessions.list", &Value::Null)
            .unwrap()
            .requires_admin());
    }
}
