//! What the owner is changing on inbox items (docs/api.md, "Changing an item"): what is typed, what
//! is on its way, and what went wrong. Kept by item, so that another item chosen, a failure or a
//! refresh never takes typed text away. No GTK and no I/O.

use crate::error::RpcError;
use std::collections::{BTreeMap, BTreeSet};
use switchyard_proto::{ActionInput, ItemAction, Person};

#[derive(Debug, Default)]
pub struct ItemActions {
    texts: BTreeMap<String, String>,
    /// The action being sent, by item. One at a time: a click sends once.
    sending: BTreeMap<String, String>,
    drafting: BTreeSet<String>,
    problems: BTreeMap<String, String>,
    /// The titles of the items written on: one may have left the list when it is asked about.
    titles: BTreeMap<String, String>,
}

/// One `inbox.act` to make.
#[derive(Debug, Clone, PartialEq)]
pub struct Outgoing {
    pub item: String,
    pub action: String,
    pub value: Option<String>,
    /// The text of the field when it was sent; it is cleared only if it is still that.
    typed: Option<String>,
}

impl ItemActions {
    pub fn text(&self, item: &str) -> &str {
        self.texts.get(item).map_or("", String::as_str)
    }

    pub fn set_text(&mut self, item: &str, text: &str) {
        if text.is_empty() {
            self.texts.remove(item);
        } else {
            self.texts.insert(item.into(), text.into());
        }
    }

    pub fn sending(&self, item: &str) -> Option<&str> {
        self.sending.get(item).map(String::as_str)
    }

    pub fn is_drafting(&self, item: &str) -> bool {
        self.drafting.contains(item)
    }

    pub fn problem(&self, item: &str) -> Option<&str> {
        self.problems.get(item).map(String::as_str)
    }

    pub fn dismiss_problem(&mut self, item: &str) {
        self.problems.remove(item);
    }

    pub fn name_item(&mut self, item: &str, title: &str) {
        self.titles.insert(item.into(), title.into());
    }

    /// The titles of the items with words that are not sent.
    pub fn unsent(&self) -> Vec<&str> {
        self.texts
            .iter()
            .filter(|(_, text)| !text.trim().is_empty())
            .map(|(id, _)| self.titles.get(id).map_or(id.as_str(), String::as_str))
            .collect()
    }

    pub fn has_typed_text(&self) -> bool {
        !self.unsent().is_empty()
    }

    pub fn can_send(&self, item: &str, action: &ItemAction) -> bool {
        action.blocked.is_none()
            && self.can_draft(item)
            && (action.input != ActionInput::Text || !self.text(item).trim().is_empty())
    }

    pub fn can_draft(&self, item: &str) -> bool {
        !self.sending.contains_key(item) && !self.drafting.contains(item)
    }

    /// `chosen` is the value of a choice or a person; the text actions take what is typed.
    pub fn begin_send(
        &mut self,
        item: &str,
        action: &ItemAction,
        chosen: Option<&str>,
    ) -> Option<Outgoing> {
        if !self.can_send(item, action) {
            return None;
        }
        let takes_text = matches!(action.input, ActionInput::Text | ActionInput::OptionalText);
        let typed = takes_text.then(|| self.text(item).to_string());
        let value = match &typed {
            Some(text) => Some(text.clone()).filter(|t| !t.trim().is_empty()),
            None => chosen.map(str::to_string),
        };
        self.problems.remove(item);
        self.sending.insert(item.into(), action.id.clone());
        Some(Outgoing {
            item: item.into(),
            action: action.id.clone(),
            value,
            typed,
        })
    }

    pub fn sent(&mut self, sent: &Outgoing, result: Result<(), &RpcError>) {
        self.sending.remove(&sent.item);
        match result {
            // What was typed while it was on its way stays.
            Ok(()) if sent.typed.as_deref() == Some(self.text(&sent.item)) => {
                self.texts.remove(&sent.item);
            }
            Ok(()) => {}
            Err(error) => {
                let words = match error {
                    RpcError::Disconnected | RpcError::TimedOut => {
                        "Not sure whether it was done. Look at the item before you try again."
                            .into()
                    }
                    other => other.to_string(),
                };
                self.problems.insert(sent.item.clone(), words);
            }
        }
    }

