//! GNOME's search provider, `org.gnome.Shell.SearchProvider2`. The id of a result is its
//! place.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use switchyard_proto::{LauncherEntry, Place};
use zbus::interface;
use zbus::zvariant::Value;

use crate::core::{lines, new_text, Asker};
use crate::idle::Idle;
use crate::krunner::ICON;
use crate::open;

/// GNOME shows so many of each app.
const MOST: usize = 3;

pub struct Provider {
    asker: Arc<Asker>,
    idle: Arc<Idle>,
    /// The entries of the last answer by id, for `GetResultMetas`.
    last: Mutex<HashMap<String, LauncherEntry>>,
}

impl Provider {
    pub fn new(asker: Arc<Asker>, idle: Arc<Idle>) -> Self {
        Self {
            asker,
            idle,
            last: Mutex::default(),
        }
    }

    fn last(&self) -> MutexGuard<'_, HashMap<String, LauncherEntry>> {
        self.last.lock().unwrap_or_else(|e| e.into_inner())
    }

    async fn results(&self, terms: &[String]) -> Vec<String> {
        let words = terms.join(" ");
        let answer = self.asker.query(&words, MOST as u32).await;
        let mut ids = Vec::new();
        let mut found = HashMap::new();
        for entry in lines(answer, &words).into_iter().take(MOST) {
            let id = Place::of(&entry).to_string();
            found.entry(id).or_insert_with_key(|id| {
                ids.push(id.clone());
                entry
            });
        }
        *self.last() = found;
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
        let last = self.last();
        identifiers
            .into_iter()
            .filter_map(|id| {
                let entry = last.get(&id)?;
                Some(HashMap::from([
                    ("name", Value::from(entry.title.clone())),
                    ("description", Value::from(entry.note.clone())),
                    ("gicon", Value::from(ICON)),
                    ("id", Value::from(id)),
                ]))
            })
            .collect()
    }

    fn activate_result(&self, identifier: &str, terms: Vec<String>, _timestamp: u32) {
        let _busy = self.idle.call();
        if let Some(place) = Place::parse(identifier) {
            let text = new_text(&terms.join(" "));
            open::start(open::command(&place, text.as_deref(), None));
        }
    }

    fn launch_search(&self, _terms: Vec<String>, _timestamp: u32) {
        let _busy = self.idle.call();
        open::start(open::command(&Place::Show, None, None));
    }
}
