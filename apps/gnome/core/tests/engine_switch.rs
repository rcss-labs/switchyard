//! Switching the engine of an agent: the tabs, the calls and their refusals, against the fake Core.
//! No GTK.

mod common;

use app_core::agent_kinds::{self, Kind};
use app_core::client::ClientConfig;
use app_core::controller::Controller;
use app_core::engine_switch::{move_choice, tabs};
use app_core::testing::{enable_engine_switch, sample_data, FakeCore, FakeData};
use app_core::{RpcError, RpcResult};
use common::wait_until;
use serde_json::{json, Value};
use std::sync::mpsc;
use std::time::Duration;
use switchyard_proto::{
    AgentKind, EngineTab, MessageKind, OnLimit, Session, SessionState, SwitchWhen,
    CAPABILITY_ENGINE_SWITCH,
};

fn start(edit: impl FnOnce(&mut FakeData)) -> (tempfile::TempDir, FakeCore, Controller, String) {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("core.sock");
    let mut data = sample_data();
    let id = data.sessions[0].id.clone();
    edit(&mut data);
    let core = FakeCore::start(&socket, data);
    let controller = Controller::new(ClientConfig::new(&socket));
    controller.start();
    wait_until("the app to know the agents", || {
        controller.snapshot().loaded_once
    });
    (dir, core, controller, id)
}

fn start_with_switch(
    edit: impl FnOnce(&mut FakeData),
) -> (tempfile::TempDir, FakeCore, Controller, String) {
    let (dir, core, controller, id) = start(|data| {
        enable_engine_switch(data);
        edit(data);
    });
    wait_until("the capability", || {
        controller.snapshot().has(CAPABILITY_ENGINE_SWITCH)
    });
    (dir, core, controller, id)
}

/// Runs one call of the controller and waits for its answer.
fn answer<T: Send + 'static>(
    call: impl FnOnce(Box<dyn FnOnce(RpcResult<T>) + Send>),
) -> RpcResult<T> {
    let (tx, rx) = mpsc::channel();
    call(Box::new(move |result| tx.send(result).unwrap()));
    rx.recv_timeout(Duration::from_secs(5))
        .expect("Core did not answer")
}

fn tab(value: Value) -> EngineTab {
    serde_json::from_value(value).unwrap()
}

#[test]
fn an_agent_with_one_engine_has_one_tab() {
    let session = sample_data().sessions[0].clone();
    assert!(session.engines.is_empty());
    let shown = tabs(&session);
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].agent, Kind::CLAUDE);
    assert!(shown[0].working);
    assert!(!shown[0].paused);
}

#[test]
fn the_tabs_keep_the_order_of_first_use() {
    let mut session = sample_data().sessions[0].clone();
    session.agent = AgentKind::Codex;
    session.engines = vec![
        tab(json!({"agent": "claude", "conversation_id": "b",
                   "paused_at": "2026-12-28T11:00:00Z",
                   "limit_resets_at": "2026-12-28T16:00:00Z"})),
        tab(json!({"agent": "codex", "by_itself": false})),
        tab(json!({"agent": "opencode", "conversation_id": "o",
                   "paused_at": "2026-12-28T12:00:00Z"})),
    ];
    let shown = tabs(&session);
    let order: Vec<(Kind, bool, bool)> = shown
        .iter()
        .map(|t| (t.agent, t.working, t.paused))
        .collect();
    assert_eq!(
        order,
        vec![
            (Kind::CLAUDE, false, true),
            (Kind::CODEX, true, false),
            (Kind::OPENCODE, false, true),
        ]
    );
    assert!(shown[0].resets_at.is_some());
}

#[test]
fn an_unknown_engine_in_a_tab_is_left_out() {
    let session = sample_data().sessions[0].clone();
    let mut wire = serde_json::to_value(&session).unwrap();
    wire["engines"] = json!([
        {"agent": "claude", "conversation_id": "c1", "paused_at": "2026-12-28T11:00:00Z"},
        {"agent": "mystery", "conversation_id": "m1", "paused_at": "2026-12-28T11:00:00Z"},
        {"agent": "codex", "by_itself": false}
    ]);
    agent_kinds::tolerate(&mut wire);
    let session: Session = serde_json::from_value(wire).unwrap();
    let kinds: Vec<Kind> = tabs(&session).iter().map(|t| t.agent).collect();
    assert_eq!(kinds, vec![Kind::CLAUDE, Kind::CODEX]);
}

#[test]
fn moving_keeps_every_engine() {
    let mut order = OnLimit::default().order;
    move_choice(&mut order, 0, 2);
    let agents: Vec<AgentKind> = order.iter().map(|c| c.agent).collect();
    assert_eq!(
        agents,
        vec![AgentKind::Codex, AgentKind::Opencode, AgentKind::Claude]
    );
    move_choice(&mut order, 2, -9);
    assert_eq!(order[0].agent, AgentKind::Claude);
    move_choice(&mut order, 7, 1);
    move_choice(&mut order, 1, 1);
    let agents: Vec<AgentKind> = order.iter().map(|c| c.agent).collect();
    assert_eq!(
        agents,
        vec![AgentKind::Claude, AgentKind::Opencode, AgentKind::Codex]
    );
    assert!(order.iter().all(|c| c.used));
}

