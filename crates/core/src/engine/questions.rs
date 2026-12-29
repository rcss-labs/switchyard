//! The questions an agent asks its owner, and how an answer gets back to it. They live in memory
//! only; after a restart of Core the agent's terminal still has them.
//!
//! Only the owner's click produces an answer. Nothing here decides about a call of an agent.

use super::kinds::can;
use super::*;
use chrono::{DateTime, Utc};
use std::collections::HashSet;
use std::time::{Duration, Instant};
use switchyard_proto::kinds::Answers;
use switchyard_proto::{
    AgentKind, Answer, AnswerQuestion, AskedQuestion, HookAnswer, HookReply, PermissionReply,
    Question, QuestionKind, QuestionOption, Step, WaitingReason,
};
use switchyard_runner::caller;

/// One `hook.answer` is held at most this long; the hook then asks again.
const HELD: Duration = Duration::from_secs(20);
/// Between two of its calls a hook still waits; longer without one, it does not.
const BETWEEN_POLLS: Duration = Duration::from_secs(3);
const LONGEST_TEXT: usize = 16 << 10;
/// A question in a message ends within this many characters of the message's end.
const NEAR_THE_END: usize = 600;
/// The end of every dialog of Codex. It comes only after all hooks have ended, the owner's own
/// ones too, and a key pressed before that is lost.
const CODEX_DIALOG: &str = "esc to cancel";
const ANSWERABLE_WITH_YES: &[&str] = &[
    "do", "does", "did", "is", "are", "was", "should", "shall", "can", "could", "would", "will",
    "want", "may",
];

/// A tool call of an agent, or of one of its subagents.
#[derive(Debug, Clone)]
struct ToolCall {
    agent_id: Option<String>,
    tool: String,
    input: Value,
}

impl ToolCall {
    fn of(payload: &Value) -> Option<ToolCall> {
        let tool = payload.get("tool_name")?.as_str()?.to_string();
        let input = payload.get("tool_input").cloned().unwrap_or(Value::Null);
        Some(ToolCall {
            agent_id: agent_of(payload),
            tool,
            input,
        })
    }

    /// Codex says why it asks only when it asks, not when the call has ended.
    fn is_same(&self, other: &ToolCall) -> bool {
        let without_reason = |call: &ToolCall| {
            let mut input = call.input.clone();
            if let Some(input) = input.as_object_mut() {
                input.remove("description");
                // Claude adds what the owner answered to the input of its own question.
                if call.tool == "AskUserQuestion" {
                    input.remove("answers");
                }
            }
            input
        };
        self.agent_id == other.agent_id
            && self.tool == other.tool
            && without_reason(self) == without_reason(other)
    }
}

