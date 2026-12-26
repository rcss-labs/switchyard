//! The one way an answer reaches an agent, whether it was given in the dropdown, on the Questions
//! page, from a notification or from the jump field: what is kept of it, what goes to Core, and what
//! is then typed into the agent's terminal, shown or not.

use crate::ctx::Ctx;
use crate::terminal::Terminals;
use adw::prelude::*;
use app_core::questions::*;
use app_core::state::AppState;
use gtk::glib;
use serde::Deserialize;
use serde_json::json;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};
use switchyard_proto::{method, Answer, Question, Session, Step};
use vte::prelude::*;

#[derive(Deserialize)]
struct Typed {
    #[serde(rename = "type")]
    steps: Vec<Step>,
}

/// What became of an answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Sent,
    /// Its question had ended: nothing was sent.
    Over,
    Failed(String),
}

type Done = Box<dyn FnOnce(Outcome)>;

/// One answer on its way.
struct Sending {
    id: String,
    key: String,
    question_id: Option<String>,
    answer: Answer,
    /// The agent's terminal at the click: the steps go there or nowhere.
    terminal: Option<vte::Terminal>,
    name: String,
    /// The owner was looking at the agent: leaving it before a key is typed drops the answer.
    watched: bool,
    done: Done,
}

/// An agent whose question is another one than before, or gone.
pub struct Changed {
    pub id: String,
    /// An answer from here ended it and another one waits.
    pub advances: bool,
    /// The answer that ended it was given here.
    pub answered_here: bool,
}

/// What the views are told.
pub enum Told {
    /// Core says other questions are open now.
    Changed(Vec<Changed>),
    /// What was sent, failed or typed is different.
    Updated,
    /// This question of the agent was delivered: its field is empty again.
    Sent { id: String, key: String },
    /// Core says the answered question was over already.
    Gone(String),
}

type Listener = Rc<dyn Fn(&Told)>;
type OnScreen = Box<dyn Fn(&str) -> bool>;

pub struct Answering {
    ctx: Rc<Ctx>,
    pub terminals: Rc<Terminals>,
    /// Drafts and what became of the answers. Never borrowed over a GTK call.
    pub questions: RefCell<Questions>,
    listeners: RefCell<Vec<Listener>>,
    /// Whether the owner looks at this agent's page now.
    on_screen: RefCell<Option<OnScreen>>,
}

impl Answering {
    pub fn new(ctx: Rc<Ctx>, terminals: Rc<Terminals>) -> Rc<Answering> {
        let this = Rc::new(Answering {
            ctx,
            terminals,
            questions: RefCell::default(),
            listeners: RefCell::default(),
            on_screen: RefCell::new(None),
        });
        let weak = Rc::downgrade(&this);
        this.terminals.set_on_owner_key(move |id| {
            if let Some(this) = weak.upgrade() {
                this.answered_in_terminal(id);
            }
        });
        let weak = Rc::downgrade(&this);
        this.terminals.set_on_typable_changed(move || {
            if let Some(this) = weak.upgrade() {
                this.tell(Told::Updated);
            }
        });
        this
    }

    pub fn listen(&self, listener: impl Fn(&Told) + 'static) {
        self.listeners.borrow_mut().push(Rc::new(listener));
    }

    pub fn set_on_screen(&self, f: impl Fn(&str) -> bool + 'static) {
        *self.on_screen.borrow_mut() = Some(Box::new(f));
    }

    fn on_screen(&self, id: &str) -> bool {
        self.on_screen.borrow().as_ref().is_some_and(|f| f(id))
    }

    fn tell(&self, told: Told) {
        let listeners: Vec<Listener> = self.listeners.borrow().clone();
        for listener in listeners {
            listener(&told);
        }
    }

    pub fn session(&self, id: &str) -> Option<Session> {
        self.ctx.controller.snapshot().agents.get(id).cloned()
    }

    pub fn state(&self) -> AppState {
        self.ctx.controller.snapshot()
    }

    pub fn answers_supported(&self) -> bool {
        self.ctx.controller.snapshot().answers_supported
    }

