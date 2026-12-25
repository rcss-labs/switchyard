//! The plan screen: what it says about the steps, the changes and the waits of `plan.get`. It only
//! counts steps: no percentage, no time left, no date of an end. Texts come from agents and are
//! plain text.

mod by_agent;
pub use by_agent::*;

use crate::state::AppState;
use chrono::{DateTime, Duration, FixedOffset, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use switchyard_proto::{
    Plan, PlanChange, PlanEdit, PlanGoal, PlanGroup, PlanLinkKind, PlanSource, PlanState, PlanStep,
    PlanWaitKind, SessionState, StepSource, CAPABILITY_PLAN,
};

type Now = DateTime<FixedOffset>;

/// The most changes Core lists.
const CHANGES: usize = 200;

/// What a click on a step opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Opens {
    Nothing,
    Agent(String),
    /// The agent with this subagent chosen in its panel.
    Worker(String, String),
    /// The agent with its pull request panel.
    Pull(String),
    Url(String),
}

pub fn supported(capabilities: &[String]) -> bool {
    capabilities.iter().any(|c| c == CAPABILITY_PLAN)
}

/// An agent's text on one line, cut with "…".
pub fn plain(text: &str, most: usize) -> String {
    let line = text
        .split(['\n', '\r'])
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let line: String = line
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    // Characters that turn the text around are spelled out.
    let line = crate::copies::visible(&line);
    match line.char_indices().nth(most) {
        None => line,
        Some(_) => {
            let mut cut: String = line.chars().take(most.saturating_sub(1)).collect();
            cut.push('\u{2026}');
            cut
        }
    }
}

/// "09:40", "yesterday 09:40" or "Dec 22".
pub fn when(at: DateTime<Utc>, now: Now) -> String {
    let at = at.with_timezone(now.offset());
    let day = at.date_naive();
    if day == now.date_naive() {
        at.format("%H:%M").to_string()
    } else if day == (now - Duration::days(1)).date_naive() {
        at.format("yesterday %H:%M").to_string()
    } else {
        at.format("%b %-d").to_string()
    }
}

/// How long since then: "just now", "12 min", "3 h", "2 days".
pub fn ago(at: DateTime<Utc>, now: Now) -> String {
    let passed = now.with_timezone(&Utc) - at;
    if passed.num_minutes() < 1 {
        return "just now".into();
    }
    match (
        passed.num_minutes().max(0),
        passed.num_hours(),
        passed.num_days(),
    ) {
        (minutes, ..) if minutes < 60 => format!("{minutes} min"),
        (_, hours, _) if hours < 48 => format!("{hours} h"),
        (.., days) => format!("{days} days"),
    }
}

pub fn state_word(state: PlanState) -> &'static str {
    match state {
        PlanState::Todo => "to come",
        PlanState::Running => "running",
        PlanState::Waiting => "waiting",
        PlanState::Done => "done",
        PlanState::Failed => "failed",
        PlanState::Skipped => "skipped",
    }
}

/// So that a fact is never mistaken for a claim.
pub fn source_word(source: StepSource) -> &'static str {
    match source {
        StepSource::Stated => "stated",
        StepSource::List => "step list",
        StepSource::Worker => "subagent",
        StepSource::Session => "agent",
        StepSource::Pull => "pull request",
        StepSource::Check => "check",
        StepSource::Tag => "tag",
        StepSource::Release => "release",
        StepSource::Owner => "set by you",
    }
}

