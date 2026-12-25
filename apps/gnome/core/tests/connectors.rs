//! The cases of the Mac's ConnectorStoreTests that are not about a screen, against the fake Core.
//! Every service word is a stand-in: nothing here talks to Jira, GitHub, Slack or 1Password.

mod common;
use app_core::connectors::{notice_service, ConnectRequest, Service};
use app_core::controller::{Change, ConnectHandle};
use app_core::state::{AppState, Connectors};
use app_core::testing::{sample_data, FakeData};
use app_core::{RpcError, RpcResult, Secret};
use common::*;
use std::sync::mpsc;
use std::time::Duration;
use switchyard_proto::*;

fn not_connected() -> FakeData {
    let mut data = sample_data();
    for entry in data.connectors.as_mut().unwrap() {
        entry.is_set = false;
        entry.state = ConnectorState::NotSet;
    }
    data.settings.enabled_sources = vec![];
    data.settings.jira_base_url = String::new();
    data.settings.jira_email = String::new();
    data.settings.yumdrake_url = String::new();
    data
}

fn jira(token: &str) -> ConnectRequest {
    ConnectRequest {
        service: Service::Jira,
        token: Some(Secret::new(token)),
        site: Some("acme.atlassian.net".into()),
        email: Some("sam@example.com".into()),
        unchecked: false,
    }
}

fn github(token: &str) -> ConnectRequest {
    ConnectRequest {
        service: Service::Github,
        token: Some(Secret::new(token)),
        site: None,
        email: None,
        unchecked: false,
    }
}

type Answer = mpsc::Receiver<RpcResult<()>>;

fn start(rig: &Rig, request: ConnectRequest) -> (ConnectHandle, Answer) {
    let (tx, rx) = mpsc::channel();
    let handle = rig.controller.connect(request, move |r| {
        let _ = tx.send(r);
    });
    (handle, rx)
}

fn connect(rig: &Rig, request: ConnectRequest) -> RpcResult<()> {
    let (_handle, answer) = start(rig, request);
    answer
        .recv_timeout(Duration::from_secs(5))
        .expect("an answer")
}

fn entry(state: &AppState, name: &str) -> ConnectorStatus {
    match &state.connectors {
        Connectors::Loaded(list) => list.iter().find(|c| c.name == name).unwrap().clone(),
        other => panic!("{other:?}"),
    }
}

fn ready(data: FakeData) -> Rig {
    let supported = data.connect_supported;
    let r = rig(data);
    start_and_load(&r);
    // An older Core is known as one only once its reply to the probe is in.
    wait_until("the probe", || {
        r.core
            .methods_called()
            .contains(&"connectors.connect".to_string())
            && r.controller.snapshot().connect_supported == supported
    });
    r
}

fn settings(r: &Rig) -> Settings {
    r.controller.snapshot().settings.unwrap()
}

#[test]
fn connecting_saves_and_takes_over_the_settings() {
    let r = ready(not_connected());
    connect(&r, jira("tok-do-not-print")).unwrap();
    let state = r.controller.snapshot();
    assert_eq!(entry(&state, "jira").state, ConnectorState::Connected);
    wait_for_state(&r.controller, "settings read again", |s| {
        s.settings.as_ref().unwrap().jira_base_url == "https://acme.atlassian.net"
    });
    assert_eq!(settings(&r).jira_email, "sam@example.com");
    assert_eq!(settings(&r).enabled_sources, [SourceKind::Jira]);
    assert!(!format!("{:?}", r.controller.snapshot()).contains("do-not-print"));
    wait_until("the connection is closed", || {
        r.core.open_connections() == 1
    });
}

#[test]
fn a_refusal_names_the_field_and_saves_nothing() {
    let r = ready(not_connected());
    let token = connect(&r, jira("bad")).unwrap_err();
    assert!(
        matches!(&token, RpcError::Refused { field, .. } if field == "token"),
        "{token:?}"
    );
    let mut request = jira("good");
    request.site = Some("nosuch.atlassian.net".into());
    let site = connect(&r, request).unwrap_err();
    assert_eq!(
        site,
        RpcError::Refused {
            field: "site".into(),
            message: "There is no Jira site at nosuch.atlassian.net.".into()
        }
    );
    assert_eq!(
        entry(&r.controller.snapshot(), "jira").state,
        ConnectorState::NotSet
    );
    assert!(r.core.data().settings.jira_base_url.is_empty());
}

#[test]
fn an_unreachable_service_can_be_saved_unchecked() {
    let r = ready(not_connected());
    let error = connect(&r, github("offline")).unwrap_err();
    assert!(
        matches!(&error, RpcError::Rpc { code, .. } if *code == error_code::CONNECTOR_UNREACHABLE),
        "{error:?}"
    );
    let mut request = github("offline");
    request.unchecked = true;
    connect(&r, request).unwrap();
    assert_eq!(
        entry(&r.controller.snapshot(), "github").state,
        ConnectorState::Unchecked
    );
}