    pub fn begin_draft(&mut self, item: &str) -> bool {
        if !self.can_draft(item) {
            return false;
        }
        self.problems.remove(item);
        self.drafting.insert(item.into())
    }

    /// The draft goes into the field of the item it was asked for, after what is there.
    pub fn drafted(&mut self, item: &str, result: Result<&str, &RpcError>) {
        self.drafting.remove(item);
        match result {
            Ok(draft) => {
                let before = self.text(item);
                let text = match before.trim().is_empty() {
                    true => draft.to_string(),
                    false => format!("{before}\n\n{draft}"),
                };
                self.set_text(item, &text);
            }
            Err(error) => {
                let words = match error {
                    RpcError::Disconnected | RpcError::TimedOut => {
                        "No draft came: the connection to Switchyard Core was lost.".into()
                    }
                    other => format!("No draft. {other}"),
                };
                self.problems.insert(item.into(), words);
            }
        }
    }

    pub fn people_failed(&mut self, item: &str, error: &RpcError) {
        let words = match error {
            RpcError::Disconnected | RpcError::TimedOut => {
                "The search for people got no answer. Try again.".into()
            }
            other => format!("The search for people failed. {other}"),
        };
        self.problems.insert(item.into(), words);
    }
}

/// The search of a person picker: only the people found for what is typed now are shown.
#[derive(Debug, Default)]
pub struct PeopleSearch {
    query: String,
    found: Vec<Person>,
    found_for: String,
}

impl PeopleSearch {
    pub fn set_query(&mut self, query: &str) {
        self.query = query.to_string();
    }

    /// What to ask Core about now.
    pub fn asks(&self) -> Option<String> {
        Some(self.query.trim().to_string()).filter(|q| !q.is_empty())
    }

    pub fn answered(&mut self, asked: &str, people: Vec<Person>) {
        // An answer that comes after the text changed is left out.
        if asked == self.query.trim() {
            self.found = people;
            self.found_for = asked.to_string();
        }
    }

