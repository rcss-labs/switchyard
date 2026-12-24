use super::*;
use switchyard_proto::error_code;

fn entry(id: &str, state: TeachEntryState) -> TeachEntry {
    TeachEntry {
        id: id.into(),
        said: "use the dev profile".into(),
        conversations: 4,
        line: "Use --profile dev.".into(),
        state,
        files: vec![],
        branch: Some("switchyard/agents-know".into()),
        pull_url: Some("https://github.com/acme/shop/pull/12".into()),
    }
}

#[test]
fn the_state_of_an_entry_is_said_in_words() {
    let words = |state| state_words(&entry("e", state));
    assert_eq!(words(TeachEntryState::Open), None);
    assert_eq!(words(TeachEntryState::Refused), None);
    assert_eq!(
        words(TeachEntryState::PullRequest).unwrap(),
        "In pull request #12"
    );
    assert_eq!(
        words(TeachEntryState::Branch).unwrap(),
        "On branch switchyard/agents-know: merge it"
    );
    assert_eq!(words(TeachEntryState::Merged).unwrap(), "Agents know it");
    assert_eq!(
        words(TeachEntryState::AlreadyThere).unwrap(),
        "Already there"
    );
    assert_eq!(words(TeachEntryState::Adding).unwrap(), "Adding\u{2026}");
    let mut odd = entry("e", TeachEntryState::PullRequest);
    odd.pull_url = Some("https://example.test/x/".into());
    assert_eq!(state_words(&odd).unwrap(), "In a pull request");
    assert_eq!([agents(1), agents(4)], ["1 agent", "4 agents"]);
}

#[test]
fn only_a_changed_line_is_sent_and_it_stays_through_a_failure() {
    let mut drafts = Drafts::default();
    let open = entry("e", TeachEntryState::Open);
    assert_eq!(drafts.begin_add("/p", &open).unwrap().line, None);
    assert_eq!(drafts.begin_add("/p", &open), None, "on its way");
    assert_eq!(drafts.begin_refuse("/p", "e", false), None);
    drafts.done("/p", "e", Ok(()));
    drafts.set_line("/p", &open, "Always --profile dev.");
    assert_eq!(
        drafts.begin_add("/p", &open).unwrap().line.as_deref(),
        Some("Always --profile dev.")
    );
    let moved = RpcError::Rpc {
        code: error_code::CONFLICT,
        message: "the base branch moved".into(),
    };
    drafts.done("/p", "e", Err(&moved));
    assert_eq!(drafts.line("/p", &open), "Always --profile dev.");
    assert!(drafts
        .error("/p", "e")
        .unwrap()
        .contains("base branch moved"));
    // The same id in another project is another entry.
    assert_eq!(drafts.line("/q", &open), "Use --profile dev.");
    assert_eq!(drafts.error("/q", "e"), None);
}

#[test]
fn it_is_offered_for_the_repositories_of_this_computer() {
    let mut a = crate::testing::sample_data().sessions.remove(0);
    a.repo_path = Some("/work/shop".into());
    a.host = "local".into();
    let mut twin = a.clone();
    twin.id = "twin".into();
    let mut away = a.clone();
    (away.id, away.host, away.repo_path) = ("away".into(), "builder".into(), Some("/srv/x".into()));
    let mut scratch = a.clone();
    (scratch.id, scratch.repo_path) = ("scratch".into(), None);
    let mut state = AppState {
        capabilities: vec!["teach".into()],
        ..AppState::default()
    };
    state.set_agents(vec![a, twin, away, scratch]);
    assert_eq!(projects(&state), ["/work/shop"]);
    state.capabilities.clear();
    assert!(projects(&state).is_empty(), "an older Core");
}

#[test]
fn a_changed_line_counts_only_while_it_can_be_added() {
    let mut drafts = Drafts::default();
    let open = entry("e", TeachEntryState::Open);
    let view = |state| {
        BTreeMap::from([(
            "/p".to_string(),
            TeachView {
                project: "/p".into(),
                state: TeachState::Idle,
                looked_at: None,
                days: 30,
                problem: None,
                notes: vec![],
                entries: vec![entry("e", state)],
            },
        )])
    };
    drafts.set_line("/p", &open, "Use --profile dev.");
    assert!(
        !drafts.has_typed_text(&view(TeachEntryState::Open)),
        "unchanged"
    );
    drafts.set_line("/p", &open, "Mine.");
    assert!(drafts.has_typed_text(&view(TeachEntryState::Open)));
    assert!(!drafts.has_typed_text(&view(TeachEntryState::Merged)));
}