#[test]
fn a_missing_permission_is_saved_as_incomplete() {
    let r = ready(not_connected());
    connect(&r, github("limited")).unwrap();
    let got = entry(&r.controller.snapshot(), "github");
    assert_eq!(got.state, ConnectorState::Incomplete);
    assert_eq!(got.missing, ["repo"]);
}

#[test]
fn cancel_closes_its_own_connection_and_nothing_is_saved() {
    let mut data = not_connected();
    data.connect_delay = Duration::from_millis(400);
    let r = ready(data);
    let (handle, answer) = start(&r, github("good"));
    wait_until("a connection of its own", || r.core.open_connections() == 2);
    wait_until("the check runs", || {
        r.core
            .last_params("connectors.connect")
            .is_some_and(|p| p["name"] == "github")
    });
    handle.cancel();
    wait_until("closed", || r.core.open_connections() == 1);
    std::thread::sleep(Duration::from_millis(600));
    assert!(
        answer.try_recv().is_err(),
        "a cancelled check answers nothing"
    );
    assert!(!r
        .core
        .data()
        .connectors
        .as_ref()
        .unwrap()
        .iter()
        .any(|c| c.is_set));
    assert!(connected(&r.controller));
}

#[test]
fn a_check_that_hangs_ends_with_a_message() {
    let mut data = not_connected();
    data.connect_delay = Duration::from_secs(30);
    let r = ready(data);
    r.controller.set_connect_timeout(Duration::from_millis(300));
    let error = connect(&r, github("good")).unwrap_err();
    assert_eq!(
        error.user_message(),
        "Switchyard Core did not answer in time."
    );
    wait_until("closed", || r.core.open_connections() == 1);
}

#[test]
fn a_restart_of_core_during_a_check_is_an_error() {
    let mut data = not_connected();
    data.connect_delay = Duration::from_secs(30);
    let r = ready(data);
    let (_handle, answer) = start(&r, github("good"));
    wait_until("the check runs", || {
        r.core
            .last_params("connectors.connect")
            .is_some_and(|p| p["name"] == "github")
    });
    r.core.kick_clients();
    let error = answer
        .recv_timeout(Duration::from_secs(5))
        .unwrap()
        .unwrap_err();
    assert_eq!(error, RpcError::Disconnected);
}

#[test]
fn what_another_app_connects_shows_here() {
    let r = ready(not_connected());
    {
        let mut data = r.core.data();
        let entry = &mut data.connectors.as_mut().unwrap()[1];
        entry.is_set = true;
        entry.state = ConnectorState::Connected;
        data.settings.enabled_sources = vec![SourceKind::Github];
    }
    r.core.push_event(&Event::ConnectorsChanged {});
    wait_for_state(&r.controller, "listed and read again", |s| {
        entry(s, "github").state == ConnectorState::Connected
            && s.settings.as_ref().unwrap().enabled_sources == [SourceKind::Github]
    });
}

#[test]
fn saving_other_settings_keeps_what_a_connect_stored() {
    let r = ready(not_connected());
    let base = settings(&r);
    connect(&r, jira("good")).unwrap();
    let mut draft = base.clone();
    draft.poll_interval_seconds = 300;
    blocking::<()>(|d| r.controller.save_settings(draft, base, d)).unwrap();
    let sent = r.core.last_params("settings.save").unwrap();
    assert_eq!(
        sent["settings"],
        serde_json::json!({"poll_interval_seconds": 300})
    );
    let now = r.core.data().settings.clone();
    assert_eq!(now.jira_base_url, "https://acme.atlassian.net");
    assert_eq!(now.enabled_sources, [SourceKind::Jira]);
    assert_eq!(settings(&r).poll_interval_seconds, 300);
}

#[test]
fn check_and_disconnect_show_their_answer_at_once() {
    let r = ready(not_connected());
    let mut request = github("offline");
    request.unchecked = true;
    connect(&r, request).unwrap();
    blocking::<()>(|d| r.controller.check_connector(Service::Github, d)).unwrap();
    assert_eq!(
        entry(&r.controller.snapshot(), "github").state,
        ConnectorState::Connected
    );
    blocking::<()>(|d| r.controller.disconnect_connector(Service::Github, d)).unwrap();
    assert_eq!(
        entry(&r.controller.snapshot(), "github").state,
        ConnectorState::NotSet
    );
    wait_for_state(&r.controller, "source off", |s| {
        s.settings.as_ref().unwrap().enabled_sources.is_empty()
    });
}