/// What a step says of its state. `agent` is the name and state of the step's agent.
pub fn step_detail(step: &PlanStep, agent: Option<(&str, SessionState)>, now: Now) -> String {
    let since = step.since.map(|at| when(at, now));
    let at = |word: &str| match &since {
        Some(at) => format!("{word} {at}"),
        None => word.to_string(),
    };
    let mut parts = vec![];
    // The note of a failure is its reason and stands with it.
    let mut note = step.note.as_deref();
    if step.stale {
        // Nothing is assumed about a step whose agent no longer works on it.
        let mut said = state_word(step.state).to_string();
        if let (PlanState::Waiting, Some(what)) = (step.state, step.waiting_for.as_deref()) {
            said = format!("{said} for {}", plain(what, 80));
        }
        let but = match agent.map(|a| a.1) {
            Some(SessionState::WaitingOnMe) => "the agent waits for you",
            Some(SessionState::Review | SessionState::Done) => "the agent ended",
            Some(SessionState::Failed) => "the agent failed",
            None => "the agent is gone",
            _ => "the agent no longer works on it",
        };
        parts.push(match &since {
            Some(at) => format!("said {said} at {at}; {but}"),
            None => format!("said {said}; {but}"),
        });
    } else {
        match step.state {
            PlanState::Done => parts.push(at("done")),
            PlanState::Todo => parts.push("to come".into()),
            PlanState::Skipped => parts.push("skipped".into()),
            PlanState::Running => {
                parts.push("running".into());
                if let Some(by) = &step.by {
                    parts.push(plain(by, 60));
                } else if let Some((name, _)) = agent {
                    parts.push(format!("agent \u{201c}{}\u{201d}", plain(name, 60)));
                }
                if let Some(since) = step.since {
                    parts.push(ago(since, now));
                }
            }
            PlanState::Waiting => {
                let what = step
                    .waiting_for
                    .as_deref()
                    .map(|w| format!(" for {}", plain(w, 80)))
                    .unwrap_or_default();
                parts.push(match &since {
                    Some(at) => format!("waits{what} since {at}"),
                    None => format!("waits{what}"),
                });
            }
            PlanState::Failed => parts.push(match note.take() {
                Some(why) => format!("{}: {}", at("failed"), plain(why, 120)),
                None => at("failed"),
            }),
        }
    }
    // The word of the step's source says that already.
    if let Some(note) = note.filter(|note| *note != source_word(step.source)) {
        parts.push(plain(note, 120));
    }
    if let Some(said) = &step.said {
        parts.push(format!("the agent said {}", state_word(said.state)));
    }
    parts.join(" \u{b7} ")
}

