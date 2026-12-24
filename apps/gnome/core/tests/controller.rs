mod common;
use app_core::api_types::Credential;
use app_core::api_types::CONNECTOR_NAMES;
use app_core::controller::Change;
use app_core::state::{Area, Connectors, Programs};
use app_core::testing::{sample_data, FakeData};
use app_core::viewmodel::{dismissable_ids, filter_inbox, InboxFilter};
use app_core::{RpcError, Secret};
use common::*;
use serde_json::{json, Value};
use switchyard_proto::*;

#[test]
fn loads_every_list_when_the_connection_is_ready() {
    let r = rig(sample_data());
    start_and_load(&r);
    let s = r.controller.snapshot();
    assert_eq!(s.agents.len(), sample_data().sessions.len());
    assert!(!s.inbox.is_empty() && !s.repos.is_empty());
    let called = r.core.methods_called();
    assert!(!called
        .iter()
        .any(|m| m.starts_with("approvals.") || m.starts_with("policies.")));
    assert_eq!(s.credentials.len(), 1);
    assert_eq!(s.hosts.len(), 3);
    assert!(matches!(s.connectors, Connectors::Loaded(ref l) if l.len() == 4));
    assert!(s.load_errors.is_empty());
}

#[test]
fn an_empty_core_loads_as_empty_not_as_an_error() {
    let r = rig(FakeData::default());
    start_and_load(&r);
    let s = r.controller.snapshot();
    assert!(s.agents.is_empty() && s.inbox.is_empty());
    assert!(s.load_errors.is_empty());
}

#[test]
fn a_failing_list_is_reported_for_its_area_only() {
    let mut data = sample_data();
    data.failing_methods.push("inbox.list".into());
    let r = rig(data);
    start_and_load(&r);
    let s = r.controller.snapshot();
    assert!(s.load_errors.contains_key(&Area::Inbox));
    assert_eq!(s.load_errors.len(), 1);
    assert!(!s.agents.is_empty());
}

#[test]
fn relists_everything_after_a_reconnect() {
    let r = rig(sample_data());
    start_and_load(&r);
    r.core.data().sessions.clear();
    r.core.kick_clients();
    wait_for_state(&r.controller, "agents cleared by re-list", |s| {
        s.is_connected() && s.agents.is_empty()
    });
}

#[test]
fn pushed_session_events_reach_the_state_and_notices_reach_the_listener() {
    let r = rig(FakeData::default());
    let changes = collect_changes(&r.controller);
    start_and_load(&r);
    let session = sample_data().sessions.remove(0);
    r.core.push_event(&Event::SessionChanged(session.clone()));
    wait_for_state(&r.controller, "session pushed", |s| {
        s.agents.contains_key(&session.id)
    });
    r.core.push_event(&Event::Notice {
        kind: NoticeKind::AgentFinished,
        title: "Finished".into(),
        body: "The agent is done".into(),
        session_id: Some(session.id.clone()),
        connector: None,
        question_id: None,
    });
    let notice = loop {
        match changes
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("a change")
        {
            Change::Notice(n) => break n,
            Change::State | Change::TerminalWanted(_) | Change::TerminalType(_) => continue,
        }
    };
    assert_eq!(notice.session_id, Some(session.id));
}

#[test]
fn a_notice_of_a_question_comes_after_the_session_that_shows_it() {
    let mut data = sample_data();
    app_core::testing::enable_questions(&mut data);
    let r = rig(data);
    let changes = collect_changes(&r.controller);
    start_and_load(&r);
    // Core's notice is here before its change of the session.
    let question = {
        let mut data = r.core.data();
        let session = data
            .sessions
            .iter_mut()
            .find(|s| s.id == "q-command")
            .unwrap();
        let question = session.question.as_mut().unwrap();
        question.id = "the-next-one".into();
        question.id.clone()
    };
    r.core.push_event(&Event::Notice {
        kind: NoticeKind::WaitingOnYou,
        title: "Agent".into(),
        body: "Wants to run a command".into(),
        session_id: Some("q-command".into()),
        connector: None,
        question_id: Some(question.clone()),
    });
    let notice = loop {
        match changes
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("a change")
        {
            Change::Notice(n) => break n,
            Change::State | Change::TerminalWanted(_) | Change::TerminalType(_) => continue,
        }
    };
    assert_eq!(notice.question_id.as_ref(), Some(&question));
    let shown = r.controller.snapshot().agents["q-command"].clone();
    assert_eq!(shown.question.unwrap().id, question);
}