    /// Follows what Core says in `state`, which is also what the caller then draws: a question that
    /// was drawn and never noted here would not be seen to end. Without news it does nothing.
    pub fn sync(self: &Rc<Self>, state: &AppState) {
        let sessions: Vec<&Session> = state.agents.values().collect();
        let changed: Vec<Changed> = {
            let mut questions = self.questions.borrow_mut();
            // Asked before `note`, which forgets what was sent.
            let before: Vec<(String, bool, bool)> = sessions
                .iter()
                .map(|s| {
                    (
                        s.id.clone(),
                        questions.advances(s),
                        questions.answered_here(&s.id),
                    )
                })
                .collect();
            questions
                .note(&sessions)
                .into_iter()
                .map(|id| {
                    let known = before.iter().find(|b| b.0 == id);
                    Changed {
                        advances: known.is_some_and(|b| b.1),
                        answered_here: known.is_some_and(|b| b.2),
                        id,
                    }
                })
                .collect()
        };
        if !changed.is_empty() {
            self.tell(Told::Changed(changed));
        }
    }

    /// An agent whose terminal runs here can be typed into, shown or not.
    pub fn can_type(&self, id: &str) -> bool {
        self.terminals.typable(id).is_some()
    }

    /// The dropdown's controls for the question `ask` of this agent, as things are now.
    pub fn controls(&self, session: &Session, ask: &AgentAsk) -> (AnswerControls, Phase) {
        let can_type = self.can_type(&session.id);
        let questions = self.questions.borrow();
        let phase = questions.phase(&session.id, &ask.key);
        let controls = AnswerControls::of(
            ask,
            app_core::agent_kinds::kind_of(session),
            can_type,
            matches!(phase, Phase::TerminalOnly(_)),
            questions.is_busy(&session.id) || phase == Phase::Sent,
            &questions.draft(&session.id, &ask.key),
        );
        (controls, phase)
    }

    pub fn draft(&self, id: &str, key: &str) -> AnswerDraft {
        self.questions.borrow().draft(id, key)
    }

    pub fn edit(&self, id: &str, key: &str, change: impl FnOnce(&mut AnswerDraft)) {
        let mut draft = self.draft(id, key);
        change(&mut draft);
        self.questions.borrow_mut().set_draft(id, key, draft);
    }

    /// Sends an answer to Core, then types what Core says into this agent's terminal only. `key` is
    /// that of the question that was shown: nothing is sent once another has taken its place.
    pub fn answer(
        self: &Rc<Self>,
        id: &str,
        key: &str,
        answer: Answer,
        done: impl FnOnce(Outcome) + 'static,
    ) {
        // The question that is answered may have been drawn before anything noted it.
        self.sync(&self.state());
        let session = self.session(id);
        let ask = session.as_ref().and_then(AgentAsk::of);
        let (Some(session), Some(ask)) = (session, ask.filter(|a| a.key == key)) else {
            return done(Outcome::Over);
        };
        if self.questions.borrow().is_busy(id) {
            return done(Outcome::Over);
        }
        let sending = Sending {
            key: ask.key.clone(),
            question_id: ask.question_id.clone(),
            answer,
            // Before the call: the steps go to the terminal that was there at the click, or nowhere.
            terminal: self.terminals.typable(id),
            name: session.name.clone(),
            id: id.to_string(),
            watched: self.on_screen(id),
            done: Box::new(done),
        };
        // Codex takes no key before its dialog is up, and a lost one leaves it waiting.
        match session.question.filter(|q| q.dialog.is_some()) {
            Some(question) => {
                self.questions.borrow_mut().wait(&sending.id, &sending.key);
                self.tell(Told::Updated);
                self.await_dialog(sending, question, Instant::now());
            }
            None => self.send(sending),
        }
    }

    /// Sends once the question's dialog is on the agent's screen, or not at all.
    fn await_dialog(self: &Rc<Self>, sending: Sending, question: Question, started: Instant) {
        let now = self.session(&sending.id).and_then(|s| AgentAsk::of(&s));
        let terminal = self.terminals.typable(&sending.id);
        let seen = Waiting {
            open: now.is_some_and(|ask| ask.key == sending.key),
            here: terminal == sending.terminal && (!sending.watched || self.on_screen(&sending.id)),
            up: terminal.is_some_and(|t| dialog_is_up(&screen_of(&t), &question)),
        };
        match dialog_wait(started.elapsed(), seen) {
            Wait::Go => self.send(sending),
            Wait::Sleep(long) => {
                let weak = Rc::downgrade(self);
                glib::timeout_add_local_once(long, move || {
                    if let Some(this) = weak.upgrade() {
                        this.await_dialog(sending, question, started);
                    }
                });
            }
            Wait::Drop => {
                self.questions
                    .borrow_mut()
                    .ended(&sending.id, &sending.key, Phase::Ready);
                self.tell(Told::Updated);
                (sending.done)(Outcome::Over);
            }
            Wait::GiveUp(sentence) => self.report(sending, sentence),
        }
    }

