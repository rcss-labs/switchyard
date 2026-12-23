use super::*;
use crate::testing::{enable_questions, sample_data, FakeData};
use chrono::Duration as Ago;
use switchyard_proto::{AgentKind, Session};

/// These agents of the demo's questions, asked in this order.
fn state(ids: &[&str]) -> AppState {
    let mut data: FakeData = sample_data();
    enable_questions(&mut data);
    let sessions = ids.iter().enumerate().map(|(at, id)| {
        let mut s: Session = data
            .sessions
            .iter()
            .find(|s| &s.id == id)
            .expect("a session")
            .clone();
        if let Some(q) = &mut s.question {
            q.asked_at = Utc::now() - Ago::minutes(60 - at as i64);
        }
        s
    });
    let mut state = AppState::default();
    state.set_agents(sessions.collect());
    state.answers_supported = true;
    state
}

fn ids(screen: &Screen, state: &AppState) -> Vec<String> {
    screen
        .lines(state)
        .into_iter()
        .map(|q| q.session_id)
        .collect()
}

/// The open question was drawn long enough ago; the key goes down now.
fn pressed(screen: &mut Screen, state: &AppState, key: Key, can_type: bool) -> Effect {
    let now = Instant::now();
    if let Some(active) = screen.active(state) {
        screen.drawn(&active.id(), now);
    }
    let mut questions = Questions::default();
    screen.press(key, now + SETTLE, state, &mut questions, |_| can_type)
}

fn answer(session: &str, key: &str, answer: Answer) -> Effect {
    Effect::Answer {
        session_id: session.into(),
        key: key.into(),
        answer,
    }
}

#[test]
fn the_oldest_is_first_a_skipped_one_goes_to_the_end_and_finished_turns_are_apart() {
    let state = state(&["q-plan", "q-command", "q-finished", "q-choice"]);
    let mut screen = Screen::default();
    assert_eq!(ids(&screen, &state), ["q-plan", "q-command", "q-choice"]);
    assert_eq!(finished_turns(&state)[0].session_id, "q-finished");
    assert_eq!(
        pressed(&mut screen, &state, Key::Skip, true),
        Effect::Changed
    );
    assert_eq!(ids(&screen, &state), ["q-command", "q-choice", "q-plan"]);
    assert_eq!(screen.active(&state).unwrap().session_id, "q-command");
}

#[test]
fn a_key_that_went_down_before_the_question_was_drawn_answers_nothing() {
    let state = state(&["q-command", "q-edit"]);
    let mut screen = Screen::default();
    screen.enter(&state);
    let first = "q-command/qc";
    let drawn = Instant::now();
    let tick = Duration::from_millis(1);
    assert!(!screen.takes_answer(first, drawn + tick), "not drawn yet");
    screen.drawn(first, drawn);
    assert!(!screen.takes_answer(first, drawn - tick));
    assert!(
        screen.takes_answer(first, drawn + tick),
        "the owner asked for it"
    );

    // The next one comes by itself, as after an answer.
    let second = "q-edit/qe";
    screen.drawn(second, drawn);
    assert!(!screen.takes_answer(second, drawn + SETTLE - tick));
    assert!(screen.takes_answer(second, drawn + SETTLE));
    // Unless the owner opens it.
    screen.show(second);
    assert!(screen.takes_answer(second, drawn + tick));
}

#[test]
fn y_on_a_plan_asks_about_edits_and_a_digit_picks() {
    let mut screen = Screen::default();
    let plan = state(&["q-plan"]);
    assert_eq!(
        pressed(&mut screen, &plan, Key::Yes, true),
        answer("q-plan", "qp", Answer::Yes { mode: None })
    );
    let choice = state(&["q-choice"]);
    assert_eq!(
        pressed(&mut screen, &choice, Key::Yes, true),
        Effect::Nothing
    );
    assert_eq!(
        pressed(&mut screen, &choice, Key::Digit(2), true),
        answer(
            "q-choice",
            "q1c",
            Answer::Choices(
                [(
                    "Which database should the dev environment use?".to_string(),
                    "MongoDB Atlas".to_string()
                )]
                .into()
            )
        )
    );
    assert_eq!(
        pressed(&mut screen, &choice, Key::Digit(9), true),
        Effect::Nothing
    );
}

#[test]
fn without_its_terminal_only_what_the_hook_takes_is_answered() {
    let mut screen = Screen::default();
    let command = state(&["q-command"]);
    assert_eq!(
        pressed(&mut screen, &command, Key::No, false),
        answer("q-command", "qc", Answer::No {})
    );
    let message = state(&["q-message"]);
    assert_eq!(
        pressed(&mut screen, &message, Key::No, false),
        Effect::Nothing
    );
    let mut codex = state(&["q-command"]);
    codex.agents.get_mut("q-command").unwrap().agent = AgentKind::Codex;
    assert_eq!(
        pressed(&mut screen, &codex, Key::Yes, false),
        Effect::Nothing
    );
}

#[test]
fn keys_that_follow_typing_answer_nothing_for_a_moment() {
    let state = state(&["q-command"]);
    let mut screen = Screen::default();
    screen.enter(&state);
    let now = Instant::now();
    screen.drawn("q-command/qc", now);
    screen.typed(now);
    let mut questions = Questions::default();
    let mut press = |at| screen.press(Key::Yes, at, &state, &mut questions, |_| true);
    assert_eq!(press(now + Duration::from_secs(1)), Effect::Nothing);
    assert_ne!(press(now + TYPING_PAUSE), Effect::Nothing);
}

#[test]
fn a_closed_line_says_what_it_is_about() {
    let state = state(&["q-command", "q-edit", "q-choices", "q-message", "q-long"]);
    let summaries: Vec<String> = Screen::default()
        .lines(&state)
        .iter()
        .map(|q| q.ask.summary())
        .collect();
    assert!(summaries[0].starts_with("Wants to run a command: aws docdb create-db-cluster"));
    assert_eq!(
        summaries[1],
        "Wants to edit a file: /home/dev/IdeaProjects/infra/envs/dev/eks.tf"
    );
    assert_eq!(summaries[2], "Which region should the cluster be in?");
    assert_eq!(summaries[3], "Should I apply it to the dev account now?");
    assert!(!summaries[4].contains('\n'), "one line");
}
