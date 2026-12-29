//! Switching the engine of an agent: what it can be switched to, and the checks before anything
//! is stopped.

use super::kinds::program_kinds;
use super::on_limit::OWNER_CHOOSES_ENGINE;
use super::*;
use chrono::TimeDelta;
use switchyard_proto::{
    kinds, AgentKind, CliCheck, Session, SwitchEngine, SwitchOption, WaitingReason,
};

/// The version that brought the switch.
const BROUGHT_IN: (u32, u32, u32) = (0, 1, 33);
const UPDATE_TO_SWITCH: &str = "Update Switchyard on this computer to switch the engine.";
/// An agent that was heard this long after its log was last written may have gone on in a
/// conversation that Core does not know. The notice of an idle prompt comes a minute after a turn.
const HEARD_AFTER_THE_LOG: TimeDelta = TimeDelta::minutes(2);
const CHECK_LIMIT: std::time::Duration = std::time::Duration::from_secs(8);
const HOST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// A refusal that an app can tell apart by `data.why`.
fn refused(why: &str, message: impl Into<String>) -> RpcError {
    let mut error = conflict(message);
    error.data = Some(serde_json::json!({ "why": why }));
    error
}

fn name_of(agent: AgentKind) -> &'static str {
    kinds::of(agent).name
}

/// Why an engine with this check cannot start. One that is signed out can: its login appears.
fn cannot_start(check: &CliCheck) -> Option<String> {
    let usable = check.found && check.version.is_some() && check.too_old != Some(true);
    (!usable).then(|| {
        check
            .problem
            .clone()
            .unwrap_or_else(|| format!("{} cannot start there.", name_of(check.agent)))
    })
}

fn option_of(
    session: &Session,
    agent: AgentKind,
    checked: &Result<Vec<CliCheck>, String>,
) -> SwitchOption {
    let check = checked
        .as_ref()
        .ok()
        .and_then(|clis| clis.iter().find(|check| check.agent == agent));
    let reason = match (checked, check) {
        (Err(why), _) => Some(why.clone()),
        (Ok(_), Some(check)) => cannot_start(check),
        (Ok(_), None) => Some(UPDATE_TO_SWITCH.into()),
    };
    let signed_out = check.is_some_and(|check| check.logged_in == Some(false));
    SwitchOption {
        agent,
        available: reason.is_none(),
        warning: (reason.is_none() && signed_out).then(|| {
            let name = name_of(agent);
            format!("{name} is signed out. Its sign-in appears in the tab.")
        }),
        reason,
        has_tab: session.engines.iter().any(|tab| tab.agent == agent),
        limit_reached: false,
        resets_at: None,
    }
}

impl Engine {
    /// The programs of `agents` on a computer as they are now, or why none of them can be used.
    async fn engine_checks(
        &self,
        host: &str,
        agents: Vec<AgentKind>,
    ) -> Result<Vec<CliCheck>, String> {
        if host == switchyard_proto::LOCAL_HOST {
            let engine = self.arc();
            return tokio::task::spawn_blocking(move || {
                agents
                    .into_iter()
                    .map(|agent| engine.check_cli(agent, CHECK_LIMIT))
                    .collect()
            })
            .await
            .map_err(|e| e.to_string());
        }
        // An old Runner that says its version is told to update, though it is not connected.
        let version_known = self.links().is_some_and(|links| {
            links
                .hosts()
                .iter()
                .any(|h| h.name == host && h.daemon_version.is_some())
        });
        if version_known && !self.runner_is_new_enough(host, BROUGHT_IN) {
            return Err(UPDATE_TO_SWITCH.into());
        }
        if !self.host_connected(host) {
            return Err(format!("{host} is not connected."));
        }
        self.check_clis_on(host).await
    }

