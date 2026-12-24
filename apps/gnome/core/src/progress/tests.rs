use super::*;
use chrono::TimeDelta;

fn session(state: SessionState, progress: Option<Progress>) -> Session {
    let mut s = crate::testing::sample_data().sessions.remove(0);
    s.state = state;
    s.waiting_reason = None;
    s.question = None;
    s.progress = progress;
    s
}

fn working(current: Option<&str>, has_list: bool) -> Progress {
    Progress {
        working_since: Some(Utc::now() - TimeDelta::minutes(18)),
        done: 4,
        total: if has_list { 7 } else { 0 },
        current: current.map(Into::into),
        activity: Some("Runs: cargo test upload".into()),
        activity_at: None,
        has_list,
    }
}

#[test]
fn a_row_shows_the_step_else_the_last_action_and_a_bar_only_with_a_list() {
    let with = row(&session(
        SessionState::Running,
        Some(working(Some("Writing the test"), true)),
    ))
    .unwrap();
    assert_eq!(with.line.as_deref(), Some("Writing the test"));
    assert_eq!(with.bar, Some((4, 7)));
    assert!(with.since.is_some());
    let without = row(&session(SessionState::Running, Some(working(None, false)))).unwrap();
    assert_eq!(without.line.as_deref(), Some("Runs: cargo test upload"));
    assert_eq!(without.bar, None, "no list, no bar");
}

#[test]
fn a_waiting_agent_keeps_its_count_and_an_ended_one_shows_nothing() {
    let asks = {
        let mut s = session(SessionState::WaitingOnMe, Some(working(Some("x"), true)));
        s.waiting_reason = Some(WaitingReason::Terminal);
        row(&s).unwrap()
    };
    assert_eq!(
        (asks.line, asks.since, asks.bar),
        (None, None, Some((4, 7)))
    );
    let mut finished = session(SessionState::WaitingOnMe, Some(working(Some("x"), true)));
    finished.waiting_reason = Some(WaitingReason::Question);
    assert_eq!(row(&finished), None, "it finished its turn");
    for state in [
        SessionState::Done,
        SessionState::Failed,
        SessionState::Review,
    ] {
        assert_eq!(row(&session(state, Some(working(Some("x"), true)))), None);
    }
    assert_eq!(
        row(&session(SessionState::Running, None)),
        None,
        "an older Core"
    );
}

#[test]
fn how_long_is_said_in_minutes_and_hours() {
    let now = Utc::now();
    let ago = |m| elapsed(now - TimeDelta::minutes(m), now);
    assert_eq!(
        [ago(0), ago(18), ago(65), ago(-3)],
        ["<1 min", "18 min", "1 h 5 min", "<1 min"]
    );
}

fn steps(done: usize, rest: usize) -> Vec<ProgressStep> {
    let step = |i, state| ProgressStep {
        text: format!("step {i}"),
        state,
    };
    (0..done)
        .map(|i| step(i, StepState::Done))
        .chain((0..rest).map(|i| step(done + i, StepState::Pending)))
        .collect()
}

fn read(lists: &[(&str, Option<&str>, Vec<ProgressStep>)]) -> SessionProgress {
    SessionProgress {
        lists: lists
            .iter()
            .map(|(worker, role, steps)| ProgressList {
                worker: worker.to_string(),
                role: role.map(Into::into),
                steps: steps.clone(),
                updated_at: Utc::now(),
            })
            .collect(),
        activity: None,
    }
}

