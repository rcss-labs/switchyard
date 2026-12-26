//! The plan one agent at a time: the list of agents, whose plan is on screen, and one agent's page.
//! The rules are those of the KDE app (`models/plan.cpp`).

use super::{opens, plain, when, Now, Opens, Read};
use crate::agent_kinds::Kind;
use crate::questions::finished_turn;
use crate::state::AppState;
use crate::viewmodel::agent_title;
use chrono::{DateTime, Utc};
use switchyard_proto::{
    PlanGoal, PlanState, PlanStep, PlanWait, PlanWaitKind, Session, SessionState,
};

/// The row of the whole plan.
pub const ALL: &str = "all";
/// The row of the goals that no agent works on.
pub const NOBODY: &str = "none";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    NeedsYou,
    Working,
    Finished,
}

impl Group {
    pub fn heading(self) -> &'static str {
        match self {
            Group::NeedsYou => "Needs you",
            Group::Working => "Working",
            Group::Finished => "Finished",
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            Group::NeedsYou => "needs you",
            Group::Working => "working",
            Group::Finished => "finished",
        }
    }
}

/// The colour of an agent's dot, as in the sidebar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Grey,
    Failed,
    Asks,
    FinishedTurn,
    Works,
    Review,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub id: String,
    pub name: String,
    pub tone: Tone,
    /// What waits for the owner.
    pub badge: usize,
    pub done: usize,
    pub total: usize,
    pub group: Group,
}

impl Line {
    /// What a screen reader is told of its row.
    pub fn spoken(&self) -> String {
        let mut said = format!("{}, {}", self.name, self.group.word());
        if self.total > 0 {
            said += &format!(", {} of {} done", self.done, self.total);
        }
        if self.badge > 0 {
            said += &format!(", {} waiting for you", self.badge);
        }
        said
    }

    /// "done/total", when it has steps of its own.
    pub fn count(&self) -> Option<String> {
        (self.total > 0).then(|| format!("{}/{}", self.done, self.total))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Left {
    /// Over all counted goals.
    pub done: usize,
    pub total: usize,
    /// Ordered by their group.
    pub agents: Vec<Line>,
    /// Some goal is nobody's.
    pub nobody: bool,
}

impl Left {
    /// What a screen reader is told of the row of all agents.
    pub fn spoken(&self) -> String {
        format!("All agents, {} of {} done", self.done, self.total)
    }

    /// The rows that can be chosen, in their order.
    pub fn ids(&self) -> Vec<&str> {
        let agents = self.agents.iter().map(|l| l.id.as_str());
        let nobody = self.nobody.then_some(NOBODY);
        [ALL].into_iter().chain(agents).chain(nobody).collect()
    }
}

/// Hidden goals count nowhere unless they are shown.
fn goals(plan: &Read, hidden: bool) -> impl Iterator<Item = &PlanGoal> {
    let all = plan.groups.iter().flat_map(|g| &g.goals);
    all.filter(move |g| hidden || !g.hidden)
}

/// A step is an agent's when it says so, or says nothing and the goal is that agent's alone.
fn step_of(agent: &str, goal: &PlanGoal, step: &PlanStep) -> bool {
    match &step.session_id {
        _ if agent == NOBODY => step.session_id.is_none() && goal.session_ids.is_empty(),
        Some(session) => session == agent,
        None => goal.session_ids.len() == 1 && goal.session_ids[0] == agent,
    }
}

/// The goals an agent has a part in: it works on them, or a step of them is its own.
fn goals_of<'a>(plan: &'a Read, agent: &str, hidden: bool) -> Vec<&'a PlanGoal> {
    goals(plan, hidden)
        .filter(|goal| {
            goal.session_ids.iter().any(|id| id == agent)
                || goal.steps.iter().any(|s| step_of(agent, goal, s))
        })
        .collect()
}

fn works(s: &Session) -> bool {
    matches!(s.state, SessionState::Running | SessionState::Preparing)
}

/// Gone, done or failed.
fn ended(s: Option<&Session>) -> bool {
    s.is_none_or(|s| matches!(s.state, SessionState::Done | SessionState::Failed))
}