pub(super) fn agent_of(payload: &Value) -> Option<String> {
    payload
        .get("agent_id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .map(str::to_string)
}

struct Open {
    /// `position` and `count` are filled in when it is shown.
    shown: Question,
    agent_id: Option<String>,
    /// The call a permission is about.
    call: Option<ToolCall>,
    /// `hook.answer` calls that are held right now, and when the last one ended.
    polls: u32,
    polled: Option<Instant>,
}

impl Open {
    fn hook_waits(&self) -> bool {
        self.polls > 0 || self.polled.is_some_and(|at| at.elapsed() < BETWEEN_POLLS)
    }
}

/// An answer on its way to the hook, with its question in case it does not get there.
struct Unfetched {
    open: Open,
    /// What `hook.answer` gives.
    told: Value,
}

#[derive(Default)]
struct Asked {
    open: Vec<Open>,
    /// Questions that ended since none was open.
    gone: u32,
    /// Answers that the waiting hook has not fetched yet.
    answers: Vec<Unfetched>,
    /// Calls allowed by an answer from here: their end is not the end of another question.
    allowed: Vec<ToolCall>,
    /// The owner said no; the interruption that follows is news to nobody.
    declined: bool,
}

impl Asked {
    fn remove(&mut self, question: &str) -> Option<Open> {
        let at = self.open.iter().position(|q| q.shown.id == question)?;
        let removed = self.open.remove(at);
        self.gone = if self.open.is_empty() {
            0
        } else {
            self.gone + 1
        };
        Some(removed)
    }

    /// Removes the questions of `agent_id`; without one, all. True when something was removed.
    fn end(&mut self, agent_id: Option<&str>) -> bool {
        let before = self.open.len();
        self.open
            .retain(|q| agent_id.is_some() && q.agent_id.as_deref() != agent_id);
        self.allowed
            .retain(|c| agent_id.is_some() && c.agent_id.as_deref() != agent_id);
        let ended = before - self.open.len();
        self.gone = if self.open.is_empty() {
            0
        } else {
            self.gone + ended as u32
        };
        ended > 0
    }

    /// Removes the agent's own questions and leaves those of its subagents.
    fn end_own(&mut self) -> bool {
        let before = self.open.len();
        self.open.retain(|q| q.agent_id.is_some());
        self.allowed.retain(|c| c.agent_id.is_some());
        let ended = before - self.open.len();
        self.gone = if self.open.is_empty() {
            0
        } else {
            self.gone + ended as u32
        };
        ended > 0
    }

    fn get_mut(&mut self, question: &str) -> Option<&mut Open> {
        self.open.iter_mut().find(|q| q.shown.id == question)
    }

    fn unfetched(&self, question: &str) -> Option<usize> {
        self.answers
            .iter()
            .position(|a| a.open.shown.id == question)
    }

    /// Asks again what was answered for a hook that is gone: its agent still shows the dialog.
    fn take_back(&mut self, question: &str) -> Option<String> {
        let mut open = self.answers.remove(self.unfetched(question)?).open;
        (open.polls, open.polled) = (0, None);
        if let Some(call) = &open.call {
            if let Some(at) = self.allowed.iter().position(|c| c.is_same(call)) {
                self.allowed.remove(at);
            }
        }
        self.declined = false;
        self.gone = self.gone.saturating_sub(1);
        let title = open.shown.title.clone();
        let asked_later = |q: &Open| q.shown.asked_at > open.shown.asked_at;
        let at = self.open.iter().position(asked_later);
        self.open.insert(at.unwrap_or(self.open.len()), open);
        Some(title)
    }
}

pub(crate) struct Questions {
    sessions: Mutex<HashMap<String, Asked>>,
    /// Per session, the questions a notice was sent for.
    announced: Mutex<HashMap<String, HashSet<String>>>,
    changed: watch::Sender<()>,
}

impl Default for Questions {
    fn default() -> Self {
        Self {
            sessions: Mutex::default(),
            announced: Mutex::default(),
            changed: watch::channel(()).0,
        }
    }
}

impl Questions {
    fn with<T>(&self, session: &str, act: impl FnOnce(&mut Asked) -> T) -> T {
        let mut sessions = self.sessions.lock().unwrap();
        let done = act(sessions.entry(session.to_string()).or_default());
        drop(sessions);
        self.changed.send_replace(());
        done
    }

    fn read<T>(&self, session: &str, look: impl FnOnce(&Asked) -> T) -> Option<T> {
        self.sessions.lock().unwrap().get(session).map(look)
    }

    /// The oldest open question, as the apps show it.
    fn oldest(&self, session: &str) -> Option<Question> {
        self.read(session, |asked| {
            asked.open.first().map(|q| Question {
                position: asked.gone + 1,
                count: asked.gone + asked.open.len() as u32,
                ..q.shown.clone()
            })
        })?
    }

    pub(super) fn is_open(&self, session: &str) -> bool {
        self.read(session, |a| !a.open.is_empty()) == Some(true)
    }

    /// What the open questions make a session wait for. An agent's dialog is in its terminal.
    fn reason(&self, session: &str) -> Option<WaitingReason> {
        self.read(session, |a| {
            let dialog = |q: &Open| q.shown.kind != QuestionKind::Message;
            (!a.open.is_empty()).then(|| match a.open.iter().any(dialog) {
                true => WaitingReason::Terminal,
                false => WaitingReason::Question,
            })
        })?
    }

    /// An agent's dialog is open in its terminal.
    pub(super) fn dialog_is_open(&self, session: &str) -> bool {
        self.reason(session) == Some(WaitingReason::Terminal)
    }

    /// Read by the notice of an interruption, and dropped by the owner's next message.
    pub(super) fn take_declined(&self, session: &str) -> bool {
        self.with(session, |a| std::mem::take(&mut a.declined))
    }

    pub(super) fn drop_answers(&self, session: &str) {
        self.with(session, |a| a.answers.clear());
    }

    /// True the first time it is asked about this question: its notice is due.
    pub(super) fn first_notice(&self, session: &str, question: &str) -> bool {
        let mut announced = self.announced.lock().unwrap();
        let of_session = announced.entry(session.to_string()).or_default();
        of_session.insert(question.to_string())
    }

    pub(super) fn forget(&self, session: &str) {
        self.announced.lock().unwrap().remove(session);
        self.sessions.lock().unwrap().remove(session);
        self.changed.send_replace(());
    }
}

/// Counts a held `hook.answer` for as long as it is held.
struct Poll<'a> {
    questions: &'a Questions,
    session: &'a str,
    question: &'a str,
    /// It ran its time, so the hook asks again; else its caller may be gone for good.
    asks_again: bool,
}

impl<'a> Poll<'a> {
    fn begin(questions: &'a Questions, session: &'a str, question: &'a str) -> Poll<'a> {
        questions.with(session, |a| {
            if let Some(q) = a.get_mut(question) {
                q.polls += 1;
            }
        });
        Poll {
            questions,
            session,
            question,
            asks_again: false,
        }
    }
}

impl Drop for Poll<'_> {
    fn drop(&mut self) {
        // Not through `with`: nobody has to look again for this.
        let mut sessions = self.questions.sessions.lock().unwrap();
        let asked = sessions.get_mut(self.session);
        if let Some(q) = asked.and_then(|a| a.get_mut(self.question)) {
            q.polls = q.polls.saturating_sub(1);
            q.polled = self.asks_again.then(Instant::now);
        }
    }
}

/// The words of a question in a notice.
pub(super) fn said(shown: &Question) -> String {
    if shown.kind != QuestionKind::Permission {
        return shown.title.clone();
    }
    // Never the agent's description: it is not what runs. The detail as it is, because two lines
    // are two commands.
    match &shown.detail {
        Some(about) => format!("{}: {about}", shown.title),
        None => shown.title.clone(),
    }
}

fn question_gone() -> RpcError {
    rpc(
        error_code::QUESTION_GONE,
        "that question is not open any more",
    )
}

fn does_not_fit() -> RpcError {
    invalid("this answer does not fit the question")
}

/// What Claude Code reads from its `PermissionRequest` hook.
fn hook_output(decision: Value) -> Value {
    json!({"hookSpecificOutput": {"hookEventName": "PermissionRequest", "decision": decision}})
}

fn deny() -> Value {
    hook_output(json!({"behavior": "deny", "interrupt": true}))
}

pub(super) fn typed(text: &str) -> Result<String, RpcError> {
    let text = plain(&text.replace("\r\n", "\n"));
    match text.trim().is_empty() {
        true => Err(invalid("the answer is empty")),
        false => Ok(text),
    }
}

fn paste(text: String) -> [Step; 2] {
    [Step::Paste(text), Step::Key("enter".into())]
}

