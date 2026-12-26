use super::*;
use crate::testing::{enable_questions, sample_data};
use chrono::Duration as Ago;
use switchyard_proto::{SourceKind, WaitingReason};

const SETTINGS: [(&str, &str); 2] = [("general", "General"), ("hosts", "Hosts")];

fn state() -> AppState {
    let mut data = sample_data();
    enable_questions(&mut data);
    let mut state = AppState {
        inbox: data.inbox.clone(),
        ..AppState::default()
    };
    state.set_agents(data.sessions);
    state.answers_supported = true;
    state
}

fn find(state: &AppState, query: &str) -> Vec<JumpEntry> {
    results(state, query, &[], &SETTINGS, |_| false)
}

fn titles(entries: &[JumpEntry], group: JumpGroup) -> Vec<String> {
    entries
        .iter()
        .filter(|e| e.group == group)
        .map(|e| e.title.clone())
        .collect()
}

#[test]
fn every_typed_word_must_occur_and_no_group_shows_more_than_six() {
    let state = state();
    let found = find(&state, "dev documentdb");
    assert!(titles(&found, JumpGroup::Agents).contains(&"Create the dev DocumentDB cluster".into()));
    assert!(find(&state, "documentdb zzz")
        .iter()
        .all(|e| matches!(e.action, JumpAction::NewAgent { .. })));
    let many = find(&state, "a");
    for group in [JumpGroup::Agents, JumpGroup::Inbox, JumpGroup::Do] {
        assert!(titles(&many, group).len() <= 6);
    }
    assert_eq!(
        titles(&find(&state, "hosts"), JumpGroup::Settings),
        ["Hosts"]
    );
}

#[test]
fn a_start_of_a_word_comes_first_then_who_asks_then_the_latest() {
    let mut state = state();
    let template = state.agents["q-command"].clone();
    let mut add = |id: &str, name: &str, asks: bool, minutes: i64| {
        let mut s = template.clone();
        s.id = id.into();
        s.name = name.into();
        s.branch = None;
        s.repo_path = None;
        s.source_item_id = None;
        if !asks {
            s.state = SessionState::Running;
            s.question = None;
        } else {
            s.waiting_reason = Some(WaitingReason::Question);
        }
        s.last_event_at = Some(Utc::now() - Ago::minutes(minutes));
        state.agents.insert(id.into(), s);
    };
    add("1", "Tokyo old", false, 50);
    add("2", "Tokyo new", false, 1);
    add("3", "Tokyo asks", true, 90);
    add("4", "Kyotokyo asks", true, 1);
    assert_eq!(
        titles(&find(&state, "tok"), JumpGroup::Agents),
        ["Tokyo asks", "Tokyo new", "Tokyo old", "Kyotokyo asks"]
    );
}

#[test]
fn an_empty_field_has_those_that_ask_the_last_used_and_the_usual_actions() {
    let state = state();
    let recent = vec!["q-finished".to_string()];
    let found = results(&state, "", &recent, &SETTINGS, |_| false);
    let agents = titles(&found, JumpGroup::Agents);
    assert!(!agents.is_empty() && agents.len() <= 6);
    assert_eq!(
        titles(&found, JumpGroup::Do),
        [
            "New agent",
            "Questions",
            "Refresh Inbox",
            "Check for updates"
        ]
    );
    assert!(titles(&found, JumpGroup::Inbox).is_empty());
    let mut quiet = state.clone();
    quiet.agents.retain(|id, _| id == "q-finished");
    let found = results(&quiet, "", &recent, &SETTINGS, |_| false);
    assert_eq!(titles(&found, JumpGroup::Agents), ["Tag the EBS volumes"]);
}

#[test]
fn return_takes_a_new_agent_only_when_nothing_else_matches() {
    let state = state();
    let found = find(&state, "refresh");
    let at = preferred(&found).unwrap();
    assert_eq!(found[at].action, JumpAction::RefreshInbox);
    assert_eq!(
        titles(&found, JumpGroup::Do).last().unwrap(),
        "New agent: \u{201c}refresh\u{201d}"
    );
    let found = find(&state, "something nobody has");
    assert_eq!(
        found[preferred(&found).unwrap()].action,
        JumpAction::NewAgent {
            task: "something nobody has".into()
        }
    );
}

