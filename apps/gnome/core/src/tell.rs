//! Words the owner writes, or approves, for an agent that is working (`sessions.tell`): kept by the
//! place they are typed at until they are sent. The key of a place ends with the agent that gets
//! them, so that words never reach another one. No GTK.

use std::collections::{BTreeMap, HashMap, HashSet};

pub const NOT_OPEN: &str = "This agent's terminal is not open in this app. Nothing was sent.";

/// The agent that gets the words of a place.
pub fn receiver(key: &str) -> Option<&str> {
    key.rsplit_once(':').map(|(_, id)| id)
}

/// The place in the circles bar of an agent.
pub fn circles_key(session: &str) -> String {
    format!("circles:{session}")
}

#[derive(Debug, Default)]
pub struct Tells {
    drafts: BTreeMap<String, String>,
    sent: HashSet<String>,
    problems: HashMap<String, String>,
    busy: HashSet<String>,
    open: HashSet<String>,
}

impl Tells {
    /// What the field shows.
    pub fn text(&self, key: &str, prefill: &str) -> String {
        match self.drafts.get(key) {
            Some(draft) => draft.clone(),
            None if self.sent.contains(key) => String::new(),
            None => prefill.to_string(),
        }
    }

    pub fn set(&mut self, key: &str, text: &str, prefill: &str) {
        // An emptied field over a prefill stays empty.
        if text == self.text(key, prefill) {
            return;
        }
        self.problems.remove(key);
        if text == prefill || (text.is_empty() && prefill.is_empty()) {
            self.drafts.remove(key);
        } else {
            self.drafts.insert(key.into(), text.into());
        }
    }

    /// Words of the owner that have not gone.
    pub fn draft(&self, key: &str) -> Option<&str> {
        self.drafts
            .get(key)
            .map(String::as_str)
            .filter(|text| !text.trim().is_empty())
    }

    /// The places that hold unsent words.
    pub fn drafts(&self) -> impl Iterator<Item = &str> {
        self.drafts.keys().map(String::as_str)
    }

    pub fn has_typed(&self) -> bool {
        self.drafts.values().any(|text| !text.trim().is_empty())
    }

    /// False while the words of this place are on their way.
    pub fn begin(&mut self, key: &str) -> bool {
        self.problems.remove(key);
        self.busy.insert(key.into())
    }

    pub fn went(&mut self, key: &str, words: &str) {
        self.busy.remove(key);
        self.problems.remove(key);
        self.open.remove(key);
        self.sent.insert(key.into());
        // What was typed on while they went is kept.
        if self.drafts.get(key).is_some_and(|d| d == words) {
            self.drafts.remove(key);
        }
    }

    pub fn failed(&mut self, key: &str, problem: String) {
        self.busy.remove(key);
        self.problems.insert(key.into(), problem);
    }

    pub fn sending(&self, key: &str) -> bool {
        self.busy.contains(key)
    }

    /// The words went, and nothing new was typed since.
    pub fn was_sent(&self, key: &str) -> bool {
        self.sent.contains(key) && !self.drafts.contains_key(key)
    }

    pub fn problem(&self, key: &str) -> Option<&str> {
        self.problems.get(key).map(String::as_str)
    }

    /// The place is gone: what belongs to it goes too.
    /// The owner asked for the field of this place.
    pub fn open(&mut self, key: &str) {
        self.open.insert(key.into());
        // An empty field again, also where words went before.
        self.sent.remove(key);
    }

    pub fn is_open(&self, key: &str) -> bool {
        self.open.contains(key)
    }

    pub fn forget(&mut self, gone: impl Fn(&str) -> bool) {
        self.drafts.retain(|key, _| !gone(key));
        self.sent.retain(|key| !gone(key));
        self.problems.retain(|key, _| !gone(key));
        self.busy.retain(|key| !gone(key));
        self.open.retain(|key| !gone(key));
    }
}

#[cfg(test)]
mod place_tests {
    use super::*;

    #[test]
    fn a_place_names_its_agent_and_is_open_until_its_words_went() {
        assert_eq!(receiver(&circles_key("ag-a")), Some("ag-a"));
        assert_eq!(receiver("collision:c:1:ag-b"), Some("ag-b"));
        let mut tells = Tells::default();
        assert!(!tells.is_open("circles:a"));
        tells.open("circles:a");
        assert!(tells.is_open("circles:a"));
        tells.set("circles:a", "x", "");
        tells.begin("circles:a");
        tells.went("circles:a", "x");
        assert!(!tells.is_open("circles:a"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_stay_until_they_went_and_go_once() {
        let mut tells = Tells::default();
        assert_eq!(tells.text("c:a", "start"), "start");
        assert!(!tells.has_typed(), "a prefill is not the owner's");
        tells.set("c:a", "try the other port", "start");
        assert_eq!(tells.draft("c:a"), Some("try the other port"));
        assert!(tells.has_typed());
        assert!(tells.begin("c:a") && !tells.begin("c:a"));
        tells.failed("c:a", "no".into());
        assert_eq!(
            (tells.problem("c:a"), tells.sending("c:a")),
            (Some("no"), false)
        );
        assert!(tells.begin("c:a"));
        tells.went("c:a", "try the other port");
        assert!(tells.was_sent("c:a") && !tells.has_typed());
        assert_eq!(
            tells.text("c:a", "start"),
            "",
            "sent words do not come back"
        );
        tells.set("c:a", "  \n", "");
        assert!(!tells.has_typed());
    }

    #[test]
    fn words_typed_while_the_others_went_are_kept() {
        let mut tells = Tells::default();
        tells.set("k", "one", "");
        tells.begin("k");
        tells.set("k", "one two", "");
        tells.went("k", "one");
        assert_eq!(tells.draft("k"), Some("one two"));
        tells.forget(|key| key == "k");
        assert!(!tells.has_typed());
    }
}
