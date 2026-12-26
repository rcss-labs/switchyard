//! Answering an agent's question from the orange bar: what the bar says, what its dropdown offers,
//! what is typed into the agent's terminal and where the question is in it. The same rules as the Mac
//! app (docs/superpowers/specs/2026-12-23-answer-questions-design.md). Everything an agent wrote is
//! plain text.

pub mod screen;

use crate::agent_kinds::{self, Answers, Kind};
use crate::error::RpcError;
use crate::viewmodel::{agent_kind_label, waiting_reason_label};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::time::Duration;
use switchyard_proto::{
    error_code, Answer, AskedQuestion, Question, QuestionKind, Session, SessionState, Step,
    WaitingReason,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AskKind {
    Permission,
    Choice,
    Plan,
    Message,
    /// The turn ended and nothing was asked.
    Finished,
    /// Something Switchyard has no text for.
    Terminal,
}

/// The turn ended and nothing was asked ("Finished, your turn"). Such an agent is listed with those
/// that wait, but is not counted and is shown in teal, not orange.
pub fn finished_turn(session: &Session) -> bool {
    session.state == SessionState::WaitingOnMe
        && session.waiting_reason == Some(WaitingReason::Question)
        && session.question.is_none()
}

/// What the bar says about a waiting agent, and what its dropdown shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentAsk {
    /// New for every question; "finished" and "terminal" when Core has no question.
    pub key: String,
    pub question_id: Option<String>,
    pub kind: AskKind,
    /// The bar's words.
    pub title: String,
    pub text: Option<String>,
    pub detail: Option<String>,
    pub questions: Vec<AskedQuestion>,
    /// A message that yes or no answers.
    pub yes_no: bool,
    /// Which subagent asks.
    pub asker: Option<String>,
    /// "1 of 3".
    pub place: Option<String>,
    /// Only parts of what is asked are known: no Yes is offered for it.
    pub incomplete: bool,
    /// A permission whose whole command fits one short line: the only kind the jump field and a
    /// notification offer Yes for.
    pub brief: bool,
}

impl AgentAsk {
    /// Whether the jump field and a notification may offer Yes for this question: a permission only
    /// when the owner can read all of it, a message only when it is a yes or no question.
    pub fn yes_from_jump(&self) -> bool {
        match self.kind {
            AskKind::Permission => self.brief && !self.incomplete,
            AskKind::Message => self.yes_no,
            _ => false,
        }
    }

    /// The title, and in one line what it is about: for a line that shows nothing else.
    pub fn summary(&self) -> String {
        let first = |text: &str| text.lines().next().unwrap_or_default().to_string();
        match (self.kind, self.questions.first(), &self.detail) {
            (AskKind::Choice, Some(question), _) => first(&question.question),
            (AskKind::Permission, _, Some(detail)) => format!("{}: {}", self.title, first(detail)),
            _ => first(&self.title),
        }
    }

    /// The line of the Questions page for an agent that waits and asks nothing Switchyard can
    /// answer. Also an interrupted one, which has no question at all.
    pub fn listed(session: &Session) -> Option<AgentAsk> {
        AgentAsk::of(session).or_else(|| {
            (session.state == SessionState::WaitingOnMe).then(|| AgentAsk {
                key: "interrupted".into(),
                question_id: None,
                kind: AskKind::Terminal,
                title: words(session),
                text: Some("It was interrupted. Open the agent to go on.".into()),
                detail: None,
                questions: vec![],
                yes_no: false,
                incomplete: false,
                brief: false,
                asker: None,
                place: None,
            })
        })
    }

