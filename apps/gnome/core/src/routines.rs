//! The page "Routines" (docs/api.md, "Routines"): its words, the form and what is kept of the
//! list. Names and prompts can come from an agent: plain text only.

use crate::agent_kinds::Kind;
use crate::viewmodel::agent_kind_label;
use chrono::{DateTime, Duration, Local, NaiveDate, NaiveDateTime, NaiveTime, Utc};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use switchyard_proto::*;

pub const INTRO: &str = "An agent that starts by itself at set times with a set prompt.";
pub const NONE_YET: &str = "No routines yet.";
pub const NO_RUNS: &str = "No runs yet.";
pub const PROTECTION: &str = "The routine's agent runs as you. yard reaches only what you choose \
     here; this computer's own ssh is not limited. The agent's own permissions may ask, then the \
     run waits for you.";
pub const NEXT_RUN: &str = "A changed choice counts from the next run. The earlier run's agent \
     loses its access when the next one begins.";
pub const OWN_FOLDER: &str = "The same folder for each run, under your scratch folders.";
pub const NONE_SAVED: &str = "None saved yet. Add them in Settings, Connections.";
pub const ONLY_HERE: &str = "Connections work only for a routine on this computer.";

pub const WEEK: [(Weekday, &str); 7] = [
    (Weekday::Mon, "Mon"),
    (Weekday::Tue, "Tue"),
    (Weekday::Wed, "Wed"),
    (Weekday::Thu, "Thu"),
    (Weekday::Fri, "Fri"),
    (Weekday::Sat, "Sat"),
    (Weekday::Sun, "Sun"),
];

/// What the app keeps of routines.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Part {
    pub list: Option<Arc<Vec<Routine>>>,
    pub error: Option<String>,
    /// The number of the question the list answers.
    pub(crate) at: u64,
    /// The time of each open proposal, in Core's own text.
    pub proposal_at: BTreeMap<String, String>,
    /// What Core could not read of its file of routines.
    pub file_problem: Option<String>,
    /// Why the saved connections could not be read.
    pub saved_error: Option<String>,
    /// The newest runs of the routines whose runs are on screen.
    pub runs: BTreeMap<String, Arc<Vec<RoutineRun>>>,
    pub opened: BTreeSet<String>,
    /// What the last change of a routine could not do.
    pub problems: BTreeMap<String, String>,
    /// One change of a routine at a time.
    pub busy: BTreeSet<String>,
    /// The saved connections, for the form and the page. None until they are read.
    pub saved: Option<Arc<Servers>>,
    pub(crate) saved_at: u64,
    /// The page or its form is on screen.
    pub shown: bool,
}

impl Part {
    pub fn get(&self, id: &str) -> Option<&Routine> {
        self.list.iter().flat_map(|l| l.iter()).find(|r| r.id == id)
    }

    pub fn proposals(&self) -> usize {
        let list = self.list.iter().flat_map(|l| l.iter());
        list.filter(|r| r.proposal.is_some()).count()
    }

    /// The routine a notice about a proposal is of: it names the routine.
    pub fn proposed(&self, name: &str) -> Option<&Routine> {
        let mut list = self.list.iter().flat_map(|l| l.iter());
        list.find(|r| {
            r.proposal
                .as_ref()
                .is_some_and(|p| p.routine.name == name || r.name == name)
        })
    }

    /// The approved routines that use a saved connection, by name.
    pub fn using(&self, connection: &str) -> Vec<String> {
        let list = self.list.iter().flat_map(|l| l.iter());
        list.filter(|r| r.approved && r.connections.iter().any(|c| c == connection))
            .map(|r| shown(&r.name))
            .collect()
    }
}