fn after_prompt(first: Option<&str>, text: String) -> Vec<Step> {
    let mut steps: Vec<Step> = first.map(|k| Step::Key(k.into())).into_iter().collect();
    steps.push(Step::Wait("prompt".into()));
    steps.extend(paste(text));
    steps
}

/// The answers as Claude takes them: by the text of each question as it wrote it.
fn choices_of(
    open: &Open,
    chosen: &std::collections::BTreeMap<String, String>,
) -> Result<Value, RpcError> {
    let input = &open.call.as_ref().ok_or_else(does_not_fit)?.input;
    let asked = &open.shown.questions;
    if chosen.len() != asked.len() {
        return Err(does_not_fit());
    }
    let mut answers = serde_json::Map::new();
    for (at, question) in asked.iter().enumerate() {
        let answer = chosen.get(&question.question).ok_or_else(does_not_fit)?;
        let original = input["questions"][at]["question"]
            .as_str()
            .ok_or_else(does_not_fit)?;
        answers.insert(original.to_string(), Value::from(typed(answer)?));
    }
    let mut updated = input.clone();
    updated["answers"] = Value::Object(answers);
    Ok(updated)
}

/// What a waiting hook of Claude is told for this answer, and what is then typed.
fn through_hook(open: &Open, answer: &Answer) -> Result<(Value, Vec<Step>), RpcError> {
    let kind = open.shown.kind;
    let input = open.call.as_ref().map(|c| c.input.clone());
    let allow = |updated: Option<Value>| {
        let mut decision = json!({"behavior": "allow"});
        if let Some(input) = updated {
            decision["updatedInput"] = input;
        }
        decision
    };
    match (answer, kind) {
        (Answer::Yes { mode: None }, QuestionKind::Permission) => {
            Ok((hook_output(allow(None)), Vec::new()))
        }
        (Answer::Yes { mode }, QuestionKind::Plan) => {
            let mut decision = allow(input);
            match mode.as_deref() {
                None => {}
                Some("auto") => {
                    decision["updatedPermissions"] =
                        json!([{"type": "setMode", "mode": "auto", "destination": "session"}]);
                }
                Some(_) => return Err(does_not_fit()),
            }
            Ok((hook_output(decision), Vec::new()))
        }
        (Answer::Choices(chosen), QuestionKind::Choice) => {
            let updated = choices_of(open, chosen)?;
            Ok((hook_output(allow(Some(updated))), Vec::new()))
        }
        (Answer::No {}, _) => Ok((deny(), Vec::new())),
        // Claude does not follow a text that comes with a refusal, so it is typed.
        (Answer::Text(text), QuestionKind::Permission | QuestionKind::Plan) => {
            Ok((deny(), after_prompt(None, typed(text)?)))
        }
        _ => Err(does_not_fit()),
    }
}

/// What is typed for a question that only the terminal answers: Codex's, and one in a message.
fn in_the_terminal(kind: QuestionKind, answer: &Answer) -> Result<Vec<Step>, RpcError> {
    let message = kind == QuestionKind::Message;
    Ok(match answer {
        Answer::Yes { mode: None } if message => paste("yes".into()).into(),
        Answer::No {} if message => paste("no".into()).into(),
        Answer::Text(text) if message => paste(typed(text)?).into(),
        Answer::Yes { mode: None } => vec![Step::Key("y".into())],
        Answer::No {} => vec![Step::Key("escape".into())],
        Answer::Text(text) => after_prompt(Some("escape"), typed(text)?),
        _ => return Err(does_not_fit()),
    })
}

impl Engine {
    /// The session as the apps see it, with what its agent asks.
    pub(crate) fn shown(&self, mut session: Session) -> Session {
        session.question = self.questions.oldest(&session.id);
        self.show_circles_on(&mut session);
        self.count_collisions_on(&mut session);
        self.show_limit_stop_on(&mut session);
        session.progress = self.progress_shown(&session);
        session.copy_removed_at = self.copies.removed_at(&session.id);
        session.account = self.account_shown(&session.id);
        session.files = self.files_counted(&session.id);
        session.running = self.running.count(&session.id);
        session
    }

    /// Tells the apps that the questions of a session changed, and lets its waiting reason follow.
    pub(super) fn publish_questions(&self, id: &str) {
        let reason = self.questions.reason(id);
        let changed = std::cell::Cell::new(false);
        let session = self.update_session(id, |s| {
            let follows = s.state == SessionState::WaitingOnMe
                && s.waiting_reason != reason
                && matches!(
                    s.waiting_reason,
                    Some(WaitingReason::Question | WaitingReason::Terminal)
                )
                && reason.is_some();
            if follows {
                s.waiting_reason = reason;
                changed.set(true);
            }
            follows
        });
        if let Ok(session) = session {
            if !changed.get() {
                self.emit_session(&session);
            }
        }
    }

    /// A question ended while the agent goes on: with none left, the session runs again.
    pub(super) fn question_ended(&self, id: &str) {
        self.leave_waiting(id, &[WaitingReason::Question, WaitingReason::Terminal]);
        self.publish_questions(id);
    }

    /// Every question of a session is over: its run began or ended.
    pub(super) fn end_questions(&self, id: &str) {
        let ended = self.questions.is_open(id);
        self.questions.forget(id);
        if ended {
            self.publish_questions(id);
        }
    }

    /// The turn of the agent, or of its subagent `agent_id`, ended or began anew.
    pub(super) fn end_turn_questions(&self, id: &str, agent_id: Option<&str>) -> bool {
        self.questions.with(id, |a| a.end(agent_id))
    }

    pub(super) fn end_own_questions(&self, id: &str) -> bool {
        self.questions.with(id, |a| a.end_own())
    }