/// The counts on top, in their order.
pub fn tiles(plan: &Plan) -> [(&'static str, u32); 5] {
    let c = &plan.counts;
    [
        ("done", c.done),
        ("running", c.running),
        ("waiting", c.waiting),
        ("failed", c.failed),
        ("to come", c.todo),
    ]
}

fn counted(n: usize, one: &str) -> String {
    format!("{n} {one}{}", if n == 1 { "" } else { "s" })
}

pub fn totals(plan: &Plan) -> String {
    let goals: Vec<&PlanGoal> = plan.groups.iter().flat_map(|g| &g.goals).collect();
    // The steps of a hidden goal are not counted, as in the counts of Core.
    let steps = goals.iter().filter(|g| !g.hidden).map(|g| g.steps.len());
    format!(
        "{} \u{b7} {} \u{b7} {}",
        counted(plan.groups.len(), "group"),
        counted(goals.len(), "goal"),
        counted(steps.sum(), "step"),
    )
}

pub fn goal_badge(goal: &PlanGoal) -> String {
    format!("{} of {}", goal.done, goal.total)
}

pub fn group_badge(group: &PlanGroup) -> String {
    let goals: Vec<&PlanGoal> = group.goals.iter().filter(|g| !g.hidden).collect();
    if goals.is_empty() {
        return "no goals".into();
    }
    let has =
        |g: &PlanGoal, states: &[PlanState]| g.steps.iter().any(|s| states.contains(&s.state));
    let working = goals
        .iter()
        .filter(|g| {
            has(
                g,
                &[PlanState::Running, PlanState::Waiting, PlanState::Failed],
            )
        })
        .count();
    let done = goals
        .iter()
        .filter(|g| g.total > 0 && g.done >= g.total)
        .count();
    if working > 0 {
        format!("{working} of {} in work", counted(goals.len(), "goal"))
    } else if done == goals.len() {
        "all done".into()
    } else if goals
        .iter()
        .all(|g| !has(g, &[PlanState::Done, PlanState::Skipped]))
    {
        "not started".into()
    } else {
        format!("{done} of {} done", counted(goals.len(), "goal"))
    }
}

/// Whether a change left its step waiting for the owner.
fn for_you(plan: &Plan, change: &PlanChange) -> bool {
    plan.waits.iter().any(|w| {
        w.kind == PlanWaitKind::Step
            && w.goal.as_deref() == Some(&change.goal)
            && w.step.as_deref() == Some(&change.step)
    })
}

/// The one line under the counts. Nothing before the owner has looked once.
pub fn since_line(plan: &Plan, now: Now) -> Option<String> {
    since(plan, now, &HashMap::new())
}

/// `unknown`: the changes to a state that this app does not know, by their place in the list.
fn since(plan: &Plan, now: Now, unknown: &HashMap<usize, String>) -> Option<String> {
    let looked = match ago(plan.seen_at?, now) {
        moment if moment == "just now" => moment,
        passed => format!("{passed} ago"),
    };
    if plan.changes.is_empty() {
        return Some(format!("Nothing changed since you looked {looked}."));
    }
    let count = |to: PlanState, yours: Option<bool>| {
        plan.changes
            .iter()
            .enumerate()
            .filter(|(at, c)| !unknown.contains_key(at) && c.to == to)
            .filter(|(_, c)| yours.is_none_or(|y| y == for_you(plan, c)))
            .count()
    };
    let kinds = [
        (
            count(PlanState::Done, None),
            "was finished",
            "were finished",
        ),
        (count(PlanState::Failed, None), "failed", "failed"),
        (
            count(PlanState::Waiting, Some(true)),
            "now waits for you",
            "now wait for you",
        ),
        (
            count(PlanState::Waiting, Some(false)),
            "now waits",
            "now wait",
        ),
        (count(PlanState::Running, None), "started", "started"),
        (count(PlanState::Todo, None), "was added", "were added"),
        (
            count(PlanState::Skipped, None),
            "was skipped",
            "were skipped",
        ),
        (unknown.len(), "changed", "changed"),
    ];
    let mut parts = vec![];
    for (n, one, more) in kinds.into_iter().filter(|k| k.0 > 0) {
        let words = if n == 1 { one } else { more };
        parts.push(match (parts.is_empty(), n, words) {
            // "1 now waits for you" reads without the noun.
            (true, _, words) if !words.starts_with("now") => {
                format!("{} {words}", counted(n, "step"))
            }
            _ => format!("{n} {words}"),
        });
    }
    let more = if plan.changes.len() >= CHANGES {
        " Only the newest 200 changes are listed."
    } else {
        ""
    };
    Some(format!(
        "Since you looked {looked}: {}.{more}",
        parts.join(", ")
    ))
}

/// The second line of a change in the list.
pub fn change_detail(plan: &Plan, change: &PlanChange, now: Now) -> String {
    let goal = plan
        .groups
        .iter()
        .flat_map(|g| &g.goals)
        .find(|g| g.id == change.goal);
    let what = match change.from {
        None => format!("new, {}", state_word(change.to)),
        Some(_) => state_word(change.to).to_string(),
    };
    let mut parts = vec![what];
    if let Some(goal) = goal {
        parts.push(plain(&goal.title, 60));
    }
    parts.push(when(change.at, now));
    parts.join(" \u{b7} ")
}

/// `held`: the pull request that the panel of the step's agent holds.
pub fn opens(step: &PlanStep, held: Option<&str>) -> Opens {
    let agent = step.session_id.clone();
    if let (Some(agent), Some(worker)) = (&agent, &step.worker) {
        return Opens::Worker(agent.clone(), worker.clone());
    }
    if let Some(link) = &step.link {
        let url = link.url.clone().filter(|u| u.starts_with("https://"));
        let pull = matches!(link.kind, PlanLinkKind::Pull | PlanLinkKind::Check);
        // One agent has several pull requests over time: the panel shows only one.
        let in_panel = pull
            && match (&url, held) {
                (Some(url), Some(held)) => same_pull(url, held),
                _ => false,
            };
        match (&agent, url) {
            (Some(agent), _) if in_panel => return Opens::Pull(agent.clone()),
            (_, Some(url)) => return Opens::Url(url),
            _ => {}
        }
    }
    agent.map_or(Opens::Nothing, Opens::Agent)
}

/// How many steps come from where, for the legend.
pub fn source_counts(plan: &Plan) -> Vec<(&'static str, usize)> {
    use StepSource::*;
    let kinds: [(&str, &[StepSource]); 7] = [
        ("Stated by an agent", &[Stated]),
        ("Agent\u{2019}s own list", &[List]),
        ("Agents", &[Session]),
        ("Subagents", &[Worker]),
        ("Pull requests, checks", &[Pull, Check]),
        ("Tags, releases", &[Tag, Release]),
        ("Set by you", &[Owner]),
    ];
    kinds
        .into_iter()
        .map(|(word, sources)| {
            let n = plan
                .groups
                .iter()
                .flat_map(|g| &g.goals)
                .flat_map(|g| &g.steps)
                .filter(|s| sources.contains(&s.source))
                .count();
            (word, n)
        })
        .filter(|(_, n)| *n > 0)
        .collect()
}

fn goal<'a>(plan: &'a Plan, id: &str) -> Option<(&'a PlanGroup, &'a PlanGoal)> {
    plan.groups
        .iter()
        .find_map(|group| Some((group, group.goals.iter().find(|g| g.id == id)?)))
}