    fn send(self: &Rc<Self>, sending: Sending) {
        // Another question has taken the place of the one that was answered: nothing is sent.
        if !still_asks(self.session(&sending.id).as_ref(), &sending.key) {
            self.questions
                .borrow_mut()
                .ended(&sending.id, &sending.key, Phase::Ready);
            self.sync(&self.ctx.controller.snapshot());
            self.tell(Told::Updated);
            return (sending.done)(Outcome::Over);
        }
        self.questions.borrow_mut().began(&sending.id, &sending.key);
        self.tell(Told::Updated);
        let answer = sending.answer.clone();
        let params =
            json!({"id": sending.id, "question_id": sending.question_id, "answer": answer});
        let weak = Rc::downgrade(self);
        self.ctx
            .call::<Typed>(method::SESSIONS_ANSWER, params, move |result| {
                let Some(this) = weak.upgrade() else { return };
                match result {
                    Err(error) => this.refused(sending, refusal(&error)),
                    Ok(typed) => match terminal_steps(&typed.steps) {
                        Some(steps) => this.type_steps(sending, Typing::new(steps), Instant::now()),
                        None => this.refused(sending, unknown_step()),
                    },
                }
            });
    }

    fn refused(self: &Rc<Self>, sending: Sending, why: Refusal) {
        let (id, key) = (&sending.id, &sending.key);
        match why {
            Refusal::Gone(sentence) => {
                self.questions.borrow_mut().ended(id, key, Phase::Ready);
                self.tell(Told::Gone(id.clone()));
                self.ctx.toast(sentence);
                (sending.done)(Outcome::Over);
            }
            Refusal::TerminalOnly(sentence) => {
                let phase = Phase::TerminalOnly(sentence.into());
                self.questions.borrow_mut().ended(id, key, phase);
                self.tell(Told::Updated);
                (sending.done)(Outcome::Failed(sentence.into()));
            }
            Refusal::Failed(sentence) => self.report(sending, &sentence),
        }
    }

    /// Says so where the owner looks, and keeps what was typed.
    fn report(self: &Rc<Self>, sending: Sending, sentence: &str) {
        // Whatever changed meanwhile is taken in first, so that it does not take the sentence along.
        self.sync(&self.state());
        let now = self.session(&sending.id).and_then(|s| AgentAsk::of(&s));
        // What was typed for one question is never put into the next one.
        let keeps = match &now {
            Some(ask) if ask.question_id.is_some() => Some(sending.key.as_str()),
            other => other.as_ref().map(|ask| ask.key.as_str()),
        };
        {
            let mut questions = self.questions.borrow_mut();
            questions.ended(&sending.id, &sending.key, Phase::Ready);
            questions.report(&sending.id, keeps, sentence, &sending.answer);
        }
        // Not opened again: the dropdown says it if it is open, else the bar does.
        self.tell(Told::Updated);
        if now.is_none() || !self.on_screen(&sending.id) {
            self.ctx.toast(&format!("{}: {sentence}", sending.name));
        }
        (sending.done)(Outcome::Failed(sentence.into()));
    }

    fn type_steps(self: &Rc<Self>, sending: Sending, typing: Typing, started: Instant) {
        let (id, terminal) = (sending.id.clone(), sending.terminal.clone());
        let weak = Rc::downgrade(self);
        let done = Box::new(move |typed: Result<(), String>| {
            let Some(this) = weak.upgrade() else { return };
            match typed {
                Ok(()) => this.sent(sending),
                Err(why) => this.report(sending, &why),
            }
        });
        self.type_into(id, terminal, typing, started, done);
    }

    pub fn terminals(&self) -> &Rc<Terminals> {
        &self.terminals
    }

