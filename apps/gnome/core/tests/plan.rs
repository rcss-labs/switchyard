mod common;

use app_core::plan::{self, Opens};
use app_core::testing::{sample_data, sample_plan, FakeData};
use chrono::{DateTime, FixedOffset};
use common::*;
use std::time::Duration;
use switchyard_proto::{Event, PlanEdit, PlanState, SessionState};

fn now() -> DateTime<FixedOffset> {
    DateTime::parse_from_rfc3339("2026-12-24T09:42:00Z").unwrap()
}

fn data() -> FakeData {
    let mut data = sample_data();
    sample_plan(&mut data, false);
    data
}

fn gets(r: &Rig, method: &str) -> usize {
    r.core
        .methods_called()
        .iter()
        .filter(|m| *m == method)
        .count()
}

#[test]
fn the_plan_is_read_only_while_the_screen_is_shown_and_after_a_reconnect() {
    let r = rig(data());
    start_and_load(&r);
    r.core.push_event(&Event::PlanChanged {});
    std::thread::sleep(Duration::from_millis(150));
    assert_eq!(gets(&r, "plan.get"), 0);

    r.controller.plan_show();
    wait_for_state(&r.controller, "plan", |s| s.plan.is_some());
    r.core.push_event(&Event::PlanChanged {});
    wait_until("read after a change", || gets(&r, "plan.get") == 2);
    r.core.kick_clients();
    wait_until("read after a reconnect", || gets(&r, "plan.get") == 3);
}

#[test]
fn seen_moves_when_the_screen_is_left_and_not_before() {
    let r = rig(data());
    start_and_load(&r);
    // Never shown: nothing to have seen.
    r.controller.plan_hide();
    r.controller.plan_show();
    wait_for_state(&r.controller, "plan", |s| s.plan.is_some());
    assert_eq!(gets(&r, "plan.seen"), 0);
    r.controller.plan_hide();
    wait_for_state(&r.controller, "seen", |s| {
        s.plan.as_ref().is_some_and(|p| p.changes.is_empty())
    });
    assert_eq!(gets(&r, "plan.seen"), 1);
}

#[test]
fn an_older_core_has_no_plan() {
    let r = rig(sample_data());
    start_and_load(&r);
    r.controller.plan_show();
    std::thread::sleep(Duration::from_millis(150));
    assert!(!plan::supported(&r.controller.snapshot().capabilities));
    assert_eq!(gets(&r, "plan.get"), 0);
}

#[test]
fn every_state_is_said_in_words() {
    let data = data();
    let p = data.plan.unwrap();
    let steps = &p.groups[0].goals[0].steps;
    let line = |id: &str, agent| {
        let step = steps.iter().find(|s| s.id == id).unwrap();
        plan::step_detail(step, Some(("Split payment", agent)), now())
    };
    assert_eq!(line("design", SessionState::Running), "done 07:40");
    assert_eq!(
        line("tests", SessionState::Running),
        "running \u{b7} test writer \u{b7} 30 min"
    );
    assert_eq!(
        line("review", SessionState::Running),
        "waits for you since 09:30"
    );
    assert_eq!(
        line("checks", SessionState::Running),
        "failed 09:20: unit tests (linux) failed \u{b7} the agent said done"
    );
    assert_eq!(line("tag", SessionState::Running), "to come");
    assert_eq!(line("docs", SessionState::Running), "skipped");
    // The word of the source says it: not twice.
    let written = &p.groups[0].goals[1].steps[0];
    assert_eq!(plan::step_detail(written, None, now()), "done 06:00");

    let certs = &p.groups[1].goals[1].steps[0];
    let stale = |agent| plan::step_detail(certs, Some(("Certs", agent)), now());
    assert_eq!(
        stale(SessionState::WaitingOnMe),
        "said running at 09:10; the agent waits for you"
    );
    assert_eq!(
        stale(SessionState::Review),
        "said running at 09:10; the agent ended"
    );
    // Without a name of a subagent, the agent is named.
    let work = &p.groups[1].goals[0].steps[0];
    assert_eq!(
        plan::step_detail(work, Some(("Retry uploads", SessionState::Running)), now()),
        "running \u{b7} agent \u{201c}Retry uploads\u{201d} \u{b7} 42 min \u{b7} Running cargo test upload"
    );
}