/// A goal dropped onto a goal: its agents work for that one.
pub fn drop_on_goal(plan: &Plan, dragged: &str, target: &str) -> Vec<PlanEdit> {
    let (Some((_, from)), Some((_, to))) = (goal(plan, dragged), goal(plan, target)) else {
        return vec![];
    };
    if dragged == target {
        return vec![];
    }
    from.session_ids
        .iter()
        .filter(|id| !to.session_ids.contains(id))
        .map(|id| PlanEdit::Assign {
            session_id: id.clone(),
            goal: target.to_string(),
        })
        .collect()
}

/// A goal dropped onto a group moves there. A project's group is made by itself.
pub fn drop_on_group(plan: &Plan, dragged: &str, target: &str) -> Vec<PlanEdit> {
    let into = plan.groups.iter().find(|g| g.id == target);
    match (goal(plan, dragged), into) {
        (Some((from, _)), Some(into))
            if from.id != into.id && into.source != PlanSource::Project =>
        {
            vec![PlanEdit::Move {
                id: dragged.to_string(),
                group: Some(target.to_string()),
                before: None,
            }]
        }
        _ => vec![],
    }
}

/// What the mark of "Plan" counts: what the plan lists under "Waits for you".
pub fn waits_mark(state: &AppState) -> usize {
    state.plan.as_deref().map_or(0, |plan| plan.waits.len())
}

/// The words of a later Core that this app does not know, by where they stand.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Unknown {
    /// Of steps, by goal and step.
    states: HashMap<(String, String), String>,
    sources: HashMap<(String, String), String>,
    said: HashMap<(String, String), String>,
    /// By their place in the list.
    changes: HashMap<usize, String>,
    waits: HashMap<usize, String>,
}

/// A plan as the app holds it. Where Core used a word that this app does not know, the plan has a
/// stand-in and the word is kept here.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Read {
    plan: Plan,
    unknown: Unknown,
    /// Goes up with every plan that is kept.
    pub number: u64,
}

impl std::ops::Deref for Read {
    type Target = Plan;
    fn deref(&self) -> &Plan {
        &self.plan
    }
}

impl Read {
    /// Whether both show the same.
    pub fn same(&self, other: &Read) -> bool {
        self.plan == other.plan && self.unknown == other.unknown
    }

    pub fn state_unknown(&self, goal: &str, step: &str) -> Option<&str> {
        self.unknown
            .states
            .get(&key(goal, step))
            .map(String::as_str)
    }

    pub fn wait_word(&self, at: usize) -> Option<&str> {
        self.unknown.waits.get(&at).map(String::as_str)
    }

    pub fn source_word(&self, goal: &str, step: &PlanStep) -> String {
        let unknown = self.unknown.sources.get(&key(goal, &step.id));
        unknown.map_or_else(|| source_word(step.source).to_string(), String::clone)
    }

    pub fn step_detail(
        &self,
        goal: &str,
        step: &PlanStep,
        agent: Option<(&str, SessionState)>,
        now: Now,
    ) -> String {
        let id = key(goal, &step.id);
        let said = self.unknown.said.get(&id);
        let mut detail = match self.unknown.states.get(&id) {
            Some(word) => {
                let mut parts = vec![match step.since {
                    Some(at) => format!("{word} {}", when(at, now)),
                    None => word.clone(),
                }];
                parts.extend(step.note.as_deref().map(|note| plain(note, 120)));
                parts.join(" \u{b7} ")
            }
            None => step_detail(step, agent, now),
        };
        if let Some(word) = said {
            detail = format!("{detail} \u{b7} the agent said {word}");
        }
        detail
    }

