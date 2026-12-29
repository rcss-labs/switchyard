//! Switching the engine of an agent: the tabs, the calls and their refusals, against the fake Core.
//! No GTK.

mod common;

use app_core::agent_kinds::{self, Kind};
use app_core::client::ClientConfig;
use app_core::controller::Controller;
use app_core::engine_switch::{add_earlier, folded, move_choice, tabs, Fold, PAGE};
use app_core::search::{self, Row};
use app_core::testing::{enable_engine_switch, sample_data, FakeCore, FakeData};
use app_core::{RpcError, RpcResult};
use common::wait_until;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::sync::mpsc;
use std::time::Duration;
use switchyard_proto::{
    AgentKind, ConversationMessage, ConversationView, EngineTab, MessageKind, OnLimit, Question,
    Session, SessionState, SwitchWhen, WaitingReason, CAPABILITY_ENGINE_SWITCH,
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
    let question: Question = serde_json::from_value(json!({
        "id": "q1", "kind": "permission", "title": "Wants to run a command", "text": "ls",
        "yes_no": true, "position": 1, "count": 1, "asked_at": "2026-12-28T11:00:00Z"
    }))
    .unwrap();
    let waits = |reason| (SessionState::WaitingOnMe, Some(reason), None);
    let cases = [
        ((SessionState::Running, None, None), true),
        (waits(WaitingReason::Terminal), true),
        (
            (
                SessionState::WaitingOnMe,
                Some(WaitingReason::Question),
                Some(question),
            ),
            true,
        ),
        // The turn is over: nothing is stopped by a switch.
        (waits(WaitingReason::Question), false),
        (waits(WaitingReason::Interrupted), false),
    ];
    for ((state, reason, question), works) in cases {
        let (_dir, _core, controller, id) = start_with_switch(|data| {
            let session = &mut data.sessions[0];
            session.state = state;
            session.waiting_reason = reason;
            session.question = question.clone();
        });
        let now =
            answer(|done| controller.switch_to(&id, AgentKind::Codex, None, None, false, done));
        if !works {
            assert_eq!(now.unwrap().agent, AgentKind::Codex, "{state:?} {reason:?}");
            continue;
        }
        assert!(
            matches!(&now, Err(RpcError::SwitchRefused { why, .. }) if why == "working"),
            "{state:?} {reason:?}: {now:?}"
        );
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
    let refused = [
        answer(|done| controller.switch_options(&id, done)).err(),
        answer(|done| {
            controller.switch_to(
                &id,
                AgentKind::Codex,
                None,
                Some(SwitchWhen::Now),
                false,
                done,
            )
        })
        .err(),
        answer(|done| controller.switch_cancel(&id, done)).err(),
        answer(|done| controller.conversation(&id, AgentKind::Claude, None, None, done)).err(),
        answer(|done| controller.set_on_limit(&id, None, done)).err(),
    ];
    for error in refused {
        assert!(matches!(error, Some(RpcError::Local(_))), "{error:?}");
    }
    assert!(!core.methods_called().iter().any(|m| {
        m.starts_with("sessions.switch") || m == "sessions.conversation" || m == "sessions.on_limit"
    }));
}

#[test]
fn an_unknown_engine_among_the_options_costs_only_its_entry() {
    let (_dir, _core, controller, id) = start_with_switch(|data| {
        data.switch.as_mut().unwrap().more_options =
            vec![json!({"agent": "mystery", "available": true})];
    });
    let options = answer(|done| controller.switch_options(&id, done)).unwrap();
    let agents: Vec<AgentKind> = options.iter().map(|o| o.agent).collect();
    assert_eq!(agents, AgentKind::ALL);
}

#[test]
fn a_switch_in_an_unknown_phase_is_no_switch() {
    let session = sample_data().sessions[0].clone();
    let mut wire = serde_json::to_value(&session).unwrap();
    wire["switching"] = json!({"to": "codex", "phase": "dreaming"});
    agent_kinds::tolerate(&mut wire);
    let read: Session = serde_json::from_value(wire).unwrap();
    assert_eq!(read.id, session.id);
    assert!(read.switching.is_none());
}

#[test]
fn the_working_tab_has_the_reset_of_the_limit_it_stopped_at() {
    let mut session = sample_data().sessions[0].clone();
    session.limit_stop = Some(
        serde_json::from_value(
            json!({"agent": "claude", "resets_at": "2026-12-28T16:00:00Z", "continued": 0}),
        )
        .unwrap(),
    );
    let reset = session.limit_stop.as_ref().unwrap().resets_at;
    assert!(reset.is_some());
    assert_eq!(tabs(&session)[0].resets_at, reset);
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
    let page = answer(|done| controller.conversation(&id, AgentKind::Claude, Some(1), None, done))
        .unwrap();
    let texts: Vec<String> = page
        .messages
        .iter()
        .map(|m| m.text.iter().map(|span| span.text.as_str()).collect())
        .collect();
    assert_eq!(texts, vec!["second", "third"]);
    assert!(page.earlier);
    assert!(!page.later);
}

fn said(n: u32, kind: MessageKind, text: &str) -> ConversationMessage {
    serde_json::from_value(json!({"n": n, "kind": kind, "text": [{"text": text}]})).unwrap()
}

fn page(messages: Vec<ConversationMessage>, earlier: bool, later: bool) -> ConversationView {
    let mut view: ConversationView = serde_json::from_value(json!({
        "key": "claude:c", "agent": "claude", "title": "", "project": "", "folder": "",
        "messages": []
    }))
    .unwrap();
    view.messages = messages;
    view.earlier = earlier;
    view.later = later;
    view
}

fn words(row: &Row) -> String {
    match row {
        Row::Part { spans, .. } => spans.iter().map(|s| s.text.as_str()).collect(),
        other => format!("{other:?}"),
    }
}

#[test]
fn commands_and_output_are_folded_to_their_first_line() {
    let long = "line\n".repeat(2_000);
    let view = page(
        vec![
            said(0, MessageKind::Agent, "I run the tests.\nAll of them."),
            said(1, MessageKind::Command, "cargo test"),
            said(2, MessageKind::Output, &long),
        ],
        true,
        false,
    );
    let closed = folded(search::rows(&view), &BTreeSet::new());
    let shown: Vec<(String, Fold)> = closed.iter().map(|(r, f)| (words(r), *f)).collect();
    assert_eq!(
        shown,
        vec![
            ("Earlier".into(), Fold::None),
            ("I run the tests.\nAll of them.".into(), Fold::None),
            ("cargo test".into(), Fold::None),
            ("line".into(), Fold::Closed),
        ]
    );
    let open = folded(search::rows(&view), &BTreeSet::from([2]));
    assert_eq!(open[3].1, Fold::Open);
    assert!(open.len() > 4, "a long output is in parts");
    assert!(open[4..].iter().all(|(_, fold)| *fold == Fold::None));
    let text: String = open[3..].iter().map(|(r, _)| words(r)).collect();
    assert_eq!(text, long);
}

#[test]
fn a_folded_output_shows_its_first_line_that_says_something() {
    let view = page(
        vec![said(0, MessageKind::Output, "\n  \nerror: no\nmore")],
        false,
        false,
    );
    let closed = folded(search::rows(&view), &BTreeSet::new());
    assert_eq!(words(&closed[0].0), "error: no");
}

#[test]
fn an_earlier_page_goes_on_top_once() {
    let agent = |n| said(n, MessageKind::Agent, "x");
    let mut shown = page(vec![agent(3), agent(4)], true, false);
    add_earlier(
        &mut shown,
        page(vec![agent(1), agent(2), agent(3)], false, true),
    );
    let order: Vec<u32> = shown.messages.iter().map(|m| m.n).collect();
    assert_eq!(order, vec![1, 2, 3, 4]);
    assert!(!shown.earlier);
    assert!(!shown.later, "the end of what is shown did not move");
}

#[test]
fn the_last_messages_are_the_page_that_is_read_first() {
    let (_dir, _core, controller, id) = start_with_switch(|data| {
        data.sessions[0].conversation_id = Some("c-long".into());
        data.switch.as_mut().unwrap().pages.insert(
            "claude:c-long".into(),
            (0..70)
                .map(|n| (MessageKind::Agent, format!("m{n}")))
                .collect(),
        );
    });
    let page =
        answer(|done| controller.conversation(&id, AgentKind::Claude, None, None, done)).unwrap();
    assert_eq!(page.messages.first().unwrap().n, 70 - PAGE);
    assert_eq!(page.messages.len(), PAGE as usize);
    assert!(page.earlier);
}
