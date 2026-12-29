//! Switching the engine of an agent: what it can be switched to, the checks before anything is
//! stopped, and the switch: stop the old engine, read the conversations, change the record,
//! offer the new one.

use super::handover::{message, FolderState, Remark, Told, Why};
use super::kinds::program_kinds;
use super::on_limit::{Candidate, OWNER_CHOOSES_ENGINE};
use super::opencode::new_conversation_id;
use super::runs::{is_live, Carried, Pending, CONTINUE_PROMPT};
use super::sessions::{compose_prompt, current_conversation, Busy};
use super::wind_down::{is_finishing, TurnEnd, Typed, Waiting};
use super::*;
use chrono::TimeDelta;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use switchyard_proto::{
    kinds, AgentKind, CliCheck, EngineTab, Interruption, InterruptionCause, NoticeKind, Session,
    StatedPlan, SwitchEngine, SwitchOption, SwitchPhase, SwitchWhen, Switching, WaitingReason,
};
use switchyard_runner::handover::Aside;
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
/// The most bytes of what the history is given whole, as it is sent: well below the longest line
/// that a Runner takes, which also holds the rest of the call.
const ASIDES_BYTES: usize = 256 * 1024;
/// How what graduating says begins: Core's words, not the owner's.
const MOVED: &str = "This folder moved to ";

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
    /// It worked when the switch was asked for.
    worked: bool,
}

/// A switch that holds its session. Past `committed` the record names the new engine and a cancel
/// comes too late.
#[derive(Default)]
struct Going {
    cancelled: bool,
    committed: bool,
    released: Released,
}

/// Set once a switch has let go of its session before its task ended.
type Released = Arc<AtomicBool>;

#[derive(Default)]
pub(super) struct Switches {
    /// By session, the switch that holds it. Locked alone: it is taken inside other locks.
    holding: Mutex<HashMap<String, Released>>,
    /// Core is stopping: what a switch leaves is for the next start to read.
    stopping: AtomicBool,
    going: Mutex<HashMap<String, Going>>,
    /// What happened and the owner's remark, for a switch that asks about gaps.
    pub(super) asked: Mutex<HashMap<String, (Why, Option<String>)>>,
    /// The `terminal_type` of a waiting switch that no app has answered yet, by `type_id`.
    pub(super) typing: Mutex<HashMap<String, tokio::sync::oneshot::Sender<Typed>>>,
    /// The waiting switches that are being looked at.
    pub(super) looking: Mutex<HashSet<String>>,
    /// The subagents of Claude that have started and not ended, as far as Core was told, by their
    /// `agent_id`.
    pub(super) subagents: Mutex<HashMap<String, HashSet<String>>>,
    /// When the last turn of an agent ended.
    pub(super) turn_ended: Mutex<HashMap<String, TurnEnd>>,
}

impl Switches {
    pub(super) fn stop(&self) {
        self.stopping.store(true, Ordering::SeqCst);
    }
}

/// What was read for a switch.
struct Prepared {
    written: HandoverWritten,
    folder: Option<FolderState>,
    /// The engine resumes its own conversation.
    back: bool,
    /// It was here before, and its conversation is not there any more.
    gone: bool,
    /// The conversation it was in stays counted as one of its earlier ones.
    keep_old: bool,
}

/// A session held for a switch. However its task ends, a panic and a store that cannot be written
/// included, the record is not left saying that a switch goes on.
struct Claim<'a> {
    engine: &'a Engine,
    id: String,
    busy: Option<Busy<'a>>,
    released: Released,
}

impl Drop for Claim<'_> {
    fn drop(&mut self) {
        let switches = &self.engine.switches;
        let stopping = switches.stopping.load(Ordering::SeqCst);
        if !stopping && !self.released.load(Ordering::SeqCst) {
            self.engine.repair_switch(&self.id);
        }
        let going = switches.going.lock();
        let mut going = going.unwrap_or_else(std::sync::PoisonError::into_inner);
        let ours = |switch: &Going| Arc::ptr_eq(&switch.released, &self.released);
        if going.get(&self.id).is_some_and(ours) {
            going.remove(&self.id);
        }
        drop(going);
        if let Some(busy) = self.busy.take() {
            if self.released.load(Ordering::SeqCst) {
                busy.disown();
            }
        }
    }
}

pub(super) fn busy() -> RpcError {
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

/// A gap as it is remembered when the owner goes on with it: with the conversations of the engine
/// that it names.
fn gap_key(session: &Session, gap: &str) -> String {
    let engine = program_kinds().find(|&agent| gap.contains(name_of(agent)));
    let conversations = engine.map_or_else(Vec::new, |agent| session.conversations_of(agent));
    format!("{gap} [{}]", conversations.join(" "))
}

pub(super) fn name_of(agent: AgentKind) -> &'static str {
    kinds::of(agent).name
}