    /// None when the agent does not wait for an answer (it works, or was interrupted).
    pub fn of(session: &Session) -> Option<AgentAsk> {
        if session.state != SessionState::WaitingOnMe
            || session.waiting_reason == Some(WaitingReason::Interrupted)
        {
            return None;
        }
        let ask = |key: &str, kind| AgentAsk {
            key: key.into(),
            question_id: None,
            kind,
            title: words(session),
            text: None,
            detail: None,
            questions: vec![],
            yes_no: false,
            asker: None,
            place: None,
            incomplete: false,
            brief: false,
        };
        if finished_turn(session) {
            return Some(AgentAsk {
                text: session.last_message.as_deref().and_then(non_empty),
                ..ask("finished", AskKind::Finished)
            });
        }
        let Some(q) = &session.question else {
            return Some(AgentAsk {
                text: Some(format!(
                    "{} is asking something that Switchyard has no text for. Answer it in the terminal.",
                    agent_kind_label(agent_kinds::kind_of(session))
                )),
                ..ask("terminal", AskKind::Terminal)
            });
        };
        let kind = match q.kind {
            QuestionKind::Permission => AskKind::Permission,
            QuestionKind::Choice => AskKind::Choice,
            QuestionKind::Plan => AskKind::Plan,
            QuestionKind::Message => AskKind::Message,
        };
        // A choice shows each question with its options; a permission without a description repeats
        // its title.
        let repeated =
            kind == AskKind::Choice || (kind == AskKind::Permission && q.text == q.title);
        Some(AgentAsk {
            question_id: Some(q.id.clone()),
            text: non_empty(&q.text).filter(|_| !repeated),
            detail: q.detail.as_deref().and_then(non_empty),
            questions: q.questions.clone(),
            yes_no: q.yes_no,
            asker: q.from.as_deref().and_then(non_empty),
            place: (q.count > 1).then(|| format!("{} of {}", q.position, q.count)),
            incomplete: q.incomplete,
            brief: q.brief,
            ..ask(&q.id, kind)
        })
    }
}

fn non_empty(text: &str) -> Option<String> {
    (!text.trim().is_empty()).then(|| text.to_string())
}

/// The words for a waiting agent in the bar and the sidebar.
pub fn words(session: &Session) -> String {
    let title = session
        .question
        .as_ref()
        .filter(|_| session.waiting_reason != Some(WaitingReason::Interrupted))
        .and_then(|q| non_empty(&q.title));
    match (title, session.waiting_reason) {
        (Some(title), _) => title,
        (None, Some(reason)) => waiting_reason_label(reason).into(),
        (None, None) => "Waiting for you".into(),
    }
}

/// The same, short enough for the header's chip.
pub fn short_words(session: &Session) -> String {
    match &session.question {
        Some(q)
            if session.waiting_reason != Some(WaitingReason::Interrupted)
                && matches!(q.kind, QuestionKind::Choice | QuestionKind::Message) =>
        {
            "Asks you".into()
        }
        _ => words(session),
    }
}

/// What the owner typed and picked for one question and has not sent.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AnswerDraft {
    pub text: String,
    pub picked: BTreeMap<usize, Vec<String>>,
    pub own: BTreeMap<usize, String>,
}

impl AnswerDraft {
    pub fn pick(&mut self, label: &str, question: usize, multi: bool) {
        if !multi {
            self.picked.insert(question, vec![label.into()]);
            self.own.remove(&question);
            return;
        }
        let picked = self.picked.entry(question).or_default();
        match picked.iter().position(|p| p == label) {
            Some(at) => {
                picked.remove(at);
            }
            None => picked.push(label.into()),
        }
    }

    /// For a question with one answer, an own one takes the choice's place.
    pub fn set_own(&mut self, text: &str, question: usize, multi: bool) {
        if text.is_empty() {
            self.own.remove(&question);
        } else {
            self.own.insert(question, text.into());
            if !multi {
                self.picked.remove(&question);
            }
        }
    }

    /// The `choices` answer; None until every question has one.
    pub fn choices(&self, questions: &[AskedQuestion]) -> Option<BTreeMap<String, String>> {
        let mut chosen = BTreeMap::new();
        for (index, question) in questions.iter().enumerate() {
            let picked = self.picked.get(&index);
            // In the options' own order, however they were clicked.
            let mut parts: Vec<String> = question
                .options
                .iter()
                .map(|o| o.label.clone())
                .filter(|l| picked.is_some_and(|p| p.contains(l)))
                .collect();
            let typed = plain_answer(self.own.get(&index).map_or("", String::as_str));
            if !typed.is_empty() {
                parts.push(typed);
            }
            if parts.is_empty() {
                return None;
            }
            chosen.insert(question.question.clone(), parts.join(", "));
        }
        (!chosen.is_empty()).then_some(chosen)
    }
}

