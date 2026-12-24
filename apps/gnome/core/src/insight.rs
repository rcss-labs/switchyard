//! What is held of the six instruments on agents (docs/api.md, "Instruments on agents"). Each part
//! is read only while something shows it.

use crate::copies::visible;
use crate::files_seen::FilesKey;
use crate::RpcError;
use std::collections::{BTreeMap, BTreeSet};
use switchyard_proto::*;

/// One answer of Core about `K`, read while it is shown.
#[derive(Debug, Clone, PartialEq)]
pub struct Watched<K, T> {
    shown: Option<K>,
    /// What `value` belongs to: it stays when the page goes, until another is asked for.
    of: Option<K>,
    pub value: Option<T>,
    pub error: Option<String>,
    asked: u64,
    taken: u64,
}

impl<K, T> Default for Watched<K, T> {
    fn default() -> Self {
        Watched {
            shown: None,
            of: None,
            value: None,
            error: None,
            asked: 0,
            taken: 0,
        }
    }
}

impl<K: Clone + PartialEq, T> Watched<K, T> {
    /// What is on screen now. True when it has to be read: it came, or another came.
    pub fn show(&mut self, key: Option<K>) -> bool {
        let came = key.is_some() && key != self.shown;
        if let Some(key) = &key {
            if self.of.as_ref() != Some(key) {
                self.of = Some(key.clone());
                self.value = None;
                self.error = None;
                // What is on its way was asked about something else.
                self.taken = self.asked;
            }
        }
        self.shown = key;
        came
    }

    pub fn shown(&self) -> Option<&K> {
        self.shown.as_ref()
    }

    pub fn of(&self) -> Option<&K> {
        self.of.as_ref()
    }

    /// The call to make, when something is shown: its key and number.
    pub fn begin(&mut self) -> Option<(K, u64)> {
        let key = self.shown.clone()?;
        self.asked += 1;
        Some((key, self.asked))
    }

