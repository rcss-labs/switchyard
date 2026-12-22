mod common;
use app_core::api_types::CONNECTOR_NAMES;
use app_core::controller::Change;
use app_core::state::{Area, Connectors, Programs};
use app_core::testing::{add_special_folder_approval, sample_data, FakeData};
use app_core::{RpcError, Secret};
use common::*;
use serde_json::{json, Value};
use std::sync::atomic::Ordering;
use switchyard_proto::*;

#[test]
fn loads_every_list_when_the_connection_is_ready() {
    let r = rig(sample_data());
    start_and_load(&r);
    let s = r.controller.snapshot();
    assert_eq!(s.agents.len(), sample_data().sessions.len());
    assert!(!s.inbox.is_empty() && !s.policies.is_empty() && !s.repos.is_empty());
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
fn pushed_session_events_reach_the_state_and_approvals_make_notices() {
    let r = rig(FakeData::default());
    let changes = collect_changes(&r.controller);
    start_and_load(&r);
    let session = sample_data().sessions.remove(0);
    r.core.push_event(&Event::SessionChanged(session.clone()));
    wait_for_state(&r.controller, "session pushed", |s| {
        s.agents.contains_key(&session.id)
    });
    let approval = sample_data().approvals.remove(0);
    r.core.push_event(&Event::ApprovalRequested(approval));
    let notice = loop {
        match changes
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("a change")
        {
            Change::Notice(n) => break n,
            Change::State | Change::TerminalWanted(_) => continue,
        }
    };
    assert_eq!(notice.approval_id.as_deref(), Some("appr-1"));
}

#[test]
fn deciding_an_approval_updates_state_and_sends_the_answer_source() {
    let r = rig(sample_data());
    start_and_load(&r);
    let result = blocking(|done| {
        r.controller.decide_approval(
            "appr-1",
            ApprovalDecision::Once,
            AnsweredFrom::App,
            None,
            done,
        )
    })
    .expect("decided");
    assert_eq!(result.decision, Some(ApprovalDecision::Once));
    let sent = r.core.last_params("approvals.decide").unwrap();
    assert_eq!(sent["answered_from"], "app");
    assert!(
        sent.get("admin_token").is_none(),
        "allow once must not need admin"
    );
    assert_eq!(r.gate.calls.load(Ordering::SeqCst), 0);
    let pending: Vec<String> = r
        .controller
        .snapshot()
        .pending_approvals()
        .map(|a| a.id.clone())
        .collect();
    assert_eq!(
        pending,
        vec!["appr-2".to_string()],
        "only the one with a warning is left"
    );
}

#[test]
fn always_needs_the_admin_token_and_asks_the_gate_once() {
    let r = rig(sample_data());
    start_and_load(&r);
    blocking(|done| {
        r.controller.decide_approval(
            "appr-1",
            ApprovalDecision::Always,
            AnsweredFrom::App,
            None,
            done,
        )
    })
    .expect("decided");
    assert_eq!(r.gate.calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        r.core.last_params("approvals.decide").unwrap()["admin_token"],
        "fake-admin-token"
    );
    assert!(r.controller.admin_unlocked());
}

#[test]
fn an_already_decided_approval_reports_a_conflict() {
    let r = rig(sample_data());
    start_and_load(&r);
    let err = blocking::<Approval>(|done| {
        r.controller.decide_approval(
            "appr-0",
            ApprovalDecision::Once,
            AnsweredFrom::App,
            None,
            done,
        )
    })
    .unwrap_err();
    assert!(err.is_conflict());
}

#[test]
fn admin_calls_unlock_once_and_reuse_the_token() {
    let r = rig(sample_data());
    start_and_load(&r);
    for name in ["a", "b"] {
        blocking::<Value>(|done| {
            r.controller.request_admin(
                method::HOSTS_ADD,
                json!({"name": name, "ssh_target": "me@x"}),
                done,
            )
        })
        .expect("added");
    }
    assert_eq!(r.gate.calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        r.core
            .methods_called()
            .iter()
            .filter(|m| *m == "admin.unlock")
            .count(),
        1
    );
    assert!(r.controller.snapshot().hosts.iter().any(|h| h.name == "b"));
}

#[test]
fn cancelling_the_unlock_fails_the_call_without_touching_core() {
    let r = rig(sample_data());
    start_and_load(&r);
    r.gate.allow.store(false, Ordering::SeqCst);
    let err = blocking::<Value>(|done| {
        r.controller.request_admin(
            method::SETTINGS_SAVE,
            json!({"settings": Settings::default()}),
            done,
        )
    })
    .unwrap_err();
    assert!(matches!(err, RpcError::Local(_)));
    assert!(!r
        .core
        .methods_called()
        .contains(&"admin.unlock".to_string()));
    assert!(!r
        .core
        .methods_called()
        .contains(&"settings.save".to_string()));
}

#[test]
fn a_stale_admin_token_is_replaced_and_the_call_retried_once() {
    let r = rig(sample_data());
    start_and_load(&r);
    blocking::<Value>(|done| {
        r.controller.request_admin(
            method::HOSTS_ADD,
            json!({"name": "a", "ssh_target": "me@x"}),
            done,
        )
    })
    .unwrap();
    // Core restarts with a new token while the client still holds the old one.
    r.core.data().admin_token = "second-token".into();
    blocking::<Value>(|done| {
        r.controller
            .request_admin(method::HOSTS_REMOVE, json!({"name": "a"}), done)
    })
    .expect("retried");
    assert_eq!(r.gate.calls.load(Ordering::SeqCst), 2);
    assert!(!r.controller.snapshot().hosts.iter().any(|h| h.name == "a"));
}

#[test]
fn settings_and_policy_saves_update_local_state() {
    let r = rig(sample_data());
    start_and_load(&r);
    let mut settings = r.controller.snapshot().settings.unwrap();
    settings.poll_interval_seconds = 300;
    blocking::<Value>(|done| {
        r.controller
            .request_admin(method::SETTINGS_SAVE, json!({"settings": settings}), done)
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

    blocking::<Value>(|done| {
        r.controller
            .request_admin(method::POLICIES_DELETE, json!({"name": "balanced"}), done)
    })
    .unwrap();
    assert!(r.controller.snapshot().policies.is_empty());
}

#[test]
fn connector_tokens_go_to_core_with_the_admin_token_and_never_into_state() {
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
    assert_eq!(sent["admin_token"], "fake-admin-token");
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
fn removing_finished_agents_takes_them_and_their_approvals_off_the_list_and_core_forgets_them() {
    let r = rig(sample_data());
    start_and_load(&r);
    r.core
        .data()
        .approvals
        .push(decided_approval("appr-done", "ag-done"));
    let result = remove(&r, &["ag-done", "ag-failed"]);
    assert_eq!(result.removed, ["ag-done", "ag-failed"]);
    assert!(result.kept.is_empty());
    let s = r.controller.snapshot();
    assert!(!s.agents.contains_key("ag-done") && !s.agents.contains_key("ag-failed"));
    assert!(s.approvals.iter().all(|a| a.session_id != "ag-done"));
    assert!(r.core.data().sessions.iter().all(|x| x.id != "ag-done"));
    // a re-list (after a reconnect) does not bring them back
    r.core.kick_clients();
    wait_for_state(&r.controller, "re-listed", |s| {
        s.is_connected() && s.loaded_once && !s.agents.is_empty()
    });
    assert!(!r.controller.snapshot().agents.contains_key("ag-done"));
}

fn decided_approval(id: &str, session: &str) -> Approval {
    let mut a = sample_data().approvals.remove(1);
    a.id = id.into();
    a.session_id = session.into();
    a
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
        r.controller.request_admin(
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
        r.controller.request_admin(
            method::EXTENSIONS_SET_ENABLED,
            json!({"id": "skill:builtin-plan", "enabled": false}),
            d,
        )
    })
    .unwrap_err();
    assert!(matches!(err, RpcError::Rpc { .. }));
    blocking::<Value>(|d| {
        r.controller
            .request_admin(method::EXTENSIONS_REMOVE, json!({"id": id}), d)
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

#[test]
fn approvals_keep_the_other_gated_parts_and_policies_keep_the_mcp_allowlist() {
    let r = rig(sample_data());
    start_and_load(&r);
    wait_for_state(&r.controller, "loaded", |s| {
        s.approvals.iter().any(|a| !a.also.is_empty())
            && s.policies.iter().any(|p| !p.mcp_allowlist.is_empty())
    });
    let state = r.controller.snapshot();
    let approval = state.approvals.iter().find(|a| a.id == "appr-1").unwrap();
    assert_eq!(approval.also.len(), 1);
    assert_eq!(
        state.policies[0].mcp_allowlist,
        vec!["github__*".to_string(), "jira__search".to_string()]
    );
}

#[test]
fn known_gaps_follow_the_chosen_agent_and_a_core_without_the_method_gives_none() {
    let mut data = sample_data();
    data.known_gaps.clear();
    data.known_gaps.insert(
        "claude".into(),
        vec!["Outbound traffic is not filtered.".into()],
    );
    let r = rig(data);
    start_and_load(&r);
    let gaps = blocking_gaps(&r, AgentKind::Claude);
    assert_eq!(gaps, vec!["Outbound traffic is not filtered.".to_string()]);
    assert!(blocking_gaps(&r, AgentKind::Codex).is_empty());
    assert!(r.core.last_params("policies.known_gaps").unwrap()["agent"] == "codex");

    let mut old = sample_data();
    old.known_gaps_supported = false;
    let r = rig(old);
    start_and_load(&r);
    assert!(blocking_gaps(&r, AgentKind::Claude).is_empty());
}

fn blocking_gaps(r: &Rig, agent: AgentKind) -> Vec<String> {
    let (tx, rx) = std::sync::mpsc::channel();
    r.controller.known_gaps(agent, None, move |gaps| {
        let _ = tx.send(gaps);
    });
    rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap()
}

#[test]
fn an_agent_that_needs_consent_is_flagged_from_the_list_and_cleared_after_a_retry() {
    let data = sample_data();
    let r = rig(data);
    start_and_load(&r);
    wait_for_state(&r.controller, "consent", |s| s.needs_consent("ag-consent"));
    assert!(!r.controller.snapshot().needs_consent("ag-docdb"));
    // Without a choice Core refuses; with one the agent starts and the flag goes away.
    let err = blocking::<Session>(|d| {
        r.controller
            .request(method::SESSIONS_RETRY, json!({"id": "ag-consent"}), d)
    })
    .unwrap_err();
    assert!(matches!(err, RpcError::Rpc { .. }));
    blocking::<Session>(|d| {
        r.controller
            .retry_agent("ag-consent", app_core::controller::RetryChoice::Trust, d)
    })
    .unwrap();
    assert_eq!(
        r.core.last_params("sessions.retry").unwrap()["trust_project_hooks"],
        true
    );
    wait_for_state(&r.controller, "cleared", |s| !s.needs_consent("ag-consent"));
    blocking::<Session>(|d| {
        r.controller
            .retry_agent("ag-consent", app_core::controller::RetryChoice::Isolate, d)
    })
    .unwrap();
    assert_eq!(
        r.core.last_params("sessions.retry").unwrap()["isolate_project"],
        true
    );
}

#[test]
fn trusting_a_project_with_unreviewable_files_is_refused_and_isolating_works() {
    let r = rig(sample_data());
    start_and_load(&r);
    let err = blocking::<Session>(|d| {
        r.controller.retry_agent(
            "ag-unreviewable",
            app_core::controller::RetryChoice::Trust,
            d,
        )
    })
    .unwrap_err();
    assert!(matches!(err, RpcError::Rpc { .. }));
    assert!(r.controller.snapshot().needs_consent("ag-unreviewable"));
    blocking::<Session>(|d| {
        r.controller.retry_agent(
            "ag-unreviewable",
            app_core::controller::RetryChoice::Isolate,
            d,
        )
    })
    .unwrap();
    wait_for_state(&r.controller, "cleared", |s| {
        !s.needs_consent("ag-unreviewable")
    });
    let state = r.controller.snapshot();
    assert!(state.agents["ag-unreviewable"]
        .unreviewable_files
        .is_empty());
}

#[test]
fn approving_the_plan_marks_it_approved_so_the_gate_closes() {
    let r = rig(sample_data());
    start_and_load(&r);
    wait_for_state(&r.controller, "gated", |s| {
        s.agents
            .get("ag-certs")
            .is_some_and(app_core::viewmodel::plan_approval_open)
    });
    blocking::<Session>(|d| {
        r.controller
            .request(method::SESSIONS_APPROVE_PLAN, json!({"id": "ag-certs"}), d)
    })
    .unwrap();
    wait_for_state(&r.controller, "approved", |s| {
        s.agents
            .get("ag-certs")
            .is_some_and(|a| !app_core::viewmodel::plan_approval_open(a))
    });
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
            .request_admin(method::SETTINGS_SAVE, json!({"settings": settings}), d)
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
    blocking::<Host>(|d| r.controller.request_admin(method::HOSTS_ADD, params, d)).unwrap();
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
            .request_admin(method::SETTINGS_SAVE, json!({"settings": settings}), d)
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
fn allowing_a_folder_sends_open_folder_and_the_agent_lists_it_afterwards() {
    let mut data = sample_data();
    data.approvals[0].folder = Some(ApprovalFolder {
        path: "/home/dev/code/infra".into(),
        name: "infra".into(),
        shown_path: "/home/dev/code/infra".into(),
        access: "Full access.".into(),
        about: None,
        is_repo: true,
        dirty: false,
        other_agents: vec![],
        only_whole_folder: false,
        no_dialog: false,
    });
    let r = rig(data);
    start_and_load(&r);
    blocking::<Approval>(|d| {
        r.controller.decide_approval_opening(
            "appr-1",
            ApprovalDecision::Session,
            AnsweredFrom::App,
            None,
            true,
            d,
        )
    })
    .unwrap();
    let sent = r.core.last_params("approvals.decide").unwrap();
    assert_eq!(sent["decision"], "session");
    assert_eq!(sent["open_folder"], true);
    wait_for_state(&r.controller, "folder listed", |s| {
        s.agents["ag-docdb"].extra_folders == vec!["/home/dev/code/infra".to_string()]
    });
}

#[test]
fn the_folder_of_an_approval_arrives_with_everything_the_owner_must_read() {
    let mut data = sample_data();
    add_special_folder_approval(&mut data, "whole");
    let r = rig(data);
    start_and_load(&r);
    let state = r.controller.snapshot();
    let folder = state
        .approvals
        .iter()
        .find(|a| a.id == "appr-folder")
        .and_then(|a| a.folder.clone())
        .expect("folder");
    assert!(folder.only_whole_folder);
    assert!(!folder.access.is_empty());
    assert!(!state.answerable_once("appr-folder"));

    let mut data = sample_data();
    add_special_folder_approval(&mut data, "agents");
    let r = rig(data);
    start_and_load(&r);
    let state = r.controller.snapshot();
    let folder = state
        .approvals
        .iter()
        .find(|a| a.id == "appr-folder")
        .and_then(|a| a.folder.clone())
        .unwrap();
    assert!(folder.other_agents.len() > 1, "{folder:?}");
    assert!(!state.agents["ag-flaky"].other_agents.is_empty());
}

#[test]
fn the_home_folder_says_what_it_is() {
    let mut data = sample_data();
    add_special_folder_approval(&mut data, "home");
    let r = rig(data);
    start_and_load(&r);
    let state = r.controller.snapshot();
    let folder = state
        .approvals
        .iter()
        .find(|a| a.id == "appr-folder")
        .and_then(|a| a.folder.clone())
        .unwrap();
    assert!(folder.about.is_some());
    assert!(state.answerable_once("appr-folder"));
}

#[test]
fn every_other_decision_sends_no_open_folder() {
    let r = rig(sample_data());
    start_and_load(&r);
    blocking::<Approval>(|d| {
        r.controller
            .decide_approval("appr-1", ApprovalDecision::Once, AnsweredFrom::App, None, d)
    })
    .unwrap();
    assert!(r
        .core
        .last_params("approvals.decide")
        .unwrap()
        .get("open_folder")
        .is_none());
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
            .request_admin(method::SETTINGS_SAVE, json!({"settings": settings}), d)
    })
    .unwrap();
    assert!(!r.core.data().settings.suggest_workspace);
}

#[test]
fn extra_folders_reach_core_when_an_agent_is_created() {
    let r = rig(FakeData::default());
    start_and_load(&r);
    let form = app_core::forms::NewAgentForm {
        repo_path: "/home/dev/billing".into(),
        extra_folders: vec!["/home/dev/docs".into()],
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
    assert_eq!(created.extra_folders, vec!["/home/dev/docs".to_string()]);
}