    /// How many steps come from where, for the legend; a source unknown here by its own word.
    pub fn source_counts(&self) -> Vec<(&str, usize)> {
        let mut known = self.plan.clone();
        for goal in known.groups.iter_mut().flat_map(|g| &mut g.goals) {
            let id = &goal.id;
            goal.steps
                .retain(|s| !self.unknown.sources.contains_key(&key(id, &s.id)));
        }
        let mut counts: Vec<(&str, usize)> = source_counts(&known);
        let mut others: Vec<&str> = self.unknown.sources.values().map(String::as_str).collect();
        others.sort_unstable();
        for word in others {
            match counts.iter_mut().find(|c| c.0 == word) {
                Some(count) => count.1 += 1,
                None => counts.push((word, 1)),
            }
        }
        counts
    }

    pub fn change_detail(&self, at: usize, now: Now) -> String {
        let Some(change) = self.plan.changes.get(at) else {
            return String::new();
        };
        let detail = change_detail(&self.plan, change, now);
        match self.unknown.changes.get(&at) {
            // The word of the state comes first.
            Some(word) => match detail.split_once(" \u{b7} ") {
                Some((_, rest)) => format!("{word} \u{b7} {rest}"),
                None => word.clone(),
            },
            None => detail,
        }
    }

    pub fn since_line(&self, now: Now) -> Option<String> {
        since(&self.plan, now, &self.unknown.changes)
    }
}

fn key(goal: &str, step: &str) -> (String, String) {
    (goal.to_string(), step.to_string())
}

/// Puts `stand_in` where the word at `field` is not one of `T`, and gives that word.
pub(crate) fn replace_unknown<T: serde::de::DeserializeOwned>(
    of: &mut Value,
    field: &str,
    stand_in: &str,
) -> Option<String> {
    let value = of.get_mut(field)?;
    if T::deserialize(&*value).is_ok() {
        return None;
    }
    let word = plain(&value.as_str()?.replace('_', " "), 40);
    *value = json!(stand_in);
    Some(word)
}

pub(crate) fn each<'a>(of: &'a mut Value, field: &str) -> impl Iterator<Item = &'a mut Value> {
    let list = of.get_mut(field).and_then(Value::as_array_mut);
    list.into_iter().flatten()
}

/// Takes out what this app does not know, so that one new word does not break the whole plan.
fn stand_ins(plan: &mut Value) -> Unknown {
    let mut unknown = Unknown::default();
    for group in each(plan, "groups") {
        replace_unknown::<PlanSource>(group, "source", "stated");
        for goal in each(group, "goals") {
            replace_unknown::<PlanSource>(goal, "source", "stated");
            let goal_id = goal["id"].as_str().unwrap_or_default().to_string();
            for step in each(goal, "steps") {
                let id = key(&goal_id, step["id"].as_str().unwrap_or_default());
                // "skipped": no count leads to it.
                if let Some(word) = replace_unknown::<PlanState>(step, "state", "skipped") {
                    unknown.states.insert(id.clone(), word);
                }
                if let Some(word) = replace_unknown::<StepSource>(step, "source", "stated") {
                    unknown.sources.insert(id.clone(), word);
                }
                let said = step.get_mut("said").filter(|s| s.is_object());
                if let Some(word) =
                    said.and_then(|s| replace_unknown::<PlanState>(s, "state", "skipped"))
                {
                    unknown.said.insert(id, word);
                    step["said"] = Value::Null;
                }
                let link = step.get("link").and_then(|l| l.get("kind"));
                if link.is_some_and(|kind| PlanLinkKind::deserialize(kind).is_err()) {
                    step["link"] = Value::Null;
                }
            }
        }
    }
    for (at, change) in each(plan, "changes").enumerate() {
        replace_unknown::<PlanState>(change, "from", "skipped");
        if let Some(word) = replace_unknown::<PlanState>(change, "to", "skipped") {
            unknown.changes.insert(at, word);
        }
    }
    for (at, wait) in each(plan, "waits").enumerate() {
        if let Some(word) = replace_unknown::<PlanWaitKind>(wait, "kind", "question") {
            unknown.waits.insert(at, word);
        }
    }
    unknown
}

