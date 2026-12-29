//! The choice at a limit, of an agent and of Settings: its words and its pending value. No GTK.

use app_core::agent_kinds::{self, Kind};
use app_core::limit_choice::{self, Sync};
use switchyard_proto::{AgentKind, EngineChoice, OnLimit};

fn choice(agent: AgentKind, used: bool) -> EngineChoice {
    EngineChoice { agent, used }
}

fn limit(on: bool, order: Vec<EngineChoice>) -> OnLimit {
    OnLimit { on, order }
}

fn all_used() -> Vec<EngineChoice> {
    vec![
        choice(AgentKind::Claude, true),
        choice(AgentKind::Codex, true),
        choice(AgentKind::Opencode, true),
    ]
}

#[test]
fn info_says_from_settings_until_it_is_changed() {
    assert_eq!(limit_choice::source_words(&None), "From Settings");
    assert_eq!(
        limit_choice::source_words(&Some(limit(true, all_used()))),
        "Set for this agent"
    );
}

#[test]
fn turning_it_on_says_what_is_given_away() {
    let asks_less = agent_kinds::asks_less(Kind::from(AgentKind::Opencode))
        .expect("OpenCode says what it does without asking");
    assert_eq!(
        limit_choice::given_away(&all_used()),
        vec![
            "At a limit the conversation is given to these engines and their providers without a question."
                .to_string(),
            asks_less.clone(),
        ]
    );

    let without_opencode = vec![
        choice(AgentKind::Claude, true),
        choice(AgentKind::Codex, true),
        choice(AgentKind::Opencode, false),
    ];
    assert_eq!(limit_choice::given_away(&without_opencode).len(), 1);
}

#[test]
fn open_code_not_last_says_that_it_tells_no_limits() {
    let opencode_first = vec![
        choice(AgentKind::Opencode, true),
        choice(AgentKind::Claude, true),
        choice(AgentKind::Codex, true),
    ];
    assert_eq!(
        limit_choice::opencode_note(&opencode_first),
        Some("OpenCode tells no limits: nothing goes on by itself from it at its own limit.")
    );
    assert_eq!(limit_choice::opencode_note(&all_used()), None);
    let unticked = vec![
        choice(AgentKind::Claude, true),
        choice(AgentKind::Opencode, false),
        choice(AgentKind::Codex, true),
    ];
    assert_eq!(limit_choice::opencode_note(&unticked), None);
}

#[test]
fn a_second_change_builds_on_the_first() {
    let saved = limit(false, all_used());
    let mut sync: Sync<OnLimit> = Sync::default();
    let first = sync
        .change(&saved, |mut value| {
            value.on = true;
            value
        })
        .expect("the first change is sent at once");
    assert!(first.on);

    // While the first call waits for its answer, the second change is kept for later.
    let second = sync.change(&saved, |mut value| {
        value.order.swap(0, 1);
        value
    });
    assert_eq!(second, None);
    assert_eq!(sync.shown(&saved).order[0].agent, AgentKind::Codex);

    let resend = sync
        .answered(true)
        .expect("the newest value is sent once more");
    assert!(
        resend.on,
        "built on the first change, not on what was saved"
    );
    assert_eq!(resend.order[0].agent, AgentKind::Codex);
    assert_eq!(sync.answered(true), None);
}

#[test]
fn an_error_drops_the_pending_value() {
    let saved = limit(false, all_used());
    let mut sync: Sync<OnLimit> = Sync::default();
    sync.change(&saved, |mut value| {
        value.on = true;
        value
    });
    sync.change(&saved, |mut value| {
        value.on = false;
        value
    });
    assert_eq!(sync.answered(false), None);
    assert_eq!(sync.shown(&saved), saved);
}

#[test]
fn a_pending_choice_is_kept_per_agent() {
    use app_core::limit_choice::PendingChoices;
    let saved = OnLimit {
        on: false,
        order: vec![],
    };
    let mut pending = PendingChoices::default();
    let first = pending.change("ag-a", &saved, |mut value| {
        value.on = true;
        value
    });
    assert!(first.unwrap().on, "the first change is sent");
    assert!(
        !pending.shown("ag-b", &saved).on,
        "another agent shows its own saved value"
    );
    assert!(
        pending.shown("ag-a", &saved).on,
        "the pending one still shows"
    );
    let second = pending.change("ag-b", &saved, |mut value| {
        value.on = true;
        value
    });
    assert!(second.is_some(), "another agent's change is not held back");
    assert_eq!(pending.answered("ag-a", false), None);
    assert!(
        !pending.shown("ag-a", &saved).on,
        "a failed answer drops only that agent's pending value"
    );
    assert!(pending.shown("ag-b", &saved).on);
}