#[test]
fn the_query_is_tested() {
    let r = ready(not_connected());
    let count = blocking::<u64>(|d| r.controller.test_query("project = A", d)).unwrap();
    assert_eq!(count, 23);
    let error = blocking::<u64>(|d| r.controller.test_query("===", d)).unwrap_err();
    assert!(matches!(&error, RpcError::Refused { field, .. } if field == "jql"));
}

#[test]
fn the_notice_of_a_refused_login_names_its_connector() {
    let r = rig(not_connected());
    let changes = collect_changes(&r.controller);
    start_and_load(&r);
    let next = || loop {
        match changes
            .recv_timeout(Duration::from_secs(5))
            .expect("a change")
        {
            Change::Notice(n) => break n,
            _ => continue,
        }
    };
    r.core
        .push_raw_event(serde_json::json!({"type": "notice", "data": {
        "kind": "connector_refused", "title": "Something is not connected any more",
        "body": "x", "session_id": null, "connector": "slack"}}));
    let notice = next();
    assert_eq!(notice.connector.as_deref(), Some("slack"));
    assert_eq!(notice_service(&notice, &[]), Some(Service::Slack));
    // An older Core names it in the title only.
    r.core.push_event(&Event::Notice {
        kind: NoticeKind::ConnectorRefused,
        title: "GitHub is not connected any more".into(),
        body: "x".into(),
        session_id: None,
        connector: None,
        question_id: None,
    });
    let notice = next();
    assert_eq!(notice.connector, None);
    assert_eq!(notice_service(&notice, &[]), Some(Service::Github));
}

#[test]
fn an_older_core_is_sent_the_calls_there_were_before() {
    let mut data = not_connected();
    data.connect_supported = false;
    let r = ready(data);
    assert!(!r.controller.snapshot().connect_supported);
    connect(&r, jira("tok")).unwrap();
    let called = r.core.methods_called();
    assert!(called.contains(&"connectors.set_token".to_string()));
    assert_eq!(r.core.open_connections(), 1);
    let now = r.core.data().settings.clone();
    assert_eq!(now.jira_base_url, "https://acme.atlassian.net");
    assert_eq!(now.jira_email, "sam@example.com");
    assert_eq!(now.enabled_sources, [SourceKind::Jira]);
    assert!(entry(&r.controller.snapshot(), "jira").is_set);
}

#[test]
fn an_older_core_is_sent_all_of_its_settings() {
    let mut data = not_connected();
    data.connect_supported = false;
    data.settings.jira_jql = "project = OURS".into();
    data.settings.poll_interval_seconds = 600;
    let r = ready(data);
    connect(&r, jira("tok")).unwrap();
    let now = r.core.data().settings.clone();
    assert_eq!(now.jira_base_url, "https://acme.atlassian.net");
    assert_eq!(now.jira_jql, "project = OURS");
    assert_eq!(now.poll_interval_seconds, 600);

    // And what the Settings page saves.
    let base = settings(&r);
    let mut draft = base.clone();
    draft.slack_trigger_emoji = "eyes".into();
    let (tx, rx) = mpsc::channel();
    r.controller.save_settings(draft, base, move |result| {
        let _ = tx.send(result);
    });
    rx.recv_timeout(Duration::from_secs(5)).unwrap().unwrap();
    let now = r.core.data().settings.clone();
    assert_eq!(now.slack_trigger_emoji, "eyes");
    assert_eq!(now.jira_jql, "project = OURS");
    assert_eq!(now.enabled_sources, [SourceKind::Jira]);
}

#[test]
fn a_question_of_a_kind_a_newer_core_has_is_left_out_alone() {
    let data = sample_data();
    let mut session = serde_json::to_value(&data.sessions[0]).unwrap();
    session["question"] = serde_json::json!({
        "id": "q", "kind": "new", "title": "?", "text": "?", "yes_no": false,
        "position": 1, "count": 1, "asked_at": "2026-12-23T10:00:00Z",
    });
    let list: Vec<Session> =
        serde_json::from_value(serde_json::json!([session.clone()])).expect("the list");
    assert_eq!(list[0].id, data.sessions[0].id);
    assert!(list[0].question.is_none());
    let event: Event = serde_json::from_value(serde_json::json!({
        "method": "session.changed", "params": session
    }))
    .or_else(|_| {
        let mut value =
            serde_json::to_value(Event::SessionChanged(data.sessions[0].clone())).unwrap();
        let params = value
            .as_object_mut()
            .and_then(|o| o.values_mut().find(|v| v.get("id").is_some()))
            .expect("the session in the event");
        *params = session.clone();
        serde_json::from_value(value)
    })
    .expect("the event");
    assert!(matches!(event, Event::SessionChanged(s) if s.question.is_none()));
}