    /// A tool call ended: whoever asked about it was answered in the terminal.
    pub(super) fn tool_call_ended(&self, id: &str, payload: &Value) -> bool {
        let Some(ended) = ToolCall::of(payload) else {
            return false;
        };
        self.questions.with(id, |a| {
            if let Some(at) = a.allowed.iter().position(|c| c.is_same(&ended)) {
                a.allowed.remove(at);
                return false;
            }
            let found = a
                .open
                .iter()
                .find(|q| q.call.as_ref().is_some_and(|c| c.is_same(&ended)));
            let Some(question) = found.map(|q| q.shown.id.clone()) else {
                return false;
            };
            a.remove(&question).is_some()
        })
    }

    /// `PermissionRequest`: the agent shows a dialog. Gives the id of the question.
    pub(super) fn ask_permission(&self, session: &Session, payload: &Value) -> Option<String> {
        let call = ToolCall::of(payload)?;
        let mut shown = dialog_question(session.agent, &call, payload, self.now());
        match session.agent {
            AgentKind::Codex => {
                shown.dialog = Some(CODEX_DIALOG.into());
                // Only a command of one text is on the dialog as it is here.
                let command = call.input["command"].as_str();
                if let Some(command) = command.filter(|_| runs_a_command(&call.tool)) {
                    shown.dialog_command = capped(command)
                        .lines()
                        .next()
                        .filter(|line| !line.trim().is_empty())
                        .map(str::to_string);
                }
            }
            AgentKind::Claude | AgentKind::Opencode => {}
        }
        let id = shown.id.clone();
        self.add_question(session, shown, Some(call)).then_some(id)
    }

    /// `Stop`: the turn may have ended with a question. Gives the question to say in the notice.
    pub(super) fn ask_in_message(&self, id: &str, message: &str) -> Option<String> {
        if !super::runs::is_live(self.session(id).ok()?.state) {
            return None;
        }
        let shown = message_question(message, self.now())?;
        let title = shown.title.clone();
        let open = Open {
            shown,
            agent_id: None,
            call: None,
            polls: 0,
            polled: None,
        };
        self.questions.with(id, |a| a.open.push(open));
        Some(title)
    }

    fn add_question(&self, session: &Session, shown: Question, call: Option<ToolCall>) -> bool {
        // Only an agent that works can ask.
        let Ok(seen) = self.session(&session.id) else {
            return false;
        };
        if !super::runs::is_live(seen.state) {
            return false;
        }
        let open = Open {
            shown,
            agent_id: call.as_ref().and_then(|c| c.agent_id.clone()),
            call,
            polls: 0,
            polled: None,
        };
        self.questions.with(&session.id, |a| a.open.push(open));
        let reason = self.questions.reason(&session.id);
        self.set_waiting(&seen, reason.unwrap_or(WaitingReason::Terminal), None);
        self.publish_questions(&session.id);
        true
    }

    /// `hook.answer`: held until the owner answers, the question is over, or for [`HELD`].
    pub(super) async fn hook_answer(&self, scope: &Scope, call: HookAnswer) -> ApiResult {
        // A host's Runner made this check before it relayed the call.
        if *scope == Scope::Local {
            self.asked_by_its_run(&call.session_id)?;
        }
        let by_api = can(self.session(&call.session_id)?.agent).answers == Answers::Api;
        let (id, question) = (call.session_id.as_str(), call.question_id.as_str());
        let gone = || Ok(json!({"gone": true}));
        if call.over {
            let removed = self.questions.with(id, |a| {
                a.answers.retain(|u| u.open.shown.id != question);
                let removed = a.remove(question).is_some();
                // A refusal by API ends no turn, so no interruption follows.
                a.declined |= removed && !by_api;
                removed
            });
            if removed {
                self.question_ended(id);
            }
            return gone();
        }
        let mut changed = self.questions.changed.subscribe();
        let mut stop = self.stop.subscribe();
        let mut poll = Poll::begin(&self.questions, id, question);
        let until = tokio::time::Instant::now() + HELD;
        loop {
            changed.borrow_and_update();
            if caller::is_gone() {
                drop(poll);
                self.hook_went_away(id, question);
                return gone();
            }
            let answered = {
                let mut sessions = self.questions.sessions.lock().unwrap();
                let Some(asked) = sessions.get_mut(id) else {
                    return gone();
                };
                match asked.unfetched(question) {
                    Some(at) => Some(asked.answers.remove(at).told),
                    None if asked.get_mut(question).is_some() => None,
                    None => return gone(),
                }
            };
            if let Some(told) = answered {
                return Ok(told);
            }
            tokio::select! {
                _ = changed.changed() => {}
                _ = stop.wait_for(|stopping| *stopping) => return gone(),
                () = caller::gone() => {}
                _ = tokio::time::sleep_until(until) => {
                    poll.asks_again = true;
                    return Ok(json!({}));
                }
            }
        }
    }

    /// The hook that was to take an answer is gone. One that was not handed out yet is taken
    /// back. Core cannot tell whether one it handed out in that very moment arrived.
    fn hook_went_away(&self, id: &str, question: &str) {
        let Some(title) = self.questions.with(id, |a| a.take_back(question)) else {
            return;
        };
        if let Ok(seen) = self.session(id) {
            if super::runs::is_live(seen.state) {
                self.set_waiting(&seen, WaitingReason::Terminal, Some(title));
            }
        }
        self.publish_questions(id);
    }

    pub(super) fn sessions_answer(&self, call: AnswerQuestion) -> ApiResult {
        self.not_an_agent(
            &call.id,
            "A process of an agent cannot answer a question. If this is your Switchyard, start it from the desktop, not from an agent's terminal.",
        )?;
        let answered = self.take_answer(&call);
        // The kind of the answer only, never what it says.
        let kind = match call.answer {
            Answer::Yes { .. } => "yes",
            Answer::No {} => "no",
            Answer::Text(_) => "text",
            Answer::Choices(_) => "choices",
            Answer::InTerminal {} => "in_terminal",
        };
        let (session, question) = (&call.id, call.question_id.as_deref());
        let peer = crate::peer::current();
        match &answered {
            Ok(_) => tracing::info!(%session, question, kind, ?peer, "question answered"),
            Err(e) => {
                tracing::warn!(%session, question, kind, ?peer, code = e.code, "answer refused");
            }
        }
        answered
    }

