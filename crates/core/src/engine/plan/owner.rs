//! What the owner added to the plan: groups and goals of their own, names, order, what is hidden,
//! which agent works for which goal, and a step's state set by hand. It arranges what is shown;
//! no agent is told of it.

use super::*;
use switchyard_proto::PlanEdit;

/// Groups and goals that the owner can make.
const MOST: usize = 500;
const OWN_GROUP: &str = "og:";
const OWN_GOAL: &str = "o:";

#[derive(Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Owner {
    next: u32,
    groups: Vec<Made>,
    goals: Vec<Made>,
    /// Of what agents and projects name.
    renames: BTreeMap<String, String>,
    hidden: BTreeSet<String>,
    /// Goal to the group it was moved into.
    placed: BTreeMap<String, String>,
    /// The order of the groups (under "") and of the goals of each group.
    orders: BTreeMap<String, Vec<String>>,
    /// Session to the goal it works for.
    assigned: BTreeMap<String, String>,
    /// Steps set by hand, by their history's key.
    set: BTreeMap<String, PlanState>,
    /// The finished steps of assigned agents, as last seen.
    finished: BTreeMap<String, (String, Vec<PlanStep>)>,
    /// Those of agents that were removed, by goal.
    left: BTreeMap<String, Vec<PlanStep>>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Made {
    id: String,
    title: String,
    /// Of a goal.
    #[serde(default)]
    group: String,
    /// What that group was last called.
    #[serde(default)]
    group_title: String,
}

/// Puts `items` in the order the owner gave; what has none keeps its place at the end.
fn ordered<T>(items: &mut [T], order: Option<&Vec<String>>, id: impl Fn(&T) -> &str) {
    let Some(order) = order else { return };
    items.sort_by_key(|item| {
        let at = order.iter().position(|o| o == id(item));
        at.unwrap_or(order.len())
    });
}

/// The one agent whose own goal this is, before anything was arranged.
fn of_one(goal: &PlanGoal) -> Option<&str> {
    match goal.session_ids.as_slice() {
        [session] => Some(session),
        _ => None,
    }
}

fn goals(groups: &[PlanGroup]) -> impl Iterator<Item = &PlanGoal> {
    groups.iter().flat_map(|g| &g.goals)
}

impl Owner {
    /// The groups with all that the owner added. `present`: the agents that are there.
    pub(super) fn arrange(
        &mut self,
        mut groups: Vec<PlanGroup>,
        present: &HashSet<&str>,
        marks: &mut BTreeMap<String, Mark>,
        now: DateTime<Utc>,
    ) -> Vec<PlanGroup> {
        for made in &self.groups {
            groups.push(PlanGroup {
                id: made.id.clone(),
                title: made.title.clone(),
                source: PlanSource::Owner,
                goals: Vec::new(),
            });
        }
        for made in &mut self.goals {
            let at = match groups.iter().position(|g| g.id == made.group) {
                Some(at) => {
                    made.group_title = groups[at].title.clone();
                    at
                }
                // Its group is gone: it stays, in one of its own with the old title.
                None => {
                    groups.push(PlanGroup {
                        id: made.group.clone(),
                        title: made.group_title.clone(),
                        source: PlanSource::Owner,
                        goals: Vec::new(),
                    });
                    groups.len() - 1
                }
            };
            let id = made.id.clone();
            let mut goal = goal(id, made.title.clone(), PlanSource::Owner, "");
            goal.session_ids.clear();
            groups[at].goals.push(goal);
        }
        self.removed(present, marks, now);
        self.gather(&mut groups);
        for (id, steps) in &self.left {
            let mut all = groups.iter_mut().flat_map(|g| &mut g.goals);
            if let Some(goal) = all.find(|g| g.id == *id) {
                goal.steps.extend(steps.iter().cloned());
            }
        }
        self.place(&mut groups);
        for group in &mut groups {
            if let Some(name) = self.renames.get(&group.id) {
                group.title = name.clone();
            }
            let group_hidden = self.hidden.contains(&group.id);
            for goal in &mut group.goals {
                if let Some(name) = self.renames.get(&goal.id) {
                    goal.title = name.clone();
                }
                goal.hidden = group_hidden || self.hidden.contains(&goal.id);
                for step in &mut goal.steps {
                    self.by_hand(&goal.id, step);
                }
            }
            ordered(&mut group.goals, self.orders.get(&group.id), |g| &g.id);
        }
        groups.retain(|g| !g.goals.is_empty() || g.source == PlanSource::Owner);
        ordered(&mut groups, self.orders.get(""), |g| &g.id);
        self.remember(&groups);
        groups
    }

