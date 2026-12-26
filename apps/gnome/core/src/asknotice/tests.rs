use super::*;
use crate::questions::OPEN_FOR_YES;
use crate::testing::{enable_questions, sample_data};
use switchyard_proto::AgentKind;

fn session(id: &str) -> Session {
    let mut data = sample_data();
    enable_questions(&mut data);
    data.sessions.into_iter().find(|s| s.id == id).unwrap()
}

fn notice(session: &Session, can_type: bool) -> AskNotice {
    AskNotice::of(session, &AgentAsk::of(session).unwrap(), "Agent", can_type)
}

fn titles(notice: &AskNotice) -> Vec<&str> {
    notice.choices.iter().map(|(t, _)| t.as_str()).collect()
}

#[test]
fn a_permission_and_a_plan_offer_yes_and_no_and_show_the_command_whole() {
    let command = session("q-tests");
    let out = notice(&command, true);
    assert_eq!(titles(&out), ["Yes", "No"]);
    assert_eq!(out.choices[0].1, Answer::Yes { mode: None });
    let detail = command.question.as_ref().unwrap().detail.clone().unwrap();
    assert!(out.body.ends_with(&detail), "{}", out.body);
    assert!(out.stays && !out.open);
    assert_eq!(titles(&notice(&session("q-plan"), true)), ["Yes", "No"]);
}

#[test]
fn a_permission_that_is_not_brief_notifies_with_no_and_open() {
    let command = session("q-command");
    for can_type in [true, false] {
        let out = notice(&command, can_type);
        assert_eq!(titles(&out), ["No"]);
        assert!(out.open && out.stays);
        assert!(out.body.ends_with(OPEN_FOR_YES), "{}", out.body);
    }
}

#[test]
fn a_brief_permission_notifies_with_yes_and_no() {
    let command = session("q-tests");
    let out = notice(&command, true);
    assert_eq!(titles(&out), ["Yes", "No"]);
    assert!(out.body.ends_with("cargo test"), "{}", out.body);
    assert!(!out.open);
}

#[test]
fn a_yes_from_the_jump_field_is_refused_once_the_permission_is_no_longer_brief() {
    let mut command = session("q-tests");
    assert_eq!(jump_yes_refusal(Some(&command), "qt"), None);
    command.question.as_mut().unwrap().brief = false;
    assert_eq!(jump_yes_refusal(Some(&command), "qt"), Some(OPEN_FOR_YES));
    assert_eq!(
        jump_yes_refusal(Some(&command), "other"),
        Some(ALREADY_ANSWERED)
    );
    assert_eq!(jump_yes_refusal(None, "qt"), Some(ALREADY_ANSWERED));
}

#[test]
fn an_incomplete_permission_notifies_with_no_yes_and_the_terminal() {
    let mut command = session("q-command");
    command.question.as_mut().unwrap().incomplete = true;
    for can_type in [true, false] {
        let out = notice(&command, can_type);
        assert_eq!(titles(&out), ["No"]);
        assert!(out.open && out.stays);
        assert!(
            out.body.ends_with("Answer Yes in the terminal."),
            "{}",
            out.body
        );
    }
}

#[test]
fn an_ordinary_permission_notifies_with_yes_whatever_yes_no_says() {
    let mut command = session("q-tests");
    command.question.as_mut().unwrap().yes_no = false;
    assert_eq!(titles(&notice(&command, true)), ["Yes", "No"]);
}

#[test]
fn choices_are_the_options_up_to_three_else_two_and_open() {
    let choice = session("q-choice");
    let question = choice.question.as_ref().unwrap().questions[0].clone();
    let out = notice(&choice, true);
    assert_eq!(out.body, question.question);
    let offered = if question.options.len() <= 3 {
        question.options.len()
    } else {
        2
    };
    assert_eq!(out.choices.len(), offered);
    assert_eq!(out.open, offered < question.options.len());
    assert_eq!(
        out.choices[0].1,
        Answer::Choices([(question.question.clone(), question.options[0].label.clone())].into())
    );
    let mut many = choice.clone();
    let asked = many.question.as_mut().unwrap();
    let option = asked.questions[0].options[0].clone();
    asked.questions[0].options = vec![option; 4];
    let out = notice(&many, true);
    assert_eq!((out.choices.len(), out.open), (2, true));
    // Several questions cannot be answered by buttons.
    let out = notice(&session("q-choices"), true);
    assert!(out.choices.is_empty() && out.open);
}

#[test]
fn without_a_terminal_only_what_claudes_hook_takes_is_offered() {
    assert_eq!(titles(&notice(&session("q-tests"), false)), ["Yes", "No"]);
    let mut codex = session("q-tests");
    codex.agent = AgentKind::Codex;
    let out = notice(&codex, false);
    assert!(out.choices.is_empty() && out.open);
    // Yes to a message is typed.
    let out = notice(&session("q-message"), false);
    assert!(out.choices.is_empty() && out.open);
    assert_eq!(titles(&notice(&session("q-message"), true)), ["Yes", "No"]);
}

#[test]
fn a_finished_turn_offers_nothing_and_does_not_stay() {
    let out = notice(&session("q-finished"), true);
    assert!(out.choices.is_empty() && !out.open && !out.stays);
}