#[test]
fn saving_settings_updates_local_state() {
    let r = rig(sample_data());
    start_and_load(&r);
    let mut settings = r.controller.snapshot().settings.unwrap();
    settings.poll_interval_seconds = 300;
    blocking::<Value>(|done| {
        r.controller
            .request(method::SETTINGS_SAVE, json!({"settings": settings}), done)
    })
    .unwrap();
    assert_eq!(
        r.controller
            .snapshot()
            .settings
            .unwrap()
            .poll_interval_seconds,
        300
    );
}

#[test]
fn connector_tokens_go_to_core_and_never_into_state() {
    let r = rig(sample_data());
    start_and_load(&r);
    let secret = "tok-1234567890-do-not-print";
    blocking::<()>(|done| {
        r.controller
            .set_connector_token("github", Secret::new(secret), done)
    })
    .expect("stored");
    let sent = r.core.last_params("connectors.set_token").unwrap();
    assert_eq!(sent["name"], "github");
    assert_eq!(sent["token"], secret);
    wait_for_state(
        &r.controller,
        "connectors reloaded",
        |s| matches!(&s.connectors, Connectors::Loaded(l) if l.iter().any(|c| c.name == "github" && c.is_set)),
    );
    // The state, which is what the UI renders and what debug output prints, holds no trace of it.
    assert!(!format!("{:?}", r.controller.snapshot()).contains(secret));
}

#[test]
fn connector_token_input_is_checked_before_any_request() {
    let r = rig(sample_data());
    start_and_load(&r);
    assert!(blocking::<()>(|d| r
        .controller
        .set_connector_token("github", Secret::new(""), d))
    .is_err());
    assert!(blocking::<()>(|d| r
        .controller
        .set_connector_token("mystery", Secret::new("x"), d))
    .is_err());
    assert!(!r
        .core
        .methods_called()
        .contains(&"connectors.set_token".to_string()));
    assert!(CONNECTOR_NAMES.contains(&"onepassword"));
}

#[test]
fn a_core_without_connectors_is_handled_as_unsupported_not_an_error() {
    let mut data = sample_data();
    data.connectors = None;
    let r = rig(data);
    start_and_load(&r);
    let s = r.controller.snapshot();
    assert_eq!(s.connectors, Connectors::Unsupported);
    assert!(s.load_errors.is_empty());
    let err = blocking::<()>(|d| {
        r.controller
            .set_connector_token("jira", Secret::new("x"), d)
    })
    .unwrap_err();
    assert!(err.is_method_not_found());
}

#[test]
fn usage_without_unpriced_models_still_parses_and_with_them_exposes_the_list() {
    let r = rig(sample_data());
    start_and_load(&r);
    assert!(r
        .controller
        .snapshot()
        .usage
        .unwrap()
        .unpriced_models
        .is_empty());
    r.core.data().unpriced_models = Some(vec!["gpt-9-codex".into()]);
    r.controller.load_usage();
    wait_for_state(&r.controller, "unpriced", |s| {
        s.usage
            .as_ref()
            .is_some_and(|u| u.unpriced_models == vec!["gpt-9-codex".to_string()])
    });
    let mut data = sample_data();
    data.unpriced_models = None; // an older Core omits the field
    let old = rig(data);
    start_and_load(&old);
    assert!(old
        .controller
        .snapshot()
        .usage
        .unwrap()
        .unpriced_models
        .is_empty());
}