#[test]
fn what_changed_since_the_look_is_counted() {
    let p = data().plan.unwrap();
    assert_eq!(
        plan::since_line(&p, now()).unwrap(),
        "Since you looked 2 h ago: 1 step failed, 1 now waits for you."
    );
    let mut quiet = p.clone();
    quiet.changes.clear();
    assert_eq!(
        plan::since_line(&quiet, now()).unwrap(),
        "Nothing changed since you looked 2 h ago."
    );
    quiet.seen_at = None;
    assert_eq!(plan::since_line(&quiet, now()), None);
}

#[test]
fn a_step_opens_what_it_stands_for() {
    let p = data().plan.unwrap();
    let step = |g: usize, goal: usize, id: &str, held: Option<&str>| {
        plan::opens(
            p.groups[g].goals[goal]
                .steps
                .iter()
                .find(|s| s.id == id)
                .unwrap(),
            held,
        )
    };
    let release = "s-release".to_string();
    assert_eq!(
        step(0, 0, "tests", None),
        Opens::Worker(release.clone(), "a-12".into())
    );
    // The panel opens only when it holds that same pull request.
    let held = Some("https://github.com/acme/shop-api/pull/415");
    assert_eq!(step(0, 0, "checks", held), Opens::Pull(release.clone()));
    assert_eq!(step(0, 0, "pr", held), Opens::Pull(release.clone()));
    let later = Some("https://github.com/acme/shop-api/pull/41");
    assert_eq!(
        step(0, 0, "checks", later),
        Opens::Url("https://github.com/acme/shop-api/pull/415/checks".into())
    );
    assert_eq!(
        step(0, 0, "pr", None),
        Opens::Url("https://github.com/acme/shop-api/pull/415".into())
    );
    assert_eq!(step(0, 0, "design", None), Opens::Agent(release));
    assert_eq!(
        step(1, 1, "rel", None),
        Opens::Url("https://github.com/acme/shop-api/releases/tag/v4.13.0".into())
    );
    assert_eq!(step(0, 1, "write", None), Opens::Nothing);
}

#[test]
fn counts_of_a_later_core_and_a_missing_one() {
    let plan = plan::read(serde_json::json!({
        "groups": [], "changes": [], "waits": [],
        "counts": {"done": 2, "stale": 1}
    }))
    .unwrap();
    let c = plan.counts;
    assert_eq!((c.done, c.running, c.stale), (2, 0, 1));
    let none = plan::read(serde_json::json!({
        "groups": [], "changes": [], "waits": [], "counts": {}
    }))
    .unwrap();
    assert_eq!(none.counts.stale, 0);
    assert_eq!(plan::stale_words(0), None);
    assert_eq!(
        plan::stale_words(1).unwrap(),
        "1 said running, its agent stopped"
    );
    assert_eq!(
        plan::stale_words(3).unwrap(),
        "3 said running, their agents stopped"
    );
}

#[test]
fn a_stale_wait_keeps_what_it_waits_for_and_a_moment_is_just_now() {
    let mut p = data().plan.unwrap();
    let mut step = p.groups[0].goals[0].steps[3].clone();
    step.stale = true;
    step.waiting_for = Some("review".into());
    assert_eq!(
        plan::step_detail(&step, Some(("x", SessionState::Review)), now()),
        "said waiting for review at 09:30; the agent ended"
    );
    let mut running = p.groups[0].goals[0].steps[1].clone();
    running.since = Some(now().to_utc());
    assert_eq!(
        plan::step_detail(&running, None, now()),
        "running \u{b7} test writer \u{b7} just now"
    );
    p.seen_at = Some(now().to_utc());
    p.changes.clear();
    assert_eq!(
        plan::since_line(&p, now()).unwrap(),
        "Nothing changed since you looked just now."
    );
}

