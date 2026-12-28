//! Switching the engine of an agent: what it can be switched to, the checks before anything is
//! stopped, and the switch: stop the old engine, read the conversations, change the record,
//! offer the new one.

use super::handover::{message, FolderState, Told, Why};
use super::kinds::program_kinds;
use super::on_limit::OWNER_CHOOSES_ENGINE;
use super::opencode::new_conversation_id;
use super::runs::{is_live, CONTINUE_PROMPT};
use super::sessions::{compose_prompt, current_conversation, Busy};
use super::*;
use chrono::TimeDelta;
use std::collections::HashMap;
use std::sync::Mutex;
use switchyard_proto::{
    kinds, AgentKind, CliCheck, EngineTab, Interruption, InterruptionCause, NoticeKind, Session,
    StatedPlan, SwitchEngine, SwitchOption, SwitchPhase, SwitchWhen, Switching, WaitingReason,
};
use switchyard_runner::handover::{EngineAsk, HandoverWritten};

/// The version that brought the switch.
const BROUGHT_IN: (u32, u32, u32) = (0, 1, 33);
const UPDATE_TO_SWITCH: &str = "Update Switchyard on this computer to switch the engine.";
/// An agent that was heard this long after its log was last written may have gone on in a
/// conversation that Core does not know. The notice of an idle prompt comes a minute after a turn.
const HEARD_AFTER_THE_LOG: TimeDelta = TimeDelta::minutes(2);
const CHECK_LIMIT: std::time::Duration = std::time::Duration::from_secs(8);
const HOST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);
const CANCELLED: &str = "The switch was cancelled.";

/// Why a switch did not happen.
#[derive(Debug)]
#[allow(dead_code)] // The words are for those that switch by themselves.
pub(super) enum SwitchFailure {
    /// The new engine cannot start. Before the record changed nothing was stopped; after it the
    /// session has failed and offers Retry.
    Unavailable(String),
    /// Not all of the conversation could be read.
    Gaps(Vec<String>),
    /// The agent stays with the engine it had.
    Kept(String),
}

/// What is asked of a switch.
struct Order {
    to: AgentKind,
    why: Why,
    remark: Option<String>,
    by_itself: bool,
    accept_gaps: bool,
}

/// A switch that holds its session. Past `committed` the record names the new engine and a cancel
/// comes too late.
#[derive(Default)]
struct Going {
    cancelled: bool,
    committed: bool,
}

#[derive(Default)]
pub(super) struct Switches {
    going: Mutex<HashMap<String, Going>>,
    /// What happened and the owner's remark, for a switch that asks about gaps.
    asked: Mutex<HashMap<String, (Why, Option<String>)>>,
}

/// What was read for a switch.
struct Prepared {
    written: HandoverWritten,
    /// The engine resumes its own conversation.
    back: bool,
    /// It was here before, and its conversation is not there any more.
    gone: bool,
}

fn busy() -> RpcError {
    refused(
        "busy",
        "Another change of this agent is under way; try again in a moment.",
    )
}

fn fresh_conversation(agent: AgentKind) -> Option<String> {
    match agent {
        AgentKind::Claude => Some(uuid::Uuid::new_v4().to_string()),
        // Codex names its own.
        AgentKind::Codex => None,
        AgentKind::Opencode => Some(new_conversation_id()),
    }
}