/// A character that cannot be seen or that turns text around.
fn hidden(c: char) -> bool {
    (c.is_control() && c != '\t')
        || matches!(c,
            '\u{ad}' | '\u{34f}' | '\u{115f}'..='\u{1160}' | '\u{3164}' | '\u{fe00}'..='\u{fe0e}'
            | '\u{ffa0}' | '\u{600}'..='\u{605}' | '\u{61c}' | '\u{6dd}' | '\u{70f}'
            | '\u{890}'..='\u{891}' | '\u{8e2}' | '\u{180e}' | '\u{200b}'..='\u{200f}'
            | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}'
            | '\u{fff9}'..='\u{fffb}' | '\u{110bd}' | '\u{110cd}' | '\u{13430}'..='\u{1343f}'
            | '\u{1bca0}'..='\u{1bca3}' | '\u{1d173}'..='\u{1d17a}' | '\u{e0000}'..='\u{e007f}'
            | '\u{e0100}'..='\u{e01ef}')
}

/// Text of a routine as the owner reads it: what cannot be seen is written out as `\u{...}`, so
/// that what is approved is what is seen. A line break in a single line is `\n`.
pub fn shown(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\n' => out += "\\n",
            c if hidden(c) => out += &format!("\\u{{{:x}}}", c as u32),
            c => out.push(c),
        }
    }
    out
}

pub fn input_of(routine: &Routine) -> RoutineInput {
    RoutineInput {
        id: Some(routine.id.clone()),
        name: routine.name.clone(),
        prompt: routine.prompt.clone(),
        schedule: routine.schedule.clone(),
        agent: routine.agent,
        host: routine.host.clone(),
        workspace: routine.workspace.clone(),
        connections: routine.connections.clone(),
        remote_control: routine.remote_control,
    }
}

/// Text with line breaks, each line shown as it is.
pub fn lines(text: &str) -> String {
    let lines: Vec<String> = text.split('\n').map(shown).collect();
    lines.join("\n")
}

pub fn when(at: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let (at, now) = (at.with_timezone(&Local), now.with_timezone(&Local));
    match at.date_naive() == now.date_naive() {
        true => format!("today at {}", at.format("%H:%M")),
        false => at.format("%a %-d %b at %H:%M").to_string(),
    }
}

fn day_word(day: Weekday) -> &'static str {
    WEEK.iter().find(|d| d.0 == day).map_or("", |d| d.1)
}

pub fn schedule_words(schedule: &RoutineSchedule) -> String {
    match schedule {
        RoutineSchedule::Weekly { days, times } => {
            let daily = WEEK.iter().all(|(day, _)| days.contains(day));
            let which = match daily {
                true => "Daily".to_string(),
                false => {
                    let words: Vec<&str> = days.iter().map(|d| day_word(*d)).collect();
                    words.join(", ")
                }
            };
            let times: Vec<String> = times.iter().map(|t| shown(t)).collect();
            format!("{which} at {}", times.join(", "))
        }
        RoutineSchedule::Once { at } => format!("Once, {}", shown(at).replace('T', " ")),
    }
}

pub fn place_words(input: &RoutineInput) -> String {
    let words = match &input.workspace {
        RoutineWorkspace::Worktree {
            repo_path,
            base_branch,
        } => {
            let from = base_branch.as_deref().map(shown);
            let from = from.map_or_else(String::new, |base| format!(" from {base}"));
            format!("A new worktree of {}{from}", shown(repo_path))
        }
        RoutineWorkspace::Folder { path } => format!("The folder {}", shown(path)),
        RoutineWorkspace::Own => "A folder of its own".into(),
    };
    let host = input.host.as_deref().filter(|h| *h != LOCAL_HOST);
    let host = host.map_or_else(|| "this computer".into(), shown);
    format!("{words} on {host}")
}

pub fn result_word(state: RunState) -> &'static str {
    match state {
        RunState::Starting => "Starting",
        RunState::Running => "Running",
        RunState::Waiting => "Waiting for you",
        RunState::Finished => "Finished",
        RunState::Failed => "Failed",
        RunState::Skipped => "Skipped",
        RunState::NeedsYou => "Needs you",
    }
}

/// "Finished · today at 09:00 · Run now".
pub fn run_words(run: &RoutineRun, now: DateTime<Utc>) -> String {
    let by_hand = if run.by_hand { " \u{b7} Run now" } else { "" };
    format!(
        "{} \u{b7} {}{by_hand}",
        result_word(run.state),
        when(run.at, now)
    )
}

