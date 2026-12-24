//! The plan screen: what it says about the steps, the changes and the waits of `plan.get`. It only
//! counts steps: no percentage, no time left, no date of an end. Texts come from agents and are
//! plain text.

use crate::questions::screen::open_questions;
use crate::state::AppState;
use chrono::{DateTime, Duration, FixedOffset, Utc};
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

/// How long since then: "12 min", "3 h", "2 days".
pub fn ago(at: DateTime<Utc>, now: Now) -> String {
    let passed = now.with_timezone(&Utc) - at;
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
        let said = state_word(step.state);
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
    if let Some(note) = note {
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
    format!(
        "{} \u{b7} {} \u{b7} {}",
        counted(plan.groups.len(), "group"),
        counted(goals.len(), "goal"),
        counted(goals.iter().map(|g| g.steps.len()).sum(), "step"),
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
    let looked = ago(plan.seen_at?, now);
    if plan.changes.is_empty() {
        return Some(format!("Nothing changed since you looked {looked} ago."));
    }
    let count = |to: PlanState, yours: Option<bool>| {
        plan.changes
            .iter()
            .filter(|c| c.to == to && yours.is_none_or(|y| y == for_you(plan, c)))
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
        "Since you looked {looked} ago: {}.{more}",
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

pub fn opens(step: &PlanStep) -> Opens {
    let agent = step.session_id.clone();
    if let (Some(agent), Some(worker)) = (&agent, &step.worker) {
        return Opens::Worker(agent.clone(), worker.clone());
    }
    if let Some(link) = &step.link {
        let url = link.url.clone().filter(|u| u.starts_with("https://"));
        match (link.kind, &agent, url) {
            (PlanLinkKind::Pull | PlanLinkKind::Check, Some(agent), _) => {
                return Opens::Pull(agent.clone())
            }
            (_, _, Some(url)) => return Opens::Url(url),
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

/// What the mark of "Plan" counts: the open questions, which the app knows at any time, and the
/// other waits of the plan as it was last read.
pub fn waits_mark(state: &AppState) -> usize {
    let others = state.plan.as_deref().map_or(0, |plan| {
        let waits = plan.waits.iter();
        waits.filter(|w| w.kind != PlanWaitKind::Question).count()
    });
    open_questions(state).len() + others
}
