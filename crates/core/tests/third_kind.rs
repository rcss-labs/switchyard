//! OpenCode as a kind that Core knows and cannot start yet: real Core behind its socket. An
//! OpenCode agent cannot be made through a call, so the stored kind of a Claude agent is changed.

mod common;

use common::direct::{id_of, rig, rig_with, Rig};
use common::insight::script;
use serde_json::{json, Value};
use switchyard_proto::{error_code, AgentKind};

async fn turned_opencode(rig: &mut Rig) -> String {
    let id = id_of(&rig.scratch(json!({"agent": "claude"})).await);
    let store = rig.store();
    let mut session = store.get_session(&id).unwrap().unwrap();
    session.agent = AgentKind::Opencode;
    store.upsert_session(&session).unwrap();
    id
}

#[tokio::test]
async fn an_opencode_agent_cannot_be_started_yet() {
    let mut rig = rig().await;
    let asked = json!({"name": "o", "agent": "opencode", "workspace": {"kind": "scratch"}});
    let (code, why) = rig.err("sessions.create", asked).await;
    assert_eq!(code, error_code::CONFLICT, "{why}");
    assert_eq!(why, "OpenCode cannot be started yet");

    let mut settings = rig.ok("settings.get", Value::Null).await;
    settings["default_agent"] = json!("opencode");
    rig.ok("settings.save", json!({"settings": settings})).await;
    let asked = json!({"name": "o", "workspace": {"kind": "scratch"}});
    let (_, why) = rig.err("sessions.create", asked).await;
    assert_eq!(why, "OpenCode cannot be started yet");

    let sessions = rig.ok("sessions.list", Value::Null).await;
    assert_eq!(sessions, json!([]), "nothing was made");
}

#[tokio::test]
async fn the_lists_of_agents_name_the_third_only_where_it_has_the_ability() {
    let mut rig = rig().await;
    let programs = rig.ok("agents.programs", Value::Null).await;
    let kinds: Vec<&Value> = programs
        .as_array()
        .unwrap()
        .iter()
        .map(|p| &p["agent"])
        .collect();
    assert_eq!(kinds, ["claude", "codex", "opencode"]);
    let limits = rig.ok("limits.get", Value::Null).await;
    let tools = limits["tools"].as_array().unwrap();
    assert!(tools.iter().all(|t| t["agent"] != "opencode"), "{limits}");
}

#[tokio::test]
async fn a_short_question_does_not_go_to_opencode() {
    let mut rig = rig_with(|cfg| {
        let web = cfg.home.join("IdeaProjects/web");
        std::fs::create_dir_all(web.join(".git")).unwrap();
        let claude = cfg.home.join("tools/claude");
        std::fs::create_dir_all(claude.parent().unwrap()).unwrap();
        let answer = json!({"type": "result", "is_error": false, "structured_output":
            {"primary": "r1", "also": [], "confidence": "medium", "reason": "by claude"}});
        script(
            &claude,
            &format!("cat >/dev/null\ncat <<'JSON'\n{answer}\nJSON"),
        );
        cfg.claude_executable = Some(claude.display().to_string());
    })
    .await;
    let asked = json!({"text": "the form is broken", "agent": "opencode"});
    let suggestion = rig.ok("workspace.suggest", asked).await;
    assert_eq!(suggestion["method"], "agent", "{suggestion}");
    assert_eq!(suggestion["reason"], "by claude", "{suggestion}");
}

#[tokio::test]
async fn usage_search_and_limits_skip_a_kind_that_has_none() {
    let mut rig = rig().await;
    let id = turned_opencode(&mut rig).await;

    let found = rig.ok("sessions.workers", json!({"id": id})).await;
    assert_eq!(found["supported"], false, "{found}");

    let limits = json!({"five_hour": {"used_percentage": 50.0, "resets_at": 4_000_000_000u64}});
    let line = json!({"session_id": id, "rate_limits": limits, "auto_continue": true});
    rig.ok("hook.status_line", line).await;
    let told = rig.ok("limits.get", Value::Null).await;
    assert_eq!(told["tools"][0]["source"], "none", "{told}");

    rig.event(&id, "UserPromptSubmit", json!({"prompt": "go"}))
        .await;
    let task = json!({"tool_name": "TaskCreate", "tool_input": {"subject": "one"},
        "tool_response": {"task": {"id": "1"}}});
    rig.event(&id, "PostToolUse", task).await;
    let todos = json!({"tool_name": "TodoWrite", "tool_input":
        {"todos": [{"content": "two", "status": "pending"}]}});
    rig.event(&id, "PostToolUse", todos).await;
    let session = rig.session(&id).await;
    assert_ne!(session["progress"]["has_list"], true, "{session}");

    rig.event(&id, "StopFailure", json!({"error": "rate_limit"}))
        .await;
    let session = rig.session(&id).await;
    assert!(session.get("limit_stop").is_none(), "{session}");
}

#[tokio::test]
async fn an_answer_to_opencode_is_neither_waited_for_nor_typed() {
    let mut rig = rig().await;
    let id = turned_opencode(&mut rig).await;
    let asked = json!({"tool_name": "Bash", "tool_input": {"command": "ls"},
        "session_id": "ses_1"});
    let reply = rig.event(&id, "PermissionRequest", asked).await;
    assert!(reply.get("question_id").is_none(), "{reply}");
    let session = rig.session(&id).await;
    let question = session["question"]["id"].clone();
    assert!(question.is_string(), "{session}");
    assert!(session["question"].get("dialog").is_none(), "{session}");
    for answer in [
        json!({"yes": {}}),
        json!({"no": {}}),
        json!({"text": "do not"}),
    ] {
        let params = json!({"id": id, "question_id": question, "answer": answer});
        let (code, why) = rig.err("sessions.answer", params).await;
        assert_eq!(code, error_code::NO_WAITING_HOOK, "{answer}: {why}");
    }
    assert_eq!(rig.session(&id).await["question"]["id"], question);
    let elsewhere = json!({"id": id, "question_id": question, "answer": {"in_terminal": {}}});
    rig.ok("sessions.answer", elsewhere).await;
}