    pub fn shown(&self) -> &[Person] {
        match self.found_for == self.query.trim() {
            true => &self.found,
            false => &[],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use switchyard_proto::error_code;

    fn action(id: &str, input: ActionInput) -> ItemAction {
        ItemAction {
            id: id.into(),
            input,
            ..Default::default()
        }
    }

    fn comment() -> ItemAction {
        action("comment", ActionInput::Text)
    }

    #[test]
    fn a_click_sends_once_and_a_text_action_needs_words() {
        let mut actions = ItemActions::default();
        assert!(!actions.can_send("a", &comment()));
        actions.set_text("a", "  \n ");
        assert_eq!(actions.begin_send("a", &comment(), None), None);
        actions.set_text("a", "Done.");
        let sent = actions.begin_send("a", &comment(), None).unwrap();
        assert_eq!(sent.value.as_deref(), Some("Done."));
        assert_eq!(actions.begin_send("a", &comment(), None), None);
        assert_eq!(
            actions.begin_send("a", &action("approve", ActionInput::OptionalText), None),
            None
        );
        assert!(!actions.can_draft("a"), "sending excludes drafting");
        // Another item is not held up.
        assert!(actions.can_draft("b"));
    }

    #[test]
    fn a_button_with_an_optional_text_may_be_sent_empty_and_a_blocked_one_never() {
        let mut actions = ItemActions::default();
        let approve = action("approve", ActionInput::OptionalText);
        assert_eq!(actions.begin_send("a", &approve, None).unwrap().value, None);
        let blocked = ItemAction {
            blocked: Some("No write access.".into()),
            ..action("done", ActionInput::None)
        };
        assert!(!actions.can_send("b", &blocked));
        let status = action("status", ActionInput::Choice);
        let sent = actions.begin_send("c", &status, Some("31")).unwrap();
        assert_eq!(sent.value.as_deref(), Some("31"));
    }

    #[test]
    fn typed_text_stays_after_a_failure_and_goes_after_success() {
        let mut actions = ItemActions::default();
        actions.set_text("a", "Looks good.");
        let sent = actions.begin_send("a", &comment(), None).unwrap();
        let refused = RpcError::Rpc {
            code: error_code::CONNECTOR_REFUSED,
            message: "You may not comment here.".into(),
        };
        actions.sent(&sent, Err(&refused));
        assert_eq!(actions.text("a"), "Looks good.");
        assert_eq!(actions.problem("a"), Some("You may not comment here."));
        assert!(actions.has_typed_text());
        let sent = actions.begin_send("a", &comment(), None).unwrap();
        assert_eq!(actions.problem("a"), None);
        actions.sent(&sent, Ok(()));
        assert_eq!(actions.text("a"), "");
        assert!(!actions.has_typed_text());
    }

    #[test]
    fn what_was_typed_while_it_was_on_its_way_stays() {
        let mut actions = ItemActions::default();
        actions.set_text("a", "First");
        let sent = actions.begin_send("a", &comment(), None).unwrap();
        actions.set_text("a", "First and second");
        actions.sent(&sent, Ok(()));
        assert_eq!(actions.text("a"), "First and second");
    }

    #[test]
    fn a_click_without_a_text_leaves_the_field_alone() {
        let mut actions = ItemActions::default();
        actions.set_text("a", "Half a thought");
        let sent = actions
            .begin_send("a", &action("status", ActionInput::Choice), Some("2"))
            .unwrap();
        actions.sent(&sent, Ok(()));
        assert_eq!(actions.text("a"), "Half a thought");
    }

    #[test]
    fn a_draft_goes_into_the_item_it_was_asked_for_and_excludes_sending() {
        let mut actions = ItemActions::default();
        actions.set_text("a", "Already here");
        assert!(actions.begin_draft("a"));
        assert!(!actions.begin_draft("a"));
        assert!(!actions.can_send("a", &comment()));
        actions.set_text("b", "Other item");
        actions.drafted("a", Ok("The draft."));
        assert_eq!(actions.text("a"), "Already here\n\nThe draft.");
        assert_eq!(actions.text("b"), "Other item");
        assert!(actions.can_send("a", &comment()));
    }

    #[test]
    fn each_failure_has_its_own_words() {
        let mut actions = ItemActions::default();
        let lost = RpcError::Disconnected;
        actions.set_text("a", "x");
        let sent = actions.begin_send("a", &comment(), None).unwrap();
        actions.sent(&sent, Err(&lost));
        let act = actions.problem("a").unwrap().to_string();
        actions.begin_draft("a");
        actions.drafted("a", Err(&lost));
        let draft = actions.problem("a").unwrap().to_string();
        actions.people_failed("a", &lost);
        let people = actions.problem("a").unwrap().to_string();
        assert!(act.starts_with("Not sure whether it was done"), "{act}");
        assert!(draft.starts_with("No draft"), "{draft}");
        assert!(people.starts_with("The search for people"), "{people}");
    }

    fn person(name: &str) -> Person {
        Person {
            id: name.into(),
            name: name.into(),
        }
    }

    #[test]
    fn people_of_an_older_search_are_never_shown() {
        let mut search = PeopleSearch::default();
        search.set_query("da");
        let first = search.asks().unwrap();
        search.set_query("dan");
        assert!(search.shown().is_empty());
        let second = search.asks().unwrap();
        search.answered(&second, vec![person("Dana")]);
        search.answered(&first, vec![person("David")]);
        assert_eq!(search.shown(), [person("Dana")]);
        // The text changed: nobody of before can be picked, not even with Return.
        search.set_query("no");
        assert!(search.shown().is_empty());
        search.set_query("  ");
        assert_eq!(search.asks(), None);
    }
}