/// Text the owner typed, as it may reach a terminal: no control characters but tab and newline.
pub fn plain_answer(text: &str) -> String {
    let kept: String = text
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .chars()
        .filter(|c| *c == '\n' || *c == '\t' || !c.is_control())
        .collect();
    kept.trim().to_string()
}

/// What the app says about a permission whose parts are known only: its Yes is given in the terminal.
pub const INCOMPLETE_YES: &str = "Answer Yes in the terminal.";

/// What the app says about a permission that is not short enough to be shown whole: its Yes is not offered here.
pub const OPEN_FOR_YES: &str = "Open Switchyard to answer Yes.";

#[derive(Debug, Clone, PartialEq)]
pub struct Button {
    pub title: &'static str,
    pub answer: Answer,
    pub primary: bool,
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    pub placeholder: &'static str,
    pub enabled: bool,
}

/// The buttons and the field of the dropdown, and why some of them are off.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AnswerControls {
    pub buttons: Vec<Button>,
    /// None for choices, where each question has its own field.
    pub field: Option<Field>,
    /// Sends what was typed or picked (Ctrl+Return).
    pub send: Option<Button>,
    pub choices_enabled: bool,
    /// A click on an option answers at once.
    pub sends_on_pick: bool,
    pub reason: Option<&'static str>,
}

impl AnswerControls {
    pub fn of(
        ask: &AgentAsk,
        agent: impl Into<Kind>,
        can_type: bool,
        terminal_only: bool,
        busy: bool,
        draft: &AnswerDraft,
    ) -> AnswerControls {
        let mut controls = AnswerControls::default();
        let agent = agent_kinds::answers(agent.into());
        if terminal_only {
            return controls;
        }
        if agent == Answers::Unknown {
            controls.reason = Some("Answer it in its terminal.");
            return controls;
        }
        let mut held = false;
        // Whether it can be used now. What needs typing waits for the terminal to be here.
        let mut usable = |answer: &Answer| {
            if !can_type && needs_typing(answer, ask.kind, agent) {
                held = true;
                return false;
            }
            !busy
        };
        let button = |title, answer: Answer, primary, usable: &mut dyn FnMut(&Answer) -> bool| {
            let enabled = usable(&answer);
            Button {
                title,
                answer,
                primary,
                enabled,
            }
        };
        let yes = || Answer::Yes { mode: None };
        let placeholder = match ask.kind {
            AskKind::Permission => {
                controls.buttons = if ask.incomplete {
                    controls.reason = Some(INCOMPLETE_YES);
                    vec![button("No", Answer::No {}, false, &mut usable)]
                } else {
                    vec![
                        button("Yes", yes(), true, &mut usable),
                        button("No", Answer::No {}, false, &mut usable),
                    ]
                };
                // A server takes yes or no; anything else would have to be typed.
                (agent != Answers::Api).then_some("No, do this instead…")
            }
            AskKind::Plan => {
                let auto = Answer::Yes {
                    mode: Some("auto".into()),
                };
                controls.buttons = vec![
                    button("Yes, auto mode", auto, true, &mut usable),
                    button("Yes, ask me about edits", yes(), false, &mut usable),
                ];
                Some("What should change?")
            }
            AskKind::Message => {
                if ask.yes_no {
                    controls.buttons = vec![
                        button("Yes", yes(), true, &mut usable),
                        button("No", Answer::No {}, false, &mut usable),
                    ];
                }
                Some("Your answer…")
            }
            AskKind::Finished => Some("Write the next message…"),
            AskKind::Choice => {
                let chosen = draft.choices(&ask.questions);
                controls.choices_enabled = usable(&Answer::Choices(BTreeMap::new()));
                controls.sends_on_pick = ask.questions.len() == 1 && !ask.questions[0].multi;
                controls.send = Some(Button {
                    title: "Send",
                    enabled: controls.choices_enabled && chosen.is_some(),
                    answer: Answer::Choices(chosen.unwrap_or_default()),
                    primary: true,
                });
                None
            }
            AskKind::Terminal => None,
        };
        if let Some(placeholder) = placeholder {
            let text = plain_answer(&draft.text);
            let enabled = usable(&Answer::Text(text.clone()));
            controls.field = Some(Field {
                placeholder,
                enabled,
            });
            controls.send = Some(Button {
                title: "Send",
                enabled: enabled && !text.is_empty(),
                answer: Answer::Text(text),
                primary: controls.buttons.is_empty(),
            });
        }
        if held {
            controls.reason =
                Some("This agent's terminal is not open here, so nothing can be typed into it.");
        }
        controls
    }
}

