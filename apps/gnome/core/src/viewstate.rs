//! What the app remembers between runs (docs/api.md, "Agents keep their state"): the selected agent or
//! page, filters, and the window and sidebar size. Nothing here is an agent's
//! state: agents run in the app's own terminals, and quitting stops them (they are resumed next time).

use crate::boards::AssigneeFilter;
use crate::grouping::Grouping;
use crate::state::AppState;
use crate::viewmodel::sidebar_groups;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SavedSelection {
    #[default]
    Inbox,
    Questions,
    Plan,
    Boards,
    Routines,
    Timeline,
    Logs,
    Agent {
        id: String,
    },
    Settings {
        page: String,
    },
    Extensions,
    Usage,
    Machine,
    Search,
    Branches,
    /// A plain terminal of the sidebar.
    Terminal {
        id: String,
    },
}

/// The colour scheme the owner chose. Kept by the client, not by Core, and applied at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Theme {
    System,
    Light,
    Dark,
}

impl Theme {
    pub const ALL: [Theme; 3] = [Theme::System, Theme::Light, Theme::Dark];
    pub fn name(self) -> &'static str {
        match self {
            Theme::System => "system",
            Theme::Light => "light",
            Theme::Dark => "dark",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Theme::System => "System",
            Theme::Light => "Light",
            Theme::Dark => "Dark",
        }
    }
    pub fn from_name(name: &str) -> Option<Theme> {
        Theme::ALL.into_iter().find(|t| t.name() == name)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ViewState {
    pub theme: Option<String>,
    pub usage_days: Option<u32>,
    pub usage_metric: Option<String>,
    pub usage_grouping: Option<String>,
    /// "model" or "tool": what the chart of the Usage page is split by.
    pub usage_split: Option<String>,
    pub machine_period: Option<String>,
    pub selection: Option<SavedSelection>,
    /// Whose tickets each Jira board shows, by the board's number; "Everyone" is not stored.
    pub board_assignees: BTreeMap<u64, AssigneeFilter>,
    pub inbox_source: Option<String>,
    pub inbox_unseen_only: bool,
    pub inbox_show_dismissed: bool,
    pub extension_agent: Option<String>,
    pub extension_kind: Option<String>,
    pub extension_scope: Option<String>,
    pub extension_text: String,
    pub window_width: Option<i32>,
    pub window_height: Option<i32>,
    pub window_maximized: bool,
    pub sidebar_width: Option<i32>,
    /// "state", "project" or "computer": how the sidebar groups the agents.
    pub agent_grouping: Option<String>,
    /// The agents looked at, the last first.
    pub recent_agents: Vec<String>,
    /// The notifications of questions that are on the desktop. A run that ended without quitting
    /// left them there.
    pub question_notifications: Vec<String>,
    /// The Core version this app already restarted itself for after an update, so it never does so
    /// twice for the same version.
    pub relaunched_for: Option<String>,
    /// Whose plan the owner picked on the Plan screen: "all", "none" or an agent's id.
    pub plan_agent: Option<String>,
    /// The plain terminals of the sidebar: name and folder only, never what was typed or shown.
    pub terminals: Vec<crate::plainterm::SavedTerminal>,
    /// The owner has started an OpenCode agent, and so has read that it asks less than others.
    pub opencode_told: bool,
    /// The engines, by their word, that the owner has read are given the conversation of an agent.
    pub engines_told: Vec<String>,
}

pub fn default_path() -> PathBuf {
    let base = std::env::var_os("XDG_STATE_HOME")
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("switchyard").join("gnome-view.json")
}

impl ViewState {
    /// A missing or damaged file is not an error: the app just starts with defaults.
    pub fn load(path: &Path) -> ViewState {
        let Some(mut value) = std::fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        else {
            return ViewState::default();
        };
        let Some(object) = value.as_object_mut() else {
            return ViewState::default();
        };
        // What a newer or damaged file may hold that this version cannot read is dropped by itself: the
        // rest of the view (sizes, filters) is not lost with it.
        let terminals: Vec<crate::plainterm::SavedTerminal> = object
            .remove("terminals")
            .and_then(|rows| rows.as_array().cloned())
            .unwrap_or_default()
            .into_iter()
            .filter_map(|row| serde_json::from_value(row).ok())
            .collect();
        let board_assignees: BTreeMap<u64, AssigneeFilter> = object
            .remove("board_assignees")
            .and_then(|boards| boards.as_object().cloned())
            .unwrap_or_default()
            .into_iter()
            .filter_map(|(id, chosen)| {
                Some((id.parse().ok()?, serde_json::from_value(chosen).ok()?))
            })
            .collect();
        let selection = object
            .remove("selection")
            .and_then(|s| serde_json::from_value::<SavedSelection>(s).ok());
        let mut state: ViewState = serde_json::from_value(value).unwrap_or_default();
        state.terminals = terminals;
        state.selection = selection;
        state.board_assignees = board_assignees;
        state
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let temp = path.with_extension("json.tmp");
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&temp)?;
        file.write_all(serde_json::to_string_pretty(self)?.as_bytes())?;
        file.sync_all()?;
        std::fs::rename(temp, path)
    }

    pub fn board_assignee(&self, board: u64) -> AssigneeFilter {
        self.board_assignees
            .get(&board)
            .cloned()
            .unwrap_or_default()
    }

    pub fn set_board_assignee(&mut self, board: u64, chosen: AssigneeFilter) {
        if chosen == AssigneeFilter::Everyone {
            self.board_assignees.remove(&board);
        } else {
            self.board_assignees.insert(board, chosen);
        }
    }

    pub fn grouping(&self) -> Grouping {
        self.agent_grouping
            .as_deref()
            .and_then(Grouping::from_name)
            .unwrap_or_default()
    }

    /// An agent was looked at. The last twelve are kept.
    pub fn looked_at(&mut self, id: &str) {
        self.recent_agents.retain(|other| other != id);
        self.recent_agents.insert(0, id.to_string());
        self.recent_agents.truncate(12);
    }

    pub fn theme(&self) -> Theme {
        self.theme
            .as_deref()
            .and_then(Theme::from_name)
            .unwrap_or(Theme::System)
    }
}