/// The reason, else what the agent said.
pub fn run_detail(run: &RoutineRun) -> Option<String> {
    run.reason.as_deref().or(run.said.as_deref()).map(lines)
}

/// A proposal runs nothing, whatever else is said of it.
pub fn status_words(routine: &Routine, now: DateTime<Utc>) -> String {
    if !routine.approved {
        return "Proposed. It does not run until you approve it.".into();
    }
    if !routine.enabled {
        return "Off".into();
    }
    if routine.waits_for_app {
        return "Waits for Switchyard to open".into();
    }
    match routine.next_run {
        Some(next) => format!("Next run {}", when(next, now)),
        None => "Nothing to come".into(),
    }
}

/// "db1 (SSH)". Until the connections are read, what is chosen cannot be named.
pub fn connection_words(id: &str, saved: Option<&Servers>) -> String {
    let Some(saved) = saved else {
        return "a connection".into();
    };
    match saved.servers.iter().find(|s| s.id == id) {
        Some(server) => connection_label(server),
        None => "a deleted connection".into(),
    }
}

pub fn connection_label(server: &Server) -> String {
    let kind = match is_database(&server.protocol) {
        true => crate::servers::database_word(&server.protocol),
        false => crate::servers::protocol_word(&server.protocol),
    };
    format!("{} ({kind})", shown(&server.name))
}

pub fn reach_words(connections: &[String], saved: Option<&Servers>) -> String {
    let words: Vec<String> = connections
        .iter()
        .map(|id| connection_words(id, saved))
        .collect();
    match words.is_empty() {
        true => "Can reach: no saved connections".into(),
        false => format!("Can reach: {}", words.join(", ")),
    }
}

/// One line of what is approved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub label: &'static str,
    /// The approved value, only where the proposal differs from it.
    pub before: Option<String>,
    pub after: String,
}

/// What the owner approves; for a change, beside what is approved now.
pub fn approval(
    proposed: &RoutineInput,
    approved: Option<&RoutineInput>,
    saved: Option<&Servers>,
) -> Vec<Row> {
    let values = |input: &RoutineInput| -> Vec<(&'static str, String)> {
        let connections: Vec<String> = input
            .connections
            .iter()
            .map(|id| connection_words(id, saved))
            .collect();
        let connections = match connections.is_empty() {
            true => "None".into(),
            false => connections.join(", "),
        };
        let agent = input.agent.map_or("The default agent", |kind| {
            agent_kind_label(Kind::from(kind))
        });
        let remote = match input.remote_control {
            Some(true) => "On",
            Some(false) => "Off",
            None => "As in Settings",
        };
        vec![
            ("Name", shown(&input.name)),
            ("Prompt", lines(&input.prompt)),
            ("Schedule", schedule_words(&input.schedule)),
            ("Agent", agent.into()),
            ("Where", place_words(input)),
            ("Connections", connections),
            ("Remote Control", remote.into()),
        ]
    };
    let old = approved.map(values);
    values(proposed)
        .into_iter()
        .enumerate()
        .map(|(at, (label, after))| {
            let before = old.as_ref().map(|old| old[at].1.clone());
            Row {
                label,
                before: before.filter(|before| *before != after),
                after,
            }
        })
        .collect()
}

