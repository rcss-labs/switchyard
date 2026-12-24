//! What `yard plan set` sends: read by hand, so that a refusal names the place.

use super::text;
use serde_json::Value;
use std::collections::HashSet;
use switchyard_proto::{PlanState, PullRef, StatedGoal, StatedGroup, StatedPlan, StatedStep};

/// Room for 2000 steps with full titles; a Runner passes lines of up to this and a little more.
pub(super) const BYTES: usize = 1_000_000;
const GROUPS: usize = 20;
const GOALS: usize = 200;
const STEPS: usize = 2000;
pub(super) const TITLE: usize = 200;
pub(super) const NOTE: usize = 500;

/// Where and why.
pub(super) type Refused = (String, String);

#[derive(Default)]
struct Seen {
    groups: HashSet<String>,
    goals: HashSet<String>,
    steps: HashSet<String>,
}

fn refused<T>(path: impl Into<String>, reason: impl Into<String>) -> Result<T, Refused> {
    Err((path.into(), reason.into()))
}

/// A text of an agent: one line, as typed, and not longer than `most` characters.
pub(super) fn said(value: &Value, path: &str, most: usize) -> Result<String, Refused> {
    let Some(given) = value.as_str() else {
        return refused(path, "a text is expected");
    };
    let plain = text::plain(given);
    if plain.chars().count() > most {
        return refused(path, format!("at most {most} characters"));
    }
    if plain.is_empty() {
        return refused(path, "it is empty");
    }
    Ok(plain)
}

fn maybe(value: &Value, path: &str, most: usize) -> Result<Option<String>, Refused> {
    match value {
        Value::Null => Ok(None),
        Value::String(s) if text::plain(s).is_empty() => Ok(None),
        given => said(given, path, most).map(Some),
    }
}

fn list<'a>(value: &'a Value, path: &str) -> Result<&'a [Value], Refused> {
    match value.as_array() {
        Some(list) => Ok(list),
        None => refused(path, "a list is expected"),
    }
}

/// `id` and `title` of a group, goal or step; the id is new among its kind.
fn named(
    value: &Value,
    path: &str,
    seen: &mut HashSet<String>,
    most: usize,
) -> Result<(String, String), Refused> {
    if !value.is_object() {
        return refused(path, "an object is expected");
    }
    let id_at = format!("{path}.id");
    let id = match &value["id"] {
        Value::Number(n) => n.to_string(),
        other => said(other, &id_at, TITLE)?,
    };
    if !seen.insert(id.clone()) {
        return refused(id_at, "this id is used twice");
    }
    if seen.len() > most {
        return refused(path, format!("at most {most}"));
    }
    let title = said(&value["title"], &format!("{path}.title"), TITLE)?;
    Ok((id, title))
}

fn step(value: &Value, path: &str, seen: &mut Seen) -> Result<StatedStep, Refused> {
    let (id, title) = named(value, path, &mut seen.steps, STEPS)?;
    let at = |field: &str| format!("{path}.{field}");
    let state: PlanState = match serde_json::from_value(value["state"].clone()) {
        Ok(state) => state,
        Err(_) => {
            return refused(
                at("state"),
                "one of todo, running, waiting, done, failed, skipped",
            )
        }
    };
    let pull = match &value["pull"] {
        Value::Null => None,
        Value::Number(n) if n.as_u64().is_some() => n.as_u64().map(PullRef::Number),
        given @ Value::String(_) => Some(PullRef::Url(said(given, &at("pull"), NOTE)?)),
        _ => return refused(at("pull"), "a number or an address is expected"),
    };
    Ok(StatedStep {
        id,
        title,
        state,
        by: maybe(&value["by"], &at("by"), TITLE)?,
        waiting_for: maybe(&value["waiting_for"], &at("waiting_for"), TITLE)?,
        note: maybe(&value["note"], &at("note"), NOTE)?,
        pull,
        tag: maybe(&value["tag"], &at("tag"), TITLE)?,
        release: maybe(&value["release"], &at("release"), TITLE)?,
    })
}

fn goal(value: &Value, path: &str, seen: &mut Seen) -> Result<StatedGoal, Refused> {
    let (id, title) = named(value, path, &mut seen.goals, GOALS)?;
    let at = format!("{path}.steps");
    let steps = list(&value["steps"], &at)?
        .iter()
        .enumerate()
        .map(|(n, v)| step(v, &format!("{at}[{n}]"), seen))
        .collect::<Result<_, _>>()?;
    Ok(StatedGoal { id, title, steps })
}

fn goals(value: &Value, path: &str, seen: &mut Seen) -> Result<Vec<StatedGoal>, Refused> {
    list(value, path)?
        .iter()
        .enumerate()
        .map(|(n, v)| goal(v, &format!("{path}[{n}]"), seen))
        .collect()
}

/// The step at which a plan that is too long passes the limit.
fn too_long_at(value: &Value) -> String {
    let goals: Vec<(String, &Value)> = match value["groups"].as_array() {
        Some(groups) => groups
            .iter()
            .enumerate()
            .flat_map(|(g, group)| {
                let goals = group["goals"].as_array().into_iter().flatten();
                goals
                    .enumerate()
                    .map(move |(n, goal)| (format!("groups[{g}].goals[{n}]"), goal))
            })
            .collect(),
        None => value["goals"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
            .map(|(n, goal)| (format!("goals[{n}]"), goal))
            .collect(),
    };
    let mut length = 0;
    let mut last = String::new();
    for (path, goal) in goals {
        for (n, step) in goal["steps"].as_array().into_iter().flatten().enumerate() {
            length += step.to_string().len();
            last = format!("{path}.steps[{n}]");
            if length > BYTES {
                return last;
            }
        }
    }
    last
}

/// The whole plan, or nothing of it. A plan of goals alone is one group without id and title,
/// which is shown under the agent's name.
pub(super) fn read(value: &Value) -> Result<StatedPlan, Refused> {
    if value.to_string().len() > BYTES {
        return refused(too_long_at(value), "the plan is over 1 MB from here on");
    }
    if !value.is_object() {
        return refused("", "an object with \"groups\" is expected");
    }
    let mut seen = Seen::default();
    if value["groups"].is_null() && value["goals"].is_array() {
        let goals = goals(&value["goals"], "goals", &mut seen)?;
        let group = StatedGroup {
            id: String::new(),
            title: String::new(),
            goals,
        };
        return Ok(StatedPlan {
            groups: vec![group],
        });
    }
    let groups = list(&value["groups"], "groups")?
        .iter()
        .enumerate()
        .map(|(n, v)| {
            let path = format!("groups[{n}]");
            let (id, title) = named(v, &path, &mut seen.groups, GROUPS)?;
            let goals = goals(&v["goals"], &format!("{path}.goals"), &mut seen)?;
            Ok(StatedGroup { id, title, goals })
        })
        .collect::<Result<_, Refused>>()?;
    Ok(StatedPlan { groups })
}
