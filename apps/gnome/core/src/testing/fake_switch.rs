//! `sessions.switch_*`, `sessions.conversation` and `sessions.on_limit` of the fake Core
//! (docs/api.md, "Switching the engine"). A switch changes the session the way Core does: the old
//! engine becomes a paused tab, the new one works, and `switching` goes away.

use super::fake_core::{FakeData, Outcome, DATA_MARK};
use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use switchyard_proto::*;

/// What the fake Core holds for switching. Tests set it through `FakeData::switch`.
#[derive(Debug, Clone, Default)]
pub struct FakeSwitch {
    /// Conversations that cannot be read in full: a switch is refused with `gaps` unless it
    /// accepts them, and names them.
    pub gaps: Vec<String>,
    /// Engines that cannot start on this computer, with the reason. A switch to one is refused
    /// with `unavailable`, and `sessions.switch_options` says why.
    pub unavailable: Vec<(AgentKind, String)>,
    /// Engines that `sessions.switch_options` warns about, such as one that is signed out.
    pub warnings: Vec<(AgentKind, String)>,
    /// Engines at their own limit, with the time that their limit is new at, when it is known.
    pub limits: Vec<(AgentKind, Option<DateTime<Utc>>)>,
    /// Rows that `sessions.switch_options` answers after those of the engines, as a newer Core may.
    pub more_options: Vec<Value>,
    /// The most messages that fit in one answer of `sessions.conversation`: a page that is too
    /// long keeps its end, as Core's does.
    pub longest: Option<usize>,
    /// The order of the limit switch in Settings, as a newer Core sends it: with engines that this
    /// version does not know.
    pub limit_order: Option<Vec<Value>>,
    /// The messages of a conversation, by its key `AGENT:ID`: what `sessions.conversation` pages.
    pub pages: BTreeMap<String, Vec<(MessageKind, String)>>,
}

/// Core says it can switch the engine.
pub fn enable_engine_switch(data: &mut FakeData) {
    data.switch = Some(FakeSwitch::default());
}

fn refusal(why: &str, gaps: &[String], message: &str) -> (i64, String) {
    let data = json!({"why": why, "gaps": gaps});
    (
        switchyard_proto::error_code::CONFLICT,
        format!("{data}{DATA_MARK}{message}"),
    )
}

fn word(agent: AgentKind) -> String {
    serde_json::to_value(agent)
        .ok()
        .and_then(|value| value.as_str().map(str::to_string))
        .unwrap_or_default()
}

fn session_mut<'a>(data: &'a mut FakeData, id: &str) -> Result<&'a mut Session, (i64, String)> {
    data.sessions.iter_mut().find(|s| s.id == id).ok_or((
        switchyard_proto::error_code::NOT_FOUND,
        "agent not found".into(),
    ))
}

pub(super) fn answer(
    data: &mut FakeData,
    name: &str,
    params: &Value,
    events: &mut Vec<Event>,
) -> Option<Outcome> {
    use method::*;
    if !matches!(
        name,
        SESSIONS_SWITCH_OPTIONS
            | SESSIONS_SWITCH_ENGINE
            | SESSIONS_SWITCH_CANCEL
            | SESSIONS_CONVERSATION
            | SESSIONS_ON_LIMIT
    ) {
        return None;
    }
    let config = data.switch.clone()?;
    Some(config.answer(data, name, params, events))
}

/// The params of a call, read as the contract has them.
fn parse<T: serde::de::DeserializeOwned>(params: &Value) -> Result<T, (i64, String)> {
    serde_json::from_value(params.clone())
        .map_err(|e| (switchyard_proto::error_code::INVALID_PARAMS, e.to_string()))
}