#[test]
fn an_incomplete_permission_gets_no_answer_yes_entry() {
    let mut state = state();
    let question = state
        .agents
        .get_mut("q-command")
        .unwrap()
        .question
        .as_mut()
        .unwrap();
    question.incomplete = true;
    let found = results(&state, "answer yes documentdb", &[], &SETTINGS, |_| true);
    assert!(found
        .iter()
        .all(|e| !matches!(e.action, JumpAction::AnswerYes { .. })));
}

#[test]
fn a_permission_that_is_not_brief_gets_no_answer_yes_entry() {
    let mut state = state();
    let long = "aws docdb create-db-cluster ".repeat(12);
    for detail in [long.as_str(), "ls\nrm x"] {
        let question = state
            .agents
            .get_mut("q-command")
            .unwrap()
            .question
            .as_mut()
            .unwrap();
        question.detail = Some(detail.into());
        let found = results(&state, "answer yes documentdb", &[], &SETTINGS, |_| true);
        assert!(found
            .iter()
            .all(|e| !matches!(e.action, JumpAction::AnswerYes { .. })));
    }
}

#[test]
fn a_brief_permission_keeps_answer_yes_with_its_whole_command() {
    let state = state();
    let found = find(&state, "answer yes tests");
    let entry = found
        .iter()
        .find(|e| matches!(e.action, JumpAction::AnswerYes { .. }))
        .unwrap();
    assert_eq!(entry.command.as_deref(), Some("cargo test"));
}

#[test]
fn yes_is_offered_only_for_a_yes_or_no_question_that_can_be_answered_from_here() {
    let state = state();
    let yes = |query: &str, can_type: bool| -> Vec<String> {
        results(&state, query, &[], &SETTINGS, |_| can_type)
            .into_iter()
            .filter(|e| matches!(e.action, JumpAction::AnswerYes { .. }))
            .map(|e| e.title)
            .collect()
    };
    // Claude's waiting hook takes it; no terminal is needed.
    assert_eq!(
        yes("answer yes tests", false),
        ["Answer Yes to Run the tests"]
    );
    let found = find(&state, "answer yes tests");
    let command = found[preferred(&found).unwrap()].command.clone().unwrap();
    assert_eq!(command, "cargo test");
    // A message is answered by typing; a choice is not a yes or no question.
    assert!(yes("answer yes NAT", false).is_empty());
    assert_eq!(yes("answer yes NAT", true).len(), 1);
    assert!(yes("answer yes mongo", true).is_empty());
}

#[test]
fn a_slack_item_is_found_without_slacks_ids() {
    let state = state();
    let slack = state
        .inbox
        .iter()
        .find(|i| i.source == SourceKind::Slack)
        .unwrap();
    for entry in find(&state, "slack") {
        assert!(
            !entry.detail.contains(&slack.external_id),
            "{}",
            entry.detail
        );
    }
    assert!(find(&state, &slack.external_id)
        .iter()
        .all(|e| e.group != JumpGroup::Inbox));
}

#[test]
fn five_hundred_entries_are_filtered_without_a_delay() {
    let mut state = state();
    let template = state.agents["q-command"].clone();
    for n in 0..500 {
        let mut s = template.clone();
        s.id = format!("many-{n}");
        s.name = format!("Agent number {n}");
        state.agents.insert(s.id.clone(), s);
    }
    let started = std::time::Instant::now();
    assert_eq!(
        titles(&find(&state, "agent numb"), JumpGroup::Agents).len(),
        6
    );
    assert!(
        started.elapsed().as_millis() < 500,
        "{:?}",
        started.elapsed()
    );
}

#[test]
fn search_old_work_is_found_where_core_can_search() {
    let mut state = state();
    let has = |state: &AppState| {
        find(state, "old work")
            .iter()
            .any(|e| e.action == JumpAction::SearchOldWork)
    };
    assert!(!has(&state));
    state
        .capabilities
        .push(switchyard_proto::CAPABILITY_SEARCH.into());
    assert!(has(&state));
}

#[test]
fn a_template_is_found_by_its_name() {
    let mut state = state();
    let mut template = crate::templates::blank_template();
    template.id = "write-tests".into();
    template.name = "Write tests".into();
    state.templates = crate::state::Remote::Loaded(std::sync::Arc::new(vec![template]));
    let found = find(&state, "write te");
    let at = preferred(&found).unwrap();
    assert_eq!(found[at].title, "New agent: Write tests");
    assert_eq!(
        found[at].action,
        JumpAction::NewFromTemplate("write-tests".into())
    );
    assert!(find(&state, "")
        .iter()
        .all(|e| !matches!(e.action, JumpAction::NewFromTemplate(_))));
}
