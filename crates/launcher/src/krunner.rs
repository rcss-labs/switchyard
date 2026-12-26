//! KRunner's runner, `org.kde.krunner1`. The id of a line is its place.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use switchyard_proto::{Place, LAUNCHER_LIMIT};
use zbus::interface;
use zbus::zvariant::Value;

use crate::core::{lines, new_text, Asker};
use crate::idle::Idle;
use crate::open;

pub const ICON: &str = "com.rcsslabs.switchyard";
/// `KRunner::QueryMatch`'s value for a possible match.
const POSSIBLE_MATCH: i32 = 30;

type Match = (
    String,
    String,
    String,
    i32,
    f64,
    HashMap<&'static str, Value<'static>>,
);

pub struct Runner {
    asker: Arc<Asker>,
    idle: Arc<Idle>,
    kept: Mutex<Kept>,
}

/// Held in memory until `Teardown`.
#[derive(Default)]
struct Kept {
    /// Numbers the questions, so that an older one that ends late does not win.
    asked: u64,
    offered: u64,
    /// The text of the last New agent line offered: `Run` carries only the line's id.
    text: Option<String>,
    token: Option<String>,
}

impl Runner {
    pub fn new(asker: Arc<Asker>, idle: Arc<Idle>) -> Self {
        Self {
            asker,
            idle,
            kept: Mutex::default(),
        }
    }

    fn kept(&self) -> MutexGuard<'_, Kept> {
        self.kept.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[interface(name = "org.kde.krunner1")]
impl Runner {
    #[zbus(name = "Match", out_args("matches"))]
    async fn matches(&self, query: String) -> Vec<Match> {
        let _busy = self.idle.call();
        let number = {
            let mut kept = self.kept();
            kept.asked += 1;
            kept.asked
        };
        let answer = self.asker.query(&query, LAUNCHER_LIMIT).await;
        let entries = lines(answer, &query);
        if entries.iter().any(|e| Place::of(e) == Place::New) {
            let mut kept = self.kept();
            if number > kept.offered {
                kept.offered = number;
                kept.text = new_text(&query);
            }
        }
        entries
            .into_iter()
            .enumerate()
            .map(|(at, entry)| {
                let place = Place::of(&entry).to_string();
                let relevance = 1.0 - at as f64 * 0.04;
                let mut properties = HashMap::new();
                properties.insert("subtext", Value::from(entry.note));
                (
                    place,
                    entry.title,
                    ICON.to_string(),
                    POSSIBLE_MATCH,
                    relevance,
                    properties,
                )
            })
            .collect()
    }

    #[zbus(out_args("matches"))]
    fn actions(&self) -> Vec<(String, String, String)> {
        let _busy = self.idle.call();
        Vec::new()
    }

    fn set_activation_token(&self, token: String) {
        let _busy = self.idle.call();
        self.kept().token = Some(token);
    }

    #[zbus(name = "Run")]
    fn run(&self, match_id: &str, _action_id: &str) {
        let _busy = self.idle.call();
        let (text, token) = {
            let mut kept = self.kept();
            (kept.text.clone(), kept.token.take())
        };
        if let Some(place) = Place::parse(match_id) {
            open::start(open::command(&place, text.as_deref(), token.as_deref()));
        }
    }

    fn teardown(&self) {
        let _busy = self.idle.call();
        let mut kept = self.kept();
        kept.text = None;
        kept.token = None;
    }
}
