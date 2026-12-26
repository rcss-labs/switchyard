//! Answering from the notification: what a notification about one question says and offers.

use crate::agent_kinds::{self, Answers};
use crate::questions::{AgentAsk, AskKind, INCOMPLETE_YES, OPEN_FOR_YES};
use switchyard_proto::{Answer, Session};

pub const ALREADY_ANSWERED: &str = "That question is already answered.";

/// Why a Yes from the jump field may not be sent now, as the sentence to show; None when it may.
pub fn jump_yes_refusal(session: Option<&Session>, key: &str) -> Option<&'static str> {
    match session.and_then(AgentAsk::of).filter(|ask| ask.key == key) {
        None => Some(ALREADY_ANSWERED),
        Some(ask) if !ask.yes_from_jump() => Some(OPEN_FOR_YES),
        Some(_) => None,
    }
}

/// What a notification about one question shows.
#[derive(Debug, Clone, PartialEq)]
pub struct AskNotice {
    /// The `AgentAsk::key` of the question: an answer goes to it and to no other.
    pub key: String,
    pub title: String,
    pub body: String,
    /// At most three buttons, counting "Open".
    pub choices: Vec<(String, Answer)>,
    /// An "Open" button, where the buttons cannot say everything.
    pub open: bool,
    /// Until the question ends; anything else goes after a few seconds.
    pub stays: bool,
}

impl AskNotice {
    /// `can_type`: the agent's terminal runs in this app. Without it, only what Claude's waiting
    /// hook takes is offered.
    pub fn of(session: &Session, ask: &AgentAsk, name: &str, can_type: bool) -> AskNotice {
        let what = match ask.kind {
            AskKind::Permission => ask.detail.clone().or_else(|| ask.text.clone()),
            AskKind::Choice => Some(
                ask.questions
                    .iter()
                    .map(|q| q.question.as_str())
                    .collect::<Vec<_>>()
                    .join("\n"),
            )
            .filter(|w| !w.is_empty()),
            AskKind::Plan | AskKind::Message | AskKind::Finished => ask.text.clone(),
            AskKind::Terminal => None,
        };
        // A choice and a message say what they ask themselves.
        let body = match (ask.kind, what) {
            (AskKind::Choice | AskKind::Message, what) => what.unwrap_or_else(|| ask.title.clone()),
            (_, Some(what)) => format!("{}: {what}", ask.title),
            (_, None) => ask.title.clone(),
        };
        let body = if ask.incomplete {
            format!("{body}\n{INCOMPLETE_YES}")
        } else if ask.kind == AskKind::Permission && !ask.brief {
            format!("{body}\n{OPEN_FOR_YES}")
        } else {
            body
        };
        // What needs no typing: a waiting hook takes these, a server only a permission.
        let answers = agent_kinds::answers(agent_kinds::kind_of(session));
        let hook_takes = match answers {
            Answers::Hook => matches!(
                ask.kind,
                AskKind::Permission | AskKind::Plan | AskKind::Choice
            ),
            Answers::Api => ask.kind == AskKind::Permission,
            Answers::Keys | Answers::Unknown => false,
        };
        // A way of answering this app does not know offers nothing, not even where it could type.
        let answerable = answers != Answers::Unknown && (can_type || hook_takes);
        let yes_no = || {
            vec![
                ("Yes".to_string(), Answer::Yes { mode: None }),
                ("No".to_string(), Answer::No {}),
            ]
        };
        let (mut choices, mut open) = (vec![], false);
        match ask.kind {
            // Its Yes is given in the terminal or in Switchyard: only No, and the place to open.
            AskKind::Permission if ask.incomplete || !ask.brief => {
                if answerable {
                    choices = vec![("No".to_string(), Answer::No {})];
                }
                open = true;
            }
            AskKind::Permission | AskKind::Plan if answerable => choices = yes_no(),
            AskKind::Message if answerable && ask.yes_no => choices = yes_no(),
            AskKind::Choice if answerable => match ask.questions.as_slice() {
                [question] if !question.multi => {
                    let count = question.options.len();
                    let offered = if count <= 3 { count } else { 2 };
                    choices = question
                        .options
                        .iter()
                        .take(offered)
                        .map(|o| {
                            let chosen = [(question.question.clone(), o.label.clone())].into();
                            (o.label.clone(), Answer::Choices(chosen))
                        })
                        .collect();
                    open = offered < count;
                }
                _ => open = true,
            },
            AskKind::Finished => {}
            _ => open = true,
        }
        AskNotice {
            key: ask.key.clone(),
            title: name.to_string(),
            body,
            choices,
            open,
            stays: ask.kind != AskKind::Finished,
        }
    }
}

#[cfg(test)]
mod tests;