#[test]
fn a_switch_sends_what_was_chosen() {
    let (_dir, core, controller, id) = start_with_switch(|data| {
        data.sessions[0].state = SessionState::Review;
    });
    let switched = answer(|done| {
        controller.switch_to(
            &id,
            AgentKind::Codex,
            Some("Keep the tests green.".into()),
            Some(SwitchWhen::Now),
            false,
            done,
        )
    })
    .unwrap();
    let sent = core
        .data()
        .requests
        .iter()
        .rev()
        .find(|(m, _)| m == "sessions.switch_engine")
        .map(|(_, params)| params.clone())
        .unwrap();
    assert_eq!(
        sent,
        json!({"id": id, "agent": "codex", "remark": "Keep the tests green.", "when": "now"})
    );
    assert_eq!(switched.agent, AgentKind::Codex);
    let shown: Vec<(Kind, bool)> = tabs(&switched)
        .iter()
        .map(|t| (t.agent, t.working))
        .collect();
    assert_eq!(shown, vec![(Kind::CLAUDE, false), (Kind::CODEX, true)]);
    assert!(switched.switching.is_none());
    wait_until("the session in the app", || {
        controller
            .snapshot()
            .agents
            .get(&id)
            .is_some_and(|s| s.agent == AgentKind::Codex)
    });
}

#[test]
fn a_refusal_for_work_is_asked_about() {
    // The first session is waiting for an answer, so it is refused without `when`.
    let (_dir, _core, controller, id) = start_with_switch(|_| {});
    let refused =
        answer(|done| controller.switch_to(&id, AgentKind::Codex, None, None, false, done));
    assert!(matches!(
        &refused,
        Err(RpcError::SwitchRefused { why, .. }) if why == "working"
    ));
    let waiting = answer(|done| {
        controller.switch_to(
            &id,
            AgentKind::Codex,
            None,
            Some(SwitchWhen::Finished),
            false,
            done,
        )
    })
    .unwrap();
    assert!(waiting.switching.is_some());
    assert_eq!(waiting.agent, AgentKind::Claude);
}

#[test]
fn a_refusal_for_gaps_names_them_and_is_accepted_when_taken() {
    let gap = "Codex conversation of 2026-11-02";
    let (_dir, core, controller, id) = start_with_switch(|data| {
        data.sessions[0].state = SessionState::Review;
        data.switch.as_mut().unwrap().gaps = vec![gap.into()];
    });
    let refused = answer(|done| {
        controller.switch_to(
            &id,
            AgentKind::Codex,
            None,
            Some(SwitchWhen::Now),
            false,
            done,
        )
    });
    assert!(matches!(
        &refused,
        Err(RpcError::SwitchRefused { why, gaps, .. }) if why == "gaps" && gaps == &vec![gap.to_string()]
    ));
    let accepted = answer(|done| {
        controller.switch_to(
            &id,
            AgentKind::Codex,
            None,
            Some(SwitchWhen::Now),
            true,
            done,
        )
    });
    assert!(accepted.is_ok());
    let asked = core
        .methods_called()
        .iter()
        .filter(|m| *m == "sessions.switch_engine")
        .count();
    assert_eq!(asked, 2);
}

#[test]
fn an_older_core_is_asked_nothing() {
    let (_dir, core, controller, id) = start(|_| {});
    assert!(!controller.snapshot().has(CAPABILITY_ENGINE_SWITCH));
    let result = answer(|done| {
        controller.switch_to(
            &id,
            AgentKind::Codex,
            None,
            Some(SwitchWhen::Now),
            false,
            done,
        )
    });
    assert!(matches!(result, Err(RpcError::Local(_))));
    assert!(!core
        .methods_called()
        .iter()
        .any(|m| m.starts_with("sessions.switch")));
}

#[test]
fn the_options_say_why_an_engine_cannot_be_chosen() {
    let (_dir, _core, controller, id) = start_with_switch(|data| {
        data.switch.as_mut().unwrap().unavailable = vec![(
            AgentKind::Opencode,
            "OpenCode is not installed here.".into(),
        )];
    });
    let options = answer(|done| controller.switch_options(&id, done)).unwrap();
    assert_eq!(options.len(), 3);
    let opencode = options
        .iter()
        .find(|o| o.agent == AgentKind::Opencode)
        .unwrap();
    assert!(!opencode.available);
    assert_eq!(
        opencode.reason.as_deref(),
        Some("OpenCode is not installed here.")
    );
}

#[test]
fn a_page_of_a_paused_conversation_is_read_from_its_engine() {
    let (_dir, _core, controller, id) = start_with_switch(|data| {
        data.sessions[0].conversation_id = Some("c-first".into());
        data.switch.as_mut().unwrap().pages.insert(
            "claude:c-first".into(),
            vec![
                (MessageKind::Owner, "first".into()),
                (MessageKind::Agent, "second".into()),
                (MessageKind::Agent, "third".into()),
            ],
        );
    });
    let page =
        answer(|done| controller.conversation(&id, AgentKind::Claude, Some(1), done)).unwrap();
    let texts: Vec<String> = page
        .messages
        .iter()
        .map(|m| m.text.iter().map(|span| span.text.as_str()).collect())
        .collect();
    assert_eq!(texts, vec!["second", "third"]);
    assert!(page.earlier);
    assert!(!page.later);
}