    pub(super) async fn switch_options(&self, id: &str) -> ApiResult {
        let session = self.session(id)?;
        let others: Vec<AgentKind> = program_kinds()
            .filter(|&agent| agent != session.agent)
            .collect();
        let checked = self.engine_checks(&session.host, others.clone()).await;
        let options: Vec<SwitchOption> = others
            .into_iter()
            .map(|agent| {
                let spent = self.spent(agent, &session.host);
                SwitchOption {
                    limit_reached: spent.is_some(),
                    // A guess is not shown as the time of a reset.
                    resets_at: spent.filter(|(_, known)| *known).map(|(until, _)| until),
                    ..option_of(&session, agent, &checked)
                }
            })
            .collect();
        to_value(&options)
    }

    /// `sessions.switch_engine`: nothing is changed or stopped until every check has passed.
    pub(super) async fn switch_engine(&self, call: SwitchEngine) -> ApiResult {
        self.not_an_agent(&call.id, OWNER_CHOOSES_ENGINE)?;
        let session = self.session(&call.id)?;
        if call.agent == session.agent {
            let name = name_of(call.agent);
            return Err(invalid(format!("the agent works with {name} already")));
        }
        self.can_switch(&session)?;
        if call.when.is_none() && self.in_mid_turn(&session) {
            let name = name_of(session.agent);
            return Err(refused("working", format!("{name} is working.")));
        }
        let checked = self.engine_checks(&session.host, vec![call.agent]).await;
        if let Some(reason) = option_of(&session, call.agent, &checked).reason {
            return Err(refused("unavailable", reason));
        }
        if !call.accept_gaps {
            if let Some(gap) = self.part_may_be_missing(&session).await {
                let mut error = conflict(gap.clone());
                error.data = Some(serde_json::json!({ "why": "gaps", "gaps": [gap] }));
                return Err(error);
            }
        }
        self.begin_switch(call).await
    }

    /// `sessions.switch_cancel`. No switch can be under way yet, so the session stays as it is.
    pub(super) fn switch_cancel(&self, id: &str) -> ApiResult {
        let session = self.session(id)?;
        to_value(&self.shown(session))
    }

    fn can_switch(&self, session: &Session) -> Result<(), RpcError> {
        if !matches!(
            session.state,
            SessionState::Running | SessionState::WaitingOnMe | SessionState::Failed
        ) {
            return Err(conflict(
                "An agent that is being prepared, in review or done cannot switch its engine.",
            ));
        }
        // A folder on another computer is not looked for here.
        let gone = session.path.is_empty()
            || session.copy_removed_at.is_some()
            || (session.host == switchyard_proto::LOCAL_HOST
                && !std::path::Path::new(&session.path).is_dir());
        if gone {
            return Err(conflict("The folder of this agent is not there."));
        }
        // Only a look: the switch takes the lock itself.
        if session.switching.is_some() || self.mark_busy(&session.id).is_err() {
            return Err(refused(
                "busy",
                "Another change of this agent is under way; try again in a moment.",
            ));
        }
        Ok(())
    }

    /// In the middle of a turn. A question at the end of a turn does not count.
    fn in_mid_turn(&self, session: &Session) -> bool {
        match session.state {
            SessionState::Running => true,
            SessionState::WaitingOnMe => {
                session.waiting_reason == Some(WaitingReason::Terminal)
                    || self.questions.dialog_is_open(&session.id)
            }
            _ => false,
        }
    }

    /// The sentence for a conversation that Core may know only in part: one that the owner began
    /// inside the program before Core followed those.
    async fn part_may_be_missing(&self, session: &Session) -> Option<String> {
        let heard = session.last_event_at?;
        let mut conversations = session.conversations_of(session.agent);
        // Claude's first conversation has the agent's own id.
        if session.agent == AgentKind::Claude {
            conversations.push(session.id.clone());
        }
        let workspace = self.workspace(&session.host).ok()?;
        let asked = workspace.log_written(session.agent, conversations);
        let written = tokio::time::timeout(HOST_TIMEOUT, asked)
            .await
            .ok()?
            .ok()??;
        (heard > written + HEARD_AFTER_THE_LOG).then(|| {
            let name = name_of(session.agent);
            format!("The newest part of the conversation of {name} may be missing.")
        })
    }

    async fn begin_switch(&self, _call: SwitchEngine) -> ApiResult {
        Err(internal("not built yet"))
    }
}