    /// The answer of call `number`; an older one than what is held is left out.
    pub fn take(&mut self, number: u64, key: &K, result: Result<T, RpcError>) {
        if number <= self.taken || self.of.as_ref() != Some(key) {
            return;
        }
        match result {
            Ok(value) => {
                self.taken = number;
                self.value = Some(value);
                self.error = None;
            }
            // It is read again after the reconnect.
            Err(RpcError::Disconnected) => {}
            Err(error) => {
                self.taken = number;
                self.error = Some(visible(&error.user_message()));
            }
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Insight {
    pub branches: Watched<(), Branches>,
    pub running: Watched<(), Running>,
    pub files: Watched<FilesKey, SeenFiles>,
    pub toolbox: Watched<String, Toolbox>,
    pub account: Watched<String, Account>,
    pub bundles: Watched<String, Vec<Bundle>>,
    /// The window is minimised or hidden: nothing is read until it is back.
    pub away: bool,
    /// The fetches that were asked for and not answered.
    fetching: BTreeSet<(String, Option<String>)>,
    /// The agent for which AWS is being asked.
    asking_aws: Option<String>,
    /// Why "Stop" did not do it, by row.
    stop_notes: BTreeMap<String, String>,
    /// Why a fetch did not start, by repository and host.
    pub fetch_problems: BTreeMap<(String, Option<String>), String>,
    /// Why a bundle was not taken, by agent.
    bundle_problems: BTreeMap<String, String>,
    /// Bundles this app added to running agents, which are told when they are ready.
    to_tell: BTreeSet<(String, String)>,
    /// Those that could not be typed: the card offers them, a quit names them.
    held_back: BTreeSet<(String, String)>,
    /// What `bundle_changed` last said of each: it may be ahead of the answer of `bundles.add`.
    heard: BTreeMap<(String, String), Bundle>,
}

impl Insight {
    /// False when this one is on its way already.
    pub fn begin_fetch(&mut self, key: &(String, Option<String>)) -> bool {
        self.fetching.insert(key.clone())
    }

    pub fn end_fetch(&mut self, key: &(String, Option<String>)) {
        self.fetching.remove(key);
    }

    pub fn is_fetching(&self, key: &(String, Option<String>)) -> bool {
        self.fetching.contains(key)
    }

    pub fn asking_aws(&self) -> Option<&str> {
        self.asking_aws.as_deref()
    }

    pub fn set_asking_aws(&mut self, id: Option<String>) {
        self.asking_aws = id;
    }

    /// The bundles not told yet: the agent, and the bundle's name.
    pub fn untold(&self) -> Vec<(String, String)> {
        self.to_tell
            .union(&self.held_back)
            .filter_map(|key| Some((key.0.clone(), self.heard.get(key)?.name.clone())))
            .collect()
    }

    pub fn stop_note(&self, id: &str) -> Option<&str> {
        self.stop_notes.get(id).map(String::as_str)
    }

    pub fn set_stop_note(&mut self, id: &str, note: Option<String>) {
        match note {
            Some(note) => self.stop_notes.insert(id.into(), note),
            None => self.stop_notes.remove(id),
        };
    }

    pub fn bundle_problem(&self, session: &str) -> Option<&str> {
        self.bundle_problems.get(session).map(String::as_str)
    }

    pub fn set_bundle_problem(&mut self, session: &str, problem: Option<String>) {
        match problem {
            Some(problem) => self.bundle_problems.insert(session.into(), problem),
            None => self.bundle_problems.remove(session),
        };
    }

    /// `bundle_changed`, heard also of bundles nothing shows.
    pub fn bundle_event(&mut self, session: &str, bundle: Bundle) {
        let key = (session.to_string(), bundle.id.clone());
        self.heard.insert(key, bundle.clone());
        self.bundle_changed(session, bundle);
    }

    /// The bundle of an answer, or what was heard of it since.
    pub fn newest(&mut self, session: &str, answer: Bundle) -> Bundle {
        let key = (session.to_string(), answer.id.clone());
        self.heard.entry(key).or_insert(answer).clone()
    }

    /// The agent whose bundles are shown; a problem line of the one before goes.
    pub fn show_bundles(&mut self, id: Option<String>) -> bool {
        if let Some(before) = self.bundles.of().cloned() {
            if id.as_ref().is_some_and(|id| *id != before) {
                self.bundle_problems.remove(&before);
            }
        }
        self.bundles.show(id)
    }

    /// A list that was read: what a failed "Stop" said has had its time.
    pub fn running_read(&mut self, number: u64, result: Result<Running, RpcError>) {
        if let Ok(list) = &result {
            self.stop_notes
                .retain(|id, _| list.rows.iter().any(|row| row.id == *id));
        }
        self.running.take(number, &(), result);
    }

    pub fn branches_read(&mut self, number: u64, result: Result<Branches, RpcError>) {
        if let Ok(list) = &result {
            self.fetch_problems.retain(|key, _| {
                let repos = list.repos.iter();
                repos
                    .into_iter()
                    .any(|r| r.repo == key.0 && r.host == key.1)
            });
        }
        self.branches.take(number, &(), result);
    }

    /// A bundle this app added to a running agent: it is told once it is ready.
    pub fn tell_later(&mut self, session: &str, id: &str) {
        self.to_tell.insert((session.into(), id.into()));
    }

    /// The agent was told, or the owner asked to have it told.
    pub fn told(&mut self, session: &str, id: &str) {
        let key = (session.to_string(), id.to_string());
        self.to_tell.remove(&key);
        self.held_back.remove(&key);
    }

    /// Telling was refused: the owner's line, or no terminal.
    pub fn hold_back(&mut self, session: &str, id: &str) {
        self.to_tell.remove(&(session.to_string(), id.to_string()));
        self.held_back.insert((session.into(), id.into()));
    }

    /// The agents that have a bundle to be told of.
    pub fn to_tell_of(&self) -> BTreeSet<String> {
        self.to_tell.iter().map(|key| key.0.clone()).collect()
    }

    /// The bundles of this agent to tell it of now, each once. While a question is on its screen
    /// (`blocked`) they wait.
    pub fn take_ready(&mut self, session: &str, blocked: bool) -> Vec<String> {
        let mut ready = vec![];
        let heard = &self.heard;
        self.to_tell.retain(|key| {
            if key.0 != session {
                return true;
            }
            match heard.get(key).map(|bundle| bundle.state) {
                Some(BundleState::Ready | BundleState::GivenAsIs) if !blocked => {
                    ready.push(key.1.clone());
                    false
                }
                Some(BundleState::Failed | BundleState::Cancelled) => false,
                _ => true,
            }
        });
        ready
    }

    /// The list shown gets it: from an event, or from the answer of `bundles.add`.
    pub fn bundle_changed(&mut self, session: &str, bundle: Bundle) {
        if self.bundles.of().map(String::as_str) != Some(session) {
            return;
        }
        let list = self.bundles.value.get_or_insert_with(Vec::new);
        match list.iter_mut().find(|b| b.id == bundle.id) {
            Some(slot) => *slot = bundle,
            None => list.push(bundle),
        }
    }
}