pub fn left(state: &AppState, plan: &Read, hidden: bool) -> Left {
    // In the order the plan first names them, so that a line moves only between groups.
    let mut ids: Vec<&str> = vec![];
    let mut name = |id| {
        if !ids.contains(&id) {
            ids.push(id);
        }
    };
    let mut left = Left::default();
    for goal in goals(plan, hidden) {
        goal.session_ids.iter().for_each(|id| name(id.as_str()));
        let mut anyones = !goal.session_ids.is_empty();
        for step in &goal.steps {
            if let Some(id) = &step.session_id {
                name(id.as_str());
                anyones = true;
            }
            left.total += 1;
            left.done += usize::from(done(plan, goal, step));
        }
        left.nobody |= !anyones;
    }
    plan.waits.iter().for_each(|w| name(w.session_id.as_str()));

    for id in ids {
        let session = state.agents.get(id);
        let mine = goals_of(plan, id, hidden);
        let (mut done_steps, mut open, mut total) = (0, 0, 0);
        for goal in &mine {
            for step in goal.steps.iter().filter(|s| step_of(id, goal, s)) {
                total += 1;
                done_steps += usize::from(done(plan, goal, step));
                open += usize::from(!over(plan, goal, step));
            }
        }
        let badge = plan.waits.iter().filter(|w| w.session_id == id).count();
        let failed = session.is_some_and(|s| s.state == SessionState::Failed);
        let waits = session.is_some_and(|s| s.state == SessionState::WaitingOnMe);
        let asks = waits && !session.is_some_and(finished_turn);
        let at_work = session.is_some_and(works);
        let group = if badge > 0 || asks || failed {
            Group::NeedsYou
        } else if ended(session) || (total > 0 && open == 0 && !at_work) {
            Group::Finished
        } else {
            Group::Working
        };
        let tone = match session {
            _ if failed => Tone::Failed,
            _ if asks => Tone::Asks,
            _ if waits => Tone::FinishedTurn,
            _ if at_work => Tone::Works,
            Some(s) if s.state == SessionState::Review => Tone::Review,
            _ => Tone::Grey,
        };
        let title = match session {
            Some(s) => plain(&agent_title(s, state), 200),
            // An agent that is gone has no name left: its goal says which it was.
            None => mine
                .first()
                .map_or_else(gone_name, |g| plain(&g.title, 200)),
        };
        left.agents.push(Line {
            id: id.to_string(),
            name: title,
            tone,
            badge,
            done: done_steps,
            total,
            group,
        });
    }
    // What waits for an answer stands above what only failed.
    left.agents
        .sort_by_key(|l| (l.group, l.group == Group::NeedsYou && l.badge == 0));
    left
}

fn gone_name() -> String {
    "An agent".into()
}

/// The state as Core sent it: a word unknown here is neither done nor over.
fn known(plan: &Read, goal: &PlanGoal, step: &PlanStep) -> Option<PlanState> {
    let unknown = plan.state_unknown(&goal.id, &step.id).is_some();
    (!unknown).then_some(step.state)
}

fn done(plan: &Read, goal: &PlanGoal, step: &PlanStep) -> bool {
    known(plan, goal, step) == Some(PlanState::Done)
}

fn over(plan: &Read, goal: &PlanGoal, step: &PlanStep) -> bool {
    matches!(
        known(plan, goal, step),
        Some(PlanState::Done | PlanState::Skipped)
    )
}

/// Whose plan is on screen.
#[derive(Debug, Clone, Default)]
pub struct Pick {
    current: Option<String>,
    /// The rule is applied again at the next reading.
    again: bool,
}

impl Pick {
    pub fn current(&self) -> Option<&str> {
        self.current.as_deref()
    }

    /// The screen is opened: the saved pick counts again.
    pub fn reopened(&mut self) {
        self.again = true;
    }

    /// The owner's pick.
    pub fn choose(&mut self, id: &str) {
        self.current = Some(id.to_string());
        self.again = false;
    }