/// The files that a patch of `git diff` names.
fn files_of(patch: &str) -> Vec<String> {
    let named = |line: &str| {
        if let Some(names) = line.strip_prefix("diff --git ") {
            let name = names
                .rsplit_once(" b/")
                .or_else(|| names.rsplit_once(" \"b/"))?
                .1;
            return Some(name.trim_end_matches('"').to_string());
        }
        let large = line.strip_prefix("[untracked file too large to show: ")?;
        Some(large.strip_suffix(']')?.to_string())
    };
    patch.lines().filter_map(named).collect()
}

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
            .map(|agent| option_of(&session, agent, &checked))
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

    /// `sessions.switch_cancel`: ends a switch that waits, and one that has not changed the record
    /// yet.
    pub(super) fn switch_cancel(&self, id: &str) -> ApiResult {
        self.not_an_agent(id, OWNER_CHOOSES_ENGINE)?;
        self.session(id)?;
        // Both: a switch that has just begun to wait still holds the session for a moment.
        self.end_switch(id);
        self.drop_waiting_switch(id);
        to_value(&self.shown(self.session(id)?))
    }

    /// Tells a switch that is going on to end.
    pub(super) fn end_switch(&self, id: &str) {
        if let Some(switch) = self.switches.going.lock().unwrap().get_mut(id) {
            switch.cancelled |= !switch.committed;
        }
    }

    /// A switch that only waits, for the end of a turn or for the owner's word, is over.
    pub(super) fn drop_waiting_switch(&self, id: &str) {
        let _ = self.update_session(id, |s| {
            let waits = s
                .switching
                .as_ref()
                .is_some_and(|w| matches!(w.phase, SwitchPhase::Asks | SwitchPhase::Finishing));
            if waits {
                s.switching = None;
            }
            waits
        });
    }

    fn switch_state(&self, session: &Session) -> Result<(), RpcError> {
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
        let under_way = session
            .switching
            .as_ref()
            .is_some_and(|w| !matches!(w.phase, SwitchPhase::Asks | SwitchPhase::Finishing));
        if under_way {
            return Err(busy());
        }
        Ok(())
    }

    fn can_switch(&self, session: &Session) -> Result<(), RpcError> {
        self.switch_state(session)?;
        // Only a look: the switch takes the lock itself.
        self.mark_busy(&session.id).map(drop).map_err(|_| busy())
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
        // Only a record from before conversations were followed names none; for any other the
        // times say nothing.
        if session.agent != AgentKind::Claude || session.conversation_id.is_some() {
            return None;
        }
        let heard = session.last_event_at?;
        let mut conversations = session.conversations_of(session.agent);
        // Claude's first conversation has the agent's own id.
        conversations.push(session.id.clone());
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

    /// Starts the switch and answers the session as soon as it holds it; the rest goes on by
    /// itself and is told by events.
    async fn begin_switch(&self, call: SwitchEngine) -> ApiResult {
        let engine = self.arc();
        let (say, said) = tokio::sync::oneshot::channel();
        tokio::spawn(async move {
            let claimed = engine.claim_switch(&call.id, call.agent, call.when, false);
            let (_busy, in_turn, was_asking) = match claimed {
                Ok(claimed) => claimed,
                Err(e) => {
                    let _ = say.send(Err(e));
                    return;
                }
            };
            let session = engine.session(&call.id);
            let asked = engine.switches.asked.lock().unwrap().remove(&call.id);
            // Kept only for the switch that asks now; one that ended otherwise left it behind.
            let asked = asked.filter(|_| was_asking);
            let (why, remark) = match (asked, &session) {
                (Some((why, remark)), _) => (why, call.remark.clone().or(remark)),
                (None, Ok(session)) => (
                    engine.why_of(session, call.agent, in_turn),
                    call.remark.clone(),
                ),
                (None, Err(_)) => return,
            };
            let _ = say.send(session.map(|session| engine.shown(session)));
            let order = Order {
                to: call.agent,
                why,
                remark,
                by_itself: false,
                accept_gaps: call.accept_gaps,
            };
            let _ = engine.run_switch(&call.id, order).await;
        });
        let session = said
            .await
            .map_err(|_| internal("the switch did not start"))??;
        to_value(&session)
    }

    /// What Core does without the owner: at a limit, and back when it is over.
    pub(super) async fn switch_now(
        &self,
        id: &str,
        to: AgentKind,
        why: Why,
        remark: Option<String>,
        by_itself: bool,
    ) -> Result<(), SwitchFailure> {
        let kept = |e: RpcError| SwitchFailure::Kept(e.message);
        let (_busy, ..) = self
            .claim_switch(id, to, Some(SwitchWhen::Now), by_itself)
            .map_err(kept)?;
        let host = self.session(id).map_err(kept)?.host;
        let checked = self.engine_checks(&host, vec![to]).await;
        let session = self.session(id).map_err(kept)?;
        if let Some(reason) = option_of(&session, to, &checked).reason {
            self.not_switching(id);
            self.switches.going.lock().unwrap().remove(id);
            return Err(SwitchFailure::Unavailable(reason));
        }
        let order = Order {
            to,
            why,
            remark,
            by_itself,
            accept_gaps: false,
        };
        self.run_switch(id, order).await
    }

    /// Takes the session for a switch and looks again at what may have changed since the checks.
    /// Also says whether a turn is open, and whether a switch was asking about gaps.
    fn claim_switch(
        &self,
        id: &str,
        to: AgentKind,
        when: Option<SwitchWhen>,
        by_itself: bool,
    ) -> Result<(Busy<'_>, bool, bool), RpcError> {
        let held = self.mark_busy(id).map_err(|_| busy())?;
        let session = self.session(id)?;
        if session.agent == to {
            let name = name_of(to);
            return Err(invalid(format!("the agent works with {name} already")));
        }
        self.switch_state(&session)?;
        let in_turn = self.in_mid_turn(&session);
        if in_turn && when != Some(SwitchWhen::Now) {
            let name = name_of(session.agent);
            let message = match when {
                None => format!("{name} is working."),
                Some(_) => format!("Waiting for {name} to finish is not built yet."),
            };
            return Err(refused("working", message));
        }
        let was_asking = session
            .switching
            .as_ref()
            .is_some_and(|w| w.phase == SwitchPhase::Asks);
        self.switches
            .going
            .lock()
            .unwrap()
            .insert(id.to_string(), Going::default());
        self.update_session(id, |s| {
            s.switching = Some(Switching {
                to,
                phase: SwitchPhase::Stopping,
                gaps: Vec::new(),
                by_itself,
            });
            true
        })?;
        Ok((held, in_turn, was_asking))
    }

    /// What happened to the agent, as the new engine is told, from before anything is stopped.
    fn why_of(&self, session: &Session, to: AgentKind, in_turn: bool) -> Why {
        let was_here = session
            .engines
            .iter()
            .any(|tab| tab.agent == to && tab.agent_started);
        let shown = self.shown(session.clone());
        if was_here {
            Why::Back
        } else if shown.limit_stop.is_some() {
            Why::Limit
        } else {
            let question = shown.question.map(|q| format!("{}\n{}", q.title, q.text));
            Why::Owner { in_turn, question }
        }
    }

    /// The caller holds the session.
    async fn run_switch(&self, id: &str, order: Order) -> Result<(), SwitchFailure> {
        let outcome = self.switch_held(id, order).await;
        self.switches.going.lock().unwrap().remove(id);
        outcome
    }

    async fn switch_held(&self, id: &str, order: Order) -> Result<(), SwitchFailure> {
        let to = order.to;
        let session = self
            .session(id)
            .map_err(|e| SwitchFailure::Kept(e.message))?;
        let was_working = self.in_mid_turn(&session);
        let stop = self.shown(session.clone()).limit_stop;
        let limit_resets_at = stop.and_then(|stop| stop.resets_at);

        if let Err(e) = self.stop_for_switch(id).await {
            // With its run still there nothing happened, and the agent goes on.
            if self.run_may_remain(id) == Some(true) {
                self.not_switching(id);
                self.say_not_switched(&session, &e.message);
                return Err(SwitchFailure::Kept(e.message));
            }
            return Err(self.give_up(id, was_working, e.message));
        }
        if self.switch_is_cancelled(id) {
            return Err(self.cancelled(id, was_working));
        }
        let _ = self.update_session(id, |s| {
            if let Some(switching) = &mut s.switching {
                switching.phase = SwitchPhase::Reading;
            }
            true
        });
        // The old engine is gone: what it said last and where it is are final now.
        let session = self
            .session(id)
            .map_err(|e| SwitchFailure::Kept(e.message))?;
        let prepared = match self.prepare_handover(&session, to).await {
            Ok(prepared) => prepared,
            Err(why) => return Err(self.give_up(id, was_working, why)),
        };
        if self.switch_is_cancelled(id) {
            return Err(self.cancelled(id, was_working));
        }
        let gaps = prepared.written.gaps.clone();
        if !gaps.is_empty() && !order.accept_gaps {
            let asks = (!order.by_itself).then(|| Switching {
                to,
                phase: SwitchPhase::Asks,
                gaps: gaps.clone(),
                by_itself: false,
            });
            if asks.is_some() {
                let asked = (order.why, order.remark);
                let mut all = self.switches.asked.lock().unwrap();
                all.insert(id.to_string(), asked);
            } else {
                self.say_not_switched(&session, &gaps.join(" "));
            }
            self.stopped_without_offer(id, was_working, asks);
            return Err(SwitchFailure::Gaps(gaps));
        }

        let idle = order.by_itself && !was_working && matches!(order.why, Why::Back);
        let why = match order.why {
            Why::Back if !prepared.back => Why::Owner {
                in_turn: false,
                question: None,
            },
            why => why,
        };
        let told = Telling {
            why,
            from: session.agent,
            to,
            remark: order.remark.as_deref(),
            back: prepared.back,
            idle,
        };
        let text = self.first_message(&session, told, &prepared.written).await;
        {
            let mut going = self.switches.going.lock().unwrap();
            let switch = going.entry(id.to_string()).or_default();
            if switch.cancelled {
                drop(going);
                return Err(self.cancelled(id, was_working));
            }
            switch.committed = true;
        }

        // A message of the owner that the old engine never had is not given to another.
        let unsent = self.kept_handover(id).is_none()
            && self
                .undelivered_prompt(id)
                .is_some_and(|p| p != CONTINUE_PROMPT);
        if session.agent == AgentKind::Opencode && unsent {
            self.say_message_in_doubt(id);
        }
        // OpenCode takes no instructions for one start.
        let quiet = idle && to != AgentKind::Opencode;
        match quiet {
            true => self.keep_note_for(id, to, &text),
            false => self.keep_prompt_for(id, to, &text),
        }
        let now = self.now();
        self.update_session(id, |s| {
            change_engine(s, to, &prepared, order.by_itself, now, limit_resets_at);
            true
        })
        .map_err(|e| SwitchFailure::Kept(e.message))?;
        self.end_questions(id);
        self.end_limit_stop(id);
        self.last_events.lock().unwrap().remove(id);
        self.resume_log.lock().unwrap().remove(id);
        self.resume_notes.lock().unwrap().remove(id);

        if let Err(e) = self.resume_session(id, false).await {
            let reason = e.reason().to_string();
            self.not_switching(id);
            self.fail_session(id, &reason);
            return Err(SwitchFailure::Unavailable(reason));
        }
        let _ = self.update_session(id, |s| {
            s.switching = None;
            if quiet && s.state == SessionState::Running {
                s.state = SessionState::WaitingOnMe;
                s.waiting_reason = Some(WaitingReason::Question);
            }
            true
        });
        if prepared.gone {
            let name = name_of(to);
            self.notice(
                NoticeKind::WaitingOnYou,
                &session,
                "a new conversation",
                &format!(
                    "The earlier conversation of {name} is gone; it starts a new one with the \
                     whole history."
                ),
            );
        }
        Ok(())
    }

    fn switch_is_cancelled(&self, id: &str) -> bool {
        let going = self.switches.going.lock().unwrap();
        going.get(id).is_some_and(|switch| switch.cancelled)
    }

    fn not_switching(&self, id: &str) {
        let _ = self.update_session(id, |s| s.switching.take().is_some());
    }

    fn say_not_switched(&self, session: &Session, why: &str) {
        self.notice(
            NoticeKind::AgentFailed,
            session,
            "could not switch the engine",
            why,
        );
    }

    fn cancelled(&self, id: &str, was_working: bool) -> SwitchFailure {
        self.stopped_without_offer(id, was_working, None);
        SwitchFailure::Kept(CANCELLED.into())
    }

    fn give_up(&self, id: &str, was_working: bool, why: String) -> SwitchFailure {
        self.stopped_without_offer(id, was_working, None);
        if let Ok(session) = self.session(id) {
            self.say_not_switched(&session, &why);
        }
        SwitchFailure::Kept(why)
    }

    /// The old engine is stopped and nothing is offered: it stays so, with Continue, until the
    /// owner acts. `switching` is what still waits for them.
    fn stopped_without_offer(&self, id: &str, was_working: bool, switching: Option<Switching>) {
        self.end_questions(id);
        self.leave_stopped(id, true);
        let at = self.now();
        let _ = self.update_session(id, |s| {
            s.interruption.get_or_insert(Interruption {
                cause: InterruptionCause::Unknown,
                was_working,
                at,
            });
            s.state = SessionState::WaitingOnMe;
            s.waiting_reason = Some(WaitingReason::Interrupted);
            s.failure_reason = None;
            s.ended_at = None;
            s.switching = switching;
            true
        });
    }

    /// A switch that Core was stopped in: after the record changed the new engine gets the kept
    /// message, before it the old one stays interrupted.
    pub(super) fn recover_switch(&self, session: Session) -> Session {
        let Some(switching) = &session.switching else {
            return session;
        };
        if switching.phase != SwitchPhase::Finishing && is_live(session.state) {
            self.leave_stopped(&session.id, session.agent != switching.to);
        }
        self.not_switching(&session.id);
        self.session(&session.id).unwrap_or(session)
    }

    /// Whether the computer has this conversation. Core cannot look into OpenCode's database:
    /// there one that was begun counts.
    async fn has_conversation(
        &self,
        ws: &Workspace,
        session_id: &str,
        agent: AgentKind,
        conversation: &str,
        started: bool,
    ) -> Result<bool, String> {
        let unknown = |e: switchyard_runner::ops::OpError| {
            format!("could not look for the conversation: {}", e.0)
        };
        Ok(match agent {
            AgentKind::Claude => ws.has_transcript(conversation).await.map_err(unknown)?,
            AgentKind::Codex => ws
                .find_codex_conversation(session_id, conversation)
                .await
                .map_err(unknown)?
                .is_some(),
            AgentKind::Opencode => started,
        })
    }

    /// The conversations of an engine that are there to read.
    async fn conversations_to_read(
        &self,
        ws: &Workspace,
        session: &Session,
        agent: AgentKind,
    ) -> Result<Vec<String>, String> {
        let mut all = session.conversations_of(agent);
        let working = agent == session.agent;
        let (current, started) = if working {
            if session.conversation_id.is_none() {
                all.extend(current_conversation(session).map(str::to_string));
            }
            (current_conversation(session), session.agent_started)
        } else {
            let tab = session.engines.iter().find(|tab| tab.agent == agent);
            (
                tab.and_then(|t| t.conversation_id.as_deref()),
                tab.is_some_and(|t| t.agent_started),
            )
        };
        let Some(current) = current else {
            return Ok(all);
        };
        // One in which nothing was said yet may not be on disk: that is no gap.
        let unbegun = working
            && std::fs::read_to_string(self.unbegun_note(&session.id))
                .is_ok_and(|noted| noted == current);
        if (!started || unbegun)
            && !self
                .has_conversation(ws, &session.id, agent, current, started)
                .await?
        {
            all.retain(|c| c != current);
        }
        Ok(all)
    }

    /// Reads the conversations of every engine and writes the history file, for a switch to `to`.
    async fn prepare_handover(&self, session: &Session, to: AgentKind) -> Result<Prepared, String> {
        let ws = self.workspace(&session.host).map_err(|e| e.message)?;
        let tab = session
            .engines
            .iter()
            .find(|tab| tab.agent == to && to != session.agent);
        let (mut back, mut gone) = (false, false);
        if let Some((tab, conversation)) = tab
            .filter(|tab| tab.agent_started)
            .and_then(|tab| Some((tab, tab.conversation_id.as_deref()?)))
        {
            back = self
                .has_conversation(&ws, &session.id, to, conversation, tab.agent_started)
                .await?;
            gone = !back;
        }
        let since = tab.filter(|_| back).and_then(|tab| tab.paused_at);
        let mut agents: Vec<AgentKind> = session.engines.iter().map(|tab| tab.agent).collect();
        if agents.is_empty() {
            agents.push(session.agent);
        }
        let mut engines = Vec::new();
        for agent in agents {
            let conversations = self.conversations_to_read(&ws, session, agent).await?;
            if !conversations.is_empty() {
                engines.push(EngineAsk {
                    agent,
                    conversations,
                    since: since.filter(|_| agent == to),
                });
            }
        }
        let opencode = match engines.iter().any(|e| e.agent == AgentKind::Opencode) {
            true => self.opencode_for(&session.host, &ws).await,
            false => None,
        };
        // No lock is held while this waits; a link to a host gives it a minute.
        let written = ws
            .write_handover(&session.id, &session.path, &session.name, engines, opencode)
            .await
            .map_err(|e| format!("The history could not be written: {}", e.0))?;
        Ok(Prepared {
            written,
            back,
            gone,
        })
    }

    /// The history and the first message for the working engine of an agent with several, when it
    /// starts with no conversation and none is kept.
    pub(super) async fn handover_anew(&self, session: &Session) -> Result<String, String> {
        let prepared = self.prepare_handover(session, session.agent).await?;
        let paused = session
            .engines
            .iter()
            .filter(|tab| tab.agent != session.agent)
            .max_by_key(|tab| tab.paused_at);
        let told = Telling {
            why: Why::Owner {
                in_turn: false,
                question: None,
            },
            from: paused.map_or(session.agent, |tab| tab.agent),
            to: session.agent,
            remark: None,
            back: false,
            idle: false,
        };
        Ok(self.first_message(session, told, &prepared.written).await)
    }

    async fn folder_state(&self, ws: &Workspace, path: &str) -> Option<FolderState> {
        let facts = tokio::time::timeout(HOST_TIMEOUT, ws.branch_facts(path, true));
        let facts = facts.await.ok()?.ok()??;
        // Against `HEAD`: what is changed and not committed.
        let diff = tokio::time::timeout(HOST_TIMEOUT, ws.diff(path, "HEAD"));
        let diff = diff.await.ok()?.ok()?;
        Some(FolderState {
            branch: facts.branch,
            commits: facts.ahead.unwrap_or(0),
            changed: files_of(&diff.patch),
        })
    }

    /// The plan the agent stated, a line for each step.
    fn plan_lines(&self, id: &str) -> Option<String> {
        let shown = self.plan_show(id).ok()?;
        let plan: StatedPlan = serde_json::from_value(shown["plan"].clone()).ok()?;
        let goals = plan.groups.iter().flat_map(|group| &group.goals);
        let steps = goals.flat_map(|goal| &goal.steps);
        let line = |step: &switchyard_proto::StatedStep| {
            let state = serde_json::to_value(step.state).unwrap_or_default();
            format!("- [{}] {}", state.as_str().unwrap_or_default(), step.title)
        };
        let lines: Vec<String> = steps.map(line).collect();
        (!lines.is_empty()).then(|| lines.join("\n"))
    }

    async fn first_message(
        &self,
        session: &Session,
        telling: Telling<'_>,
        written: &HandoverWritten,
    ) -> String {
        let request = self.load_request(&session.id);
        let source = session
            .source_item_id
            .as_deref()
            .and_then(|s| self.store.get_source_item(s).ok().flatten());
        let first_prompt = request.as_ref().and_then(|r| r.first_prompt.as_deref());
        let task = compose_prompt(source.as_ref(), first_prompt)
            .or_else(|| written.first.as_ref().map(|entry| entry.text.clone()));
        let brief = source
            .is_some()
            .then(|| format!("{}/.switchyard/brief.md", session.path));
        let plan = self.plan_lines(&session.id);
        let folder = match self.workspace(&session.host) {
            Ok(ws) => self.folder_state(&ws, &session.path).await,
            Err(_) => None,
        };
        // Its conversations were retired when the folder moved.
        let retired = session.engines.iter().any(|tab| {
            tab.agent == telling.to
                && tab.conversation_id.is_none()
                && !tab.earlier_conversations.is_empty()
        });
        message(&Told {
            why: telling.why,
            from: name_of(telling.from),
            remark: telling.remark,
            task: task.as_deref(),
            brief: brief.as_deref(),
            plan: plan.as_deref(),
            folder,
            moved: session.graduated_to.as_deref().filter(|_| retired),
            written,
            back: telling.back,
            idle: telling.idle,
        })
    }

    /// What Core does by itself when the limit of an engine is over and the turn has ended.
    #[doc(hidden)]
    pub async fn switch_back_for_test(&self, id: &str, to: AgentKind) -> Result<(), String> {
        let switched = self.switch_now(id, to, Why::Back, None, true).await;
        switched.map_err(|e| format!("{e:?}"))
    }
}