    fn take_answer(&self, call: &AnswerQuestion) -> ApiResult {
        let session = self.session(&call.id)?;
        let steps = match &call.question_id {
            None => {
                let idle = session.state == SessionState::WaitingOnMe
                    && session.waiting_reason == Some(WaitingReason::Question);
                if !idle || self.questions.is_open(&call.id) {
                    return Err(question_gone());
                }
                let Answer::Text(text) = &call.answer else {
                    return Err(does_not_fit());
                };
                paste(typed(text)?).into()
            }
            Some(question) => {
                let steps = self.questions.with(&call.id, |asked| {
                    answer_one(asked, session.agent, question, &call.answer)
                })?;
                self.question_ended(&call.id);
                steps
            }
        };
        Ok(json!({ "type": steps }))
    }
}

fn answer_one(
    asked: &mut Asked,
    agent: AgentKind,
    question: &str,
    answer: &Answer,
) -> Result<Vec<Step>, RpcError> {
    let open = asked.get_mut(question).ok_or_else(question_gone)?;
    let kind = open.shown.kind;
    if matches!(answer, Answer::InTerminal {}) {
        asked.remove(question);
        return Ok(Vec::new());
    }
    // Before anything is removed, queued or typed.
    if open.shown.incomplete && matches!(answer, Answer::Yes { .. }) {
        return Err(invalid(
            "Switchyard does not show all of what is asked. Answer Yes in the terminal.",
        ));
    }
    let answers = can(agent).answers;
    let through = match answers {
        Answers::Hook | Answers::Api => kind != QuestionKind::Message,
        Answers::Keys => false,
    };
    // A refusal by API lets the agent go on, so no interruption follows.
    let by_api = through && answers == Answers::Api;
    let (told, steps) = if through {
        let (told, steps) = match answers {
            // Nothing is typed into the terminal for it.
            Answers::Api => (json!(reply_of(answer)?), Vec::new()),
            Answers::Hook | Answers::Keys => {
                let (output, steps) = through_hook(open, answer)?;
                (json!({ "output": output }), steps)
            }
        };
        if !open.hook_waits() {
            return Err(rpc(
                error_code::NO_WAITING_HOOK,
                "the agent waits for this answer in its terminal only",
            ));
        }
        (Some(told), steps)
    } else {
        (None, in_the_terminal(kind, answer)?)
    };
    let refused = matches!(answer, Answer::No {})
        || (matches!(answer, Answer::Text(_)) && kind != QuestionKind::Message);
    asked.declined |= refused && !by_api;
    if let Some(removed) = asked.remove(question) {
        // A call refused by API still ends, as a failed one.
        if !refused || by_api {
            asked.allowed.extend(removed.call.clone());
        }
        if let Some(told) = told {
            asked.answers.push(Unfetched {
                open: removed,
                told,
            });
        }
    }
    Ok(steps)
}

/// What OpenCode takes for a permission: yes or no, and nothing else.
fn reply_of(answer: &Answer) -> Result<HookReply, RpcError> {
    let reply = match answer {
        Answer::Yes { mode: None } => PermissionReply::Once,
        Answer::No {} => PermissionReply::Reject,
        _ => return Err(does_not_fit()),
    };
    Ok(HookReply { reply })
}

/// Without control characters but tab and newline.
fn plain(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control() || matches!(c, '\t' | '\n'))
        .collect()
}

/// Each control character but tab and newline, and each mark that is invisible or turns the
/// direction of the text after it, written out as `\u{…}`.
fn spelled(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if is_mark(c) || (c.is_control() && !matches!(c, '\t' | '\n')) {
            out.push_str(&format!("\\u{{{:x}}}", c as u32));
        } else {
            out.push(c);
        }
    }
    out
}

fn is_mark(c: char) -> bool {
    matches!(
        c as u32,
        0x00AD
            | 0x034F
            | 0x061C
            | 0x115F..=0x1160
            | 0x180E
            | 0x200B..=0x200F
            | 0x2028..=0x202E
            | 0x2060..=0x206F
            | 0x2800
            | 0x3164
            | 0xFE00..=0xFE0F
            | 0xFEFF
            | 0xFFA0
            | 0xE0000..=0xE007F
            | 0xE0100..=0xE01EF
    )
}

/// Plain text of at most 16 KB, marked where it was cut.
fn capped(text: &str) -> String {
    capped_cut(text).0
}

/// The longest mark that `spelled` writes, `\u{e01ef}`.
const LONGEST_SPELLED: usize = 9;

/// What a permission or a plan shows: nothing left out, its control characters and marks written
/// out, then cut at 16 KB. A cut never splits a written-out mark, and a text that grows past 16 KB
/// by being spelled counts as cut.
fn shown_cut(text: &str) -> (String, bool) {
    let mut text = spelled(&text.replace("\r\n", "\n"));
    if text.len() <= LONGEST_TEXT {
        return (text, false);
    }
    let mut end = LONGEST_TEXT - '…'.len_utf8();
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    if let Some(start) = text[..end].rfind('\\') {
        let mark = text[start..].starts_with("\\u{") && !text[start..end].contains('}');
        if mark && end - start <= LONGEST_SPELLED {
            end = start;
        }
    }
    text.truncate(end);
    text.push('…');
    (text, true)
}

