//! The plan one agent at a time: the cases of the KDE app's `tst_plan.cpp`, on the same busy plan.

mod common;

use app_core::plan::{self, Block, Left, Pick, ALL, NOBODY};
use app_core::state::AppState;
use app_core::testing::{busy_plan, sample_data, FakeData};
use chrono::Local;
use common::*;
use switchyard_proto::{PlanState, SessionState};

fn read(edit: impl FnOnce(&mut FakeData)) -> AppState {
    let mut data = sample_data();
    busy_plan(&mut data);
    edit(&mut data);
    let r = rig(data);
    start_and_load(&r);
    wait_for_state(&r.controller, "plan", |s| s.plan.is_some());
    r.controller.snapshot()
}

fn left(state: &AppState) -> Left {
    plan::left(state, state.plan.as_deref().unwrap(), false)
}

/// The left column as text: headings and "id 7/11 !1" lines.
fn listed(state: &AppState) -> Vec<String> {
    let left = left(state);
    let mut out = vec![format!("All agents {}/{}", left.done, left.total)];
    let mut group = None;
    for line in &left.agents {
        if group != Some(line.group) {
            group = Some(line.group);
            out.push(line.group.heading().to_string());
        }
        let mut text = line.id.clone();
        if let Some(count) = line.count() {
            text += &format!(" {count}");
        }
        if line.badge > 0 {
            text += &format!(" !{}", line.badge);
        }
        out.push(text);
    }
    if left.nobody {
        out.push("No agent".into());
    }
    out
}

/// A page as text: headings in capitals, goal names in brackets, then the steps' titles.
fn page(state: &AppState, agent: &str, done_open: bool, next_open: bool) -> Vec<String> {
    let read = state.plan.as_deref().unwrap();
    let mut out = vec![];
    for block in plan::page(read, agent, false, done_open, next_open) {
        match block {
            Block::Heading {
                section,
                count,
                skipped,
                ..
            } => {
                let mut text = section.title().to_uppercase();
                if let Some(count) = count {
                    text += &format!(" {count}");
                }
                if skipped > 0 {
                    text += &format!(" \u{b7} {skipped} SKIPPED");
                }
                out.push(text);
            }
            Block::Goal { goal, .. } => out.push(format!("[{}]", goal.title)),
            Block::Steps { steps, .. } => out.extend(steps.iter().map(|s| s.title.clone())),
            Block::Wait { wait, .. } => out.push(format!("? {}", wait.title)),
            Block::More { rest, open: false } => out.push(format!("{rest} more to come")),
            Block::More { .. } => out.push("Show less".into()),
            Block::Empty => out.push("No steps yet.".into()),
        }
    }
    out
}

fn head(state: &AppState, agent: &str) -> plan::Head {
    let now = Local::now().fixed_offset();
    plan::head(state, state.plan.as_deref().unwrap(), agent, false, now)
}

fn picked(state: &AppState, saved: Option<&str>) -> Pick {
    let mut pick = Pick::default();
    pick.read(&left(state), saved);
    pick
}

#[test]
fn the_agents_are_listed_by_what_they_need_with_their_own_counts() {
    let state = read(|_| {});
    assert_eq!(
        listed(&state),
        [
            "All agents 15/31",
            "Needs you",
            "helper 1/3 !2",
            "jenkins 1/3",
            "Working",
            "yum 7/11",
            "timeline 2/5",
            "eks 0/2",
            "state 0/1",
            "Finished",
            "docdb 2/2",
            "ami 2/2",
            "No agent"
        ]
    );
    let tones: Vec<_> = left(&state).agents.iter().map(|l| l.tone).collect();
    use plan::Tone::*;
    assert_eq!(
        tones,
        [Asks, Failed, Works, Works, Works, Works, Grey, Grey]
    );
}

#[test]
fn an_agents_page_holds_its_own_steps_in_order() {
    let state = read(|_| {});
    let review = "Final review of everything, on all three desktops and against a real Yumdrake";
    let folded = [
        "NOW",
        "[The screens of the three apps]",
        review,
        "NEXT",
        "[Release 0.1.20]",
        "What is new in 0.1.20",
        "Merge",
        "Release 0.1.20",
        "DONE 7",
    ];
    assert_eq!(page(&state, "yum", false, false), folded);
    // Under their two goals.
    assert_eq!(page(&state, "yum", true, false).len(), 9 + 7 + 2);
    let head = head(&state, "yum");
    assert_eq!(head.name, "Yumdrake in Switchyard");
    assert_eq!(
        head.line,
        "Claude \u{b7} switchyard \u{b7} working for 2 h 1 min"
    );
    assert!(head.ask && head.open && head.goal.is_none() && head.failure.is_none());
}