/// What of a first message is not read from the session or its history.
struct Telling<'a> {
    why: Why,
    from: AgentKind,
    to: AgentKind,
    remark: Option<&'a str>,
    back: bool,
    idle: bool,
}

/// The one change of the record: the working engine's values go into its tab, those of `to` into
/// the session. Tabs keep their order.
fn change_engine(
    s: &mut Session,
    to: AgentKind,
    prepared: &Prepared,
    by_itself: bool,
    now: chrono::DateTime<chrono::Utc>,
    limit_resets_at: Option<chrono::DateTime<chrono::Utc>>,
) {
    fn put(tabs: &mut Vec<EngineTab>, tab: EngineTab) {
        match tabs.iter_mut().find(|t| t.agent == tab.agent) {
            Some(there) => *there = tab,
            None => tabs.push(tab),
        }
    }
    let empty = |agent| EngineTab {
        agent,
        conversation_id: None,
        earlier_conversations: Vec::new(),
        agent_started: false,
        paused_at: None,
        limit_resets_at: None,
        by_itself: false,
    };
    let left = EngineTab {
        conversation_id: current_conversation(s).map(str::to_string),
        earlier_conversations: std::mem::take(&mut s.earlier_conversations),
        agent_started: s.agent_started,
        paused_at: Some(now),
        limit_resets_at,
        ..empty(s.agent)
    };
    put(&mut s.engines, left);
    let before = s.engines.iter().find(|t| t.agent == to).cloned();
    let before = before.unwrap_or_else(|| empty(to));
    put(
        &mut s.engines,
        EngineTab {
            by_itself,
            ..empty(to)
        },
    );
    s.agent = to;
    s.earlier_conversations = before.earlier_conversations;
    s.agent_started = prepared.back;
    s.conversation_id = match prepared.back {
        true => before.conversation_id,
        false => {
            let gone = before.conversation_id.filter(|_| prepared.gone);
            s.earlier_conversations.extend(gone);
            fresh_conversation(to)
        }
    };
    s.state = SessionState::Running;
    s.waiting_reason = None;
    s.interruption = None;
    s.failure_reason = None;
    s.ended_at = None;
    s.switching = Some(Switching {
        to,
        phase: SwitchPhase::Starting,
        gaps: Vec::new(),
        by_itself,
    });
}