/// What `capped` gives, and whether the text was cut.
fn capped_cut(text: &str) -> (String, bool) {
    let mut text = plain(text);
    if text.len() <= LONGEST_TEXT {
        return (text, false);
    }
    let mut end = LONGEST_TEXT - '…'.len_utf8();
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
    text.push('…');
    (text, true)
}

fn new_question(kind: QuestionKind, title: &str, text: &str, asked_at: DateTime<Utc>) -> Question {
    Question {
        id: uuid::Uuid::new_v4().to_string(),
        kind,
        title: capped(title),
        text: capped(text),
        detail: None,
        yes_no: false,
        questions: Vec::new(),
        from: None,
        dialog: None,
        dialog_command: None,
        incomplete: false,
        brief: false,
        position: 1,
        count: 1,
        asked_at,
    }
}

fn text_of<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|v| !v.trim().is_empty())
}

fn asked_questions(input: &Value) -> Vec<AskedQuestion> {
    let text = |value: &Value, key: &str| capped(value[key].as_str().unwrap_or_default());
    let list = |value: &Value, key: &str| value[key].as_array().cloned().unwrap_or_default();
    list(input, "questions")
        .iter()
        .map(|q| AskedQuestion {
            question: text(q, "question"),
            header: text(q, "header"),
            multi: q["multiSelect"].as_bool().unwrap_or(false),
            options: list(q, "options")
                .iter()
                .map(|o| QuestionOption {
                    label: text(o, "label"),
                    description: text(o, "description"),
                })
                .collect(),
        })
        .collect()
}

/// A command of one text, or of words that are all text, unless it is blank.
fn command_of(command: &Value) -> Option<String> {
    let command = match command {
        Value::Array(words) => words
            .iter()
            .map(Value::as_str)
            .collect::<Option<Vec<_>>>()?
            .join(" "),
        other => other.as_str()?.to_string(),
    };
    (!command.trim().is_empty()).then_some(command)
}

/// A tool that changes a file: its path says what it is about.
fn edits_a_file(tool: &str) -> bool {
    matches!(
        tool,
        // The last three are OpenCode's.
        "Edit"
            | "Write"
            | "MultiEdit"
            | "NotebookEdit"
            | "apply_patch"
            | "edit"
            | "write"
            | "patch"
    )
}

/// A field beside the named one that does not change what runs.
fn is_harmless(tool: &str, field: &str, input: &Value) -> bool {
    match field {
        _ if input[field].is_null() => true,
        // Said although it is so anyway.
        "dangerouslyDisableSandbox" => input[field] == false,
        "description" => input[field].is_string(),
        "timeout" | "run_in_background" | "offset" | "limit" => true,
        // An edit that does not replace every match, in either tool's spelling.
        "replace_all" | "replaceAll" => input[field] == false,
        // What the agent wants to know of the page, and how it is given to it.
        "prompt" | "format" => matches!(tool, "WebFetch" | "webfetch"),
        _ => false,
    }
}

/// The fields that hold the new or the old text of an edit, in Claude's and OpenCode's names.
const EDIT_TEXTS: [&str; 7] = [
    "content",
    "old_string",
    "new_string",
    "new_source",
    "edits",
    "oldString",
    "newString",
];

/// A text as the agent sent it, or a value's JSON on one line; from 64 KB on, yard has cut it.
fn edit_text_size(value: &Value) -> String {
    const YARD_CUT: usize = 65_536;
    let text = match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    };
    let chars = text.chars().count();
    match text.len() >= YARD_CUT - 4 {
        true => format!("at least {chars}"),
        false => chars.to_string(),
    }
}

/// The fields of a call beside the named one that do not change what runs. An edit's texts are
/// left out too: they are named with their size.
fn other_fields(tool: &str, key: &str, input: &Value) -> serde_json::Map<String, Value> {
    input
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(field, _)| {
            *field != key
                && !(edits_a_file(tool) && EDIT_TEXTS.contains(&field.as_str()))
                && !is_harmless(tool, field, input)
        })
        .map(|(field, value)| (field.clone(), value.clone()))
        .collect()
}

/// An edit's path, its texts named with their size, then its other fields as JSON.
fn edit_detail(tool: &str, key: &str, named: String, input: &Value) -> String {
    let mut lines = Vec::new();
    for name in EDIT_TEXTS {
        if let Some(value) = input.get(name).filter(|v| !v.is_null()) {
            lines.push(format!(
                "{name}: ({} characters, not shown here)",
                edit_text_size(value)
            ));
        }
    }
    let mut detail = named;
    if !lines.is_empty() {
        detail = format!("{detail}\n\n{}", lines.join("\n"));
    }
    let more = other_fields(tool, key, input);
    if !more.is_empty() {
        detail = format!("{detail}\n\n{:#}", Value::Object(more));
    }
    detail
}

/// A resource, a path or a part on one line: each line break is written as `\n`.
fn one_line(text: &str) -> String {
    text.replace("\r\n", "\\n").replace('\n', "\\n")
}

/// The command or the path of a call and, below it, its other fields that change what runs; else
/// the whole input, as the agent sent it.
fn raw_detail(tool: &str, input: &Value) -> Option<String> {
    let named = match &input["command"] {
        Value::Null => ["file_path", "notebook_path", "path", "url"]
            .iter()
            .find_map(|key| Some((*key, one_line(text_of(input, key)?)))),
        command => command_of(command).map(|c| ("command", c)),
    };
    let Some((key, named)) = named else {
        let empty = input.is_null() || input.as_object().is_some_and(|o| o.is_empty());
        return (!empty).then(|| format!("{input:#}"));
    };
    if edits_a_file(tool) {
        return Some(edit_detail(tool, key, named, input));
    }
    let more = other_fields(tool, key, input);
    Some(match more.is_empty() {
        true => named,
        false => format!("{named}\n\n{:#}", Value::Object(more)),
    })
}