#[test]
fn only_the_fake_core_lets_a_screen_act() {
    let r = ready(not_connected());
    assert!(r.controller.snapshot().demo_core());
    let mut real = r.controller.snapshot();
    real.capabilities = vec![switchyard_proto::CAPABILITY_DIRECT_TERMINAL.into()];
    assert!(!real.demo_core());
}

fn yumdrake(service: Service, token: &str) -> ConnectRequest {
    ConnectRequest {
        service,
        token: Some(Secret::new(token)),
        site: Some("https://yum.acme.example".into()),
        email: None,
        unchecked: false,
    }
}

#[test]
fn the_two_yumdrake_logins_connect_and_disconnect_by_themselves() {
    let r = ready(not_connected());
    connect(&r, yumdrake(Service::Yumdrake, "tok-do-not-print")).unwrap();
    wait_for_state(&r.controller, "the server is stored", |s| {
        s.settings.as_ref().unwrap().yumdrake_url == "https://yum.acme.example"
    });
    assert_eq!(settings(&r).enabled_sources, [SourceKind::Yumdrake]);
    connect(&r, yumdrake(Service::YumdrakeAgents, "agents-tok")).unwrap();
    let state = r.controller.snapshot();
    assert_eq!(
        entry(&state, "yumdrake_agents").access,
        Some(ConnectorAccess::ReadOnly)
    );
    assert_eq!(settings(&r).enabled_sources, [SourceKind::Yumdrake]);
    assert!(!format!("{state:?}").contains("do-not-print"));
    blocking::<()>(|d| {
        r.controller
            .disconnect_connector(Service::YumdrakeAgents, d)
    })
    .unwrap();
    let state = r.controller.snapshot();
    assert!(!entry(&state, "yumdrake_agents").is_set);
    assert!(entry(&state, "yumdrake").is_set);
}

#[test]
fn the_switch_of_the_runs_changes_only_the_sources() {
    let r = ready(not_connected());
    connect(&r, yumdrake(Service::Yumdrake, "good")).unwrap();
    wait_for_state(&r.controller, "on", |s| {
        s.settings.as_ref().unwrap().enabled_sources == [SourceKind::Yumdrake]
    });
    let base = settings(&r);
    let mut draft = base.clone();
    draft.enabled_sources.clear();
    blocking::<()>(|d| r.controller.save_settings(draft, base, d)).unwrap();
    assert_eq!(
        r.core.last_params("settings.save").unwrap()["settings"],
        serde_json::json!({"enabled_sources": []})
    );
    assert!(entry(&r.controller.snapshot(), "yumdrake").is_set);
}

#[test]
fn the_agent_opened_notice_names_the_new_agent_and_the_switch_is_saved() {
    let r = rig(not_connected());
    let changes = collect_changes(&r.controller);
    start_and_load(&r);
    r.core.push_event(&Event::Notice {
        kind: NoticeKind::AgentOpened,
        title: "infra opened the agent fix".into(),
        body: "x".into(),
        session_id: Some("new-agent".into()),
        connector: None,
        question_id: None,
    });
    let notice = loop {
        match changes.recv_timeout(Duration::from_secs(5)).unwrap() {
            Change::Notice(n) => break n,
            _ => continue,
        }
    };
    assert_eq!(notice.session_id.as_deref(), Some("new-agent"));

    let base = settings(&r);
    assert!(base.teach_open_agents);
    let mut draft = base.clone();
    draft.teach_open_agents = false;
    blocking::<()>(|d| r.controller.save_settings(draft, base, d)).unwrap();
    blocking::<()>(|d| {
        r.controller.load_settings();
        d(Ok(()))
    })
    .unwrap();
    wait_for_state(&r.controller, "read back", |s| {
        !s.settings.as_ref().unwrap().teach_open_agents
    });
}

#[test]
fn a_saved_yumdrake_token_is_refused_at_another_address() {
    let r = ready(not_connected());
    connect(&r, yumdrake(Service::Yumdrake, "mine")).unwrap();
    connect(&r, yumdrake(Service::YumdrakeAgents, "theirs")).unwrap();
    let mut moved = yumdrake(Service::Yumdrake, "mine");
    moved.site = Some("https://other.example".into());
    connect(&r, moved).unwrap();
    let mut kept = yumdrake(Service::YumdrakeAgents, "unused");
    kept.token = None;
    kept.site = Some("https://other.example".into());
    let refused = connect(&r, kept).unwrap_err();
    assert!(
        matches!(&refused, RpcError::Refused { field, .. } if field == "token"),
        "{refused:?}"
    );
}