/// What is asked before a routine is deleted.
pub fn delete_question(routine: &Routine, scratch_root: &str) -> (String, String) {
    let mut body = "Agents it started stay.".to_string();
    if routine.workspace == RoutineWorkspace::Own {
        let on = routine.host.as_deref().filter(|h| *h != LOCAL_HOST);
        let on = on.map_or_else(String::new, |host| format!(" on {}", shown(host)));
        body = format!(
            "Its folder {}/routines/{} stays{on}. {body}",
            shown(scratch_root),
            shown(&routine.id)
        );
    }
    (format!("Delete {}?", shown(&routine.name)), body)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Place {
    Worktree,
    Folder,
    #[default]
    Own,
}

impl Place {
    pub const ALL: [(Place, &'static str); 3] = [
        (Place::Worktree, "Repo + worktree"),
        (Place::Folder, "Existing folder"),
        (Place::Own, "A folder of its own"),
    ];
}

/// What the form holds, and what it sends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Draft {
    pub id: Option<String>,
    pub name: String,
    pub prompt: String,
    pub repeats: bool,
    pub days: Vec<Weekday>,
    /// "09:00", each.
    pub times: Vec<String>,
    /// Of a run that is once: "2027-01-04" and "09:00".
    pub date: String,
    pub time: String,
    /// The `once` as it was saved: left as it is, it may have passed.
    saved_once: Option<String>,
    /// None: the default agent, of whenever it runs.
    pub agent: Option<Kind>,
    pub host: String,
    pub place: Place,
    pub repo_path: String,
    pub base_branch: String,
    pub folder: String,
    pub connections: Vec<String>,
    pub remote_control: Option<bool>,
}

fn clock(text: &str) -> Option<NaiveTime> {
    NaiveTime::parse_from_str(text.trim(), "%H:%M").ok()
}

impl Draft {
    pub fn new(agent: Kind, now: DateTime<Local>) -> Draft {
        let once = now + Duration::hours(1);
        Draft {
            id: None,
            name: String::new(),
            prompt: String::new(),
            repeats: true,
            days: WEEK[..5].iter().map(|d| d.0).collect(),
            times: vec!["09:00".into()],
            date: once.format("%Y-%m-%d").to_string(),
            time: once.format("%H:%M").to_string(),
            saved_once: None,
            agent: Some(match agent == Kind::OPENCODE {
                true => Kind::CLAUDE,
                false => agent,
            }),
            host: LOCAL_HOST.into(),
            place: Place::Own,
            repo_path: String::new(),
            base_branch: String::new(),
            folder: String::new(),
            connections: Vec::new(),
            remote_control: None,
        }
    }

    pub fn of(input: &RoutineInput, now: DateTime<Local>) -> Draft {
        let mut draft = Draft::new(Kind::CLAUDE, now);
        draft.agent = input.agent.map(Kind::from);
        draft.id = input.id.clone();
        draft.name = input.name.clone();
        draft.prompt = input.prompt.clone();
        match &input.schedule {
            RoutineSchedule::Weekly { days, times } => {
                draft.days = days.clone();
                draft.times = times.clone();
            }
            RoutineSchedule::Once { at } => {
                draft.repeats = false;
                draft.saved_once = Some(at.clone());
                if let Some((date, time)) = at.split_once('T') {
                    draft.date = date.into();
                    draft.time = time.into();
                }
            }
        }
        if let Some(host) = &input.host {
            draft.host = host.clone();
        }
        match &input.workspace {
            RoutineWorkspace::Worktree {
                repo_path,
                base_branch,
            } => {
                draft.place = Place::Worktree;
                draft.repo_path = repo_path.clone();
                draft.base_branch = base_branch.clone().unwrap_or_default();
            }
            RoutineWorkspace::Folder { path } => {
                draft.place = Place::Folder;
                draft.folder = path.clone();
            }
            RoutineWorkspace::Own => {}
        }
        draft.connections = input.connections.clone();
        draft.remote_control = input.remote_control;
        draft
    }

    /// The chosen databases that go through this server.
    pub fn needed_by(&self, id: &str, saved: &[Server]) -> Vec<String> {
        saved
            .iter()
            .filter(|s| s.through.as_deref() == Some(id) && self.connections.contains(&s.id))
            .map(|s| shown(&s.name))
            .collect()
    }

    /// A database is chosen together with the server it goes through, which stays while the
    /// database is chosen.
    pub fn toggle(&mut self, id: &str, saved: &[Server]) {
        if self.connections.iter().any(|c| c == id) {
            if self.needed_by(id, saved).is_empty() {
                self.connections.retain(|c| c != id);
            }
            return;
        }
        self.connections.push(id.into());
        let through = saved.iter().find(|s| s.id == id);
        if let Some(through) = through.and_then(|s| s.through.clone()) {
            if !self.connections.contains(&through) {
                self.connections.push(through);
            }
        }
    }

    pub fn note(&self, id: &str, saved: &[Server]) -> Option<String> {
        let by = self.needed_by(id, saved);
        if !by.is_empty() {
            let goes = if by.len() == 1 { "goes" } else { "go" };
            let by = by.join(", ");
            return Some(format!("{by} {goes} through it, so it is chosen too."));
        }
        let through = saved.iter().find(|s| s.id == id)?.through.as_ref()?;
        let server = saved.iter().find(|s| &s.id == through)?;
        Some(format!(
            "It goes through {}, which is chosen with it.",
            shown(&server.name)
        ))
    }

    fn once(&self) -> Option<NaiveDateTime> {
        let date = NaiveDate::parse_from_str(self.date.trim(), "%Y-%m-%d").ok()?;
        Some(date.and_time(clock(&self.time)?))
    }

    /// Why it cannot be saved. Core refuses the same, and more.
    pub fn problem(&self, now: DateTime<Local>) -> Option<&'static str> {
        if self.name.trim().is_empty() {
            return Some("Give it a name.");
        }
        if self.prompt.trim().is_empty() {
            return Some("Say what the agent should do.");
        }
        if self.repeats {
            if self.days.is_empty() {
                return Some("Choose at least one day.");
            }
            if self.times.is_empty() {
                return Some("Add at least one time.");
            }
            if self.times.iter().any(|t| clock(t).is_none()) {
                return Some("Write a time as 09:00.");
            }
        } else {
            match self.once() {
                None => return Some("Write the date as 2027-01-04 and the time as 09:00."),
                Some(once) if once <= now.naive_local() => {
                    let sent = once.format("%Y-%m-%dT%H:%M").to_string();
                    if self.saved_once.as_ref() != Some(&sent) {
                        return Some("That time has passed.");
                    }
                }
                Some(_) => {}
            }
        }
        if self.place == Place::Worktree && self.repo_path.trim().is_empty() {
            return Some("Choose a repository.");
        }
        if self.place == Place::Folder && self.folder.trim().is_empty() {
            return Some("Choose a folder.");
        }
        if !self.connections.is_empty() && self.host != LOCAL_HOST {
            return Some("With connections a routine runs on this computer.");
        }
        None
    }

    pub fn input(&self) -> RoutineInput {
        let written = |time: &str| {
            clock(time).map_or_else(|| time.to_string(), |t| t.format("%H:%M").to_string())
        };
        let schedule = match self.repeats {
            true => {
                let times: BTreeSet<String> = self.times.iter().map(|t| written(t)).collect();
                RoutineSchedule::Weekly {
                    days: WEEK
                        .iter()
                        .map(|d| d.0)
                        .filter(|d| self.days.contains(d))
                        .collect(),
                    times: times.into_iter().collect(),
                }
            }
            false => RoutineSchedule::Once {
                at: self.once().map_or_else(
                    || format!("{}T{}", self.date, self.time),
                    |at| at.format("%Y-%m-%dT%H:%M").to_string(),
                ),
            },
        };
        let workspace = match self.place {
            Place::Worktree => RoutineWorkspace::Worktree {
                repo_path: self.repo_path.trim().into(),
                base_branch: Some(self.base_branch.trim().to_string()).filter(|b| !b.is_empty()),
            },
            Place::Folder => RoutineWorkspace::Folder {
                path: self.folder.trim().into(),
            },
            Place::Own => RoutineWorkspace::Own,
        };
        RoutineInput {
            id: self.id.clone(),
            name: self.name.trim().into(),
            prompt: self.prompt.clone(),
            schedule,
            agent: self.agent.and_then(Kind::shared),
            host: Some(self.host.clone()).filter(|h| h != LOCAL_HOST),
            workspace,
            connections: self.connections.clone(),
            remote_control: self.remote_control,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{database_servers, routine};

    #[test]
    fn a_proposal_runs_nothing_whatever_else_is_said_of_it() {
        let mut proposed = routine("r1", "nightly");
        proposed.approved = false;
        let words = status_words(&proposed, Utc::now());
        assert_eq!(words, "Proposed. It does not run until you approve it.");
    }

    #[test]
    fn a_database_is_chosen_with_the_server_it_goes_through() {
        let saved = database_servers().servers;
        let mut draft = Draft::new(Kind::OPENCODE, Local::now());
        assert_eq!(draft.agent, Some(Kind::CLAUDE), "OpenCode is not offered");
        draft.toggle("d1", &saved);
        assert_eq!(draft.connections, ["d1", "s1"]);
        draft.toggle("s1", &saved);
        assert_eq!(draft.connections, ["d1", "s1"], "it stays");
        draft.toggle("d1", &saved);
        draft.toggle("s1", &saved);
        assert!(draft.connections.is_empty());
    }

    #[test]
    fn a_past_time_and_connections_on_a_host_are_refused() {
        let now = Local::now();
        let mut draft = Draft::new(Kind::CLAUDE, now);
        draft.name = "n".into();
        draft.prompt = "p".into();
        assert_eq!(draft.problem(now), None);
        draft.repeats = false;
        draft.date = "2000-01-01".into();
        assert_eq!(draft.problem(now), Some("That time has passed."));
        draft.repeats = true;
        draft.connections = vec!["s1".into()];
        draft.host = "build".into();
        assert_eq!(
            draft.problem(now),
            Some("With connections a routine runs on this computer.")
        );
    }

    #[test]
    fn what_the_form_holds_of_a_routine_is_sent_back_as_it_was() {
        let mut kept = routine("r1", "nightly");
        kept.schedule = RoutineSchedule::Once {
            at: "2027-01-04T09:00".into(),
        };
        kept.workspace = RoutineWorkspace::Worktree {
            repo_path: "/src/app".into(),
            base_branch: Some("main".into()),
        };
        kept.connections = vec!["s1".into()];
        let input = input_of(&kept);
        assert_eq!(Draft::of(&input, Local::now()).input(), input);
    }

    #[test]
    fn a_routine_of_the_default_agent_stays_one() {
        let mut kept = routine("r1", "nightly");
        kept.agent = None;
        let input = input_of(&kept);
        assert_eq!(Draft::of(&input, Local::now()).input().agent, None);
    }

    #[test]
    fn what_cannot_be_seen_in_a_proposal_is_written_out() {
        let hidden = [
            '\u{e0041}',
            '\u{200b}',
            '\u{200d}',
            '\u{2060}',
            '\u{2064}',
            '\u{feff}',
            '\u{ad}',
            '\u{2028}',
            '\u{2029}',
            '\u{180e}',
            '\u{fffa}',
            '\u{e0100}',
            '\u{202e}',
            '\u{7}',
            '\u{61c}',
            '\u{3164}',
            '\u{115f}',
            '\u{1160}',
            '\u{ffa0}',
            '\u{34f}',
            '\u{fe00}',
            '\u{fe0e}',
        ];
        for c in hidden {
            let mut input = input_of(&routine("r1", "nightly"));
            input.name = format!("a{c}b");
            input.prompt = format!("one\n\tt{c}wo");
            let rows = approval(&input, None, None);
            let code = format!("\\u{{{:x}}}", c as u32);
            assert_eq!(rows[0].after, format!("a{code}b"));
            assert_eq!(rows[1].after, format!("one\n\tt{code}wo"));
        }
    }

    #[test]
    fn a_used_up_once_can_be_saved_while_its_time_is_left_alone() {
        let now = Local::now();
        let mut kept = routine("r1", "nightly");
        kept.schedule = RoutineSchedule::Once {
            at: "2000-01-01T09:00".into(),
        };
        let mut draft = Draft::of(&input_of(&kept), now);
        draft.prompt = "another".into();
        assert_eq!(draft.problem(now), None);
        draft.time = "10:00".into();
        assert_eq!(draft.problem(now), Some("That time has passed."));
    }
}