/// The resources of a permission for something else than the call, one `For:` line each, then the
/// body. What is shown is cut once, so the resources are never cut off alone.
fn shown_with(resources: &[String], body: Option<String>) -> Option<(String, bool)> {
    let lines: Vec<String> = resources
        .iter()
        .map(|r| format!("For: {}", one_line(r)))
        .collect();
    let whole = match (lines.is_empty(), body) {
        (true, body) => body?,
        (false, None) => lines.join("\n"),
        (false, Some(body)) => format!("{}\n\n{body}", lines.join("\n")),
    };
    Some(shown_cut(&whole))
}

/// What a request asks for, other than the call's own action. `known` is false when its resources
/// are missing, empty, not a list, or hold something that is no text.
struct Requested {
    action: String,
    resources: Vec<String>,
    known: bool,
}

fn asked_for(tool: &str, payload: &Value) -> Option<Requested> {
    let permission = payload.get("permission")?;
    let action = permission["action"].as_str()?;
    if own_action(tool, action) {
        return None;
    }
    let list = permission["resources"].as_array();
    let known = list.is_some_and(|l| !l.is_empty() && l.iter().all(Value::is_string));
    let resources = list
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect();
    Some(Requested {
        action: action.to_string(),
        resources,
        known,
    })
}

/// Whether `action` is what the tool itself does: a command runs, a file is edited.
fn own_action(tool: &str, action: &str) -> bool {
    if runs_a_command(tool) {
        return matches!(action, "shell" | "bash") || action == tool;
    }
    match tool {
        "edit" | "write" | "patch" | "apply_patch" => action == "edit" || action == tool,
        _ => action == tool,
    }
}

/// The known parts of a call that is not known whole, one per line.
fn parts_of(input: &Value) -> Option<String> {
    let parts = input["resources"].as_array()?;
    let lines: Vec<String> = parts
        .iter()
        .filter_map(Value::as_str)
        .map(one_line)
        .collect();
    (!lines.is_empty()).then(|| lines.join("\n"))
}

/// A permission's text is brief when Core shows it whole: one line of at most this many characters.
const BRIEF_CHARS: usize = 80;

/// Whether `original`, as the agent sent it, is short enough to stand whole in a jump field.
fn is_brief(original: &str) -> bool {
    !original.trim().is_empty()
        && spelled(original) == original
        && !original.contains(['\n', '\t'])
        && original.chars().count() <= BRIEF_CHARS
}

fn runs_a_command(tool: &str) -> bool {
    matches!(tool, "Bash" | "shell" | "exec_command" | "local_shell")
}

/// Marks a permission's description as the agent's word, not the command that runs.
const AGENT_SAYS: &str = "The agent says: ";

fn dialog_question(
    agent: AgentKind,
    call: &ToolCall,
    payload: &Value,
    now: DateTime<Utc>,
) -> Question {
    // Only Claude Code asks a choice or shows a plan; elsewhere such a name is any other tool.
    let claude = agent == AgentKind::Claude;
    let incomplete = payload["incomplete"].as_bool() == Some(true);
    let asked = asked_for(&call.tool, payload);
    let resources: &[String] = asked.as_ref().map_or(&[][..], |a| a.resources.as_slice());
    let choices = if claude && call.tool == "AskUserQuestion" && !incomplete {
        asked_questions(&call.input)
    } else {
        Vec::new()
    };
    let mut question = if incomplete {
        let title = match &asked {
            Some(asked) => format!("Wants permission: {}; not all of it is known", asked.action),
            None if runs_a_command(&call.tool) => {
                "Wants to run a command; only its parts are known".into()
            }
            None => format!("Wants to use {}; not all of it is known", call.tool),
        };
        let mut q = new_question(QuestionKind::Permission, &title, &title, now);
        q.title = shown_cut(&title).0;
        q.text = shown_cut(&title).0;
        let body = parts_of(&call.input).or_else(|| raw_detail(&call.tool, &call.input));
        q.detail = shown_with(resources, body).map(|(detail, _)| detail);
        q.incomplete = true;
        q
    } else if let Some(first) = choices.first() {
        let asks = first.question.clone();
        let mut q = new_question(QuestionKind::Choice, &asks, &asks, now);
        q.questions = choices;
        q
    } else if claude && call.tool == "ExitPlanMode" {
        let title = "Has a plan for you";
        let plan = text_of(&call.input, "plan").unwrap_or(title);
        let mut q = new_question(QuestionKind::Plan, title, plan, now);
        q.text = shown_cut(plan).0;
        q
    } else {
        let base = match (&asked, call.tool.as_str()) {
            (Some(asked), _) => format!("Wants permission: {}", asked.action),
            (None, tool) if runs_a_command(tool) => "Wants to run a command".into(),
            (None, "Edit" | "Write" | "MultiEdit" | "NotebookEdit" | "apply_patch") => {
                "Wants to edit a file".into()
            }
            (None, other) => format!("Wants to use {other}"),
        };
        let unknown = asked.as_ref().is_some_and(|a| !a.known);
        let description = text_of(&call.input, "description");
        // A cut title, detail or description (with its prefix, as shown) is not shown whole.
        let said_cut = description.is_some_and(|d| shown_cut(&format!("{AGENT_SAYS}{d}")).1);
        let (detail, detail_cut) = shown_with(resources, raw_detail(&call.tool, &call.input))
            .map_or((None, false), |(d, cut)| (Some(d), cut));
        let cut = detail_cut || said_cut || shown_cut(&base).1;
        let title = if unknown {
            format!("{base}; not all of it is known")
        } else if cut {
            format!("{base}; it is too long to show whole")
        } else {
            base
        };
        let text = match description {
            Some(description) => format!("{AGENT_SAYS}{description}"),
            None => title.clone(),
        };
        let mut q = new_question(QuestionKind::Permission, &title, &text, now);
        q.title = shown_cut(&title).0;
        q.text = shown_cut(&text).0;
        q.detail = detail;
        q.yes_no = !cut && !unknown;
        q.incomplete = cut || unknown;
        q.brief = !cut
            && asked.is_none()
            && raw_detail(&call.tool, &call.input).is_some_and(|d| is_brief(&d));
        q
    };
    if call.agent_id.is_some() {
        question.from = text_of(payload, "agent_type").map(capped);
    }
    question
}