    /// An agent that is gone leaves what it finished in the owner's goal.
    fn removed(
        &mut self,
        present: &HashSet<&str>,
        marks: &mut BTreeMap<String, Mark>,
        now: DateTime<Utc>,
    ) {
        let gone: Vec<String> = self
            .assigned
            .keys()
            .chain(self.finished.keys())
            .filter(|s| !present.contains(s.as_str()))
            .cloned()
            .collect();
        for session in gone {
            self.assigned.remove(&session);
            let Some((goal, mut steps)) = self.finished.remove(&session) else {
                continue;
            };
            for step in &mut steps {
                // It was finished before: that it stays is not news.
                let since = marks.get(&key(&goal, step)).map(|mark| mark.since);
                let since = since.unwrap_or(now);
                step.session_id = None;
                let state = step.state;
                marks.insert(key(&goal, step), Mark { state, since });
            }
            self.left.entry(goal).or_default().extend(steps);
        }
    }

    /// The goals of an assigned agent become part of the goal it works for.
    fn gather(&mut self, groups: &mut [PlanGroup]) {
        // What an assigned agent's own goal stands for.
        let mut moved: HashMap<&str, &str> = HashMap::new();
        for goal in goals(groups) {
            if let Some(session) = of_one(goal).filter(|s| self.assigned.contains_key(*s)) {
                moved.insert(&goal.id, session);
            }
        }
        let mut targets: BTreeMap<String, String> = BTreeMap::new();
        for (session, goal) in &self.assigned {
            let mut goal = goal.as_str();
            // A goal of an agent that itself works for another stands for that one.
            for _ in 0..self.assigned.len() {
                match moved.get(goal) {
                    Some(other) if *other != session => goal = &self.assigned[*other],
                    _ => break,
                }
            }
            let there = goals(groups).any(|g| g.id == goal) && !moved.contains_key(goal);
            if there {
                targets.insert(session.clone(), goal.to_string());
            }
        }
        // In the order of the agents, not of their ids.
        let mut taken: Vec<(String, Vec<PlanStep>)> = Vec::new();
        for group in groups.iter_mut() {
            group.goals.retain_mut(|goal| {
                let session = of_one(goal).filter(|s| targets.contains_key(*s));
                let Some(session) = session.map(str::to_string) else {
                    return true;
                };
                let at = match taken.iter().position(|(s, _)| *s == session) {
                    Some(at) => at,
                    None => {
                        taken.push((session.clone(), Vec::new()));
                        taken.len() - 1
                    }
                };
                for mut step in goal.steps.drain(..) {
                    step.id = format!("{session}:{}", step.id);
                    taken[at].1.push(step);
                }
                false
            });
        }
        for (session, steps) in taken {
            let target = &targets[&session];
            let mut all = groups.iter_mut().flat_map(|g| &mut g.goals);
            if let Some(goal) = all.find(|g| g.id == *target) {
                goal.session_ids.push(session);
                goal.steps.extend(steps);
            }
        }
    }

    /// Keeps the finished steps of the agents that work for the owner's goals, for the day one
    /// is removed. One that is not seen for a moment, as a pull request after a restart, stays.
    fn remember(&mut self, groups: &[PlanGroup]) {
        for (session, target) in &self.assigned {
            if !target.starts_with(OWN_GOAL) {
                continue;
            }
            let Some(goal) = goals(groups).find(|g| g.id == *target) else {
                continue;
            };
            let entry = self.finished.entry(session.clone()).or_default();
            if entry.0 != *target {
                *entry = (target.clone(), Vec::new());
            }
            let theirs = goal.steps.iter();
            for step in theirs.filter(|s| s.session_id.as_deref() == Some(session)) {
                let at = entry.1.iter().position(|s| s.id == step.id);
                match (step.state == PlanState::Done, at) {
                    (true, None) => entry.1.push(step.clone()),
                    (true, Some(at)) => entry.1[at] = step.clone(),
                    (false, Some(at)) => {
                        entry.1.remove(at);
                    }
                    (false, None) => {}
                }
            }
        }
    }