/// Whether what keeps `to` from starting stays so until the owner does something.
fn lasts(host: &str, to: AgentKind, checked: &Result<Vec<CliCheck>, String>) -> bool {
    let clis = match checked {
        Ok(clis) => clis,
        Err(why) => return why == UPDATE_TO_SWITCH,
    };
    let here = host == switchyard_proto::LOCAL_HOST;
    let gone = |path: &String| here && !std::path::Path::new(path).exists();
    clis.iter()
        .find(|check| check.agent == to)
        .is_none_or(|check| {
            !check.found || check.too_old == Some(true) || check.path.as_ref().is_some_and(gone)
        })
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

    /// What a switch by itself knows of these engines on a computer.
    pub(super) async fn engine_candidates(
        &self,
        host: &str,
        agents: Vec<AgentKind>,
    ) -> Vec<(Candidate, bool)> {
        let checked = self.engine_checks(host, agents.clone()).await;
        agents
            .into_iter()
            .map(|agent| {
                let clis = checked.as_ref().ok();
                let check = clis.and_then(|clis| clis.iter().find(|check| check.agent == agent));
                let candidate = Candidate {
                    agent,
                    can_start: check.is_some_and(|check| cannot_start(check).is_none()),
                    signed_out: check.is_some_and(|check| check.logged_in == Some(false)),
                    spent_until: self.spent(agent, host).map(|(until, _)| until),
                };
                // It cannot start for a reason that may pass.
                let unsure = !candidate.can_start && !lasts(host, agent, &checked);
                (candidate, unsure)
            })
            .collect()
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
        // A switch that asks is the one this answers: it may still be letting go of the session.
        let asking = session
            .switching
            .as_ref()
            .is_some_and(|w| w.phase == SwitchPhase::Asks);
        match asking {
            true => self.switch_state(&session)?,
            false => self.can_switch(&session)?,
        }
        if call.when.is_none() && self.in_mid_turn(&session) {
            let name = name_of(session.agent);
            return Err(refused("working", format!("{name} is working.")));
        }
        let checked = self.engine_checks(&session.host, vec![call.agent]).await;
        if let Some(reason) = option_of(&session, call.agent, &checked).reason {
            return Err(refused("unavailable", reason));
        }
        let accepted_while_waiting = is_finishing(&session) && self.waiting(&call.id).accept_gaps;
        if !call.accept_gaps && !accepted_while_waiting {
            let accepted = self.carried(&call.id).accepted;
            let gap = self.part_may_be_missing(&session).await;
            if let Some(gap) = gap.filter(|gap| !accepted.contains(&gap_key(&session, gap))) {
                let mut error = conflict(gap.clone());
                error.data = Some(serde_json::json!({ "why": "gaps", "gaps": [gap] }));
                return Err(error);
            }
        }
        let session = self.session(&call.id)?;
        // Also one whose turn is over: the same checks come before anything is stopped.
        if call.when == Some(SwitchWhen::Finished) && !asking && is_live(session.state) {
            self.can_switch(&session)?;
            self.wait_to_switch(&call.id, call.agent, false, call.remark, call.accept_gaps)?;
            return to_value(&self.shown(self.session(&call.id)?));
        }
        self.begin_switch(call).await
    }

    /// `sessions.switch_cancel`: ends a switch that waits, and one that has not changed the record
    /// yet.
    pub(super) fn switch_cancel(&self, id: &str) -> ApiResult {
        self.not_an_agent(id, OWNER_CHOOSES_ENGINE)?;
        self.session(id)?;
        let taken = {
            let going = self.switches.going.lock().unwrap();
            going.get(id).is_some_and(|g| !g.committed)
        };
        // Both: a switch that has just begun to wait still holds the session for a moment.
        self.end_switch(id);
        // "Stay with …": an engine that was moved to by itself now stays as if chosen by hand.
        let _ = self.update_session(id, |s| {
            let stays = is_finishing(s) || taken;
            let working = s.agent;
            if let Some(tab) = s.engines.iter_mut().find(|t| t.agent == working) {
                tab.by_itself &= !stays;
            }
            stays
        });
        self.drop_finishing(id);
        self.drop_waiting_switch(id);
        self.forget_asked_remark(id);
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
        self.drop_finishing(id);
        let _ = self.update_session(id, |s| {
            let waits = s
                .switching
                .as_ref()
                .is_some_and(|w| w.phase == SwitchPhase::Asks);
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
    pub(super) fn in_mid_turn(&self, session: &Session) -> bool {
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
        let missing = || {
            let name = name_of(session.agent);
            format!("The newest part of the conversation of {name} may be missing.")
        };
        // Not knowing is no better here than knowing that a part is not there.
        let Ok(workspace) = self.workspace(&session.host) else {
            return Some(missing());
        };
        let asked = workspace.log_written(session.agent, conversations);
        match tokio::time::timeout(HOST_TIMEOUT, asked).await {
            Ok(Ok(written)) => written
                .is_some_and(|written| heard > written + HEARD_AFTER_THE_LOG)
                .then(missing),
            _ => Some(missing()),
        }
    }

    /// Starts the switch and answers the session as soon as it holds it; the rest goes on by
    /// itself and is told by events.
    async fn begin_switch(&self, call: SwitchEngine) -> ApiResult {
        let engine = self.arc();
        let (say, said) = tokio::sync::oneshot::channel();
        tokio::spawn(async move {
            let waiting = engine.session(&call.id).ok().and_then(|s| s.switching);
            let phase = waiting.map(|w| w.phase);
            if phase == Some(SwitchPhase::Asks) {
                drop(engine.wait_until_free(&call.id).await);
            }
            // "Switch now" for a switch that waits: read before the claim drops it.
            let finishing = phase == Some(SwitchPhase::Finishing);
            let waiting = finishing.then(|| engine.waiting(&call.id));
            let waiting = waiting.unwrap_or_default();
            let claimed = engine.claim_switch(&call.id, call.agent, call.when, false, false);
            let (_claim, in_turn, was_asking) = match claimed {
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
                (None, Ok(session)) => {
                    let why = match engine.why_of(session, in_turn) {
                        Why::Owner { in_turn: false, .. }
                            if waiting.was_working && engine.turn_ended_by_itself(&call.id) =>
                        {
                            Why::WoundDown
                        }
                        why => why,
                    };
                    (why, call.remark.clone().or(waiting.remark))
                }
                (None, Err(_)) => return,
            };
            let _ = say.send(session.map(|session| engine.shown(session)));
            let order = Order {
                to: call.agent,
                why,
                remark,
                by_itself: false,
                accept_gaps: call.accept_gaps || waiting.accept_gaps,
                worked: waiting.was_working,
            };
            let _ = engine.switch_held(&call.id, order).await;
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
        let (_claim, ..) = self
            .claim_switch(id, to, Some(SwitchWhen::Now), by_itself, false)
            .map_err(kept)?;
        let host = self.session(id).map_err(kept)?.host;
        let checked = self.engine_checks(&host, vec![to]).await;
        let session = self.session(id).map_err(kept)?;
        if let Some(reason) = option_of(&session, to, &checked).reason {
            self.not_switching(id);
            return Err(SwitchFailure::Unavailable(reason));
        }
        let order = Order {
            to,
            why,
            remark,
            by_itself,
            accept_gaps: false,
            worked: false,
        };
        self.switch_held(id, order).await
    }

    /// Whether `to` can start now, before a waiting switch takes the session. What lasts ends
    /// the waiting; what may pass is tried again.
    pub(super) async fn can_start_there(&self, session: &Session, to: AgentKind) -> bool {
        let host = session.host.as_str();
        let checked = self.engine_checks(host, vec![to]).await;
        let Some(reason) = option_of(session, to, &checked).reason else {
            return true;
        };
        if self.host_forgotten(host) {
            let reason = format!("{host} is not a computer of this Switchyard.");
            self.end_waiting_switch(session, to, &reason);
        } else if !self.host_connected(host) {
            // A computer that just went away is waited for.
        } else if lasts(host, to, &checked) {
            self.end_waiting_switch(session, to, &reason);
        } else {
            self.try_again_later(session, to, &reason);
        }
        false
    }

    pub(super) fn host_forgotten(&self, host: &str) -> bool {
        host != switchyard_proto::LOCAL_HOST && matches!(self.store.get_host(host), Ok(None))
    }

    /// The switch that waits for `to` cannot happen. The owner's words are for the next try.
    fn end_waiting_switch(&self, session: &Session, to: AgentKind, why: &str) {
        let remark = self.waiting(&session.id).remark;
        let by_itself = session.switching.as_ref().is_some_and(|w| w.by_itself);
        self.switch_failed(&session.id, to, by_itself, why);
        // Kept first: the owner may switch again as soon as nothing is seen to wait.
        let now = self.session(&session.id).ok();
        if now.is_some_and(|s| s.switching.is_some_and(|w| w.to == to)) {
            self.keep_asked_remark(&session.id, remark);
        }
        if self.drop_finishing_to(&session.id, Some(to)) {
            self.say_not_switched(session, why);
        }
    }

    /// A switch by itself for an engine that was just checked, so that nothing slow comes between
    /// the look at the prompt and the stop. None: the session is not free.
    pub(super) async fn switch_at_limit(
        &self,
        id: &str,
        to: AgentKind,
        why: Why,
        worked: bool,
    ) -> Option<Result<(), SwitchFailure>> {
        let claimed = self.claim_switch(id, to, Some(SwitchWhen::Now), true, false);
        let (_claim, ..) = claimed.ok()?;
        let order = Order {
            to,
            why,
            remark: None,
            by_itself: true,
            accept_gaps: false,
            worked,
        };
        Some(self.switch_held(id, order).await)
    }

    /// The switch of one that waited for the end of the turn. When the session is not free, or
    /// a turn began meanwhile, it goes on waiting.
    pub(super) async fn switch_waited(
        &self,
        id: &str,
        to: AgentKind,
        why: Why,
        waiting: Waiting,
        by_itself: bool,
        submitted: Option<chrono::DateTime<chrono::Utc>>,
    ) {
        let claimed = self.claim_switch(id, to, Some(SwitchWhen::Finished), by_itself, true);
        let Ok((_claim, ..)) = claimed else {
            return;
        };
        // Looked at again with the session held: nothing slow lies between this and the stop.
        let Ok(session) = self.session(id) else {
            return;
        };
        if !self.has_finished(&self.shown(session)) || self.last_submitted(id) != submitted {
            // Held so that a cancel is either seen here or finds a switch that waits again.
            let going = self.switches.going.lock().unwrap();
            if going.get(id).is_some_and(|switch| switch.cancelled) {
                drop(going);
                self.keep_waiting(id, None);
                self.not_switching(id);
            } else {
                let _ = self.update_session(id, |s| {
                    let switching = s.switching.as_mut();
                    switching.is_some_and(|w| {
                        w.phase = SwitchPhase::Finishing;
                        true
                    })
                });
            }
            return;
        }
        self.keep_waiting(id, None);
        let order = Order {
            to,
            why,
            remark: waiting.remark,
            by_itself,
            accept_gaps: waiting.accept_gaps,
            worked: waiting.was_working,
        };
        let _ = self.switch_held(id, order).await;
    }

    /// Takes the session for a switch and looks again at what may have changed since the checks.
    /// Also says whether a turn is open, and whether a switch was asking about gaps.
    fn claim_switch(
        &self,
        id: &str,
        to: AgentKind,
        when: Option<SwitchWhen>,
        by_itself: bool,
        waited: bool,
    ) -> Result<(Claim<'_>, bool, bool), RpcError> {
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
            return Err(refused("working", format!("{name} is working.")));
        }
        let was_asking = session
            .switching
            .as_ref()
            .is_some_and(|w| w.phase == SwitchPhase::Asks);
        let released = Released::default();
        self.switches.going.lock().unwrap().insert(
            id.to_string(),
            Going {
                released: released.clone(),
                ..Going::default()
            },
        );
        // A cancel may have ended the switch that waited, or changed where it goes.
        let mut gone = false;
        self.update_session(id, |s| {
            let still = s.switching.as_ref().is_some_and(|w| w.to == to);
            gone = waited && !(still && is_finishing(s));
            if gone {
                return false;
            }
            s.switching = Some(Switching {
                to,
                phase: SwitchPhase::Stopping,
                gaps: Vec::new(),
                by_itself,
            });
            true
        })?;
        if gone {
            self.switches.going.lock().unwrap().remove(id);
            return Err(busy());
        }
        // One that waited is looked at once more before its record goes.
        if !waited {
            self.keep_waiting(id, None);
        }
        let claim = self.held_by(id, held, released);
        Ok((claim, in_turn, was_asking))
    }

    fn held_by<'a>(&'a self, id: &str, busy: Busy<'a>, released: Released) -> Claim<'a> {
        let mut holding = self.switches.holding.lock().unwrap();
        holding.insert(id.to_string(), released.clone());
        Claim {
            engine: self,
            id: id.to_string(),
            busy: Some(busy),
            released,
        }
    }

    /// The switch is over for the apps, so the session is free before they hear of it: they may
    /// act on it at once.
    fn let_go(&self, id: &str) {
        let held = self.switches.holding.lock().unwrap().remove(id);
        if let Some(released) = held {
            released.store(true, Ordering::SeqCst);
            self.resuming.lock().unwrap().remove(id);
        }
    }

    /// What happened to the agent, as the new engine is told, from before anything is stopped.
    fn why_of(&self, session: &Session, in_turn: bool) -> Why {
        let shown = self.shown(session.clone());
        if shown.limit_stop.is_some() {
            Why::Limit
        } else {
            let question = shown.question.map(|q| format!("{}\n{}", q.title, q.text));
            Why::Owner { in_turn, question }
        }
    }

    /// Ends a switch that did not end by itself.
    fn repair_switch(&self, id: &str) {
        let Ok(session) = self.session(id) else {
            return;
        };
        let Some(switching) = &session.switching else {
            return;
        };
        if matches!(switching.phase, SwitchPhase::Asks | SwitchPhase::Finishing) {
            return;
        }
        if session.agent == switching.to {
            self.not_switching(id);
            self.fail_session(id, "The switch of the engine did not finish.");
        } else {
            self.stopped_without_offer(id, false, None);
        }
    }

    async fn switch_held(&self, id: &str, order: Order) -> Result<(), SwitchFailure> {
        let to = order.to;
        let session = self
            .session(id)
            .map_err(|e| SwitchFailure::Kept(e.message))?;
        let was_working = self.in_mid_turn(&session);
        // Its end is heard while it is stopped, and says nothing about a missing part.
        let heard = session.last_event_at;
        // A guess is not kept as the time of a reset.
        let spent = self.spent(session.agent, &session.host);
        let limit_resets_at = spent.filter(|(_, known)| *known).map(|(until, _)| until);
        let at_limit = matches!(order.why, Why::Limit);

        // Cancelled during the checks: nothing is stopped yet.
        if self.switch_is_cancelled(id) {
            self.not_switching(id);
            return Err(SwitchFailure::Kept(CANCELLED.into()));
        }
        let stopped = self.stop_for_switch(id).await;
        // What the old engine says as it ends is no turn of its own: a later try must not take
        // it for one that its log does not have.
        if self.run_may_remain(id) != Some(true) {
            let _ = self.update_session(id, |s| {
                let ended = s.last_event_at != heard;
                s.last_event_at = heard;
                ended
            });
        }
        if let Err(e) = stopped {
            // With its run still there nothing happened, and the agent goes on.
            if self.run_may_remain(id) == Some(true) {
                self.not_switching(id);
                self.say_not_switched(&session, &e.message);
                self.switch_failed(id, to, order.by_itself, &e.message);
                return Err(SwitchFailure::Kept(e.message));
            }
            self.switch_failed(id, to, order.by_itself, &e.message);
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
        let carried = self.carried(id);
        let waiting = self.kept_handover(id).is_some();
        let remarks = self.remarks_so_far(id, &carried, waiting, self.now());
        let question = match &order.why {
            Why::Owner { question, .. } => question.as_deref(),
            _ => None,
        };
        let asides = asides(
            &remarks,
            [carried.asked.as_deref(), order.remark.as_deref()],
            question,
        );
        let prepared = match self.prepare_handover(&session, to, asides).await {
            Ok(prepared) => prepared,
            Err(why) => {
                self.switch_failed(id, to, order.by_itself, &why);
                return Err(self.give_up(id, was_working, why));
            }
        };
        if self.switch_is_cancelled(id) {
            return Err(self.cancelled(id, was_working));
        }
        let gaps = prepared.written.gaps.clone();
        let carried = self.carried(id);
        let keys: Vec<String> = gaps.iter().map(|gap| gap_key(&session, gap)).collect();
        let new_gap = keys.iter().any(|key| !carried.accepted.contains(key));
        if new_gap && !order.accept_gaps {
            self.switch_failed(id, to, order.by_itself, &gaps.join(" "));
            let asks = (!order.by_itself).then(|| Switching {
                to,
                phase: SwitchPhase::Asks,
                gaps: gaps.clone(),
                by_itself: false,
            });
            if asks.is_some() {
                self.keep_asked_remark(id, order.remark.clone());
                let asked = (order.why, order.remark);
                let mut all = self.switches.asked.lock().unwrap();
                all.insert(id.to_string(), asked);
            } else {
                self.say_not_switched(&session, &gaps.join(" "));
            }
            // Held so that a cancel is either seen here or finds the question it is to end.
            let going = self.switches.going.lock().unwrap();
            if going.get(id).is_some_and(|switch| switch.cancelled) {
                drop(going);
                self.forget_asked_remark(id);
                return Err(self.cancelled(id, was_working));
            }
            self.stopped_without_offer(id, was_working, asks);
            drop(going);
            return Err(SwitchFailure::Gaps(gaps));
        }

        let now = self.now();
        let note_unheard = carried
            .note
            .as_ref()
            .is_some_and(|note| note.agent == session.agent && !note.heard);
        let waiting = self.kept_handover(id);
        // An engine that has not had what it was to be told knows no more than it did.
        let told_until = match waiting.is_some() || note_unheard {
            true => None,
            false => prepared.written.newest,
        };
        let mut remarks = self.remarks_so_far(id, &carried, waiting.is_some(), now);
        // Given at a switch that did not happen: one that asked when Core was restarted before the
        // answer, or one whose engine could not start.
        let asked = carried.asked.clone();
        let asked = asked.filter(|asked| order.remark.as_ref() != Some(asked));
        remarks.extend(asked.map(|text| Remark {
            at: now,
            text,
            undelivered: false,
        }));

        // One that wound down for this is told to go on with what is left.
        // At a limit the work must go on.
        let idle = order.by_itself && !was_working && !order.worked && !at_limit;
        let why = order.why.clone();
        let told = Telling {
            why: order.why,
            from: session.agent,
            to,
            remark: order.remark.as_deref(),
            earlier: &remarks,
            back: prepared.back,
            idle,
        };
        let text = self.first_message(&session, told, &prepared);
        {
            let mut going = self.switches.going.lock().unwrap();
            let switch = going.entry(id.to_string()).or_default();
            if switch.cancelled {
                drop(going);
                return Err(self.cancelled(id, was_working));
            }
            switch.committed = true;
        }

        if let Some(remark) = order.remark {
            remarks.push(Remark {
                at: now,
                text: remark,
                undelivered: false,
            });
        }
        let mut accepted = carried.accepted;
        accepted.extend(keys.into_iter().filter(|_| new_gap));
        // OpenCode takes no instructions for one start.
        let quiet = idle && to != AgentKind::Opencode;
        self.keep_pending(
            id,
            Pending {
                agent: to,
                text,
                quiet,
                remarks,
                accepted,
            },
        );
        let left = Left {
            at: now,
            limit_resets_at,
            told_until,
        };
        if order.by_itself {
            self.begins_by_itself(&session, to, why, order.worked, idle);
        }
        self.update_session(id, |s| {
            change_engine(s, to, &prepared, order.by_itself, left);
            true
        })
        .map_err(|e| SwitchFailure::Kept(e.message))?;
        self.take_up_pending(id, to);
        self.end_questions(id);
        self.end_limit_stop(id);
        self.last_events.lock().unwrap().remove(id);
        self.resume_log.lock().unwrap().remove(id);
        self.resume_notes.lock().unwrap().remove(id);

        if let Err(e) = self.resume_session(id, false).await {
            let reason = e.reason().to_string();
            self.fail_session(id, &reason);
            self.not_switching(id);
            return Err(SwitchFailure::Unavailable(reason));
        }
        let _ = self.update_session(id, |s| {
            self.let_go(id);
            s.switching = None;
            if quiet && s.state == SessionState::Running {
                s.state = SessionState::WaitingOnMe;
                s.waiting_reason = Some(WaitingReason::Question);
            }
            true
        });
        if order.by_itself {
            self.say_moved(&session, session.agent, to, at_limit);
        }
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

    /// The owner's words that every handover repeats, with a message that was kept and that the
    /// engine now left never took.
    fn remarks_so_far(
        &self,
        id: &str,
        carried: &Carried,
        handover_waits: bool,
        now: chrono::DateTime<chrono::Utc>,
    ) -> Vec<Remark> {
        let mut remarks = carried.remarks.clone();
        let lost = match handover_waits {
            true => carried.own.clone(),
            false => {
                // What an earlier handover said was lost has been told by now.
                remarks.iter_mut().for_each(|r| r.undelivered = false);
                self.undelivered_prompt(id)
                    .filter(|prompt| prompt != CONTINUE_PROMPT && !prompt.starts_with(MOVED))
            }
        };
        remarks.extend(lost.map(|text| Remark {
            at: now,
            text,
            undelivered: true,
        }));
        remarks
    }

    fn switch_is_cancelled(&self, id: &str) -> bool {
        let going = self.switches.going.lock().unwrap();
        going.get(id).is_some_and(|switch| switch.cancelled)
    }

    fn not_switching(&self, id: &str) {
        let _ = self.update_session(id, |s| {
            let over = s.switching.take().is_some();
            if over {
                self.let_go(id);
            }
            over
        });
    }

    /// A switch by itself that will not work at the next try either.
    fn switch_failed(&self, id: &str, to: AgentKind, by_itself: bool, why: &str) {
        if by_itself {
            self.limits.at_limit.failed_to(id, to, why);
        }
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
    pub(super) fn stopped_without_offer(
        &self,
        id: &str,
        was_working: bool,
        switching: Option<Switching>,
    ) {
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
            if switching.is_none() {
                self.let_go(id);
            }
            s.switching = switching;
            true
        });
    }

    /// A switch that Core was stopped in: after the record changed the new engine gets the kept
    /// message, before it the old one stays interrupted.
    pub(super) fn recover_switch(&self, session: Session) -> Session {
        // What was pending counts only if the record came to name its engine.
        if self.carried(&session.id).pending.is_some() {
            self.take_up_pending(&session.id, session.agent);
        }
        let Some(switching) = &session.switching else {
            return session;
        };
        // It goes on waiting; what it was told is in the run record.
        if switching.phase == SwitchPhase::Finishing && is_live(session.state) {
            return session;
        }
        if is_live(session.state) {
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
            && self
                .noted_unbegun(&session.id)
                .is_some_and(|noted| noted == current);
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
    async fn prepare_handover(
        &self,
        session: &Session,
        to: AgentKind,
        asides: Vec<Aside>,
    ) -> Result<Prepared, String> {
        let ws = self.workspace(&session.host).map_err(|e| e.message)?;
        let tab = session
            .engines
            .iter()
            .find(|tab| tab.agent == to && to != session.agent);
        let (mut back, mut gone, mut keep_old) = (false, false, false);
        if let Some((tab, conversation)) =
            tab.and_then(|tab| Some((tab, tab.conversation_id.as_deref()?)))
        {
            let there = self
                .has_conversation(&ws, &session.id, to, conversation, tab.agent_started)
                .await?;
            back = tab.agent_started && there;
            gone = tab.agent_started && !there;
            keep_old = there || gone;
        }
        let since = tab.filter(|_| back).and_then(|tab| tab.told_until);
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
        let written = ws.write_handover(
            &session.id,
            &session.path,
            &session.name,
            engines,
            asides,
            opencode,
        );
        let folder = self.folder_state(&ws, &session.path, session.base_branch.as_deref());
        let (written, folder) = tokio::join!(written, folder);
        let mut written =
            written.map_err(|e| format!("The history could not be written: {}", e.0))?;
        // Nothing says what it was told: it is given the newest of everything.
        if back && since.is_none() {
            written.since_first = Some(1);
        }
        written.gaps.extend(self.part_may_be_missing(session).await);
        Ok(Prepared {
            written,
            folder,
            back,
            gone,
            keep_old,
        })
    }

    /// The history and the first message for the working engine of an agent with several, when it
    /// starts with no conversation and none is kept.
    pub(super) async fn handover_anew(&self, session: &Session) -> Result<String, String> {
        let remarks = self.carried(&session.id).remarks;
        let asides = asides(&remarks, [None, None], None);
        let prepared = self
            .prepare_handover(session, session.agent, asides)
            .await?;
        let paused = session
            .engines
            .iter()
            .filter(|tab| tab.agent != session.agent)
            .max_by_key(|tab| tab.paused_at);
        let by_itself = |tab: &EngineTab| tab.agent == session.agent && tab.by_itself;
        let told = Telling {
            why: match session.engines.iter().any(by_itself) {
                true => Why::ByItself,
                false => Why::Owner {
                    in_turn: false,
                    question: None,
                },
            },
            from: paused.map_or(session.agent, |tab| tab.agent),
            to: session.agent,
            remark: None,
            earlier: &remarks,
            back: false,
            idle: false,
        };
        Ok(self.first_message(session, told, &prepared))
    }

    async fn folder_state(
        &self,
        ws: &Workspace,
        path: &str,
        base: Option<&str>,
    ) -> Option<FolderState> {
        let facts = tokio::time::timeout(HOST_TIMEOUT, ws.branch_facts(path, true));
        let facts = facts.await.ok()?.ok()??;
        // Against `HEAD`: what is changed and not committed.
        let diff = tokio::time::timeout(HOST_TIMEOUT, ws.diff(path, "HEAD"));
        let diff = diff.await.ok()?.ok()?;
        // `ahead` is against the repository's default branch, which may not be the agent's base.
        let since_base = match base {
            Some(base) => {
                let counted = tokio::time::timeout(HOST_TIMEOUT, ws.commits_since(path, base));
                counted.await.ok().and_then(Result::ok).flatten()
            }
            None => None,
        };
        Some(FolderState {
            branch: facts.branch,
            commits: since_base.or(facts.ahead).unwrap_or(0),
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

    fn first_message(
        &self,
        session: &Session,
        telling: Telling<'_>,
        prepared: &Prepared,
    ) -> String {
        let written = &prepared.written;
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
            earlier: telling.earlier,
            folder: prepared.folder.clone(),
            moved: session.graduated_to.as_deref().filter(|_| retired),
            written,
            back: telling.back,
            idle: telling.idle,
        })
    }

    /// A switch task that holds the session in `phase`; dropping it is the task ending.
    #[doc(hidden)]
    pub fn claim_for_test(
        &self,
        id: &str,
        to: AgentKind,
        phase: SwitchPhase,
    ) -> Result<impl Sized + '_, String> {
        let held = self.mark_busy(id).map_err(|e| e.message)?;
        let switching = Switching {
            to,
            phase,
            gaps: Vec::new(),
            by_itself: false,
        };
        self.update_session(id, |s| {
            s.switching = Some(switching);
            true
        })
        .map_err(|e| e.message)?;
        Ok(self.held_by(id, held, Released::default()))
    }

    #[doc(hidden)]
    pub fn not_switching_for_test(&self, id: &str) {
        self.not_switching(id);
    }

    /// What a pull request does with its text.
    #[doc(hidden)]
    pub async fn continue_with_for_test(&self, id: &str, text: &str) -> Result<(), String> {
        let continued = self.continue_with(id, text.to_string()).await;
        continued.map_err(|e| e.message)
    }

    /// What Core does by itself when the limit of an engine is over and the turn has ended.
    #[doc(hidden)]
    pub async fn switch_back_for_test(&self, id: &str, to: AgentKind) -> Result<(), String> {
        let switched = self.switch_now(id, to, Why::ByItself, None, true).await;
        switched.map_err(|e| format!("{e:?}"))
    }
}

/// What of a first message is not read from the session or its history.
struct Telling<'a> {
    why: Why,
    from: AgentKind,
    to: AgentKind,
    remark: Option<&'a str>,
    earlier: &'a [Remark],
    back: bool,
    idle: bool,
}

/// What the engine that stops leaves in its tab besides its conversations.
struct Left {
    at: chrono::DateTime<chrono::Utc>,
    limit_resets_at: Option<chrono::DateTime<chrono::Utc>>,
    /// `None`: what it was told before still holds.
    told_until: Option<chrono::DateTime<chrono::Utc>>,
}

/// The one change of the record: the working engine's values go into its tab, those of `to` into
/// the session. Tabs keep their order.
fn change_engine(s: &mut Session, to: AgentKind, prepared: &Prepared, by_itself: bool, left: Left) {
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
        told_until: None,
    };
    let told_before = s
        .engines
        .iter()
        .find(|t| t.agent == s.agent)
        .and_then(|t| t.told_until);
    let tab = EngineTab {
        conversation_id: current_conversation(s).map(str::to_string),
        earlier_conversations: std::mem::take(&mut s.earlier_conversations),
        agent_started: s.agent_started,
        paused_at: Some(left.at),
        limit_resets_at: left.limit_resets_at,
        told_until: left.told_until.or(told_before),
        ..empty(s.agent)
    };
    put(&mut s.engines, tab);
    let before = s.engines.iter().find(|t| t.agent == to).cloned();
    let before = before.unwrap_or_else(|| empty(to));
    put(
        &mut s.engines,
        EngineTab {
            by_itself,
            told_until: before.told_until.filter(|_| prepared.back),
            ..empty(to)
        },
    );
    s.agent = to;
    s.earlier_conversations = before.earlier_conversations;
    s.agent_started = prepared.back;
    s.conversation_id = match prepared.back {
        true => before.conversation_id,
        false => {
            let old = before.conversation_id.filter(|_| prepared.keep_old);
            s.earlier_conversations.extend(old);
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

pub(super) fn bytes_sent(aside: &Aside) -> usize {
    // With the comma after it.
    serde_json::to_string(aside).map_or(usize::MAX, |json| json.len() + 1)
}

/// What the first message may cut, to be kept whole in the history: at most `ASIDES_BYTES`, of
/// which the oldest are left out first.
fn asides(remarks: &[Remark], said: [Option<&str>; 2], question: Option<&str>) -> Vec<Aside> {
    let aside = |label: &str, text: &str| Aside {
        label: label.into(),
        text: text.into(),
    };
    let remarks = remarks.iter().map(|remark| match remark.undelivered {
        true => aside(
            "A message of the owner that was not delivered",
            &remark.text,
        ),
        false => aside("A remark of the owner", &remark.text),
    });
    let said = said.into_iter().flatten();
    let said = said.map(|text| aside("A remark of the owner", text));
    let question = question.map(|text| aside("A question of the engine that was open", text));
    let mut all: Vec<Aside> = remarks.chain(said).chain(question).collect();

    let left_out_line = |count: usize| {
        let texts = match count {
            1 => "1 older text is".to_string(),
            _ => format!("{count} older texts are"),
        };
        let why = "not in this file: together they were too long to keep.";
        aside("Left out here", &format!("{texts} {why}"))
    };
    let mut room = ASIDES_BYTES - bytes_sent(&left_out_line(all.len())) - "[]".len();
    let fitting = all.iter().rev().take_while(|aside| {
        let left = room.checked_sub(bytes_sent(aside));
        room = left.unwrap_or(room);
        left.is_some()
    });
    let left_out = all.len() - fitting.count();
    if left_out > 0 {
        all.splice(..left_out, [left_out_line(left_out)]);
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    fn remark(text: String) -> Remark {
        Remark {
            at: chrono::Utc::now(),
            text,
            undelivered: false,
        }
    }

    #[test]
    fn what_the_history_is_given_whole_fits_one_line_and_the_oldest_is_left_out() {
        // Each of these takes two bytes in JSON.
        let long = "\"".repeat(120 * 1024);
        let remarks = [
            remark("the oldest".into()),
            remark(long),
            remark("a newer one".into()),
        ];
        let kept = asides(&remarks, [None, Some("the newest")], Some("Which one?"));

        let sent = serde_json::to_string(&kept).unwrap();
        assert!(sent.len() <= 256 * 1024, "{}", sent.len());
        assert!(sent.contains("the oldest"), "all of it fits");

        let longer = [remark("the oldest".into()), remark("\"".repeat(130 * 1024))];
        let remarks: Vec<Remark> = longer.into_iter().chain(remarks).skip(1).collect();
        let kept = asides(&remarks, [None, Some("the newest")], Some("Which one?"));
        let sent = serde_json::to_string(&kept).unwrap();
        assert!(sent.len() <= 256 * 1024, "{}", sent.len());
        let texts: Vec<&str> = kept.iter().map(|aside| aside.text.as_str()).collect();
        assert_eq!(
            texts[0],
            "1 older text is not in this file: together they were too long to keep."
        );
        assert_eq!(texts.len(), 6);
        assert_eq!(texts[3..], ["a newer one", "the newest", "Which one?"]);
    }
}