fn is_list_item(line: &str) -> bool {
    let line = line.trim_start();
    if ["- ", "* ", "• ", "+ "].iter().any(|m| line.starts_with(m)) {
        return true;
    }
    // "1. ", "2) ", "a) "
    let label = line.find(|c: char| !c.is_ascii_alphanumeric()).unwrap_or(0);
    let numbered = line[..label].chars().all(|c| c.is_ascii_digit()) || label == 1;
    label > 0 && numbered && (line[label..].starts_with(". ") || line[label..].starts_with(") "))
}

/// The lines of the last paragraph that is neither code nor a list of options, without options
/// at its end: each with its place in the message.
fn last_prose(message: &str) -> Vec<(usize, &str)> {
    let mut paragraphs: Vec<Vec<(usize, &str)>> = vec![Vec::new()];
    let (mut at, mut code) = (0, false);
    for line in message.split('\n') {
        let fence = line.trim_start().starts_with("```");
        if fence {
            code = !code;
        }
        if fence || code || line.trim().is_empty() {
            paragraphs.push(Vec::new());
        } else {
            paragraphs.last_mut().unwrap().push((at, line));
        }
        at += line.len() + 1;
    }
    for mut lines in paragraphs.into_iter().rev() {
        while lines.last().is_some_and(|(_, l)| is_list_item(l)) {
            lines.pop();
        }
        if !lines.is_empty() {
            return lines;
        }
    }
    Vec::new()
}

/// The last sentence of `line` that ends with a question mark, as places in the line.
fn last_question(line: &str) -> Option<(usize, usize)> {
    let closes = |c: char| matches!(c, ')' | '"' | '\'' | '*' | '_' | '`' | '”' | '’');
    let (mut start, mut found) = (0, None);
    for (at, c) in line.char_indices() {
        if !matches!(c, '.' | '!' | '?') {
            continue;
        }
        let rest = &line[at + 1..];
        let after = rest.trim_start_matches(closes);
        // A mark inside a word, as in a path or an address, ends nothing.
        if !(after.is_empty() || after.starts_with(char::is_whitespace)) {
            continue;
        }
        let end = line.len() - after.len();
        if c == '?' {
            found = Some((start, end));
        }
        start = end;
    }
    found
}

fn message_question(message: &str, now: DateTime<Utc>) -> Option<Question> {
    let prose = last_prose(message);
    let paragraph = prose.first()?.0;
    let (at, line, (start, end)) = prose
        .iter()
        .rev()
        .find_map(|(at, line)| last_question(line).map(|found| (*at, *line, found)))?;
    if message[at + end..].trim_end().chars().count() >= NEAR_THE_END {
        return None;
    }
    let mut title = line[start..end].trim();
    title = title.trim_start_matches(['#', '>', ' ']);
    if is_list_item(title) {
        title = title.split_once(' ').map(|(_, rest)| rest).unwrap_or(title);
    }
    let title = title.replace("**", "").replace("__", "").replace('`', "");
    let title = title.trim();
    let first: String = title
        .chars()
        .skip_while(|c| !c.is_alphabetic())
        .take_while(|c| c.is_alphabetic())
        .collect();
    let mut question = new_question(
        QuestionKind::Message,
        title,
        message[paragraph..].trim_end(),
        now,
    );
    question.yes_no = ANSWERABLE_WITH_YES.contains(&first.to_lowercase().as_str());
    Some(question)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(message: &str) -> Option<(String, bool)> {
        message_question(message, Utc::now()).map(|q| (q.title, q.yes_no))
    }

    #[test]
    fn the_question_of_a_message_is_the_last_one_near_its_end() {
        let asks = |title: &str, yes_no| Some((title.to_string(), yes_no));
        let cases = [
            ("Done. Should I push it?", asks("Should I push it?", true)),
            (
                "Which one do you want?\n\n- the first\n- the second",
                asks("Which one do you want?", false),
            ),
            (
                "Two ways. **Is `a.b` right?**\n1. yes\n2. no\n\n```sh\nls ?\n```",
                asks("Is a.b right?", true),
            ),
            (
                "Want me to go on? I can also stop.\nSee http://x/y?z=1 for more.",
                asks("Want me to go on?", true),
            ),
            // Asked earlier, then a paragraph that asks nothing.
            ("Should I?\n\nNo need: I did it.", None),
            ("All done.", None),
            ("```\nwhy?\n```", None),
        ];
        for (message, expected) in cases {
            assert_eq!(found(message), expected, "{message:?}");
        }
        let far = format!("Should I? {}.", "and more ".repeat(100));
        assert_eq!(found(&far), None);
        let long = format!("Before.\n\n{}Why is it so?\n- a\n- b", "Text. ".repeat(200));
        let q = message_question(&long, Utc::now()).unwrap();
        assert!(q.text.starts_with("Text.") && q.text.ends_with("- b"));
    }

    #[test]
    fn texts_of_an_agent_are_plain_and_capped() {
        assert_eq!(
            capped("a\u{1b}[31m\r\n\tb \"c\" 🚂\u{0}"),
            "a[31m\n\tb \"c\" 🚂"
        );
        let cut = capped(&"é".repeat(LONGEST_TEXT));
        assert!(cut.len() <= LONGEST_TEXT && cut.ends_with("é…"));
    }
}