    fn place(&self, groups: &mut [PlanGroup]) {
        for (id, target) in &self.placed {
            if !groups.iter().any(|g| g.id == *target) {
                continue;
            }
            let from = groups.iter_mut().find_map(|g| {
                if g.id == *target {
                    return None;
                }
                let at = g.goals.iter().position(|goal| goal.id == *id)?;
                Some(g.goals.remove(at))
            });
            if let Some(goal) = from {
                if let Some(group) = groups.iter_mut().find(|g| g.id == *target) {
                    group.goals.push(goal);
                }
            }
        }
    }

    fn by_hand(&self, goal: &str, step: &mut PlanStep) {
        let Some(state) = self.set.get(&key(goal, step)) else {
            return;
        };
        step.state = *state;
        step.source = StepSource::Owner;
        step.note = Some("set by you".into());
        step.waiting_for = (*state == PlanState::Waiting).then(|| "you".into());
        step.stale = false;
    }

    fn id(&mut self, kind: &str) -> String {
        self.next += 1;
        format!("{kind}{}", self.next)
    }

    /// One change, against the plan as it stands.
    pub(super) fn edit(&mut self, edit: PlanEdit, plan: &Plan) -> Result<(), RpcError> {
        let group = |id: &str| plan.groups.iter().find(|g| g.id == id);
        let goal = |id: &str| goals(&plan.groups).find(|g| g.id == id);
        let known = |id: &str| {
            (group(id).is_some() || goal(id).is_some())
                .then_some(())
                .ok_or_else(|| not_found("group or goal"))
        };
        match edit {
            PlanEdit::AddGroup { title } => {
                let title = title_of(&title)?;
                self.room()?;
                let id = self.id(OWN_GROUP);
                let group = String::new();
                self.groups.push(Made {
                    id,
                    title,
                    group,
                    group_title: String::new(),
                });
            }
            PlanEdit::AddGoal { group: into, title } => {
                let title = title_of(&title)?;
                self.room()?;
                let of = group(&into).ok_or_else(|| not_found("group"))?;
                let group_title = of.title.clone();
                let id = self.id(OWN_GOAL);
                // A goal of the owner stays in a group of the owner or of a project.
                self.goals.push(Made {
                    id,
                    title,
                    group: into,
                    group_title,
                });
            }
            PlanEdit::Rename { id, title } => {
                let title = title_of(&title)?;
                known(&id)?;
                let mut made = self.groups.iter_mut().chain(&mut self.goals);
                match made.find(|m| m.id == id) {
                    Some(made) => made.title = title,
                    None => {
                        self.renames.insert(id, title);
                    }
                }
            }
            PlanEdit::Move {
                id,
                group: into,
                before,
            } => self.move_to(id, into, before, plan)?,
            PlanEdit::Assign {
                session_id,
                goal: to,
            } => {
                let to = goal(&to).ok_or_else(|| not_found("goal"))?;
                // To its own goal: it is on its own.
                if to.session_ids == [session_id.clone()] && to.source != PlanSource::Owner {
                    self.assigned.remove(&session_id);
                } else {
                    self.assigned.insert(session_id.clone(), to.id.clone());
                }
                self.finished.remove(&session_id);
            }
            PlanEdit::Unassign { session_id } => {
                self.assigned.remove(&session_id);
                self.finished.remove(&session_id);
            }
            PlanEdit::Hide { id } => {
                known(&id)?;
                self.hidden.insert(id);
            }
            PlanEdit::Show { id } => {
                known(&id)?;
                self.hidden.remove(&id);
            }
            PlanEdit::SetStep {
                goal: of,
                step,
                state,
            } => {
                let goal = goal(&of).ok_or_else(|| not_found("goal"))?;
                let step = goal.steps.iter().find(|s| s.id == step);
                let key = key(&of, step.ok_or_else(|| not_found("step"))?);
                match state {
                    Some(state) => self.set.insert(key, state),
                    None => self.set.remove(&key),
                };
            }
            PlanEdit::Delete { id } => {
                known(&id)?;
                // A group that only still stands for the owner's goals in it.
                let left = group(&id).is_some_and(|g| g.source == PlanSource::Owner);
                if !left && !id.starts_with(OWN_GOAL) {
                    return Err(conflict(
                        "Only what you added can be deleted; hide it instead",
                    ));
                }
                self.delete(&id);
            }
        }
        Ok(())
    }

