//! The desktop's search: `launcher.query`, its switches and the places it opens. See
//! "Desktop search" in `docs/api.md`.

use serde::{Deserialize, Serialize};

pub const CAPABILITY_LAUNCHER: &str = "launcher";
pub const METHOD_LAUNCHER_QUERY: &str = "launcher.query";

pub const KIND_AGENT: &str = "agent";
pub const KIND_ITEM: &str = "item";
pub const KIND_NEW: &str = "new";
pub const KIND_QUESTIONS: &str = "questions";
pub const KIND_OPEN: &str = "open";

/// Entries of an answer without a `limit`.
pub const LAUNCHER_LIMIT: u32 = 6;
pub const LAUNCHER_LIMIT_MOST: u32 = 20;
/// Characters of the typed `words`.
pub const LAUNCHER_WORDS_MOST: usize = 200;
/// Characters of the text for a New agent form.
pub const LAUNCHER_TEXT_MOST: usize = 2000;
/// Characters of an entry's title.
pub const LAUNCHER_TITLE_MOST: usize = 120;

/// Ids of agents, and ids of Inbox items, which come from the services (`jira:DO-1`,
/// `github:owner/repo#1`, an alarm's name).
const AGENT_ID_MOST: usize = 64;
const ITEM_ID_MOST: usize = 512;

/// `launcher.query`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LauncherQuery {
    pub words: String,
    #[serde(default)]
    pub limit: Option<u32>,
}

/// The answer of `launcher.query`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LauncherEntries {
    pub entries: Vec<LauncherEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LauncherEntry {
    /// One of the `KIND_*`; a string, so that a word of a newer Core is kept.
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub title: String,
    pub note: String,
    pub waiting: bool,
}

/// `Settings.launcher`. `settings.save` replaces the whole of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LauncherSettings {
    /// Names of agents reach the desktop's search.
    pub agents: bool,
    /// Titles of Inbox items do too.
    pub inbox: bool,
}

impl Default for LauncherSettings {
    fn default() -> Self {
        Self {
            agents: true,
            inbox: false,
        }
    }
}

/// Where the search can lead. Written as `agent:ID`, `ask:ID`, `item:ID`, `new`, `questions`
/// and `show` (`SWITCHYARD_OPEN`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    Agent(String),
    /// The agent at its question.
    Ask(String),
    Item(String),
    New,
    Questions,
    Show,
}

fn agent_id_ok(id: &str) -> bool {
    (1..=AGENT_ID_MOST).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn item_id_ok(id: &str) -> bool {
    !id.is_empty() && id.chars().count() <= ITEM_ID_MOST && !id.chars().any(char::is_control)
}

impl Place {
    /// `None` for anything that is no place; a reader then only shows the window.
    pub fn parse(text: &str) -> Option<Place> {
        match text {
            "new" => Some(Place::New),
            "questions" => Some(Place::Questions),
            "show" => Some(Place::Show),
            _ => {
                let (kind, id) = text.split_once(':')?;
                let id_as = |ok: fn(&str) -> bool| ok(id).then(|| id.to_string());
                match kind {
                    "agent" => id_as(agent_id_ok).map(Place::Agent),
                    "ask" => id_as(agent_id_ok).map(Place::Ask),
                    "item" => id_as(item_id_ok).map(Place::Item),
                    _ => None,
                }
            }
        }
    }

    /// Where Return on an entry leads. A kind or an id that this reader does not take shows
    /// the window.
    pub fn of(entry: &LauncherEntry) -> Place {
        let id = entry.id.as_deref().unwrap_or_default();
        let written = match entry.kind.as_str() {
            KIND_AGENT if entry.waiting => format!("ask:{id}"),
            KIND_AGENT => format!("agent:{id}"),
            KIND_ITEM => format!("item:{id}"),
            KIND_NEW => return Place::New,
            KIND_QUESTIONS => return Place::Questions,
            _ => return Place::Show,
        };
        Place::parse(&written).unwrap_or(Place::Show)
    }
}

impl std::fmt::Display for Place {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Place::Agent(id) => write!(f, "agent:{id}"),
            Place::Ask(id) => write!(f, "ask:{id}"),
            Place::Item(id) => write!(f, "item:{id}"),
            Place::New => f.write_str("new"),
            Place::Questions => f.write_str("questions"),
            Place::Show => f.write_str("show"),
        }
    }
}

/// Typed words as every reader takes them: line breaks and tabs become spaces, other control
/// characters are dropped, at most [`LAUNCHER_TEXT_MOST`] characters, trimmed.
pub fn clean_text(text: &str) -> String {
    let spaced: String = text
        .chars()
        .filter_map(|c| match c {
            '\n' | '\r' | '\t' | '\u{2028}' | '\u{2029}' => Some(' '),
            c if c.is_control() => None,
            c => Some(c),
        })
        .collect();
    let cut: String = spaced.trim().chars().take(LAUNCHER_TEXT_MOST).collect();
    cut.trim_end().to_string()
}
