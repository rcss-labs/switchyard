//! The Questions page (docs/superpowers/specs/2026-12-23-answer-and-find-design.md, section 1). It
//! shows the dropdown's content and answers by the dropdown's path; here are only its order and its
//! keys, the same as the Mac app's.

use super::{AgentAsk, AnswerControls, AskKind, Phase, Questions};
use crate::state::AppState;
use chrono::{DateTime, Utc};
use std::collections::HashMap;
use std::time::{Duration, Instant};
use switchyard_proto::Answer;

/// A question that came up by itself takes a key only this long after it was drawn.
const SETTLE: Duration = Duration::from_millis(500);
/// After a key in a text field the rest of a sentence must not answer a question.
const TYPING_PAUSE: Duration = Duration::from_secs(2);

/// One line of the page.
#[derive(Debug, Clone, PartialEq)]
pub struct OpenQuestion {
    pub session_id: String,
    pub ask: AgentAsk,
    /// When it was asked, or when the agent last said anything.
    pub since: DateTime<Utc>,
}

impl OpenQuestion {
    /// Another question of the same agent is another line.
    pub fn id(&self) -> String {
        format!("{}/{}", self.session_id, self.ask.key)
    }
}

fn waiting(state: &AppState, finished: bool) -> Vec<OpenQuestion> {
    let mut list: Vec<OpenQuestion> = state
        .agents
        .values()
        .filter(|s| super::finished_turn(s) == finished)
        .filter_map(|s| {
            Some(OpenQuestion {
                session_id: s.id.clone(),
                ask: AgentAsk::listed(s)?,
                since: s
                    .question
                    .as_ref()
                    .map(|q| q.asked_at)
                    .or(s.last_event_at)
                    .unwrap_or(s.created_at),
            })
        })
        .collect();
    list.sort_by_key(|q| q.since);
    list
}

/// Every question that is open, the oldest first.
pub fn open_questions(state: &AppState) -> Vec<OpenQuestion> {
    waiting(state, false)
}

/// Turns that ended with nothing asked, the oldest first.
pub fn finished_turns(state: &AppState) -> Vec<OpenQuestion> {
    waiting(state, true)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Yes,
    No,
    Digit(usize),
    Skip,
    /// Return: sends what was picked, else opens the next line.
    Enter,
}

/// What a key did.
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    Nothing,
    /// The order or the open line changed, or something was picked.
    Changed,
    /// To be sent by the dropdown's path, for the question `key` of this agent.
    Answer {
        session_id: String,
        key: String,
        answer: Answer,
    },
}

#[derive(Debug, Default)]
pub struct Screen {
    /// The skipped lines, which go to the end in the order in which they were skipped.
    skipped: Vec<String>,
    chosen: Option<String>,
    owner_chose: Option<String>,
    drawn: HashMap<String, Instant>,
    typed_at: Option<Instant>,
}

impl Screen {
    /// The open questions in the order of the page: the oldest first, the skipped ones at the end.
    pub fn lines(&self, state: &AppState) -> Vec<OpenQuestion> {
        let mut lines = open_questions(state);
        lines.sort_by_key(|q| {
            let skipped = self.skipped.iter().position(|id| *id == q.id());
            skipped.map_or(0, |at| at + 1)
        });
        lines
    }

    /// The one that is open.
    pub fn active(&self, state: &AppState) -> Option<OpenQuestion> {
        let lines = self.lines(state);
        lines
            .iter()
            .find(|q| Some(q.id()) == self.chosen)
            .or(lines.first())
            .cloned()
    }

    /// The owner came to the page: its first question is the one asked for, and none is drawn yet.
    pub fn enter(&mut self, state: &AppState) {
        self.drawn.clear();
        self.owner_chose = self.active(state).map(|q| q.id());
    }

    pub fn show(&mut self, id: &str) {
        self.chosen = Some(id.to_string());
        self.owner_chose = Some(id.to_string());
    }

    /// Goes to the end of the list; nothing is sent.
    pub fn skip(&mut self, state: &AppState) {
        let Some(active) = self.active(state) else {
            return;
        };
        let id = active.id();
        self.skipped.retain(|other| *other != id);
        self.skipped.push(id);
        self.chosen = None;
        self.owner_chose = self.lines(state).first().map(OpenQuestion::id);
    }