impl FakeSwitch {
    fn answer(
        &self,
        data: &mut FakeData,
        name: &str,
        params: &Value,
        events: &mut Vec<Event>,
    ) -> Outcome {
        use method::*;
        match name {
            SESSIONS_SWITCH_OPTIONS => {
                let id = params["id"].as_str().unwrap_or_default();
                let session = session_mut(data, id)?;
                let mut rows: Vec<Value> = self.options(session).iter().map(|o| json!(o)).collect();
                rows.extend(self.more_options.clone());
                Ok(json!(rows))
            }
            SESSIONS_SWITCH_ENGINE => {
                let request: SwitchEngine = parse(params)?;
                let session = session_mut(data, &request.id)?;
                // A switch that asks about gaps is answered by asking for it again, and one that
                // waits for the end of a turn goes on when it is asked for now.
                let answers = session.switching.as_ref().is_some_and(|s| {
                    s.to == request.agent
                        && match s.phase {
                            SwitchPhase::Asks => request.accept_gaps,
                            SwitchPhase::Finishing => request.when == Some(SwitchWhen::Now),
                            _ => false,
                        }
                });
                if session.switching.is_some() && !answers {
                    return Err(refusal("busy", &[], "Another switch is under way."));
                }
                let working = crate::engine_switch::works(session);
                if working && request.when.is_none() {
                    return Err(refusal("working", &[], "The agent is working."));
                }
                if self
                    .unavailable
                    .iter()
                    .any(|(agent, _)| *agent == request.agent)
                {
                    return Err(refusal("unavailable", &[], "The engine cannot start here."));
                }
                if !self.gaps.is_empty() && !request.accept_gaps {
                    return Err(refusal(
                        "gaps",
                        &self.gaps,
                        "Not all of the conversation could be read.",
                    ));
                }
                let now = Utc::now();
                if working && request.when == Some(SwitchWhen::Finished) {
                    session.switching = Some(Switching {
                        to: request.agent,
                        phase: SwitchPhase::Finishing,
                        gaps: vec![],
                        by_itself: false,
                    });
                } else {
                    switch_engine(session, request.agent, now);
                }
                let session = session.clone();
                events.push(Event::SessionChanged(session.clone()));
                Ok(json!(session))
            }
            SESSIONS_SWITCH_CANCEL => {
                let id = params["id"].as_str().unwrap_or_default();
                let session = session_mut(data, id)?;
                session.switching = None;
                let session = session.clone();
                events.push(Event::SessionChanged(session.clone()));
                Ok(json!(session))
            }
            SESSIONS_ON_LIMIT => {
                let request: SetOnLimit = parse(params)?;
                let session = session_mut(data, &request.id)?;
                session.on_limit = request.on_limit;
                let session = session.clone();
                events.push(Event::SessionChanged(session.clone()));
                Ok(json!(session))
            }
            SESSIONS_CONVERSATION => {
                let request: AgentConversation = parse(params)?;
                let session = session_mut(data, &request.id)?.clone();
                let key = session
                    .conversations_of(request.agent)
                    .into_iter()
                    .rev()
                    .map(|id| format!("{}:{id}", word(request.agent)))
                    .find(|key| self.pages.contains_key(key))
                    .ok_or((
                        switchyard_proto::error_code::NOT_FOUND,
                        "conversation not found".into(),
                    ))?;
                let messages = &self.pages[&key];
                let count = request.count.unwrap_or(crate::engine_switch::PAGE) as usize;
                // Without `from` the last page, as Core does.
                let from = request
                    .from
                    .map_or(messages.len().saturating_sub(count), |from| from as usize);
                let end = from.saturating_add(count).min(messages.len());
                let from = self
                    .longest
                    .map_or(from, |longest| from.max(end.saturating_sub(longest)));
                let page: Vec<ConversationMessage> = messages
                    .iter()
                    .enumerate()
                    .take(end)
                    .skip(from)
                    .map(|(n, (kind, text))| ConversationMessage {
                        n: n as u32,
                        kind: *kind,
                        at: None,
                        text: vec![TextSpan {
                            text: text.clone(),
                            mark: false,
                        }],
                        cut: false,
                    })
                    .collect();
                let shown_end = from + page.len();
                Ok(json!(ConversationView {
                    key,
                    agent: request.agent,
                    title: String::new(),
                    project: String::new(),
                    folder: session.path.clone(),
                    gone: false,
                    folder_exists: true,
                    session_id: Some(session.id.clone()),
                    matches: vec![],
                    messages: page,
                    earlier: from > 0,
                    later: shown_end < messages.len(),
                }))
            }
            _ => Err((
                switchyard_proto::error_code::METHOD_NOT_FOUND,
                "method not found".into(),
            )),
        }
    }

    /// Each engine once, in the order of the contract: why it cannot be chosen, and whether it has a tab.
    fn options(&self, session: &Session) -> Vec<SwitchOption> {
        AgentKind::ALL
            .iter()
            .map(|&agent| {
                let unavailable = self.unavailable.iter().find(|(a, _)| *a == agent);
                let working = agent == session.agent;
                let limit = self.limits.iter().find(|(at_limit, _)| *at_limit == agent);
                let reason = match (unavailable, working) {
                    (Some((_, reason)), _) => Some(reason.clone()),
                    (None, true) => Some("This is the engine now.".into()),
                    (None, false) => None,
                };
                SwitchOption {
                    agent,
                    available: reason.is_none(),
                    reason,
                    warning: self
                        .warnings
                        .iter()
                        .find(|(a, _)| *a == agent)
                        .map(|(_, warning)| warning.clone()),
                    has_tab: working || session.engines.iter().any(|tab| tab.agent == agent),
                    limit_reached: limit.is_some(),
                    resets_at: limit.and_then(|(_, at)| *at),
                }
            })
            .collect()
    }
}

/// The session after the switch: the old engine is a paused tab with its conversation, the new one
/// works with the conversation it had as a tab, or a new one.
fn switch_engine(session: &mut Session, to: AgentKind, now: DateTime<Utc>) {
    let old = session.agent;
    let own_tab = EngineTab {
        agent: old,
        conversation_id: session.conversation_id.take(),
        earlier_conversations: std::mem::take(&mut session.earlier_conversations),
        agent_started: std::mem::take(&mut session.agent_started),
        paused_at: Some(now),
        limit_resets_at: None,
        told_until: None,
        by_itself: false,
    };
    let mut tabs: Vec<EngineTab> = if session.engines.is_empty() {
        vec![own_tab]
    } else {
        session
            .engines
            .iter()
            .map(|tab| {
                if tab.agent == old {
                    EngineTab {
                        by_itself: tab.by_itself,
                        ..own_tab.clone()
                    }
                } else {
                    tab.clone()
                }
            })
            .collect()
    };
    let working_entry = |by_itself: bool| EngineTab {
        agent: to,
        conversation_id: None,
        earlier_conversations: vec![],
        agent_started: false,
        paused_at: None,
        limit_resets_at: None,
        told_until: None,
        by_itself,
    };
    let taken = match tabs.iter().position(|tab| tab.agent == to) {
        Some(at) => {
            let taken = tabs[at].clone();
            tabs[at] = working_entry(taken.by_itself);
            Some(taken)
        }
        None => {
            tabs.push(working_entry(false));
            None
        }
    };
    session.agent = to;
    session.conversation_id = taken.as_ref().and_then(|t| t.conversation_id.clone());
    session.earlier_conversations = taken
        .as_ref()
        .map_or(vec![], |t| t.earlier_conversations.clone());
    session.agent_started = taken.as_ref().is_some_and(|t| t.agent_started);
    session.engines = tabs;
    session.switching = None;
    session.state = SessionState::Running;
    session.waiting_reason = None;
}