#[test]
fn a_count_leads_through_its_steps_and_a_closed_goal_says_what_is_wrong() {
    let p = data().plan.unwrap();
    let next = |state, after: Option<&(String, String)>| plan::next_step(&p, state, after);
    let first = next(PlanState::Running, None).unwrap();
    assert_eq!(first, ("s:s-release:upload".into(), "tests".into()));
    let second = next(PlanState::Running, Some(&first)).unwrap();
    assert_eq!(second, ("a:s-upload".into(), "work".into()));
    // Round again after the last, and a stale step is not running.
    let third = next(PlanState::Running, Some(&second)).unwrap();
    assert_eq!(third.1, "w:a-3");
    assert_eq!(next(PlanState::Running, Some(&third)).unwrap(), first);
    assert_eq!(
        plan::closed_words(&p.groups[0].goals[0]),
        "1 failed \u{b7} 1 waits for you"
    );
    assert_eq!(plan::closed_words(&p.groups[0].goals[1]), "");
}

#[test]
fn a_drop_assigns_the_agents_or_moves_the_goal() {
    let p = data().plan.unwrap();
    assert_eq!(
        plan::drop_on_goal(&p, "a:s-upload", "o:1"),
        vec![PlanEdit::Assign {
            session_id: "s-upload".into(),
            goal: "o:1".into()
        }]
    );
    assert!(plan::drop_on_goal(&p, "o:1", "o:1").is_empty());
    assert_eq!(
        plan::drop_on_group(&p, "a:s-upload", "o:3"),
        vec![PlanEdit::Move {
            id: "a:s-upload".into(),
            group: Some("o:3".into()),
            before: None
        }]
    );
    assert!(plan::drop_on_group(&p, "a:s-upload", "p:shop-api").is_empty());
}

#[test]
fn an_agents_text_is_one_plain_line_and_cut() {
    assert_eq!(
        plan::plain("<b>x</b>\n**y**\r\n[z](u)", 80),
        "<b>x</b> **y** [z](u)"
    );
    assert_eq!(plan::plain(&"a".repeat(300), 10), "aaaaaaaaa\u{2026}");
}

#[test]
fn the_tiles_are_counts_of_steps_and_a_goal_says_how_many_are_done() {
    let p = data().plan.unwrap();
    let tiles: Vec<_> = plan::tiles(&p).iter().map(|t| (t.0, t.1)).collect();
    assert_eq!(
        tiles,
        [
            ("done", 8),
            ("running", 3),
            ("waiting", 1),
            ("failed", 1),
            ("to come", 1)
        ]
    );
    assert_eq!(plan::goal_badge(&p.groups[0].goals[0]), "3 of 8");
    assert_eq!(plan::totals(&p), "3 groups \u{b7} 6 goals \u{b7} 16 steps");
    assert_eq!(plan::group_badge(&p.groups[0]), "1 of 2 goals in work");
    let mut todo = p.groups[0].clone();
    for goal in &mut todo.goals {
        for step in &mut goal.steps {
            step.state = PlanState::Todo;
        }
    }
    assert_eq!(plan::group_badge(&todo), "not started");
}

#[test]
fn the_mark_counts_open_questions_and_the_other_waits() {
    let r = rig(data());
    start_and_load(&r);
    let questions = plan::waits_mark(&r.controller.snapshot());
    r.controller.plan_show();
    wait_for_state(&r.controller, "plan", |s| s.plan.is_some());
    // The fixture has a step and a pull request that wait, besides a question.
    assert_eq!(plan::waits_mark(&r.controller.snapshot()), questions + 2);
}

#[test]
fn a_look_that_could_not_be_told_is_told_again_but_not_while_looking() {
    let mut data = data();
    data.failing_methods.push("plan.seen".into());
    let r = rig(data);
    start_and_load(&r);
    r.controller.plan_show();
    wait_for_state(&r.controller, "plan", |s| s.plan.is_some());
    r.controller.plan_hide();
    wait_until("the first try", || gets(&r, "plan.seen") == 1);
    std::thread::sleep(Duration::from_millis(100));
    r.core.data().failing_methods.clear();
    r.controller.resend_seen();
    wait_until("the second try", || gets(&r, "plan.seen") == 2);
    std::thread::sleep(Duration::from_millis(100));
    r.controller.resend_seen();
    assert_eq!(gets(&r, "plan.seen"), 2, "told once");
}

#[test]
fn leaving_without_having_looked_tells_nothing() {
    let r = rig(data());
    start_and_load(&r);
    r.controller.plan_show();
    wait_for_state(&r.controller, "plan", |s| s.plan.is_some());
    r.controller.plan_close();
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(gets(&r, "plan.seen"), 0);
}
