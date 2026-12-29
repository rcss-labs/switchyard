//! The choice at a limit, of an agent and of Settings: its words and its pending value. No GTK.

mod common;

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

// ----- engines this version does not know -----

use app_core::client::ClientConfig;
use app_core::controller::Controller;
use app_core::testing::{enable_engine_switch, sample_data, FakeCore};
use common::wait_until;
use serde_json::{json, Value};
use std::sync::mpsc;
use switchyard_proto::{method, CAPABILITY_ENGINE_SWITCH};

fn order_with_a_newer_engine() -> Vec<Value> {
    vec![
        json!({"agent": "claude", "used": true}),
        json!({"agent": "gemini", "used": true}),
        json!({"agent": "codex", "used": true}),
    ]
}

fn words(sent: &Value) -> Vec<String> {
    sent.as_array()
        .expect("an order")
        .iter()
        .map(|choice| choice["agent"].as_str().unwrap().to_string())
        .collect()
}

fn answer(call: impl FnOnce(Box<dyn FnOnce(bool) + Send>)) {
    let (tx, rx) = mpsc::channel();
    call(Box::new(move |ok| tx.send(ok).unwrap()));
    assert!(rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap());
}

/// Core knows an engine that this version does not: a save puts it back where it was, so that
/// moving the others steps over it.
#[test]
fn an_unknown_engine_keeps_its_place_when_the_order_is_saved() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("core.sock");
    let mut data = sample_data();
    enable_engine_switch(&mut data);
    data.switch.as_mut().unwrap().limit_order = Some(order_with_a_newer_engine());
    let mut session = json!(data.sessions[0]);
    let id = data.sessions[0].id.clone();
    let core = FakeCore::start(&socket, data);
    let controller = Controller::new(ClientConfig::new(&socket));
    controller.start();
    wait_until("the settings", || {
        let state = controller.snapshot();
        state.settings.is_some() && state.has(CAPABILITY_ENGINE_SWITCH) && state.loaded_once
    });
    let settings = controller.snapshot().settings.unwrap();
    let mut moved = settings.on_limit.clone();
    assert_eq!(moved.order.len(), 2, "the newer engine is not shown");
    moved.order.swap(0, 1);

    // An agent that follows Settings and takes a choice of its own.
    answer(|done| controller.set_on_limit(&id, Some(moved.clone()), |r| done(r.is_ok())));
    let sent = core.last_params(method::SESSIONS_ON_LIMIT).unwrap();
    assert_eq!(
        words(&sent["on_limit"]["order"]),
        ["codex", "gemini", "claude"]
    );

    // An agent with its own order, as an event tells it.
    let mut own = order_with_a_newer_engine();
    own.swap(0, 1);
    session["on_limit"] = json!({"on": true, "order": own});
    core.push_raw_event(json!({"type": "session_changed", "data": session}));
    wait_until("the agent's own choice", || {
        let choice = controller.snapshot().agents[&id].on_limit.clone();
        choice.is_some_and(|c| c.order[0].agent == AgentKind::Claude)
    });
    let mine = controller.snapshot().agents[&id].on_limit.clone().unwrap();
    answer(|done| controller.set_on_limit(&id, Some(mine), |r| done(r.is_ok())));
    let sent = core.last_params(method::SESSIONS_ON_LIMIT).unwrap();
    assert_eq!(
        words(&sent["on_limit"]["order"]),
        ["gemini", "claude", "codex"]
    );

    // The choice of Settings, alone and as part of all settings.
    answer(|done| controller.save_on_limit(moved.clone(), |r| done(r.is_ok())));
    let sent = core.last_params(method::SETTINGS_SAVE).unwrap();
    assert_eq!(
        words(&sent["settings"]["on_limit"]["order"]),
        ["codex", "gemini", "claude"]
    );
    let base = controller.snapshot().settings.unwrap();
    let mut draft = base.clone();
    draft.on_limit.on = !draft.on_limit.on;
    answer(|done| controller.save_settings(draft, base, |r| done(r.is_ok())));
    let sent = core.last_params(method::SETTINGS_SAVE).unwrap();
    assert_eq!(words(&sent["settings"]["on_limit"]["order"])[1], "gemini");
}
