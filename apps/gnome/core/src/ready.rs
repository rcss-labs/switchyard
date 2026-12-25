//! "Ready for an agent?" of an inbox item (docs/api.md, "Ticket check"): the card, and what the
//! owner types into its question. Every text is plain text, never markup.

use crate::state::AppState;
use crate::RpcError;
use chrono::{DateTime, Utc};
use std::collections::{BTreeMap, BTreeSet};
use switchyard_proto::*;

/// What the check of this item was asked for: a new one is due when this changes. `None` for an
/// item that has no check.
pub fn stamp(item: &SourceItem) -> Option<String> {
    let digest = item.detail.as_ref().and_then(|d| d.digest.as_ref());
    match item.source {
        SourceKind::Jira | SourceKind::Github => Some(item.updated_at.to_rfc3339()),
        SourceKind::Slack => digest
            .filter(|d| d.state == DigestState::Ready)
            .map(|_| item.updated_at.to_rfc3339()),
        // What an AI may read of a run is Yumdrake's to say, so nothing of it is sent to one.
        SourceKind::Yumdrake => None,
        // Nor anything of an alarm or a cost, before an agent starts.
        SourceKind::Aws => None,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Card {
    pub headline: String,
    pub working: bool,
    pub found: Vec<String>,
    pub missing: Vec<String>,
    /// Whom the question is for.
    pub whom: Option<String>,
    /// The question as it is to be sent; none without something missing.
    pub text: Option<String>,
    /// Why it cannot be sent from here.
    pub blocked: Option<String>,
    pub can_ask: bool,
    pub sending: bool,
    pub asked_at: Option<DateTime<Utc>>,
    /// Of the check.
    pub problem: Option<String>,
    /// Of the last try to send.
    pub error: Option<String>,
}

/// What the owner did with the cards, by item.
#[derive(Debug, Default)]
pub struct Asks {
    texts: BTreeMap<String, String>,
    /// What "Ask in the ticket" sent: the card says that, not what Core proposed.
    sent: BTreeMap<String, String>,
    titles: BTreeMap<String, String>,
    sending: BTreeSet<String>,
    errors: BTreeMap<String, String>,
    looked: BTreeMap<String, String>,
}

impl Asks {
    /// True once for each state of an item: its check is to be asked for.
    pub fn should_look(&mut self, item: &SourceItem) -> bool {
        let Some(stamp) = stamp(item) else {
            return false;
        };
        self.looked.insert(item.id.clone(), stamp.clone()) != Some(stamp)
    }

    /// After a new connection, or with the setting changed: what is shown is asked about again.
    pub fn look_again(&mut self) {
        self.looked.clear();
    }

    /// `None` while there is nothing to show, and with the setting off.
    pub fn card(&self, check: Option<&TicketCheck>) -> Option<Card> {
        let check = check?;
        let headline = match check.state {
            ReadyState::Off => return None,
            ReadyState::Working => "Checking\u{2026}".to_string(),
            ReadyState::Failed => "Not checked".to_string(),
            ReadyState::Ready => match check.missing.len() {
                0 => "Ready".to_string(),
                1 => "1 thing missing".to_string(),
                n => format!("{n} things missing"),
            },
        };
        let id = &check.item_id;
        let ask = check.ask.clone().unwrap_or_default();
        let sending = self.sending.contains(id);
        let text = check
            .question
            .as_ref()
            .filter(|_| !check.missing.is_empty())
            .map(|question| {
                let sent = check.asked_at.and_then(|_| self.sent.get(id));
                sent.or_else(|| self.texts.get(id))
                    .unwrap_or(question)
                    .clone()
            });
        Some(Card {
            headline,
            working: check.state == ReadyState::Working,
            found: check.found.clone(),
            missing: check.missing.clone(),
            whom: ask.whom,
            can_ask: text.as_ref().is_some_and(|t| !t.trim().is_empty())
                && check.state == ReadyState::Ready
                && check.asked_at.is_none()
                && ask.action.is_some()
                && !sending,
            text,
            blocked: ask.blocked,
            sending,
            asked_at: check.asked_at,
            problem: check.problem.clone(),
            error: self.errors.get(id).cloned(),
        })
    }

    pub fn set_text(&mut self, check: &TicketCheck, text: &str) {
        let id = &check.item_id;
        let shown = self.texts.get(id).or(check.question.as_ref());
        if shown.map(String::as_str) == Some(text) {
            return;
        }
        self.texts.insert(id.clone(), text.to_string());
        self.errors.remove(id);
    }

    /// What "Ask in the ticket" sends; nothing for a second click.
    pub fn begin(&mut self, check: &TicketCheck) -> Option<InboxAct> {
        let card = self.card(Some(check)).filter(|c| c.can_ask)?;
        let id = check.item_id.clone();
        self.sending.insert(id.clone());
        self.errors.remove(&id);
        self.sent.insert(id.clone(), card.text.clone()?);
        Some(InboxAct {
            id,
            action: check.ask.as_ref()?.action.clone()?,
            value: card.text,
            asks: true,
        })
    }

    pub fn sent(&mut self, item: &str, result: Result<(), &RpcError>) {
        self.sending.remove(item);
        match result {
            Ok(()) => {
                self.texts.remove(item);
            }
            Err(error) => {
                let sentence = match error {
                    RpcError::TimedOut | RpcError::Disconnected => {
                        "Not sure whether it was posted. Look at the ticket before you ask again."
                            .to_string()
                    }
                    other => other.to_string(),
                };
                self.errors.insert(item.to_string(), sentence);
            }
        }
    }

    /// A question was changed and can still be sent, or is on its way: its ticket does not leave
    /// the list under the owner's hands, also when Core lists it no more.
    pub fn holds(&self, id: &str, state: &AppState) -> bool {
        // With the card off there is nothing to send it from.
        let offered = state.has(CAPABILITY_TICKET_CHECK)
            && state.settings.as_ref().is_some_and(|s| s.ticket_check);
        offered
            && self.texts.get(id).is_some_and(|text| {
                !text.trim().is_empty()
                    && state.ticket_checks.get(id).is_none_or(|check| {
                        check.asked_at.is_none()
                            && !check.missing.is_empty()
                            && check.ask.as_ref().is_some_and(|a| a.action.is_some())
                            && check.question.as_deref() != Some(text.as_str())
                    })
            })
    }

    pub fn name_item(&mut self, id: &str, title: &str) {
        self.titles.insert(id.into(), title.into());
    }

    /// The titles of the tickets with a question that is not sent: it counts when the app quits.
    pub fn unsent(&self, state: &AppState) -> Vec<&str> {
        self.texts
            .keys()
            .filter(|id| !self.sending.contains(*id) && self.holds(id, state))
            .map(|id| self.titles.get(id).unwrap_or(id).as_str())
            .collect()
    }

    pub fn has_typed_text(&self, state: &AppState) -> bool {
        !self.unsent(state).is_empty()
    }

    /// "Discard my text".
    pub fn discard(&mut self, id: &str) {
        self.texts.remove(id);
        self.errors.remove(id);
    }
}

#[cfg(test)]
mod tests;