/// A hook takes yes, no and choices to a dialog, and a server yes and no. Everything else is
/// typed, and so is what an agent answered by keys is told.
fn needs_typing(answer: &Answer, kind: AskKind, agent: Answers) -> bool {
    matches!(kind, AskKind::Message | AskKind::Finished)
        || agent == Answers::Keys
        || matches!(answer, Answer::Text(_))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerminalKey {
    Y,
    Escape,
    Enter,
}

impl TerminalKey {
    /// What the terminal's program receives.
    pub fn bytes(self) -> &'static [u8] {
        match self {
            TerminalKey::Y => b"y",
            TerminalKey::Escape => b"\x1b",
            TerminalKey::Enter => b"\r",
        }
    }
}

/// What the app types into the agent's terminal, as Core decided.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerminalStep {
    Key(TerminalKey),
    Paste(String),
    WaitForPrompt,
}

/// None when one of them is not known: the others must not be typed without it.
pub fn terminal_steps(steps: &[Step]) -> Option<Vec<TerminalStep>> {
    steps
        .iter()
        .map(|step| match step {
            Step::Key(key) => match key.as_str() {
                "y" => Some(TerminalStep::Key(TerminalKey::Y)),
                "escape" => Some(TerminalStep::Key(TerminalKey::Escape)),
                "enter" => Some(TerminalStep::Key(TerminalKey::Enter)),
                _ => None,
            },
            Step::Paste(text) => Some(TerminalStep::Paste(text.clone())),
            Step::Wait(what) => (what == "prompt").then_some(TerminalStep::WaitForPrompt),
        })
        .collect()
}

/// What is true now about the agent the steps are for.
#[derive(Debug, Clone, Copy)]
pub struct Facts {
    /// Its terminal is still the one of the click and takes input.
    pub here: bool,
    /// The CLI shows a dialog, which Enter would accept.
    pub dialog: bool,
    /// It waits at its prompt.
    pub at_prompt: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Act {
    Press(TerminalKey),
    Paste(String),
    /// Ask again after this long.
    Sleep(Duration),
    Done,
    /// The sentence that says why not everything was typed.
    Failed(String),
}

const PROMPT_LIMIT: Duration = Duration::from_secs(5);
/// Enter follows pasted text after this: a CLI may take an Enter that comes at once for a part of the
/// paste.
pub const ENTER_DELAY: Duration = Duration::from_millis(120);

/// Carries out Core's steps, one act at a time.
#[derive(Debug)]
pub struct Typing {
    steps: VecDeque<TerminalStep>,
    what: &'static str,
    pasted: bool,
    waiting_since: Option<Duration>,
    delayed: bool,
}

impl Typing {
    pub fn new(steps: Vec<TerminalStep>) -> Typing {
        let pastes = steps.iter().any(|s| matches!(s, TerminalStep::Paste(_)));
        Typing {
            steps: steps.into(),
            what: if pastes { "The text" } else { "The answer" },
            pasted: false,
            waiting_since: None,
            delayed: false,
        }
    }