/// The answer of `plan.*`. A count that is not there is 0.
pub fn read(mut value: Value) -> Result<Read, String> {
    if let Some(plan) = value.as_object_mut() {
        let counts = plan.entry("counts").or_insert_with(|| json!({}));
        if let Some(counts) = counts.as_object_mut() {
            for key in ["done", "running", "waiting", "failed", "todo", "skipped"] {
                counts.entry(key).or_insert(json!(0));
            }
        }
    }
    let unknown = stand_ins(&mut value);
    let plan = serde_json::from_value(value);
    let plan = plan.map_err(|e| format!("The plan could not be read: {e}"))?;
    Ok(Read {
        plan,
        unknown,
        number: 0,
    })
}

/// What the counts leave out: said to run or wait, by an agent that does not work.
pub fn stale_words(stale: u32) -> Option<String> {
    match stale {
        0 => None,
        1 => Some("1 said running, its agent stopped".into()),
        n => Some(format!("{n} said running, their agents stopped")),
    }
}

/// The groups as the screen lists them: those that are all finished come last.
pub fn ordered_groups(plan: &Plan) -> Vec<&PlanGroup> {
    let mut groups: Vec<&PlanGroup> = plan.groups.iter().collect();
    groups.sort_by_key(|g| !g.goals.is_empty() && g.goals.iter().all(|g| g.folded));
    groups
}

/// The goals of a group as the screen lists them: the present work before what is finished.
pub fn ordered_goals(group: &PlanGroup) -> Vec<&PlanGoal> {
    let mut goals: Vec<&PlanGoal> = group.goals.iter().collect();
    goals.sort_by_key(|g| g.folded);
    goals
}

/// The step a count leads to: the first of that state after `after`, round again at the end.
/// What a stale step said does not count.
pub fn next_step(
    plan: &Plan,
    state: PlanState,
    after: Option<&(String, String)>,
) -> Option<(String, String)> {
    next_where(plan, |step| step.state == state && !step.stale, after)
}

/// The same for the steps whose agent stopped.
pub fn next_stale(plan: &Plan, after: Option<&(String, String)>) -> Option<(String, String)> {
    next_where(plan, |step| step.stale, after)
}

/// Hidden goals count only when there is no other.
fn next_where(
    plan: &Plan,
    is: impl Fn(&PlanStep) -> bool,
    after: Option<&(String, String)>,
) -> Option<(String, String)> {
    let steps = |hidden: bool| -> Vec<(&PlanGoal, &PlanStep)> {
        ordered_groups(plan)
            .into_iter()
            .flat_map(ordered_goals)
            .filter(|g| hidden || !g.hidden)
            .flat_map(|g| g.steps.iter().map(move |s| (g, s)))
            .collect()
    };
    let mut all = steps(false);
    if !all.iter().any(|(_, s)| is(s)) {
        all = steps(true);
    }
    let start = after
        .and_then(|(goal, step)| all.iter().position(|(g, s)| g.id == *goal && s.id == *step))
        .map_or(0, |at| at + 1);
    let mut round = all.iter().cycle().skip(start).take(all.len());
    let found = round.find(|(_, s)| is(s));
    found.map(|(g, s)| (g.id.clone(), s.id.clone()))
}

pub fn has_step(plan: &Plan, goal_id: &str, step: &str) -> bool {
    goal(plan, goal_id).is_some_and(|(_, g)| g.steps.iter().any(|s| s.id == step))
}

/// What a closed goal says beside "1 of 3".
pub fn closed_words(goal: &PlanGoal) -> String {
    let count = |wanted: fn(&PlanStep) -> bool| goal.steps.iter().filter(|s| wanted(s)).count();
    let failed = count(|s| s.state == PlanState::Failed);
    let yours = count(|s| {
        s.state == PlanState::Waiting && !s.stale && s.waiting_for.as_deref() == Some("you")
    });
    let mut parts = vec![];
    if failed > 0 {
        parts.push(format!("{failed} failed"));
    }
    if yours > 0 {
        let wait = if yours == 1 { "waits" } else { "wait" };
        parts.push(format!("{yours} {wait} for you"));
    }
    parts.join(" \u{b7} ")
}

/// Whether `url` is of the pull request at `held`, or of a page of it.
pub fn same_pull(url: &str, held: &str) -> bool {
    let held = held.trim_end_matches('/');
    url.strip_prefix(held)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/') || rest.starts_with('#'))
}