    fn room(&self) -> Result<(), RpcError> {
        match self.groups.len() + self.goals.len() < MOST {
            true => Ok(()),
            false => Err(conflict(
                "There are 500 groups and goals of your own already",
            )),
        }
    }

    fn move_to(
        &mut self,
        id: String,
        into: Option<String>,
        before: Option<String>,
        plan: &Plan,
    ) -> Result<(), RpcError> {
        let holds = |goal: &str| {
            plan.groups
                .iter()
                .find(|g| g.goals.iter().any(|x| x.id == goal))
        };
        let (container, mut order) = if plan.groups.iter().any(|g| g.id == id) {
            let order: Vec<String> = plan.groups.iter().map(|g| g.id.clone()).collect();
            (String::new(), order)
        } else {
            let from = holds(&id).ok_or_else(|| not_found("group or goal"))?;
            let to = match (&into, &before) {
                (Some(into), _) => plan.groups.iter().find(|g| g.id == *into),
                (None, Some(before)) => holds(before),
                (None, None) => Some(from),
            };
            let to = to.ok_or_else(|| not_found("group"))?;
            if to.id != from.id {
                match self.goals.iter_mut().find(|g| g.id == id) {
                    Some(made) => made.group = to.id.clone(),
                    None => {
                        self.placed.insert(id.clone(), to.id.clone());
                    }
                }
            }
            let order = to.goals.iter().map(|g| g.id.clone()).collect();
            (to.id.clone(), order)
        };
        order.retain(|o| *o != id);
        let at = match &before {
            Some(before) => order
                .iter()
                .position(|o| o == before)
                .ok_or_else(|| not_found("what to move before"))?,
            None => order.len(),
        };
        order.insert(at, id);
        self.orders.insert(container, order);
        Ok(())
    }

    fn delete(&mut self, id: &str) {
        let goals: Vec<String> = self
            .goals
            .iter()
            .filter(|g| g.id == id || g.group == id)
            .map(|g| g.id.clone())
            .collect();
        self.goals.retain(|g| !goals.contains(&g.id));
        self.groups.retain(|g| g.id != id);
        self.assigned.retain(|_, goal| !goals.contains(goal));
        self.finished.retain(|_, (goal, _)| !goals.contains(goal));
        self.left.retain(|goal, _| !goals.contains(goal));
        self.placed.retain(|_, group| group != id);
        self.orders.remove(id);
        for gone in goals.iter().map(String::as_str).chain([id]) {
            self.hidden.remove(gone);
        }
    }
}

fn title_of(title: &str) -> Result<String, RpcError> {
    let title = text::plain(title);
    if title.is_empty() {
        return Err(refused("title".into(), "it is empty".into()));
    }
    Ok(text::cut(&title, stated::TITLE))
}

impl Engine {
    pub(in crate::engine) fn plan_edit(&self, edit: PlanEdit) -> ApiResult {
        if let PlanEdit::Assign { session_id, .. } = &edit {
            self.session(session_id)?;
        }
        // Against the plan as it stands now.
        let plan = self.plan_refresh()?;
        self.plan.kept.lock().unwrap().owner.edit(edit, &plan)?;
        self.plan_keep();
        to_value(&self.plan_refresh()?)
    }
}