    /// A reading of the plan. `saved`: the owner's last pick. A choice on screen stays until its
    /// row disappears.
    pub fn read(&mut self, left: &Left, saved: Option<&str>) {
        let ids = left.ids();
        let there = |id: &str| ids.contains(&id);
        if !self.again && self.current.as_deref().is_some_and(there) {
            return;
        }
        self.again = false;
        if let Some(saved) = saved.filter(|id| there(id)) {
            self.current = Some(saved.to_string());
            return;
        }
        // The first that needs the owner, else the first that works.
        let first = left.agents.first().filter(|l| l.group < Group::Finished);
        self.again = first.is_none();
        self.current = Some(first.map_or(ALL, |l| &l.id).to_string());
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Head {
    pub name: String,
    pub line: String,
    pub failure: Option<String>,
    /// Its terminal can be opened.
    pub open: bool,
    /// Its plan can be asked for.
    pub ask: bool,
    /// The one goal, which stands under the buttons.
    pub goal: Option<String>,
}

/// The parts of what a screen reader is told of a line.
pub fn spoken(parts: &[&str]) -> String {
    let said: Vec<&str> = parts.iter().copied().filter(|p| !p.is_empty()).collect();
    said.join(". ")
}

/// How long something has lasted.
fn lasted(since: DateTime<Utc>, now: Now) -> String {
    let minutes = (now.with_timezone(&Utc) - since).num_minutes().max(0);
    match minutes {
        0 => "just now".into(),
        1..=59 => format!("{minutes} min"),
        60..=1439 => format!("{} h {} min", minutes / 60, minutes % 60),
        1440..=2879 => "1 day".into(),
        _ => format!("{} days", minutes / 1440),
    }
}

pub fn head(state: &AppState, plan: &Read, agent: &str, hidden: bool, now: Now) -> Head {
    let goals = goals_of(plan, agent, hidden);
    if agent == NOBODY {
        return Head {
            name: "No agent".into(),
            line: "Goals that no agent works on".into(),
            ..Head::default()
        };
    }
    let goal = (goals.len() == 1).then(|| goals[0].id.clone());
    let Some(s) = state.agents.get(agent) else {
        return Head {
            name: goals
                .first()
                .map_or_else(gone_name, |g| plain(&g.title, 200)),
            line: "This agent is gone".into(),
            goal,
            ..Head::default()
        };
    };
    let stands = match s.state {
        SessionState::Running | SessionState::Preparing => {
            let since = s.progress.as_ref().and_then(|p| p.working_since);
            // Under a minute there is nothing to say of how long.
            let minute =
                |since: &DateTime<Utc>| (now.with_timezone(&Utc) - *since).num_minutes() > 0;
            match since.filter(minute) {
                Some(since) => format!("working for {}", lasted(since, now)),
                None => "working".into(),
            }
        }
        SessionState::WaitingOnMe if finished_turn(s) => "finished its turn".into(),
        SessionState::WaitingOnMe => "waits for you".into(),
        SessionState::Review => "in review".into(),
        SessionState::Failed => "failed".into(),
        _ => "finished".into(),
    };
    let mut facts = vec![match crate::agent_kinds::kind_of(s) {
        Kind::CODEX => "Codex".to_string(),
        Kind::CLAUDE => "Claude".to_string(),
        other => crate::agent_kinds::name(other).to_string(),
    }];
    let project = s.repo_path.as_deref();
    let project = project.and_then(|p| p.split('/').rfind(|part| !part.is_empty()));
    facts.extend(project.map(|p| plain(p, 80)));
    if crate::otherhosts::elsewhere(&s.host) {
        facts.push(plain(&s.host, 80));
    }
    facts.push(stands);
    let failure = (s.state == SessionState::Failed)
        .then_some(s.failure_reason.as_deref())
        .flatten()
        .and_then(|why| why.lines().next())
        .map(|why| plain(why, 300));
    Head {
        name: plain(&agent_title(s, state), 200),
        line: facts.join(" \u{b7} "),
        failure,
        open: true,
        ask: !ended(Some(s)),
        goal,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Section {
    Waits,
    Failed,
    Now,
    Next,
    Done,
}

impl Section {
    pub fn title(self) -> &'static str {
        match self {
            Section::Waits => "Waits for you",
            Section::Failed => "Failed",
            Section::Now => "Now",
            Section::Next => "Next",
            Section::Done => "Done",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Block<'a> {
    Heading {
        section: Section,
        count: Option<usize>,
        skipped: usize,
        /// Only "Done" folds as a whole.
        folds: bool,
        open: bool,
    },
    /// The name of a goal, where an agent has several.
    Goal {
        section: Section,
        goal: &'a PlanGoal,
    },
    /// Steps of one goal that stand together.
    Steps {
        section: Section,
        goal: &'a PlanGoal,
        steps: Vec<&'a PlanStep>,
    },
    /// `at`: its place among the plan's waits.
    Wait {
        at: usize,
        wait: &'a PlanWait,
    },
    /// The row that shows the rest of "Next", or less of it.
    More {
        rest: usize,
        open: bool,
    },
    Empty,
}

/// How many of "Next" are shown when the rest is folded; one more than fits is shown rather than
/// folded away.
const NEXT_SHOWN: usize = 3;

fn heading<'a>(section: Section, count: Option<usize>) -> Block<'a> {
    Block::Heading {
        section,
        count,
        skipped: 0,
        folds: false,
        open: true,
    }
}

type Steps<'a> = Vec<(&'a PlanGoal, &'a PlanStep)>;

fn lay<'a>(
    out: &mut Vec<Block<'a>>,
    section: Section,
    steps: &[(&'a PlanGoal, &'a PlanStep)],
    headings: bool,
) {
    for run in steps.chunk_by(|a, b| a.0.id == b.0.id) {
        let goal = run[0].0;
        if headings {
            out.push(Block::Goal { section, goal });
        }
        out.push(Block::Steps {
            section,
            goal,
            steps: run.iter().map(|s| s.1).collect(),
        });
    }
}

/// Waits for you, Failed, Now, Next, Done; an empty one is left out.
pub fn page<'a>(
    plan: &'a Read,
    agent: &str,
    hidden: bool,
    done_open: bool,
    next_open: bool,
) -> Vec<Block<'a>> {
    let goals = goals_of(plan, agent, hidden);
    let mut out = vec![];
    // What is shown as a wait is not listed again.
    let mut waited: Vec<(&str, &str)> = vec![];
    let mut waits = vec![];
    for (at, wait) in plan.waits.iter().enumerate() {
        if wait.session_id != agent {
            continue;
        }
        if let (PlanWaitKind::Step, Some(goal), Some(step)) = (wait.kind, &wait.goal, &wait.step) {
            if super::has_step(plan, goal, step) {
                waited.push((goal, step));
            }
        }
        waits.push(Block::Wait { at, wait });
    }
    if !waits.is_empty() {
        out.push(heading(Section::Waits, Some(waits.len())));
        out.append(&mut waits);
    }

    let (mut failed, mut now, mut next, mut over): (Steps, Steps, Steps, Steps) =
        Default::default();
    let mut skipped = 0;
    for &goal in &goals {
        for step in goal.steps.iter().filter(|s| step_of(agent, goal, s)) {
            if waited.contains(&(goal.id.as_str(), step.id.as_str())) {
                continue;
            }
            match known(plan, goal, step) {
                Some(PlanState::Failed) => failed.push((goal, step)),
                Some(PlanState::Todo) => next.push((goal, step)),
                Some(PlanState::Done) => over.push((goal, step)),
                Some(PlanState::Skipped) => {
                    skipped += 1;
                    over.push((goal, step));
                }
                _ => now.push((goal, step)),
            }
        }
    }
    let headings = goals.len() > 1 || agent == NOBODY;
    if !failed.is_empty() {
        out.push(heading(Section::Failed, Some(failed.len())));
        lay(&mut out, Section::Failed, &failed, headings);
    }
    if !now.is_empty() {
        out.push(heading(Section::Now, None));
        lay(&mut out, Section::Now, &now, headings);
    }
    if !next.is_empty() {
        let folds = next.len() > NEXT_SHOWN + 1;
        let shown = if folds && !next_open {
            NEXT_SHOWN
        } else {
            next.len()
        };
        out.push(heading(Section::Next, None));
        lay(&mut out, Section::Next, &next[..shown], headings);
        if folds {
            out.push(Block::More {
                rest: next.len() - NEXT_SHOWN,
                open: next_open,
            });
        }
    }
    if !over.is_empty() {
        out.push(Block::Heading {
            section: Section::Done,
            count: Some(over.len() - skipped),
            skipped,
            folds: true,
            open: done_open,
        });
        if done_open {
            lay(&mut out, Section::Done, &over, headings);
        }
    }
    if out.is_empty() {
        out.push(Block::Empty);
    }
    out
}

/// A card of "Waits for you".
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WaitCard {
    pub title: String,
    pub action: Option<&'static str>,
    /// Why there is no action.
    pub why: Option<&'static str>,
    pub text: String,
    /// The note of the step that waits.
    pub note: Option<String>,
    pub since: String,
}

pub fn wait_card(state: &AppState, plan: &Read, at: usize, now: Now) -> WaitCard {
    let Some(wait) = plan.waits.get(at) else {
        return WaitCard::default();
    };
    let session = state.agents.get(&wait.session_id);
    let mut card = WaitCard {
        // The agent's name stands above its page already.
        title: if wait.kind == PlanWaitKind::Question && plan.wait_word(at).is_none() {
            "Asks you".into()
        } else {
            plain(&wait.title, 120)
        },
        since: format!("since {}", when(wait.since, now)),
        text: plain(wait.text.as_deref().unwrap_or_default(), 300),
        ..WaitCard::default()
    };
    if let Some(word) = plan.wait_word(at) {
        // A kind unknown here: its word, and nowhere to go.
        card.text = match wait.text {
            Some(_) => format!("{word}: {}", card.text),
            None => word.to_string(),
        };
        return card;
    }
    match wait.kind {
        PlanWaitKind::Question => match session {
            Some(s) if s.question.is_some() => card.action = Some("Answer"),
            Some(_) => card.why = Some("already answered"),
            None => card.why = Some("its agent is gone"),
        },
        PlanWaitKind::Pull if session.is_some() || wait.url.is_some() => card.action = Some("Open"),
        PlanWaitKind::Pull => card.why = Some("its agent is gone"),
        PlanWaitKind::Step => {
            let step = goals(plan, true)
                .filter(|g| Some(&g.id) == wait.goal.as_ref())
                .flat_map(|g| &g.steps)
                .find(|s| Some(&s.id) == wait.step.as_ref());
            match step {
                Some(step) => {
                    // An agent that is gone is not opened; an address still is.
                    let mut there = step.clone();
                    let gone = |id: &String| !state.agents.contains_key(id);
                    if there.session_id.as_ref().is_some_and(gone) {
                        (there.session_id, there.worker) = (None, None);
                    }
                    if opens(&there, None) != Opens::Nothing {
                        card.action = Some("Open");
                    } else if session.is_none() {
                        card.why = Some("its agent is gone");
                    }
                    let note = step.note.as_deref().map(|n| plain(n, 300));
                    // Core sends the note as the text too: it is said once.
                    card.note = note.filter(|n| *n != card.text);
                }
                None => card.why = Some("no longer in the plan"),
            }
        }
    }
    card
}

/// What a step says on its agent's page: whose it is need not be said there, nor under "Next" that
/// it is to come.
pub fn own_step_words(
    state: &AppState,
    plan: &Read,
    goal: &str,
    step: &PlanStep,
    now: Now,
) -> String {
    let quiet = step.state == PlanState::Running && !step.stale;
    let agent = step.session_id.as_deref().filter(|_| !quiet);
    let agent = agent.and_then(|id| state.agents.get(id));
    let name = agent.map(|s| agent_title(s, state));
    let agent = name.as_deref().zip(agent.map(|s| s.state));
    let words = plan.step_detail(goal, step, agent, now);
    let to_come = step.state == PlanState::Todo
        && !step.stale
        && plan.state_unknown(goal, &step.id).is_none();
    match words.strip_prefix("to come") {
        Some(rest) if to_come => rest.trim_start_matches(" \u{b7} ").to_string(),
        _ => words,
    }
}