#[test]
fn creating_an_agent_adds_it_before_the_event_arrives() {
    let r = rig(FakeData::default());
    start_and_load(&r);
    let form = app_core::forms::NewAgentForm {
        workspace: app_core::forms::WorkspaceChoice::EmptyScratch,
        ..app_core::forms::NewAgentForm::new(&Settings::default())
    };
    let created = blocking::<Session>(|done| {
        r.controller.request(
            method::SESSIONS_CREATE,
            serde_json::to_value(form.to_request().unwrap()).unwrap(),
            done,
        )
    })
    .unwrap();
    assert_eq!(created.state, SessionState::Preparing);
    assert!(r.controller.snapshot().agents.contains_key(&created.id));
}

#[test]
fn a_discarded_agent_stays_on_the_list_as_done_until_it_is_removed() {
    let r = rig(sample_data());
    start_and_load(&r);
    blocking::<Value>(|d| {
        r.controller
            .request(method::SESSIONS_DISCARD, json!({"id": "ag-scratch"}), d)
    })
    .unwrap();
    let s = r.controller.snapshot();
    assert_eq!(s.agents["ag-scratch"].state, SessionState::Done);
}

fn remove(r: &common::Rig, ids: &[&str]) -> RemoveSessionsResult {
    let ids: Vec<String> = ids.iter().map(|s| s.to_string()).collect();
    blocking(|d| r.controller.remove_agents(ids, d)).expect("removed")
}

#[test]
fn removing_finished_agents_takes_them_off_the_list_and_core_forgets_them() {
    let r = rig(sample_data());
    start_and_load(&r);
    let result = remove(&r, &["ag-done", "ag-failed"]);
    assert_eq!(result.removed, ["ag-done", "ag-failed"]);
    assert!(result.kept.is_empty());
    let s = r.controller.snapshot();
    assert!(!s.agents.contains_key("ag-done") && !s.agents.contains_key("ag-failed"));
    assert!(r.core.data().sessions.iter().all(|x| x.id != "ag-done"));
    // a re-list (after a reconnect) does not bring them back
    r.core.kick_clients();
    wait_for_state(&r.controller, "re-listed", |s| {
        s.is_connected() && s.loaded_once && !s.agents.is_empty()
    });
    assert!(!r.controller.snapshot().agents.contains_key("ag-done"));
}

#[test]
fn removing_keeps_what_core_keeps_and_says_why() {
    let mut data = sample_data();
    data.live_agents = vec!["ag-failed".into()];
    let r = rig(data);
    start_and_load(&r);
    let result = remove(&r, &["ag-failed", "ag-docdb", "nope", "ag-done"]);
    assert_eq!(result.removed, ["ag-done"]);
    let kept: Vec<&str> = result.kept.iter().map(|k| k.id.as_str()).collect();
    assert_eq!(kept, ["ag-failed", "ag-docdb", "nope"]);
    assert!(result.kept[0].reason.contains("still running"));
    let s = r.controller.snapshot();
    assert!(s.agents.contains_key("ag-failed") && s.agents.contains_key("ag-docdb"));
}

#[test]
fn an_inbox_item_of_a_removed_agent_is_free_again_after_the_inbox_is_reloaded() {
    let r = rig(sample_data());
    start_and_load(&r);
    assert_eq!(
        r.controller
            .snapshot()
            .inbox
            .iter()
            .find(|i| i.id == "item-do-4590")
            .and_then(|i| i.session_id.clone()),
        Some("ag-done".into())
    );
    remove(&r, &["ag-done"]);
    wait_for_state(&r.controller, "inbox item freed", |s| {
        s.inbox
            .iter()
            .any(|i| i.id == "item-do-4590" && i.session_id.is_none())
    });
}