    /// `now` is the time since the click.
    pub fn next(&mut self, now: Duration, facts: Facts) -> Act {
        let failed = |why: String| Act::Failed(format!("{} {why}", self.what));
        let asks_else = || failed("was not sent: the agent asks something else now.".into());
        loop {
            if self.steps.is_empty() {
                return Act::Done;
            }
            // Waiting for the prompt, the terminal is looked at when something is typed again.
            if self.steps.front() == Some(&TerminalStep::WaitForPrompt) {
                if facts.at_prompt {
                    self.steps.pop_front();
                    self.waiting_since = None;
                    continue;
                }
                let since = *self.waiting_since.get_or_insert(now);
                if now.saturating_sub(since) >= PROMPT_LIMIT {
                    return failed(
                        "was not sent. The agent did not come back to its prompt.".into(),
                    );
                }
                return Act::Sleep(Duration::from_millis(50));
            }
            if !facts.here {
                return failed("was not sent. This agent's terminal is not the one it was.".into());
            }
            return match self.steps.front() {
                Some(TerminalStep::Key(key)) => {
                    let key = *key;
                    // Enter in a dialog that opened meanwhile would accept it.
                    if key == TerminalKey::Enter && self.pasted {
                        if !self.delayed {
                            self.delayed = true;
                            return Act::Sleep(ENTER_DELAY);
                        }
                        if facts.dialog {
                            return asks_else();
                        }
                    }
                    self.steps.pop_front();
                    Act::Press(key)
                }
                Some(TerminalStep::Paste(text)) => {
                    if facts.dialog {
                        return asks_else();
                    }
                    let text = text.clone();
                    self.steps.pop_front();
                    self.pasted = true;
                    Act::Paste(text)
                }
                _ => Act::Done,
            };
        }
    }
}

/// The CLI shows a dialog for it, which Enter or a digit would answer.
pub fn dialog_open(session: &Session) -> bool {
    session
        .question
        .as_ref()
        .is_some_and(|q| q.kind != QuestionKind::Message)
}

pub fn at_prompt(session: &Session) -> bool {
    session.state == SessionState::WaitingOnMe
        && session.waiting_reason == Some(WaitingReason::Question)
        && !dialog_open(session)
}

/// The question that was answered is still the one the agent has.
pub fn still_asks(session: Option<&Session>, key: &str) -> bool {
    session
        .and_then(AgentAsk::of)
        .is_some_and(|ask| ask.key == key)
}

/// How the answer to one question is doing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Phase {
    #[default]
    Ready,
    /// For the agent's dialog, before anything is sent.
    Waiting,
    Sending,
    Sent,
    Failed(String),
    /// Core has no hook waiting for this question.
    TerminalOnly(String),
}

