//! The sidebar's agents, group by group: by state, project or computer, with the pinned ones on top
//! (docs/superpowers/specs/2026-12-23-answer-and-find-design.md, section 6).

use crate::questions::finished_turn;
use crate::state::AppState;
use crate::viewmodel::{group_of, matches_agent, Group};
use std::collections::BTreeSet;
use switchyard_proto::{ProjectColor, Session, SessionState, LOCAL_HOST};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Grouping {
    #[default]
    State,
    Project,
    Computer,
}

impl Grouping {
    pub const ALL: [Grouping; 3] = [Grouping::State, Grouping::Project, Grouping::Computer];

    pub fn name(self) -> &'static str {
        match self {
            Grouping::State => "state",
            Grouping::Project => "project",
            Grouping::Computer => "computer",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Grouping::State => "State",
            Grouping::Project => "Project",
            Grouping::Computer => "Computer",
        }
    }

    pub fn from_name(name: &str) -> Option<Grouping> {
        Grouping::ALL.into_iter().find(|g| g.name() == name)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SectionKind {
    Pinned,
    State(Group),
    /// By `repo_path`; "" is Scratch.
    Project(String),
    Computer(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Section<'a> {
    pub kind: SectionKind,
    pub title: String,
    pub agents: Vec<&'a Session>,
}

/// The colours a project can have, with the name of each and its shade on light and on dark.
/// Orange, teal and red are not among them: they mean something.
pub const COLORS: [(ProjectColor, &str, u32, u32); 8] = [
    (ProjectColor::Blue, "blue", 0x2563EB, 0x60A5FA),
    (ProjectColor::Purple, "purple", 0x7C3AED, 0xA78BFA),
    (ProjectColor::Pink, "pink", 0xDB2777, 0xF472B6),
    (ProjectColor::Yellow, "yellow", 0xCA9A04, 0xFACC15),
    (ProjectColor::Green, "green", 0x15803D, 0x4ADE80),
    (ProjectColor::Brown, "brown", 0x7C5A3C, 0xB08968),
    (ProjectColor::Indigo, "indigo", 0x3730A3, 0x6366F1),
    (ProjectColor::Grey, "grey", 0x6B7280, 0x9CA3AF),
];

pub fn color_name(color: ProjectColor) -> &'static str {
    COLORS.iter().find(|c| c.0 == color).map_or("grey", |c| c.1)
}

/// What a project's colour is stored under.
pub fn project_path(session: &Session) -> &str {
    session.repo_path.as_deref().unwrap_or("")
}

fn folder(path: &str) -> &str {
    path.trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or(path)
}

/// The folder's name; with its parent where two projects have the same one.
pub fn project_title(state: &AppState, path: &str) -> String {
    if path.is_empty() {
        return "Scratch".into();
    }
    let name = folder(path);
    let shared = state
        .agents
        .values()
        .map(project_path)
        .any(|other| !other.is_empty() && other != path && folder(other) == name);
    let parent = path
        .trim_end_matches('/')
        .rsplit_once('/')
        .map(|(parent, _)| folder(parent))
        .filter(|parent| !parent.is_empty());
    match parent.filter(|_| shared) {
        Some(parent) => format!("{parent}/{name}"),
        None => name.to_string(),
    }
}

/// What asks, then finished turns, then what runs, then the rest; the newest first in each.
fn order(session: &Session) -> (u8, std::cmp::Reverse<chrono::DateTime<chrono::Utc>>) {
    let rank = match session.state {
        SessionState::WaitingOnMe if finished_turn(session) => 1,
        SessionState::WaitingOnMe => 0,
        SessionState::Review | SessionState::Done | SessionState::Failed => 3,
        _ => 2,
    };
    (rank, std::cmp::Reverse(session.created_at))
}

/// The groups that have agents, in the order in which they are shown.
pub fn sections<'a>(state: &'a AppState, search: &str, grouping: Grouping) -> Vec<Section<'a>> {
    let (mut pinned, others): (Vec<&Session>, Vec<&Session>) = state
        .agents
        .values()
        .filter(|s| matches_agent(s, state, search))
        .partition(|s| s.pinned);
    pinned.sort_by_key(|s| order(s));
    let mut sections = vec![Section {
        kind: SectionKind::Pinned,
        title: "Pinned".into(),
        agents: pinned,
    }];
    let mut add = |kind: SectionKind, title: String, wanted: &dyn Fn(&Session) -> bool| {
        let mut agents: Vec<&Session> = others.iter().copied().filter(|s| wanted(s)).collect();
        agents.sort_by_key(|s| order(s));
        sections.push(Section {
            kind,
            title,
            agents,
        });
    };
    match grouping {
        Grouping::State => {
            for group in Group::ALL {
                add(SectionKind::State(group), group.label().into(), &|s| {
                    group_of(s.state) == group
                });
            }
        }
        Grouping::Project => {
            let mut projects: Vec<(bool, String, &str)> = others
                .iter()
                .map(|s| project_path(s))
                .collect::<BTreeSet<_>>()
                .into_iter()
                // Scratch is last.
                .map(|path| (path.is_empty(), project_title(state, path), path))
                .collect();
            projects.sort_by_key(|(scratch, title, _)| (*scratch, title.to_lowercase()));
            for (_, title, path) in projects {
                add(SectionKind::Project(path.into()), title, &|s| {
                    project_path(s) == path
                });
            }
        }
        Grouping::Computer => {
            let mut hosts: Vec<&str> = others
                .iter()
                .map(|s| s.host.as_str())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
            hosts.sort_by_key(|host| (*host != LOCAL_HOST, host.to_lowercase()));
            for host in hosts {
                let title = if host == LOCAL_HOST {
                    "This computer".to_string()
                } else {
                    host.to_string()
                };
                add(SectionKind::Computer(host.into()), title, &|s| {
                    s.host == host
                });
            }
        }
    }
    sections.retain(|s| !s.agents.is_empty());
    sections
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::sample_data;
    use switchyard_proto::WaitingReason;

    fn agent(
        id: &str,
        state: SessionState,
        repo: Option<&str>,
        host: &str,
        pinned: bool,
        age: i64,
    ) -> Session {
        let mut s = sample_data().sessions.remove(0);
        s.id = id.into();
        s.name = id.into();
        s.state = state;
        s.waiting_reason = (state == SessionState::WaitingOnMe).then_some(WaitingReason::Terminal);
        s.repo_path = repo.map(str::to_string);
        s.host = host.into();
        s.pinned = pinned;
        s.created_at = chrono::Utc::now() - chrono::Duration::minutes(age);
        s
    }

    fn state(list: Vec<Session>) -> AppState {
        let mut state = AppState::default();
        state.set_agents(list);
        state
    }

    fn shown(state: &AppState, grouping: Grouping) -> Vec<(String, Vec<String>)> {
        sections(state, "", grouping)
            .into_iter()
            .map(|s| (s.title, s.agents.iter().map(|a| a.id.clone()).collect()))
            .collect()
    }

    fn row(title: &str, ids: &[&str]) -> (String, Vec<String>) {
        (title.into(), ids.iter().map(|s| s.to_string()).collect())
    }

    #[test]
    fn pinned_agents_are_a_group_of_their_own_on_top_of_every_grouping() {
        use SessionState::*;
        let state = state(vec![
            agent("run", Running, Some("/a/infra"), LOCAL_HOST, false, 1),
            agent("kept", Done, Some("/a/infra"), "gpu", true, 2),
        ]);
        for grouping in Grouping::ALL {
            let shown = shown(&state, grouping);
            assert_eq!(shown[0], row("Pinned", &["kept"]), "{grouping:?}");
            assert_eq!(shown.len(), 2, "{grouping:?}");
            assert_eq!(shown[1].1, ["run"], "{grouping:?}");
        }
        assert_eq!(shown(&state, Grouping::State)[1].0, "Running");
    }

    #[test]
    fn a_project_is_the_repository_folder_and_inside_it_what_asks_comes_first() {
        use SessionState::*;
        let mut finished = agent(
            "finished",
            WaitingOnMe,
            Some("/a/infra"),
            LOCAL_HOST,
            false,
            9,
        );
        finished.waiting_reason = Some(WaitingReason::Question);
        let state = state(vec![
            agent("done", Done, Some("/a/infra"), LOCAL_HOST, false, 1),
            agent("run", Running, Some("/a/infra"), LOCAL_HOST, false, 2),
            finished,
            agent("asks", WaitingOnMe, Some("/a/infra"), LOCAL_HOST, false, 30),
            agent("other", Running, Some("/b/infra"), LOCAL_HOST, false, 3),
            agent("tools", Running, Some("/a/ci-tools/"), LOCAL_HOST, false, 4),
            agent("loose", Running, None, LOCAL_HOST, false, 5),
        ]);
        assert_eq!(
            shown(&state, Grouping::Project),
            [
                row("a/infra", &["asks", "finished", "run", "done"]),
                row("b/infra", &["other"]),
                row("ci-tools", &["tools"]),
                row("Scratch", &["loose"]),
            ]
        );
    }

    #[test]
    fn computers_are_grouped_with_this_one_first() {
        use SessionState::*;
        let state = state(vec![
            agent("far", Running, None, "build-box", false, 1),
            agent("here", Running, None, LOCAL_HOST, false, 2),
        ]);
        assert_eq!(
            shown(&state, Grouping::Computer),
            [row("This computer", &["here"]), row("build-box", &["far"])]
        );
    }

    #[test]
    fn after_a_removal_the_next_agent_is_the_one_below_in_the_grouping_shown() {
        use SessionState::*;
        let state = state(vec![
            agent("done", Done, Some("/a/api"), LOCAL_HOST, false, 1),
            agent("below", Running, Some("/a/web"), LOCAL_HOST, false, 2),
            agent("run", Running, Some("/a/api"), LOCAL_HOST, false, 3),
        ]);
        let next = |grouping| {
            crate::viewmodel::next_after_removal(&state, grouping, "done", &["done".to_string()])
        };
        assert_eq!(next(Grouping::Project).as_deref(), Some("below"));
        assert_eq!(
            next(Grouping::State).as_deref(),
            Some("run"),
            "the one above"
        );
        let next_of_run = crate::viewmodel::next_after_removal(
            &state,
            Grouping::Project,
            "run",
            &["run".to_string()],
        );
        assert_eq!(
            next_of_run.as_deref(),
            Some("done"),
            "above it in its project"
        );
    }
}