#[test]
fn an_older_core_hides_removing_and_a_current_one_shows_it() {
    let r = rig(sample_data());
    start_and_load(&r);
    wait_for_state(&r.controller, "probed", |s| s.remove_supported.is_some());
    assert_eq!(r.controller.snapshot().remove_supported, Some(true));
    assert_eq!(r.core.data().sessions.len(), sample_data().sessions.len());

    let mut data = sample_data();
    data.remove_supported = false;
    let old = rig(data);
    start_and_load(&old);
    wait_for_state(&old.controller, "probed", |s| s.remove_supported.is_some());
    assert_eq!(old.controller.snapshot().remove_supported, Some(false));
    let done = old.controller.snapshot().agents["ag-done"].clone();
    assert!(!app_core::viewmodel::can_remove(
        &old.controller.snapshot(),
        &done
    ));
}

#[test]
fn marking_an_item_seen_updates_the_unseen_count() {
    let r = rig(sample_data());
    start_and_load(&r);
    let before = r.controller.snapshot().inbox_unseen();
    blocking::<Value>(|d| {
        r.controller
            .request(method::INBOX_MARK_SEEN, json!({"id": "item-do-4710"}), d)
    })
    .unwrap();
    assert_eq!(r.controller.snapshot().inbox_unseen(), before - 1);
}

#[test]
fn closing_the_app_only_reads_and_never_ends_an_agent() {
    let r = rig(sample_data());
    start_and_load(&r);
    r.controller.stop();
    let called = r.core.methods_called();
    let ending = [
        "sessions.finish",
        "sessions.discard",
        "sessions.retry",
        "sessions.graduate",
    ];
    assert!(
        called.iter().all(|m| !ending.contains(&m.as_str())),
        "{called:?}"
    );
    assert!(
        called.iter().all(|m| m.ends_with(".list")
            || m.ends_with(".get")
            || m == "system.ping"
            // Asked without parameters, which changes nothing.
            || m == "sessions.answer"
            || m == "connectors.connect"
            || m == "events.subscribe"
            || m == "terminals.register"
            || m == "usage.summary"
            || m == "extensions.warnings"
            || m == "updates.status"
            || m == "agents.programs"
            // asking Core whether it knows the method, with no agent named: it changes nothing
            || m == "sessions.remove"),
        "{called:?}"
    );
    assert_eq!(
        r.core.last_params("sessions.remove").unwrap()["ids"],
        json!([])
    );
    // Agents are still there for the next run.
    assert_eq!(r.core.data().sessions.len(), sample_data().sessions.len());
}

#[test]
fn skills_and_plugins_load_change_and_report_unsupported_cores() {
    let r = rig(sample_data());
    start_and_load(&r);
    wait_for_state(&r.controller, "extensions", |s| {
        !s.extensions.is_empty() && !s.marketplaces.is_empty()
    });
    let id = "skill:terraform-style";
    blocking::<Extension>(|d| {
        r.controller.request(
            method::EXTENSIONS_SET_ENABLED,
            json!({"id": id, "enabled": false}),
            d,
        )
    })
    .unwrap();
    assert!(
        !r.controller
            .snapshot()
            .extensions
            .iter()
            .find(|e| e.id == id)
            .unwrap()
            .enabled
    );
    // A skill the CLI cannot toggle is refused by Core and the error is surfaced.
    let err = blocking::<Extension>(|d| {
        r.controller.request(
            method::EXTENSIONS_SET_ENABLED,
            json!({"id": "skill:builtin-plan", "enabled": false}),
            d,
        )
    })
    .unwrap_err();
    assert!(matches!(err, RpcError::Rpc { .. }));
    blocking::<Value>(|d| {
        r.controller
            .request(method::EXTENSIONS_REMOVE, json!({"id": id}), d)
    })
    .unwrap();
    assert!(!r
        .controller
        .snapshot()
        .extensions
        .iter()
        .any(|e| e.id == id));

    let mut data = sample_data();
    data.extensions_supported = false;
    let old = rig(data);
    start_and_load(&old);
    wait_for_state(&old.controller, "unsupported", |s| s.extensions_unsupported);
    assert!(old.controller.snapshot().load_errors.is_empty());
}