#[test]
fn a_long_list_folds_its_done_steps_and_says_what_is_not_sent() {
    let mut shown = Steps::default();
    let s = session(SessionState::Running, Some(working(None, true)));
    let ticket = shown.watch(Some(&s)).expect("asked for");
    shown.answered(
        ticket,
        Some(read(&[
            ("main", None, steps(5, 95)),
            ("a1", Some("reviewer"), steps(3, 1)),
            ("a2", None, vec![]),
        ])),
    );
    let lists = shown.lists(114);
    assert_eq!(lists.len(), 2, "an empty list is not shown");
    assert_eq!(
        (lists[0].folded, lists[0].steps.len(), lists[0].more),
        (5, 95, 14)
    );
    assert_eq!(lists[1].heading.as_deref(), Some("reviewer"));
    assert_eq!(
        (lists[1].folded, lists[1].steps.len(), lists[1].more),
        (0, 4, 0)
    );
    shown.unfold("main");
    assert_eq!(shown.lists(114)[0].steps.len(), 100);
}

#[test]
fn lists_are_asked_again_on_change_and_never_reach_another_agent() {
    let mut shown = Steps::default();
    let mut a = session(SessionState::Running, Some(working(None, true)));
    let first = shown.watch(Some(&a)).unwrap();
    assert_eq!(shown.watch(Some(&a)), None, "nothing new");
    a.progress.as_mut().unwrap().done = 5;
    let second = shown.watch(Some(&a)).unwrap();
    shown.answered(second, Some(read(&[("main", None, steps(1, 1))])));
    shown.answered(first, Some(read(&[("main", None, steps(0, 9))])));
    assert_eq!(
        shown.lists(2)[0].steps.len(),
        2,
        "the older answer is dropped"
    );
    shown.answered(second, None);
    assert_eq!(shown.lists(2).len(), 1, "a failed read keeps it");

    let mut b = a.clone();
    b.id = "other".into();
    let third = shown.watch(Some(&b)).unwrap();
    assert!(shown.lists(2).is_empty(), "not the other agent's");
    shown.watch(Some(&a));
    shown.answered(third, Some(read(&[("main", None, steps(3, 3))])));
    assert!(shown.lists(2).is_empty(), "an answer for the one before");
}

#[test]
fn an_agent_that_ended_on_screen_keeps_no_step_marked_as_running() {
    let mut shown = Steps::default();
    let mut a = session(SessionState::Running, Some(working(None, true)));
    let ticket = shown.watch(Some(&a)).unwrap();
    shown.answered(ticket, Some(read(&[("main", None, steps(1, 1))])));
    let running = |shown: &Steps| {
        let steps = shown.lists(2).remove(0).steps;
        steps.iter().any(|s| s.state == StepState::InProgress)
    };
    let mut doing = steps(1, 1);
    doing[1].state = StepState::InProgress;
    shown.answered(ticket + 1, Some(read(&[("main", None, doing)])));
    assert!(running(&shown));
    // Core takes the progress away when the run ends.
    a.state = SessionState::Done;
    a.progress = None;
    shown.watch(Some(&a));
    assert_eq!(shown.lists(2)[0].steps.len(), 2, "the list stays");
    assert!(!running(&shown));
    // Also while the session still has it.
    a.progress = Some(working(None, true));
    shown.watch(Some(&a));
    assert!(!running(&shown));
    a.state = SessionState::Running;
    shown.watch(Some(&a));
    assert!(running(&shown), "it goes on");
}

#[test]
fn the_hint_stands_only_with_the_setting_off_and_no_list() {
    let mut state = AppState {
        capabilities: vec!["progress".into()],
        settings: Some(Settings {
            step_lists: false,
            ..Settings::default()
        }),
        ..AppState::default()
    };
    assert!(!off_hint(&state), "nobody runs");
    state.set_agents(vec![session(
        SessionState::Running,
        Some(working(None, false)),
    )]);
    assert!(off_hint(&state));
    state.set_agents(vec![session(
        SessionState::Running,
        Some(working(None, true)),
    )]);
    assert!(!off_hint(&state));
    state.set_agents(vec![session(SessionState::Running, None)]);
    state.settings.as_mut().unwrap().step_lists = true;
    assert!(!off_hint(&state));
    state.settings.as_mut().unwrap().step_lists = false;
    state.capabilities.clear();
    assert!(!off_hint(&state), "an older Core");
}