/// Why Core did not take an answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// The question is over; said in a toast.
    Gone(&'static str),
    TerminalOnly(&'static str),
    Failed(String),
}

pub fn refusal(error: &RpcError) -> Refusal {
    match error {
        RpcError::Rpc { code, .. } if *code == error_code::QUESTION_GONE => {
            Refusal::Gone("That question was already answered. Nothing was sent.")
        }
        RpcError::Rpc { code, .. } if *code == error_code::NO_WAITING_HOOK => {
            Refusal::TerminalOnly(
                "Switchyard can no longer answer this one. Answer it in the terminal.",
            )
        }
        RpcError::TimedOut => unknown(&error.to_string()),
        RpcError::Disconnected => unknown("The connection to Switchyard Core was lost."),
        // Core took it and said something this app cannot read.
        RpcError::Decode(_) => unknown("Core's answer was not understood."),
        other => Refusal::Failed(format!("The answer was not sent: {other}")),
    }
}

/// No reply came: Core may have taken the answer before that.
fn unknown(why: &str) -> Refusal {
    Refusal::Failed(format!(
        "{why} It is not known whether the answer arrived: look in the terminal."
    ))
}

/// Core took the answer and asks for something this app cannot type.
pub fn unknown_step() -> Refusal {
    unknown("This app does not know what Core asks it to type. Update Switchyard.")
}

type Place = (String, String);

/// Drafts, and what became of the answers, for as long as the app runs.
#[derive(Debug, Default)]
pub struct Questions {
    drafts: HashMap<Place, AnswerDraft>,
    phases: HashMap<Place, Phase>,
    busy: HashSet<String>,
    /// What could not be delivered. It can outlive its question, which Core forgets when it takes the
    /// answer.
    failures: HashMap<String, String>,
    /// Dialogs that Core was already told the owner answered.
    reported: HashMap<String, String>,
    keys: HashMap<String, Option<String>>,
}

impl Questions {
    pub fn draft(&self, session: &str, key: &str) -> AnswerDraft {
        self.drafts
            .get(&place(session, key))
            .cloned()
            .unwrap_or_default()
    }

    pub fn set_draft(&mut self, session: &str, key: &str, draft: AnswerDraft) {
        if draft == AnswerDraft::default() {
            self.drafts.remove(&place(session, key));
        } else {
            self.drafts.insert(place(session, key), draft);
        }
    }

    pub fn phase(&self, session: &str, key: &str) -> Phase {
        match self.phases.get(&place(session, key)) {
            Some(phase) => phase.clone(),
            None => self
                .failures
                .get(session)
                .map_or(Phase::Ready, |f| Phase::Failed(f.clone())),
        }
    }

    /// An answer of this agent is being sent or typed.
    pub fn is_busy(&self, session: &str) -> bool {
        self.busy.contains(session)
    }

    pub fn began(&mut self, session: &str, key: &str) {
        self.busy.insert(session.into());
        self.failures.remove(session);
        self.phases.insert(place(session, key), Phase::Sending);
    }

    pub fn ended(&mut self, session: &str, key: &str, phase: Phase) {
        self.busy.remove(session);
        if phase == Phase::Ready {
            self.phases.remove(&place(session, key));
        } else {
            self.phases.insert(place(session, key), phase);
        }
    }

    /// The owner has seen what failed.
    pub fn seen(&mut self, session: &str) {
        self.failures.remove(session);
    }

    /// The key of an answer waits for the agent's dialog; nothing is sent yet.
    pub fn wait(&mut self, session: &str, key: &str) {
        self.began(session, key);
        self.phases.insert(place(session, key), Phase::Waiting);
    }

    /// An answer from the dropdown ends the question it was about, and the agent has another one
    /// waiting: the dropdown stays for it. Asked before `note`, which forgets what was sent.
    pub fn advances(&self, session: &Session) -> bool {
        let Some(Some(before)) = self.keys.get(&session.id) else {
            return false;
        };
        let next = AgentAsk::of(session)
            .is_some_and(|ask| ask.question_id.is_some() && ask.key != *before);
        next && matches!(
            self.phases.get(&place(&session.id, before)),
            Some(Phase::Sending | Phase::Sent)
        )
    }

    /// An answer from here is on its way for the question this agent had at the last `note`. Asked
    /// before `note`, like `advances`.
    pub fn answered_here(&self, session: &str) -> bool {
        let Some(Some(before)) = self.keys.get(session) else {
            return false;
        };
        matches!(
            self.phases.get(&place(session, before)),
            Some(Phase::Sending | Phase::Sent)
        )
    }

    /// An answer of this agent failed and the owner has not seen why.
    pub fn failed(&self, session: &str) -> bool {
        self.failures.contains_key(session)
    }

    /// The agents whose question is another one than before, or gone.
    /// `sessions` are all there are: what belongs to one that ended or is gone is dropped.
    pub fn note(&mut self, sessions: &[&Session]) -> Vec<String> {
        let live: HashSet<&str> = sessions
            .iter()
            .filter(|s| !matches!(s.state, SessionState::Done | SessionState::Failed))
            .map(|s| s.id.as_str())
            .collect();
        self.drafts.retain(|(of, _), _| live.contains(of.as_str()));
        self.reported.retain(|_, of| live.contains(of.as_str()));
        let mut changed = vec![];
        for session in sessions {
            let key = AgentAsk::of(session).map(|a| a.key);
            let before = self.keys.insert(session.id.clone(), key.clone());
            if let Some(before) = before.filter(|before| *before != key) {
                if let Some(ended) = before.filter(|ended| ended != "finished") {
                    self.keep_typed(&session.id, &ended);
                }
                // What was sent or refused belongs to the old question.
                self.phases
                    .retain(|(of, _), phase| *of != session.id || *phase == Phase::Sending);
                changed.push(session.id.clone());
            }
        }
        // Only now, so that the end of an agent still counts as a change of its question.
        self.keys.retain(|of, _| live.contains(of.as_str()));
        changed
    }

    /// What was typed for a question that ended without it waits for the finished turn: never
    /// under another question.
    fn keep_typed(&mut self, session: &str, ended: &str) {
        let at = place(session, ended);
        if self.busy.contains(session) || matches!(self.phases.get(&at), Some(Phase::Sent)) {
            return;
        }
        let Some(old) = self.drafts.remove(&at) else {
            return;
        };
        let typed: Vec<String> = std::iter::once(old.text)
            .chain(old.own.into_values())
            .filter(|text| !text.trim().is_empty())
            .collect();
        let mut draft = self.draft(session, "finished");
        if draft.text.is_empty() {
            draft.text = typed.join("\n");
            self.set_draft(session, "finished", draft);
        }
    }

    /// Keeps what was typed and could not be sent, and says why.
    pub fn report(&mut self, session: &str, key: Option<&str>, sentence: &str, answer: &Answer) {
        if let Answer::Text(text) = answer {
            let key = key.unwrap_or("finished");
            let mut draft = self.draft(session, key);
            if draft.text.is_empty() {
                draft.text = text.clone();
                self.set_draft(session, key, draft);
            }
        }
        self.failures.insert(session.into(), sentence.into());
    }

    /// Core did not take the report: the next key of the owner tries again.
    pub fn not_told(&mut self, question: &str) {
        self.reported.remove(question);
    }

    /// Enter, `y` or a digit was pressed in this agent's terminal. The question to report to Core,
    /// once: it cannot see that a permission or a plan was answered there.
    pub fn answered_in_terminal(&mut self, session: &Session, screen: &str) -> Option<String> {
        let question = session.question.as_ref()?;
        // A key before its dialog is up answers nothing.
        if !dialog_is_up(screen, question) {
            return None;
        }
        let unseen = matches!(question.kind, QuestionKind::Permission | QuestionKind::Plan);
        let first = unseen && !self.reported.contains_key(&question.id);
        first.then(|| {
            self.reported
                .insert(question.id.clone(), session.id.clone());
            question.id.clone()
        })
    }
}

fn place(session: &str, key: &str) -> Place {
    (session.into(), key.into())
}

/// The row where `needle` begins, the last time it shows in the `rows` rows that `read(first, count)`
/// gives, as the top of a screen `height` rows high. A CLI wraps and indents what it prints and draws
/// Markdown its own way, so only letters and digits are compared. It reads from the end, and no
/// further than it has to: a scrollback can be long.
pub fn find_row(
    needle: &str,
    rows: usize,
    height: usize,
    mut read: impl FnMut(usize, usize) -> String,
) -> Option<usize> {
    const CHUNK: usize = 500;
    let wanted: Vec<char> = plain(needle).chars().collect();
    if wanted.len() < 4 {
        return None;
    }
    // The end of a sentence may be printed another way (a link with its address), so its beginning
    // will do.
    let beginnings: Vec<String> = [wanted.len(), wanted.len() * 3 / 5, 24]
        .into_iter()
        .enumerate()
        .filter(|&(i, length)| i == 0 || (length >= 12 && length < wanted.len()))
        .map(|(_, length)| wanted[..length].iter().collect())
        .collect();
    // For each of them, the piece it begins in and where in that piece and what follows it.
    let mut found: Vec<Option<(usize, usize)>> = vec![None; beginnings.len()];
    // The beginning of what was read before, for what goes on over the end of a piece.
    let mut after = String::new();
    let mut end = rows;
    while end > 0 && found[0].is_none() {
        let first = end.saturating_sub(CHUNK);
        let piece = plain(&read(first, end - first));
        let window = format!("{piece}{after}");
        for (beginning, found) in beginnings.iter().zip(&mut found) {
            if found.is_none() {
                *found = window
                    .rfind(beginning.as_str())
                    .filter(|&at| at < piece.len())
                    .map(|at| (first, at));
            }
        }
        let mut keep = window.len().min(wanted.len() * 4);
        while !window.is_char_boundary(keep) {
            keep -= 1;
        }
        after = window[..keep].to_string();
        end = first;
    }
    let (first, at) = found.into_iter().flatten().next()?;
    let mut passed = 0;
    let row = (first..rows.min(first + CHUNK)).find(|&row| {
        passed += plain(&read(row, 1)).len();
        passed > at
    })?;
    Some(row.min(rows.saturating_sub(height)))
}

fn plain(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// What is seen while a key waits for the agent's dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Waiting {
    /// The question is still the one that was answered.
    pub open: bool,
    /// The agent is still the one on screen, with the same terminal.
    pub here: bool,
    /// The dialog is on the screen.
    pub up: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wait {
    Go,
    Sleep(Duration),
    /// Nothing is sent, and the owner knows why.
    Drop,
    GiveUp(&'static str),
}

/// The last five lines of `screen` that are not empty hold `needle`, over line ends too.
pub fn screen_shows(screen: &str, needle: &str) -> bool {
    let mut last: Vec<&str> = screen
        .lines()
        .rev()
        .filter(|l| !l.trim().is_empty())
        .take(5)
        .collect();
    last.reverse();
    plain(&last.concat()).contains(&plain(needle))
}

/// The dialog that takes the answer to `question` is on the screen. Codex shows the dialogs of
/// several commands in an order of its own, so the command in it has to be the question's too.
pub fn dialog_is_up(screen: &str, question: &Question) -> bool {
    let Some(dialog) = &question.dialog else {
        return true;
    };
    screen_shows(screen, dialog) && command_fits(screen, question.dialog_command.as_deref())
}

/// Whether the dialog on the screen can be the one of `command`, the question's. Its header says
/// whether it runs a command, and the command is in a line that begins with `$ `. A long command
/// can push both off the screen, and then nothing here speaks against it.
fn command_fits(screen: &str, command: Option<&str>) -> bool {
    /// Without white space, and with every other character: `./tmp` is not `/tmp`.
    fn bare(text: &str) -> String {
        text.chars().filter(|c| !c.is_whitespace()).collect()
    }
    let lines: Vec<&str> = screen.lines().collect();
    let header = lines
        .iter()
        .rposition(|l| l.trim_start().starts_with("Would you like to"));
    // It may be wrapped, so what follows it counts too.
    if let Some(at) = header {
        let runs = bare(&lines[at..].concat())
            .starts_with(&bare("Would you like to run the following command"));
        if runs != command.is_some() {
            return false;
        }
    }
    let Some(command) = command.map(bare) else {
        return true;
    };
    let below = header.map_or(0, |at| at + 1);
    let shown = (below..lines.len()).rev().find_map(|at| {
        let first = lines[at].trim_start().strip_prefix("$ ")?;
        Some((at, first))
    });
    let Some((at, first)) = shown else {
        return header.is_none();
    };
    // The CLI may wrap it: the line holds no more than the command, and with the lines below it
    // all of its beginning.
    let asked: String = command.chars().take(120).collect();
    let joined = bare(first) + &bare(&lines[at + 1..].concat());
    command.starts_with(&bare(first)) && joined.starts_with(&asked)
}

/// How long the key of an answer waits for the agent's dialog.
const DIALOG_LIMIT: Duration = Duration::from_secs(15);

/// What to do `waited` after the click.
pub fn dialog_wait(waited: Duration, seen: Waiting) -> Wait {
    if !seen.open || !seen.here {
        Wait::Drop
    } else if seen.up {
        Wait::Go
    } else if waited >= DIALOG_LIMIT {
        Wait::GiveUp("The question has not appeared in the terminal yet. Nothing was sent.")
    } else {
        Wait::Sleep(Duration::from_millis(100))
    }
}

#[cfg(test)]
mod tests;
