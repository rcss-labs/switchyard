//! KRunner's runner, `org.kde.krunner1`. The id of a line is its place.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use switchyard_proto::{Place, LAUNCHER_LIMIT};
use zbus::zvariant::Value;
use zbus::{interface, Connection};

use crate::core::{is_trigger, lines, new_text, Asker};
use crate::idle::Idle;
use crate::open;

pub const ICON: &str = "com.rcsslabs.switchyard";
/// The fifth field's `KRunner::QueryMatch::CategoryRelevance` (Low 30, Moderate 50, High 70).
const MODERATE: i32 = 50;
/// The owner asked for Switchyard by name.
const HIGH: i32 = 70;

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
    times: Times,
    kept: Mutex<Kept>,
}

#[derive(Clone, Copy)]
pub struct Times {
    /// An offered text is kept at most this long, and the helper stays for it.
    pub keep: Duration,
    /// After `Teardown`. Plasma on Wayland ends the session before it runs the line: it
    /// hides its window, waits for the activation token and only then calls `Run`.
    pub forget: Duration,
}

/// Held in memory only.
#[derive(Default)]
struct Kept {
    /// Numbers the questions, so that an older one that ends late does not win.
    asked: u64,
    offered: u64,
    /// The last question of an ended session.
    ended: u64,
    /// The text of the last New agent line offered, and until when: `Run` carries only the
    /// line's id.
    text: Option<(String, Instant)>,
    token: Option<String>,
}

impl Runner {
    pub fn new(asker: Arc<Asker>, idle: Arc<Idle>, times: Times) -> Self {
        Self {
            asker,
            idle,
            times,
            kept: Mutex::default(),
        }
    }

    fn kept(&self) -> MutexGuard<'_, Kept> {
        self.kept.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Tells the idle end how long there is a text to stay for.
    fn hold(&self, kept: &Kept) {
        self.idle.hold(kept.text.as_ref().map(|(_, until)| *until));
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
            if number > kept.offered && number > kept.ended {
                kept.offered = number;
                let until = Instant::now() + self.times.keep;
                kept.text = new_text(&query).map(|text| (text, until));
                self.hold(&kept);
            }
        }
        let category = if query.split_whitespace().next().is_some_and(is_trigger) {
            HIGH
        } else {
            MODERATE
        };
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
                    category,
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
    async fn run(
        &self,
        match_id: &str,
        _action_id: &str,
        #[zbus(connection)] connection: &Connection,
    ) {
        let _busy = self.idle.call();
        let Some(place) = Place::parse(match_id) else {
            return;
        };
        let (text, token) = {
            let mut kept = self.kept();
            let text = kept.text.take();
            self.hold(&kept);
            let text = text.filter(|(_, until)| Instant::now() < *until);
            (text.map(|(text, _)| text), kept.token.take())
        };
        let launch = open::command(&place, text.as_deref(), token.as_deref());
        open::start(launch, connection).await;
    }

    fn teardown(&self) {
        let _busy = self.idle.call();
        let mut kept = self.kept();
        kept.ended = kept.asked;
        kept.token = None;
        let until = Instant::now() + self.times.forget;
        if let Some((_, kept_until)) = &mut kept.text {
            *kept_until = until.min(*kept_until);
        }
        self.hold(&kept);
    }
}