    pub fn controller(&self) -> &app_core::controller::Controller {
        &self.ctx.controller
    }

    /// Types Core's steps into the terminal the agent had at the click, or says why not. The one
    /// way text reaches an agent: answers, and the messages of its pull request.
    pub fn type_into(
        self: &Rc<Self>,
        id: String,
        terminal: Option<vte::Terminal>,
        mut typing: Typing,
        started: Instant,
        done: Box<dyn FnOnce(Result<(), String>)>,
    ) {
        let session = self.session(&id);
        let here = terminal
            .clone()
            .filter(|t| self.terminals.typable(&id).as_ref() == Some(t));
        let facts = Facts {
            here: here.is_some() && session.is_some(),
            dialog: session.as_ref().is_some_and(dialog_open),
            at_prompt: session.as_ref().is_some_and(at_prompt),
        };
        let mut wait = Duration::from_millis(1);
        match typing.next(started.elapsed(), facts) {
            // `here` was true, so there is a terminal.
            Act::Press(key) => {
                if let Some(t) = &here {
                    self.terminals
                        .typing_for_the_agent(|| t.feed_child(key.bytes()));
                    // A Return at a dialog answers it: the line is not sent.
                    if key == TerminalKey::Enter && !facts.dialog {
                        self.terminals.app_returned(&id);
                    }
                }
            }
            // A bracketed paste: a line break in it does not send.
            Act::Paste(text) => {
                if let Some(t) = &here {
                    self.terminals.typing_for_the_agent(|| t.paste_text(&text));
                    self.terminals.app_pasted(&id);
                }
            }
            Act::Sleep(long) => wait = long,
            Act::Done => return done(Ok(())),
            Act::Failed(why) => return done(Err(why)),
        }
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(wait, move || {
            if let Some(this) = weak.upgrade() {
                this.type_into(id, terminal, typing, started, done);
            }
        });
    }

    fn sent(self: &Rc<Self>, sending: Sending) {
        // A finished turn has no question that would go away.
        let phase = if sending.question_id.is_none() {
            Phase::Ready
        } else {
            Phase::Sent
        };
        {
            let mut questions = self.questions.borrow_mut();
            questions.set_draft(&sending.id, &sending.key, AnswerDraft::default());
            questions.ended(&sending.id, &sending.key, phase);
        }
        self.tell(Told::Sent {
            id: sending.id.clone(),
            key: sending.key.clone(),
        });
        self.sync(&self.state());
        self.tell(Told::Updated);
        (sending.done)(Outcome::Sent);
    }

    /// Core cannot see that a permission or a plan was answered in the terminal.
    fn answered_in_terminal(self: &Rc<Self>, id: &str) {
        if !self.ctx.controller.snapshot().answers_supported {
            return;
        }
        let Some(session) = self.session(id) else {
            return;
        };
        let screen = self
            .terminals
            .typable(id)
            .map(|t| screen_of(&t))
            .unwrap_or_default();
        let Some(question) = self
            .questions
            .borrow_mut()
            .answered_in_terminal(&session, &screen)
        else {
            return;
        };
        let params = json!({"id": id, "question_id": question, "answer": Answer::InTerminal {}});
        // What went wrong with it is nothing the owner can do anything about; the next key tries
        // again.
        let weak = Rc::downgrade(self);
        self.ctx
            .call::<serde_json::Value>(method::SESSIONS_ANSWER, params, move |result| {
                if let (Err(_), Some(this)) = (result, weak.upgrade()) {
                    this.questions.borrow_mut().not_told(&question);
                }
            });
    }
}

/// What the program's screen holds, wherever the owner has scrolled to.
pub(crate) fn screen_of(terminal: &vte::Terminal) -> String {
    let Some(adjustment) = terminal.vadjustment() else {
        return String::new();
    };
    let end = adjustment.upper() as i64;
    let first = end - adjustment.page_size() as i64;
    text_of_rows(terminal, first, end)
}

/// The rows from `first` up to `end`.
pub(crate) fn text_of_rows(terminal: &vte::Terminal, first: i64, end: i64) -> String {
    let (text, _) = terminal.text_range_format(
        vte::Format::Text,
        first as _,
        0,
        (end - 1) as _,
        terminal.column_count(),
    );
    text.map(|t| t.to_string()).unwrap_or_default()
}