/// The first agent to show: one waiting on me, else the first of the sidebar.
pub fn first_agent(state: &AppState) -> Option<String> {
    sidebar_groups(state, "")
        .into_iter()
        .next()
        .and_then(|(_, agents)| agents.first().map(|a| a.id.clone()))
}

/// Where to land after the agents are known. A saved agent that is gone falls back to the first waiting one.
pub fn resolve_selection(saved: Option<&SavedSelection>, state: &AppState) -> SavedSelection {
    let fallback = || match first_agent(state) {
        Some(id) => SavedSelection::Agent { id },
        None => SavedSelection::Inbox,
    };
    match saved {
        None => fallback(),
        Some(SavedSelection::Agent { id }) if !state.agents.contains_key(id) => fallback(),
        Some(SavedSelection::Branches) if !state.has(switchyard_proto::CAPABILITY_BRANCHES) => {
            fallback()
        }
        Some(SavedSelection::Timeline) if !state.has(switchyard_proto::CAPABILITY_TIMELINE) => {
            fallback()
        }
        Some(SavedSelection::Logs) if !state.has(switchyard_proto::CAPABILITY_LOGS) => fallback(),
        Some(SavedSelection::Boards) if !state.has(switchyard_proto::CAPABILITY_JIRA_BOARDS) => {
            fallback()
        }
        Some(SavedSelection::Routines) if !state.has(switchyard_proto::CAPABILITY_ROUTINES) => {
            fallback()
        }
        Some(other) => other.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_damaged_terminal_or_an_unknown_selection_does_not_reset_the_view() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("view.json");
        std::fs::write(
            &path,
            r#"{"window_width": 900,
                "selection": {"kind": "from_the_future"},
                "terminals": [
                    {"id": "term-1", "name": "Home", "folder": "/home/sam"},
                    {"id": "term-2", "name": 5},
                    {"id": "term-3", "name": "shop", "folder": "/srv/shop"}
                ]}"#,
        )
        .unwrap();
        let loaded = ViewState::load(&path);
        assert_eq!(loaded.window_width, Some(900));
        assert_eq!(loaded.selection, None);
        let ids: Vec<&str> = loaded.terminals.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, ["term-1", "term-3"]);
        // Not even JSON: defaults, as before.
        std::fs::write(&path, "{{").unwrap();
        assert_eq!(ViewState::load(&path), ViewState::default());
    }

    use crate::testing::sample_data;
    use switchyard_proto::SessionState;

    fn loaded() -> AppState {
        let mut state = AppState::default();
        state.set_agents(sample_data().sessions);
        state
    }

    #[test]
    fn a_saved_page_that_core_does_not_have_is_not_returned_to() {
        let mut state = loaded();
        for saved in [SavedSelection::Timeline, SavedSelection::Logs] {
            let landed = resolve_selection(Some(&saved), &state);
            assert_ne!(landed, saved);
        }
        state.capabilities = vec![
            switchyard_proto::CAPABILITY_TIMELINE.into(),
            switchyard_proto::CAPABILITY_LOGS.into(),
        ];
        for saved in [SavedSelection::Timeline, SavedSelection::Logs] {
            assert_eq!(resolve_selection(Some(&saved), &state), saved);
        }
    }

    #[test]
    fn round_trips_through_a_file_that_only_the_owner_can_read() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub/view.json");
        let view = ViewState {
            selection: Some(SavedSelection::Agent {
                id: "ag-docdb".into(),
            }),
            window_width: Some(1200),
            sidebar_width: Some(300),
            inbox_unseen_only: true,
            ..Default::default()
        };
        view.save(&path).unwrap();
        assert_eq!(ViewState::load(&path), view);
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    #[test]
    fn a_missing_or_damaged_file_gives_defaults() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            ViewState::load(&dir.path().join("none.json")),
            ViewState::default()
        );
        let bad = dir.path().join("bad.json");
        std::fs::write(&bad, "{not json").unwrap();
        assert_eq!(ViewState::load(&bad), ViewState::default());
        std::fs::write(
            &bad,
            r#"{"window_width": 900, "future_field": true, "tabs": {"ag-1": "diff"}}"#,
        )
        .unwrap();
        assert_eq!(ViewState::load(&bad).window_width, Some(900));
    }

    #[test]
    fn the_saved_agent_is_restored_when_it_still_exists() {
        let state = loaded();
        let saved = SavedSelection::Agent {
            id: "ag-certs".into(),
        };
        assert_eq!(resolve_selection(Some(&saved), &state), saved);
        let page = SavedSelection::Settings {
            page: "hosts".into(),
        };
        assert_eq!(resolve_selection(Some(&page), &state), page);
    }

    #[test]
    fn a_vanished_agent_falls_back_to_the_first_one_waiting() {
        let state = loaded();
        let resolved =
            resolve_selection(Some(&SavedSelection::Agent { id: "gone".into() }), &state);
        let SavedSelection::Agent { id } = resolved else {
            panic!("expected an agent")
        };
        assert_eq!(state.agents[&id].state, SessionState::WaitingOnMe);
    }

    #[test]
    fn nothing_saved_and_no_agents_lands_on_the_inbox() {
        assert_eq!(
            resolve_selection(None, &AppState::default()),
            SavedSelection::Inbox
        );
        assert!(matches!(
            resolve_selection(None, &loaded()),
            SavedSelection::Agent { .. }
        ));
    }

    #[test]
    fn the_theme_choice_is_kept_and_an_unknown_one_means_the_system_theme() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("view.json");
        assert_eq!(ViewState::default().theme(), Theme::System);
        let view = ViewState {
            theme: Some("dark".into()),
            ..Default::default()
        };
        view.save(&path).unwrap();
        assert_eq!(ViewState::load(&path).theme(), Theme::Dark);
        let odd = ViewState {
            theme: Some("sepia".into()),
            ..Default::default()
        };
        assert_eq!(odd.theme(), Theme::System);
        for theme in Theme::ALL {
            assert_eq!(Theme::from_name(theme.name()), Some(theme));
        }
        assert_eq!(Theme::ALL.map(Theme::label), ["System", "Light", "Dark"]);
    }

    #[test]
    fn usage_and_machine_are_restored_like_any_other_page() {
        let state = loaded();
        for page in [
            SavedSelection::Usage,
            SavedSelection::Machine,
            SavedSelection::Search,
        ] {
            assert_eq!(resolve_selection(Some(&page), &state), page);
        }
        let json = serde_json::to_string(&SavedSelection::Machine).unwrap();
        assert_eq!(
            serde_json::from_str::<SavedSelection>(&json).unwrap(),
            SavedSelection::Machine
        );
    }
}
