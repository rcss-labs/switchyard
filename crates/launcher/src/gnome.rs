//! GNOME's search provider, `org.gnome.Shell.SearchProvider2`. The id of a result is its
//! place.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use switchyard_proto::{LauncherEntry, Place};
use zbus::zvariant::Value;
use zbus::{interface, Connection};

use crate::core::{lines, new_text, Asker};
use crate::idle::Idle;
use crate::krunner::ICON;
use crate::open;

/// GNOME shows so many of each app.
const MOST: usize = 3;
/// The Shell keeps what it was told about an id while the search goes on, so the New agent
/// line reads the same whatever is typed.
const NEW_NAME: &str = "New agent";
const NEW_NOTE: &str = "Opens the form with these words";

/// The entries of the last two answers by id: the Shell may still ask about the one before.
#[derive(Default)]
struct Answers {
    last: HashMap<String, LauncherEntry>,
    before: HashMap<String, LauncherEntry>,
}

pub struct Provider {
    asker: Arc<Asker>,
    idle: Arc<Idle>,
    /// For `GetResultMetas`.
    answers: Mutex<Answers>,
}

impl Provider {
    pub fn new(asker: Arc<Asker>, idle: Arc<Idle>) -> Self {
        Self {
            asker,
            idle,
            answers: Mutex::default(),
        }
    }

    fn answers(&self) -> MutexGuard<'_, Answers> {
        self.answers.lock().unwrap_or_else(|e| e.into_inner())
    }

    async fn results(&self, terms: &[String]) -> Vec<String> {
        let words = terms.join(" ");
        let answer = self.asker.query(&words, MOST as u32).await;
        let mut ids = Vec::new();
        let mut found = HashMap::new();
        for mut entry in lines(answer, &words).into_iter().take(MOST) {
            let place = Place::of(&entry);
            if place == Place::New {
                entry.title = NEW_NAME.into();
                entry.note = new_text(&words)
                    .map(|_| NEW_NOTE.into())
                    .unwrap_or_default();
            }
            let id = place.to_string();
            found.entry(id).or_insert_with_key(|id| {
                ids.push(id.clone());
                entry
            });
        }
        let mut answers = self.answers();
        answers.before = std::mem::replace(&mut answers.last, found);
        ids
    }
}

#[interface(name = "org.gnome.Shell.SearchProvider2")]
impl Provider {
    #[zbus(out_args("results"))]
    async fn get_initial_result_set(&self, terms: Vec<String>) -> Vec<String> {
        let _busy = self.idle.call();
        self.results(&terms).await
    }

    #[zbus(out_args("results"))]
    async fn get_subsearch_result_set(
        &self,
        _previous_results: Vec<String>,
        terms: Vec<String>,
    ) -> Vec<String> {
        let _busy = self.idle.call();
        self.results(&terms).await
    }

    #[zbus(out_args("metas"))]
    fn get_result_metas(
        &self,
        identifiers: Vec<String>,
    ) -> Vec<HashMap<&'static str, Value<'static>>> {
        let _busy = self.idle.call();
        let answers = self.answers();
        // one for every id asked: GNOME throws when the count differs
        identifiers
            .into_iter()
            .map(|id| {
                let entry = answers.last.get(&id).or_else(|| answers.before.get(&id));
                let (name, note) = entry.map_or(("Switchyard", ""), |e| (&e.title, &e.note));
                HashMap::from([
                    ("name", Value::from(name.to_string())),
                    ("description", Value::from(note.to_string())),
                    ("gicon", Value::from(ICON)),
                    ("id", Value::from(id)),
                ])
            })
            .collect()
    }

    fn activate_result(
        &self,
        identifier: &str,
        terms: Vec<String>,
        _timestamp: u32,
        #[zbus(connection)] connection: &Connection,
    ) {
        let _busy = self.idle.call();
        if let Some(place) = Place::parse(identifier) {
            let text = new_text(&terms.join(" "));
            let launch = open::command(&place, text.as_deref(), None);
            open::start(launch, connection, &self.idle);
        }
    }

    fn launch_search(
        &self,
        _terms: Vec<String>,
        _timestamp: u32,
        #[zbus(connection)] connection: &Connection,
    ) {
        let _busy = self.idle.call();
        let launch = open::command(&Place::Show, None, None);
        open::start(launch, connection, &self.idle);
    }
}