    /// The open question is on screen: its keys work from now.
    pub fn drawn(&mut self, id: &str, at: Instant) {
        self.drawn.insert(id.to_string(), at);
    }

    pub fn typed(&mut self, at: Instant) {
        self.typed_at = Some(at);
    }

    /// A key that went to no field. While the owner was typing a moment ago it belongs to those
    /// words: it starts the pause again and is used for nothing. True then.
    pub fn stray(&mut self, at: Instant) -> bool {
        let typing = self.typing(at);
        if typing {
            self.typed_at = Some(at);
        }
        typing
    }

    fn typing(&self, at: Instant) -> bool {
        self.typed_at.is_some_and(|typed| at < typed + TYPING_PAUSE)
    }

    /// Whether a press that began then may answer: never one that began before the question was
    /// drawn. A question that came up by itself also waits half a second, as in the dropdown.
    pub fn takes_answer(&self, id: &str, began: Instant) -> bool {
        match self.drawn.get(id) {
            Some(&drawn) if self.owner_chose.as_deref() == Some(id) => began >= drawn,
            Some(&drawn) => began >= drawn + SETTLE,
            None => false,
        }
    }

    /// A key, on the open question. `began` is when it went down; a held key must not be given.
    pub fn press(
        &mut self,
        key: Key,
        began: Instant,
        state: &AppState,
        questions: &mut Questions,
        can_type: impl Fn(&str) -> bool,
    ) -> Effect {
        let Some(active) = self.active(state) else {
            return Effect::Nothing;
        };
        if key == Key::Skip {
            self.skip(state);
            return Effect::Changed;
        }
        let (id, ask) = (active.session_id.clone(), &active.ask);
        let Some(session) = state.agents.get(&id) else {
            return Effect::Nothing;
        };
        let phase = questions.phase(&id, &ask.key);
        let mut draft = questions.draft(&id, &ask.key);
        let busy = questions.is_busy(&id) || phase == Phase::Sent;
        let controls = AnswerControls::of(
            ask,
            crate::agent_kinds::kind_of(session),
            can_type(&id),
            matches!(phase, Phase::TerminalOnly(_)),
            busy,
            &draft,
        );
        let takes = self.takes_answer(&active.id(), began) && !self.typing(began);
        // Only what a button of the dropdown would send now.
        let usable = |answer: Answer| {
            controls
                .buttons
                .iter()
                .any(|b| b.enabled && b.answer == answer)
                .then_some(answer)
        };
        let answer = match key {
            Key::Yes => usable(Answer::Yes { mode: None }),
            Key::No => usable(Answer::No {}),
            Key::Digit(digit) => {
                if ask.kind != AskKind::Choice || !takes || !controls.choices_enabled {
                    return Effect::Nothing;
                }
                // The first question without a pick.
                let index = (0..ask.questions.len())
                    .find(|i| draft.picked.get(i).is_none_or(Vec::is_empty))
                    .unwrap_or(0);
                let picked = ask.questions.get(index).and_then(|question| {
                    let option = question.options.get(digit.checked_sub(1)?)?;
                    Some((question, option.label.clone()))
                });
                let Some((question, label)) = picked else {
                    return Effect::Nothing;
                };
                if controls.sends_on_pick {
                    Some(Answer::Choices([(question.question.clone(), label)].into()))
                } else {
                    draft.pick(&label, index, question.multi);
                    questions.set_draft(&id, &ask.key, draft);
                    return Effect::Changed;
                }
            }
            Key::Enter => {
                let send = controls
                    .send
                    .as_ref()
                    .filter(|s| ask.kind == AskKind::Choice && s.enabled);
                match send {
                    Some(send) => Some(send.answer.clone()),
                    None => {
                        let lines = self.lines(state);
                        let at = lines.iter().position(|q| q.id() == active.id());
                        let Some(at) = at.filter(|_| lines.len() > 1) else {
                            return Effect::Nothing;
                        };
                        self.show(&lines[(at + 1) % lines.len()].id());
                        return Effect::Changed;
                    }
                }
            }
            Key::Skip => None,
        };
        match answer {
            Some(answer) if takes && !questions.is_busy(&id) => Effect::Answer {
                session_id: id,
                key: ask.key.clone(),
                answer,
            },
            _ => Effect::Nothing,
        }
    }
}

#[cfg(test)]
mod tests;