#[test]
fn a_shared_goal_gives_each_agent_its_steps() {
    let state = read(|_| {});
    assert_eq!(
        page(&state, "eks", false, false),
        ["NOW", "Autoscaling policy", "NEXT", "Plan in TerraDuckTel"]
    );
    assert_eq!(head(&state, "eks").goal.as_deref(), Some("cluster"));
    assert_eq!(
        page(&state, "state", false, false),
        ["NOW", "Move the state of the node group"]
    );
    assert_eq!(
        page(&state, NOBODY, false, false),
        ["NEXT", "[Clean up old scratch agents]", "List them"]
    );
    let nobody = head(&state, NOBODY);
    assert_eq!(nobody.name, "No agent");
    assert_eq!(nobody.line, "Goals that no agent works on");
    assert!(!nobody.open && !nobody.ask);
}

#[test]
fn what_waits_for_you_stands_first_and_once() {
    let state = read(|_| {});
    assert_eq!(picked(&state, None).current(), Some("helper"));
    assert_eq!(
        page(&state, "helper", false, false),
        [
            "WAITS FOR YOU 2",
            "? Answer the question in the terminal",
            "? Choose what to say about the redesign",
            "NEXT",
            "Publish with the release",
            "DONE 1"
        ]
    );
    let now = Local::now().fixed_offset();
    let read = state.plan.as_deref().unwrap();
    let question = plan::wait_card(&state, read, 0, now);
    assert_eq!(question.action, Some("Answer"));
    let step = plan::wait_card(&state, read, 1, now);
    assert_eq!(step.action, Some("Open"));
    // Core sends the note as the text: it is said once.
    assert_eq!(step.text, "Two wordings are ready.");
    assert_eq!(step.note, None);
    assert!(step.since.starts_with("since "), "{}", step.since);
    assert_eq!(
        page(&state, "jenkins", false, false),
        [
            "FAILED 1",
            "Pin the plugin versions",
            "NEXT",
            "Roll out the image",
            "DONE 1"
        ]
    );
    assert_eq!(
        head(&state, "jenkins").failure.as_deref(),
        Some("The agent's terminal ended with status 1.")
    );
}

#[test]
fn many_steps_to_come_are_folded() {
    let many = |n: usize| {
        read(move |data| {
            let plan = data.plan.as_mut().unwrap();
            let mut goal = plan.groups[0].goals[2].clone();
            let step = goal.steps[0].clone();
            goal.steps = (1..=n)
                .map(|i| {
                    let mut step = step.clone();
                    (step.id, step.title) = (i.to_string(), format!("Step {i}"));
                    step
                })
                .collect();
            plan.groups.truncate(1);
            plan.groups[0].goals = vec![goal];
            plan.waits.clear();
        })
    };
    let state = many(6);
    assert_eq!(
        page(&state, "yum", false, false),
        ["NEXT", "Step 1", "Step 2", "Step 3", "3 more to come"]
    );
    let open = page(&state, "yum", false, true);
    assert_eq!(open.len(), 8);
    assert_eq!(open.last().unwrap(), "Show less");
    // One more than is shown is not folded away.
    assert_eq!(page(&many(4), "yum", false, false).len(), 5);
}

#[test]
fn skipped_steps_are_done_but_not_counted_as_done_and_a_step_nobody_has_said_is_now() {
    let state = read(|data| {
        let steps = &mut data.plan.as_mut().unwrap().groups[0].goals[0].steps;
        steps[0].state = PlanState::Skipped;
    });
    assert!(page(&state, "yum", false, false).contains(&"DONE 6 \u{b7} 1 SKIPPED".to_string()));
    let state = read(|data| {
        data.plan.as_mut().unwrap().waits.clear();
    });
    assert_eq!(
        page(&state, "helper", false, false)[..2],
        ["NOW", "Choose what to say about the redesign"]
    );
}

#[test]
fn the_pick_is_kept_and_one_that_is_gone_falls_back() {
    let state = read(|_| {});
    let lines = left(&state);
    let mut pick = picked(&state, Some("timeline"));
    assert_eq!(pick.current(), Some("timeline"));
    pick.choose("yum");
    // It stays while the screen is open, whatever was saved before.
    pick.read(&lines, Some("timeline"));
    assert_eq!(pick.current(), Some("yum"));
    // Opened again: the saved one.
    pick.reopened();
    pick.read(&lines, Some("jenkins"));
    assert_eq!(pick.current(), Some("jenkins"));
    // A row that disappears falls back to the rule.
    pick.choose("gone");
    pick.read(&lines, Some("gone"));
    assert_eq!(pick.current(), Some("helper"));
}

#[test]
fn the_first_time_it_is_who_needs_the_owner_then_who_works_then_all() {
    let calm = |data: &mut FakeData| {
        data.plan.as_mut().unwrap().waits.clear();
        for session in &mut data.sessions {
            if matches!(session.id.as_str(), "jenkins" | "helper") {
                session.state = SessionState::Done;
                (session.question, session.waiting_reason) = (None, None);
            }
        }
    };
    assert_eq!(picked(&read(calm), None).current(), Some("yum"));
    let nobody_at_work = read(|data| {
        calm(data);
        for session in &mut data.sessions {
            session.state = SessionState::Done;
        }
    });
    let mut pick = picked(&nobody_at_work, None);
    assert_eq!(pick.current(), Some(ALL));
    // "All agents" by fallback: the rule is applied again at the next reading.
    pick.read(&left(&read(calm)), None);
    assert_eq!(pick.current(), Some("yum"));
}