#[test]
fn an_agents_info_lists_only_what_it_sees() {
    let r = rig(sample_data());
    start_and_load(&r);
    let seen = blocking::<Vec<Extension>>(|d| {
        r.controller.request(
            method::EXTENSIONS_LIST,
            json!({"session_id": "ag-docdb"}),
            d,
        )
    })
    .unwrap();
    assert_eq!(seen.len(), 4);
    let other = blocking::<Vec<Extension>>(|d| {
        r.controller.request(
            method::EXTENSIONS_LIST,
            json!({"session_id": "ag-certs"}),
            d,
        )
    })
    .unwrap();
    assert!(other.is_empty());
}

fn program(
    agent: AgentKind,
    source: ProgramSource,
    path: Option<&str>,
    problem: Option<&str>,
) -> AgentProgram {
    AgentProgram {
        agent,
        source,
        path: path.map(str::to_string),
        problem: problem.map(str::to_string),
    }
}

fn loaded_programs(c: &app_core::controller::Controller) -> Vec<AgentProgram> {
    wait_for_state(c, "programs answered", |s| {
        matches!(s.programs, Programs::Loaded(_))
    });
    match c.snapshot().programs {
        Programs::Loaded(list) => list,
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_programs_in_use_load_on_request_and_a_missing_one_is_reported() {
    let mut data = sample_data();
    data.programs = Some(vec![
        program(
            AgentKind::Claude,
            ProgramSource::Missing,
            None,
            Some("Not found. Install it or choose it here."),
        ),
        program(
            AgentKind::Codex,
            ProgramSource::Found,
            Some("/home/u/.local/bin/codex"),
            None,
        ),
    ]);
    let r = rig(data);
    start_and_load(&r);
    assert_eq!(r.controller.snapshot().programs, Programs::Unknown);
    r.controller.load_programs();
    let list = loaded_programs(&r.controller);
    assert_eq!(list[0].source, ProgramSource::Missing);
    assert_eq!(list[0].path, None);
    assert_eq!(list[1].path.as_deref(), Some("/home/u/.local/bin/codex"));
    assert!(r.controller.snapshot().load_errors.is_empty());
}

#[test]
fn a_core_without_the_programs_method_is_unsupported_not_an_error() {
    let mut data = sample_data();
    data.programs = None;
    let r = rig(data);
    start_and_load(&r);
    r.controller.load_programs();
    wait_for_state(&r.controller, "answered", |s| {
        s.programs == Programs::Unsupported
    });
    assert!(r.controller.snapshot().load_errors.is_empty());
}

#[test]
fn saving_settings_looks_for_the_programs_again_and_keeps_every_other_setting() {
    let r = rig(sample_data());
    start_and_load(&r);
    let mut settings = r.controller.snapshot().settings.unwrap();
    settings.claude_path = "~/tools/claude".into();
    blocking::<Settings>(|d| {
        r.controller
            .request(method::SETTINGS_SAVE, json!({"settings": settings}), d)
    })
    .unwrap();
    wait_until("programs reloaded", || {
        matches!(&r.controller.snapshot().programs,
            Programs::Loaded(l) if l[0].source == ProgramSource::Setting)
    });
    let kept = r.core.data().settings.clone();
    assert_eq!(kept.claude_path, "~/tools/claude");
    assert_eq!(kept.jira_base_url, "https://example.atlassian.net");
    assert_eq!(
        kept.enabled_sources,
        vec![SourceKind::Jira, SourceKind::Github]
    );
}

#[test]
fn the_programs_of_a_host_are_saved_and_an_older_core_is_not_asked() {
    let r = rig(sample_data());
    start_and_load(&r);
    let mut host = r.controller.snapshot().hosts[1].clone();
    host.claude_path = None;
    assert_eq!(app_core::forms::host_programs(&host, "", ""), None);
    host.claude_path = Some(String::new());
    let params = app_core::forms::host_programs(&host, " ~/bin/claude ", "").unwrap();
    blocking::<Host>(|d| r.controller.request(method::HOSTS_ADD, params, d)).unwrap();
    let saved = |h: &&Host| h.name == host.name;
    let hosts = r.core.data().hosts.clone();
    let hosts: Vec<&Host> = hosts.iter().filter(saved).collect();
    assert_eq!(hosts.len(), 1);
    assert_eq!(hosts[0].claude_path.as_deref(), Some("~/bin/claude"));
}

#[test]
fn a_path_core_refuses_comes_back_as_its_own_words() {
    let r = rig(sample_data());
    start_and_load(&r);
    let mut settings = r.controller.snapshot().settings.unwrap();
    settings.codex_path = "codex".into();
    let err = blocking::<Settings>(|d| {
        r.controller
            .request(method::SETTINGS_SAVE, json!({"settings": settings}), d)
    })
    .unwrap_err();
    assert!(matches!(&err, RpcError::Rpc { code, .. } if *code == error_code::INVALID_PARAMS));
    assert!(
        err.user_message().contains("full path"),
        "{}",
        err.user_message()
    );
    assert_eq!(r.core.data().settings.codex_path, "");
}

fn found_suggestion() -> WorkspaceSuggestion {
    WorkspaceSuggestion {
        primary: Some(RepoCandidate {
            path: "/home/dev/billing".into(),
            name: "billing".into(),
        }),
        also: vec![RepoCandidate {
            path: "/home/dev/docs".into(),
            name: "docs".into(),
        }],
        confidence: SuggestConfidence::High,
        reason: "The ticket names the billing service.".into(),
        method: SuggestMethod::Agent,
        problem: None,
    }
}

#[test]
fn suggesting_a_repository_sends_the_item_or_the_text_and_the_agent() {
    let mut data = sample_data();
    data.suggest = app_core::testing::FakeSuggest::Answer(found_suggestion());
    let r = rig(data);
    start_and_load(&r);
    let answer = blocking::<WorkspaceSuggestion>(|d| {
        r.controller
            .suggest_workspace(Some("item-1".into()), None, Some(AgentKind::Codex), d)
    })
    .unwrap();
    assert_eq!(answer.primary.unwrap().name, "billing");
    let sent = r.core.last_params("workspace.suggest").unwrap();
    assert_eq!(sent["source_item_id"], "item-1");
    assert_eq!(sent["agent"], "codex");
    assert!(sent.get("text").is_none());
    blocking::<WorkspaceSuggestion>(|d| {
        r.controller
            .suggest_workspace(None, Some("Fix the rounding of invoices".into()), None, d)
    })
    .unwrap();
    let sent = r.core.last_params("workspace.suggest").unwrap();
    assert_eq!(sent["text"], "Fix the rounding of invoices");
    assert!(sent.get("source_item_id").is_none() && sent.get("agent").is_none());
}

#[test]
fn a_core_without_workspace_suggest_answers_method_not_found() {
    let r = rig(sample_data());
    start_and_load(&r);
    let err = blocking::<WorkspaceSuggestion>(|d| {
        r.controller
            .suggest_workspace(Some("item-1".into()), None, None, d)
    })
    .unwrap_err();
    assert!(err.is_method_not_found());
}

#[test]
fn the_suggestion_setting_is_kept_when_settings_are_saved() {
    let r = rig(sample_data());
    start_and_load(&r);
    let mut settings = r.controller.snapshot().settings.unwrap();
    assert!(settings.suggest_workspace, "on by default");
    settings.suggest_workspace = false;
    blocking::<Settings>(|d| {
        r.controller
            .request(method::SETTINGS_SAVE, json!({"settings": settings}), d)
    })
    .unwrap();
    assert!(!r.core.data().settings.suggest_workspace);
}

#[test]
fn dismiss_all_sends_exactly_the_shown_ids() {
    let r = rig(sample_data());
    start_and_load(&r);
    let state = r.controller.snapshot();
    let filter = InboxFilter {
        source: Some(SourceKind::Github),
        show_dismissed: true,
        ..InboxFilter::default()
    };
    let shown = filter_inbox(&state.inbox, &filter, "");
    assert!(shown.iter().any(|i| i.dismissed), "one of them is already");
    let ids = dismissable_ids(&shown);
    assert_eq!(ids, ["item-gh-218", "item-gh-240", "item-gh-231"]);

    // It arrives while the question is open.
    let mut late = shown[0].clone();
    late.id = "item-gh-late".into();
    late.dismissed = false;
    r.core.data().inbox.push(late);
    let answer = blocking::<Value>(|d| {
        r.controller
            .request(method::INBOX_DISMISS_MANY, json!({"ids": ids}), d)
    })
    .unwrap();

    assert_eq!(answer, json!({"dismissed": 3}));
    let sent = r.core.last_params("inbox.dismiss_many").unwrap();
    assert_eq!(
        sent,
        json!({"ids": ["item-gh-218", "item-gh-240", "item-gh-231"]})
    );
    wait_for_state(&r.controller, "dismissed, the late one not", |s| {
        let dismissed = |id: &str| s.inbox.iter().find(|i| i.id == id).map(|i| i.dismissed);
        dismissed("item-gh-240") == Some(true) && dismissed("item-gh-late") == Some(false)
    });
}

fn credential(name: &str) -> Credential {
    Credential {
        name: name.into(),
        kind: "secret_service".into(),
        reference: name.into(),
        ttl_seconds: 900,
        env_var: Some("DEPLOY_TOKEN".into()),
        aws_source_profile: None,
        aws_region: None,
    }
}

#[test]
fn a_saved_credential_sends_its_value_once_and_never_keeps_it() {
    let r = rig(sample_data());
    start_and_load(&r);
    let secret = "value-1234567890-do-not-print";
    blocking::<Credential>(|d| {
        r.controller
            .save_credential(&credential("deploy"), Some(Secret::new(secret)), d)
    })
    .unwrap();
    let sent = r.core.last_params("credentials.save").unwrap();
    assert_eq!(sent["secret"], secret);
    assert_eq!(sent["binding"]["kind"], "secret_service");
    assert_eq!(sent["binding"]["env_var"], "DEPLOY_TOKEN");
    assert!(sent["binding"].get("visibility").is_none());
    assert!(sent.get("admin_token").is_none());
    let state = r.controller.snapshot();
    assert!(state.credentials.iter().any(|c| c.name == "deploy"));
    assert!(!format!("{state:?}").contains(secret));

    // Nothing typed: the secret already in the store is left alone.
    blocking::<Credential>(|d| {
        r.controller
            .save_credential(&credential("deploy"), Some(Secret::new("")), d)
    })
    .unwrap();
    let sent = r.core.last_params("credentials.save").unwrap();
    assert!(sent.get("secret").is_none());
}

#[test]
fn a_core_that_takes_answers_is_told_from_one_that_does_not() {
    let r = rig(sample_data());
    start_and_load(&r);
    wait_for_state(&r.controller, "the answer support", |s| s.answers_supported);
    let mut old = sample_data();
    old.answers_supported = false;
    let r = rig(old);
    start_and_load(&r);
    // Asked with the lists, so it has had its answer by now.
    assert!(!r.controller.snapshot().answers_supported);
}

#[test]
fn an_answer_without_a_reply_ends_in_time() {
    let mut data = sample_data();
    data.silent = vec!["sessions.answer".into()];
    let r = rig(data);
    start_and_load(&r);
    r.controller
        .set_answer_timeout(std::time::Duration::from_millis(200));
    let (tx, rx) = std::sync::mpsc::channel();
    r.controller.request::<Value>(
        "sessions.answer",
        json!({"id": "s", "answer": {"yes": {}}}),
        move |result| {
            let _ = tx.send(result);
        },
    );
    let result = rx
        .recv_timeout(std::time::Duration::from_secs(5))
        .expect("an end");
    assert!(matches!(result, Err(RpcError::TimedOut)), "{result:?}");
}