#[test]
fn an_empty_plan_shows_all_agents() {
    let state = read(|data| {
        let plan = data.plan.as_mut().unwrap();
        plan.groups.clear();
        plan.waits.clear();
    });
    assert_eq!(listed(&state), ["All agents 0/0"]);
    assert_eq!(picked(&state, Some("yum")).current(), Some(ALL));
}

#[test]
fn an_agents_new_state_moves_its_line() {
    let state = read(|data| {
        data.sessions[0].state = SessionState::Failed;
    });
    assert_eq!(listed(&state)[3], "yum 7/11", "under \"Needs you\"");
    assert!(head(&state, "yum").line.ends_with("failed"));
}

#[test]
fn a_gone_agent_is_named_by_its_goal_and_hidden_goals_count_nowhere() {
    let state = read(|data| {
        data.sessions.retain(|s| s.id != "docdb");
        data.plan.as_mut().unwrap().groups[0].goals[4].hidden = true;
    });
    let lines = left(&state);
    let gone = lines.agents.iter().find(|l| l.id == "docdb").unwrap();
    assert_eq!(gone.name, "DocumentDB in dev");
    assert_eq!(gone.group.heading(), "Finished");
    assert!(lines.agents.iter().all(|l| l.id != "timeline"));
    assert_eq!(lines.total, 31 - 5);
    let head = head(&state, "docdb");
    assert_eq!(head.line, "This agent is gone");
    assert!(!head.open && !head.ask);
}

#[test]
fn on_its_own_page_a_step_says_neither_its_agent_nor_that_it_is_to_come() {
    let state = read(|_| {});
    let read = state.plan.as_deref().unwrap();
    let now = Local::now().fixed_offset();
    let words = |goal: &str, id: &str| {
        let goal = read
            .groups
            .iter()
            .flat_map(|g| &g.goals)
            .find(|g| g.id == goal);
        let goal = goal.unwrap();
        let step = goal.steps.iter().find(|s| s.id == id).unwrap();
        plan::own_step_words(&state, read, &goal.id, step, now)
    };
    assert_eq!(
        words("apps", "review"),
        "running \u{b7} Core reviewer \u{b7} 12 min"
    );
    assert_eq!(words("timeline", "dark"), "running \u{b7} 9 min");
    assert_eq!(words("ship", "merge"), "");
    assert!(words("image", "fix").starts_with("failed "));
}

#[test]
fn a_note_that_differs_from_the_text_is_said_too() {
    let state = read(|data| {
        data.plan.as_mut().unwrap().waits[1].text = Some("Pick one.".into());
    });
    let now = Local::now().fixed_offset();
    let card = plan::wait_card(&state, state.plan.as_deref().unwrap(), 1, now);
    assert_eq!(card.text, "Pick one.");
    assert_eq!(card.note.as_deref(), Some("Two wordings are ready."));
}

#[test]
fn open_is_offered_only_where_it_does_something() {
    let state = read(|data| data.sessions.retain(|s| s.id != "helper"));
    let now = Local::now().fixed_offset();
    let read = state.plan.as_deref().unwrap();
    for at in [0, 1] {
        let card = plan::wait_card(&state, read, at, now);
        assert_eq!(card.action, None);
        assert_eq!(card.why, Some("its agent is gone"));
    }
}

#[test]
fn every_questions_card_says_that_the_agent_asks() {
    let state = read(|_| {});
    let now = Local::now().fixed_offset();
    let read = state.plan.as_deref().unwrap();
    // The agent's name stands above its page already, and Core's title is that name.
    assert_eq!(plan::wait_card(&state, read, 0, now).title, "Asks you");
    let other = plan::wait_card(&state, read, 1, now);
    assert_eq!(other.title, "Choose what to say about the redesign");
}

#[test]
fn a_rows_spoken_name_says_its_group_count_and_waits() {
    let lines = left(&read(|_| {})).agents;
    assert_eq!(
        lines[0].spoken(),
        "Codex helper that writes the release notes of the next version, needs you, \
         1 of 3 done, 2 waiting for you"
    );
    assert_eq!(
        lines[7].spoken(),
        "Rotate the Packer base AMI in all three regions, finished, 2 of 2 done"
    );
}

#[test]
fn work_that_has_just_begun_is_just_working() {
    let state = read(|data| {
        let progress = data.sessions[0].progress.as_mut().unwrap();
        progress.working_since = Some(chrono::Utc::now());
    });
    assert!(head(&state, "yum").line.ends_with("\u{b7} working"));
}

#[test]
fn a_spoken_name_has_no_empty_parts() {
    assert_eq!(plan::spoken(&["Merge", "", ""]), "Merge");
    assert_eq!(
        plan::spoken(&["Merge", "done 07:40", "stated"]),
        "Merge. done 07:40. stated"
    );
}

#[test]
fn all_agents_is_spoken_in_words() {
    assert_eq!(left(&read(|_| {})).spoken(), "All agents, 15 of 31 done");
}
