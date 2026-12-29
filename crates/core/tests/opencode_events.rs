//! What Core does with the events of an OpenCode agent: real Core behind its socket, made-up
//! payloads of `yard run`. An OpenCode agent cannot be started yet, so the stored kind of a
//! Claude agent is changed.

mod common;

use common::direct::{id_of, rig, Rig};
use common::{Client, PATIENCE};
use serde_json::{json, Value};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;
use switchyard_intake::usage::OffsetZone;
use switchyard_proto::{error_code, AgentKind};

const BLIND: &str =
    "Switchyard cannot see what this agent does. It runs; answer it in its terminal.";
const UNSENT: &str =
    "Switchyard cannot see what this agent does. Your first message was not sent: \
     type it in its terminal.";
const HOSTED: &str = "This turn went to OpenCode's hosted model, not your configured one.";

async fn agent(rig: &mut Rig) -> String {
    let id = id_of(&rig.scratch(json!({"agent": "claude"})).await);
    let store = rig.store();
    let mut session = store.get_session(&id).unwrap().unwrap();
    session.agent = AgentKind::Opencode;
    store.upsert_session(&session).unwrap();
    id
}

fn bash(command: &str) -> Value {
    json!({"tool_name": "bash", "tool_input": {"command": command}, "session_id": "ses_1"})
}

fn by_child(mut payload: Value) -> Value {
    payload["agent_id"] = json!("ses_child");
    payload["agent_type"] = json!("explore");
    payload
}

async fn ask(rig: &mut Rig, id: &str, payload: Value) -> String {
    let answer = rig.event(id, "PermissionRequest", payload).await;
    let question = answer["question_id"].as_str();
    question
        .unwrap_or_else(|| panic!("no question id: {answer}"))
        .to_string()
}

/// The waiting part of `yard run`: one held `hook.answer`, on a connection of its own.
async fn waiting(rig: &Rig, id: &str, question: &str) -> Client {
    let mut client = Client::connect(&rig.cfg.socket_path).await;
    let params = json!({"session_id": id, "question_id": question});
    client.send(1, "hook.answer", params).await;
    client
}

async fn told(mut waiting: Client) -> Value {
    let line = waiting.recv().await.expect("no answer");
    assert!(line.get("error").is_none(), "{line}");
    line["result"].clone()
}

/// `sessions.answer`, once Core has seen the hook that waits (it refuses with -32010 before).
async fn answer(rig: &mut Rig, id: &str, question: &str, answer: Value) -> Value {
    let params = json!({"id": id, "question_id": question, "answer": answer});
    let until = std::time::Instant::now() + PATIENCE;
    loop {
        let r = rig.client.call(1, "sessions.answer", params.clone()).await;
        if r["error"]["code"] != -32010 || std::time::Instant::now() > until {
            assert!(r.get("error").is_none(), "{r}");
            return r["result"]["type"].clone();
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn waits(s: &Value, reason: &str) -> bool {
    s["state"] == "waiting_on_me" && s["waiting_reason"] == reason
}

#[tokio::test(flavor = "multi_thread")]
async fn an_opencode_permission_opens_a_question_and_gives_its_id() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    let question = ask(&mut rig, &id, bash("ls")).await;
    let s = rig.session(&id).await;
    assert_eq!(s["question"]["id"], question.as_str(), "{s}");
    assert_eq!(s["question"]["kind"], "permission", "{s}");
    assert!(s["question"].get("dialog").is_none(), "{s}");
    assert!(waits(&s, "terminal"), "{s}");
}

#[tokio::test(flavor = "multi_thread")]
async fn yes_is_once_and_no_is_reject() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    for (given, reply) in [(json!({"yes": {}}), "once"), (json!({"no": {}}), "reject")] {
        let question = ask(&mut rig, &id, bash("ls")).await;
        let hook = waiting(&rig, &id, &question).await;
        answer(&mut rig, &id, &question, given).await;
        assert_eq!(told(hook).await, json!({ "reply": reply }));
        let s = rig.session(&id).await;
        assert_eq!(s["state"], "running", "{s}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_typed_for_a_kind_answered_by_api() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    let question = ask(&mut rig, &id, bash("ls")).await;
    let params = |answer: Value| json!({"id": id, "question_id": question, "answer": answer});

    // Nobody waits for it: it is not typed in its place.
    let (code, why) = rig.err("sessions.answer", params(json!({"yes": {}}))).await;
    assert_eq!(code, error_code::NO_WAITING_HOOK, "{why}");

    let hook = waiting(&rig, &id, &question).await;
    for refused in [
        json!({"text": "do not"}),
        json!({"yes": {"mode": "auto"}}),
        json!({"choices": {"a": "b"}}),
    ] {
        let (code, why) = rig.err("sessions.answer", params(refused.clone())).await;
        assert_eq!(code, -32602, "{refused}: {why}");
    }
    assert_eq!(rig.session(&id).await["question"]["id"], question.as_str());
    let typed = answer(&mut rig, &id, &question, json!({"yes": {}})).await;
    assert_eq!(typed, json!([]));
    told(hook).await;
}

fn in_parts(tool: &str) -> Value {
    let parts = json!(["test -n x", "echo A", "echo B"]);
    json!({"tool_name": tool, "tool_input": {"resources": parts}, "session_id": "ses_1",
        "incomplete": true})
}

#[tokio::test(flavor = "multi_thread")]
async fn a_permission_known_in_parts_gets_no_yes() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    let question = ask(&mut rig, &id, in_parts("shell")).await;
    let shown = rig.session(&id).await["question"].clone();
    let title = "Wants to run a command; only its parts are known";
    assert_eq!(shown["kind"], "permission", "{shown}");
    assert_eq!(shown["incomplete"], true, "{shown}");
    assert_eq!(shown["yes_no"], false, "{shown}");
    assert_eq!(shown["title"], title, "{shown}");
    assert_eq!(shown["text"], title, "{shown}");
    assert_eq!(shown["detail"], "test -n x\necho A\necho B", "{shown}");

    let hook = waiting(&rig, &id, &question).await;
    let params = |answer: Value| json!({"id": id, "question_id": question, "answer": answer});
    for yes in [json!({"yes": {}}), json!({"yes": {"mode": "auto"}})] {
        let (code, why) = rig.err("sessions.answer", params(yes)).await;
        assert_eq!(code, -32602, "{why}");
        assert_eq!(
            why,
            "Switchyard does not show all of what is asked. Answer Yes in the terminal."
        );
    }
    let s = rig.session(&id).await;
    assert_eq!(s["question"]["id"], question.as_str(), "{s}");
    assert!(waits(&s, "terminal"), "{s}");

    // What the hook gets first is the No: no Yes was queued for it.
    answer(&mut rig, &id, &question, json!({"no": {}})).await;
    assert_eq!(told(hook).await, json!({"reply": "reject"}));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_permission_of_any_kind_known_in_parts_gets_no_yes() {
    let mut rig = rig().await;
    for kind in [AgentKind::Claude, AgentKind::Codex] {
        let id = agent(&mut rig).await;
        let store = rig.store();
        let mut session = store.get_session(&id).unwrap().unwrap();
        session.agent = kind;
        store.upsert_session(&session).unwrap();
        // Codex is given no question id: its hook does not wait.
        rig.event(&id, "PermissionRequest", in_parts("edit")).await;
        let shown = rig.session(&id).await["question"].clone();
        let question = shown["id"].as_str().expect("a question").to_string();
        let title = "Wants to use edit; not all of it is known";
        assert_eq!(shown["title"], title, "{shown}");
        let params = json!({"id": id, "question_id": question, "answer": {"yes": {}}});
        let (code, why) = rig.err("sessions.answer", params).await;
        assert_eq!(code, -32602, "{kind:?}: {why}");
        let in_terminal = json!({"in_terminal": {}});
        answer(&mut rig, &id, &question, in_terminal).await;
        assert!(rig.session(&id).await["question"].is_null());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_permission_without_the_word_of_parts_is_as_before() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    ask(&mut rig, &id, bash("ls")).await;
    let shown = rig.session(&id).await["question"].clone();
    assert_eq!(shown["title"], "Wants to use bash", "{shown}");
    assert_eq!(shown["yes_no"], true, "{shown}");
    assert_eq!(shown["detail"], "ls", "{shown}");
    assert!(shown.get("incomplete").is_none(), "{shown}");
}

/// A request of `yard run` whose `permission` says what the call asks for.
fn requested(tool: &str, input: Value, action: &str, resources: Value) -> Value {
    json!({"tool_name": tool, "tool_input": input, "session_id": "ses_1",
        "permission": {"action": action, "resources": resources}})
}

#[tokio::test(flavor = "multi_thread")]
async fn a_permission_for_something_else_than_the_call_names_it() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    let payload = requested(
        "shell",
        json!({"command": "make"}),
        "external_directory",
        json!(["/outside/*"]),
    );
    let question = ask(&mut rig, &id, payload).await;
    let shown = rig.session(&id).await["question"].clone();
    assert_eq!(
        shown["title"], "Wants permission: external_directory",
        "{shown}"
    );
    assert_eq!(shown["detail"], "For: /outside/*\n\nmake", "{shown}");
    assert_eq!(shown["yes_no"], true, "{shown}");
    assert_ne!(shown["brief"], true, "{shown}");

    let hook = waiting(&rig, &id, &question).await;
    answer(&mut rig, &id, &question, json!({"yes": {}})).await;
    assert_eq!(told(hook).await, json!({"reply": "once"}));
}

#[tokio::test(flavor = "multi_thread")]
async fn two_requests_of_one_call_give_two_different_cards() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    let input = json!({"file_path": "/outside/new.txt", "content": "x"});
    let first_payload = requested(
        "write",
        input.clone(),
        "external_directory",
        json!(["/outside/*"]),
    );
    let first = ask(&mut rig, &id, first_payload).await;
    let card_one = rig.session(&id).await["question"].clone();
    let hook = waiting(&rig, &id, &first).await;
    answer(&mut rig, &id, &first, json!({"yes": {}})).await;
    told(hook).await;

    let second_payload = requested("write", input, "edit", json!(["/outside/new.txt"]));
    let second = ask(&mut rig, &id, second_payload).await;
    let card_two = rig.session(&id).await["question"].clone();
    assert_ne!(first, second);
    assert_eq!(
        card_one["title"], "Wants permission: external_directory",
        "{card_one}"
    );
    assert_eq!(card_two["id"], second.as_str(), "{card_two}");
    assert_eq!(card_two["title"], "Wants to use write", "{card_two}");
    assert_ne!(card_one["detail"], card_two["detail"]);

    // A claude agent ends a call by its PostToolUse: that end must not take the second request.
    let claude = agent(&mut rig).await;
    let store = rig.store();
    let mut session = store.get_session(&claude).unwrap().unwrap();
    session.agent = AgentKind::Claude;
    store.upsert_session(&session).unwrap();
    let command = json!({"command": "make"});
    let first = ask(
        &mut rig,
        &claude,
        requested(
            "Bash",
            command.clone(),
            "external_directory",
            json!(["/outside/*"]),
        ),
    )
    .await;
    let hook = waiting(&rig, &claude, &first).await;
    answer(&mut rig, &claude, &first, json!({"yes": {}})).await;
    told(hook).await;
    let second = ask(
        &mut rig,
        &claude,
        requested("Bash", command.clone(), "Bash", json!(["make"])),
    )
    .await;
    rig.event(
        &claude,
        "PostToolUse",
        json!({"tool_name": "Bash", "tool_input": command, "session_id": "ses_1"}),
    )
    .await;
    let s = rig.session(&claude).await;
    assert_eq!(s["question"]["id"], second.as_str(), "{s}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_permission_for_the_calls_own_action_is_as_before() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    ask(
        &mut rig,
        &id,
        requested(
            "shell",
            json!({"command": "make"}),
            "shell",
            json!(["make"]),
        ),
    )
    .await;
    let shown = rig.session(&id).await["question"].clone();
    assert_eq!(shown["title"], "Wants to run a command", "{shown}");
    assert_eq!(shown["detail"], "make", "{shown}");
    assert_eq!(shown["yes_no"], true, "{shown}");
}

#[tokio::test(flavor = "multi_thread")]
async fn many_resources_that_are_cut_take_no_yes() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    let long = "x".repeat(17 << 10);
    let question = ask(
        &mut rig,
        &id,
        requested(
            "shell",
            json!({"command": "make"}),
            "external_directory",
            json!([long]),
        ),
    )
    .await;
    let shown = rig.session(&id).await["question"].clone();
    assert_eq!(shown["incomplete"], true, "{shown}");
    assert_eq!(shown["yes_no"], false, "{shown}");
    assert_eq!(
        shown["title"], "Wants permission: external_directory; it is too long to show whole",
        "{shown}"
    );
    let (code, _) = rig
        .err(
            "sessions.answer",
            json!({"id": id, "question_id": question, "answer": {"yes": {}}}),
        )
        .await;
    assert_eq!(code, -32602);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_question_asked_in_a_message_is_pasted() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    rig.event(&id, "UserPromptSubmit", json!({})).await;
    let message = json!({"last_assistant_message": "Done. Should I push it?"});
    rig.event(&id, "Stop", message).await;
    let question = rig.session(&id).await["question"]["id"].clone();
    let params = json!({"id": id, "question_id": question, "answer": {"text": "yes please"}});
    let typed = rig.ok("sessions.answer", params).await;
    assert_eq!(typed["type"][0]["paste"], "yes please", "{typed}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_question_ends_when_yard_says_it_is_over() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    let question = ask(&mut rig, &id, bash("ls")).await;
    let over = json!({"session_id": id, "question_id": question, "over": true});
    rig.ok("hook.answer", over).await;
    let s = rig.session(&id).await;
    assert!(s.get("question").is_none(), "{s}");
    assert_eq!(s["state"], "running", "{s}");

    for end in ["Stop", "StopFailure", "Interrupt"] {
        rig.event(&id, "UserPromptSubmit", json!({})).await;
        let question = ask(&mut rig, &id, by_child(bash("ls"))).await;
        let hook = waiting(&rig, &id, &question).await;
        rig.event(&id, end, json!({})).await;
        assert_eq!(told(hook).await, json!({"gone": true}), "{end}");
        assert!(rig.session(&id).await.get("question").is_none(), "{end}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_child_keeps_its_question_when_the_parent_runs_again_and_loses_it_when_it_ends() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    ask(&mut rig, &id, bash("parent")).await;
    let childs = ask(&mut rig, &id, by_child(bash("child"))).await;
    rig.event(&id, "UserPromptSubmit", json!({})).await;
    let s = rig.session(&id).await;
    assert_eq!(s["question"]["id"], childs.as_str(), "{s}");
    assert_eq!(s["question"]["from"], "explore", "{s}");
    assert!(waits(&s, "terminal"), "{s}");

    rig.event(&id, "SubagentStop", by_child(json!({}))).await;
    let s = rig.session(&id).await;
    assert!(s.get("question").is_none(), "{s}");
    assert_eq!(s["state"], "running", "{s}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_childs_events_do_not_end_or_start_the_agents_turn() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    rig.event(&id, "UserPromptSubmit", json!({})).await;
    for end in ["Stop", "StopFailure", "Interrupt"] {
        rig.event(&id, end, by_child(json!({}))).await;
        let s = rig.session(&id).await;
        assert_eq!(s["state"], "running", "{end}: {s}");
    }
    rig.event(&id, "Stop", json!({})).await;
    rig.event(&id, "UserPromptSubmit", by_child(json!({})))
        .await;
    let s = rig.session(&id).await;
    assert!(waits(&s, "question"), "{s}");
}

/// Only the server's word ends a request: the same command may run beside one that asks.
#[tokio::test]
async fn a_tool_call_that_ended_leaves_the_question_to_yard() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    rig.event(&id, "UserPromptSubmit", json!({})).await;
    let question = ask(&mut rig, &id, bash("ls")).await;
    for event in ["PostToolUse", "PostToolUseFailure"] {
        rig.event(&id, event, bash("ls")).await;
        let s = rig.session(&id).await;
        assert_eq!(s["question"]["id"], question.as_str(), "{event}: {s}");
        assert!(waits(&s, "terminal"), "{event}: {s}");
    }
}

#[tokio::test]
async fn a_form_shows_asks_in_its_terminal() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    rig.event(&id, "UserPromptSubmit", json!({})).await;
    let form = json!({"notification_type": "elicitation_dialog"});
    rig.event(&id, "Notification", form).await;
    let s = rig.session(&id).await;
    assert!(waits(&s, "terminal"), "{s}");
    assert!(s.get("question").is_none(), "{s}");
}

#[tokio::test]
async fn the_row_follows_the_events() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    rig.event(&id, "SessionStart", json!({"session_id": "ses_1"}))
        .await;
    rig.event(&id, "UserPromptSubmit", json!({})).await;
    assert_eq!(rig.session(&id).await["state"], "running");
    ask(&mut rig, &id, bash("ls")).await;
    let s = rig.session(&id).await;
    assert!(waits(&s, "terminal"));
    let over = json!({"session_id": id, "question_id": s["question"]["id"], "over": true});
    rig.ok("hook.answer", over).await;
    rig.event(&id, "PostToolUse", bash("ls")).await;
    assert_eq!(rig.session(&id).await["state"], "running");

    let done = json!({"last_assistant_message": "All done."});
    rig.event(&id, "Stop", done).await;
    let s = rig.session(&id).await;
    assert!(waits(&s, "question"), "{s}");
    assert_eq!(s["last_message"], "All done.", "{s}");

    rig.event(&id, "UserPromptSubmit", json!({})).await;
    rig.event(&id, "StopFailure", json!({"error": "no such model"}))
        .await;
    let s = rig.session(&id).await;
    assert!(waits(&s, "question"), "{s}");
    assert_eq!(
        s["last_message"], "The turn ended with an error: no such model",
        "{s}"
    );

    rig.event(&id, "UserPromptSubmit", json!({})).await;
    rig.event(&id, "Interrupt", json!({})).await;
    assert!(waits(&rig.session(&id).await, "question"));
}

#[tokio::test]
async fn a_child_session_marks_the_timeline() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    rig.event(&id, "UserPromptSubmit", json!({})).await;
    rig.event(&id, "SubagentStart", by_child(json!({}))).await;
    rig.event(&id, "SubagentStop", by_child(json!({}))).await;
    let now = chrono::Utc::now();
    let span = json!({"from": now - chrono::Duration::hours(1),
        "to": now + chrono::Duration::hours(1)});
    let timeline = rig.ok("timeline.get", span).await.to_string();
    assert!(timeline.contains("explore"), "{timeline}");
}

#[tokio::test]
async fn blind_is_shown_and_taken_back() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    rig.event(&id, "UserPromptSubmit", json!({})).await;
    let before = rig.session(&id).await;
    for (unsent, sentence) in [(None, BLIND), (Some(true), UNSENT)] {
        let mut notice = json!({"notification_type": "blind"});
        if let Some(unsent) = unsent {
            notice["unsent"] = json!(unsent);
        }
        rig.event(&id, "Notification", notice).await;
        let s = rig.session(&id).await;
        assert_eq!(s["failure_reason"], sentence, "{s}");
        assert_eq!(s["state"], before["state"], "{s}");
        assert_eq!(s.get("waiting_reason"), before.get("waiting_reason"), "{s}");
    }
    for event in ["SubagentStart", "PostToolUse"] {
        rig.event(&id, "Notification", json!({"notification_type": "blind"}))
            .await;
        rig.event(&id, event, json!({})).await;
        let s = rig.session(&id).await;
        assert!(s["failure_reason"].is_null(), "{event}: {s}");
    }
}

fn blind_until_seeing() -> Value {
    json!({"notification_type": "blind", "until_seeing": true})
}

#[tokio::test]
async fn the_warning_stays_until_the_run_sees_again() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    rig.event(&id, "UserPromptSubmit", json!({})).await;
    rig.event(&id, "Notification", blind_until_seeing()).await;
    for event in ["SubagentStart", "PostToolUse", "Notification"] {
        let payload = if event == "Notification" {
            json!({"notification_type": "permission_prompt"})
        } else {
            json!({})
        };
        rig.event(&id, event, payload).await;
        let s = rig.session(&id).await;
        assert_eq!(s["failure_reason"], BLIND, "{event}: {s}");
    }
    let before = rig.session(&id).await;
    rig.event(&id, "Notification", json!({"notification_type": "seeing"}))
        .await;
    let s = rig.session(&id).await;
    assert!(s["failure_reason"].is_null(), "{s}");
    assert_eq!(s["state"], before["state"], "{s}");
    assert_eq!(s.get("waiting_reason"), before.get("waiting_reason"), "{s}");
}

#[tokio::test]
async fn the_warning_outlives_a_restart_of_core() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    rig.event(&id, "UserPromptSubmit", json!({})).await;
    rig.event(&id, "Notification", blind_until_seeing()).await;
    rig.stop_core().await;
    rig.start_core().await;
    rig.event(&id, "PostToolUse", json!({})).await;
    let s = rig.session(&id).await;
    assert_eq!(s["failure_reason"], BLIND, "{s}");
}

#[tokio::test]
async fn seeing_without_a_warning_changes_nothing() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    rig.event(&id, "UserPromptSubmit", json!({})).await;
    let before = rig.session(&id).await;
    rig.event(&id, "Notification", json!({"notification_type": "seeing"}))
        .await;
    let s = rig.session(&id).await;
    assert!(s["failure_reason"].is_null(), "{s}");
    assert_eq!(s["state"], before["state"], "{s}");
}

#[tokio::test]
async fn a_warning_stays_on_an_agent_that_waits_for_the_owner() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    rig.event(&id, "Notification", blind_until_seeing()).await;
    let question = ask(&mut rig, &id, bash("one")).await;
    let s = rig.session(&id).await;
    assert!(waits(&s, "terminal"), "{s}");
    assert_eq!(s["failure_reason"], BLIND, "{s}");
    assert_eq!(s["question"]["id"], question.as_str(), "{s}");
}

/// Sends one request line from a process started by this test, so below the run the test claims.
const SEND: &str =
    r#"$s=IO::Socket::UNIX->new(Peer=>$ARGV[0]) or die; print $s "$ARGV[1]\n"; print scalar <$s>"#;

async fn from_below(rig: &Rig, event: Value) -> Value {
    from_below_method(rig, "hook.event", event).await
}

async fn from_below_method(rig: &Rig, method: &str, params: Value) -> Value {
    let request = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
    let mut perl = std::process::Command::new("perl");
    perl.args(["-MIO::Socket::UNIX", "-e", SEND])
        .arg(&rig.cfg.socket_path)
        .arg(request.to_string());
    let out = tokio::task::spawn_blocking(move || perl.output().unwrap())
        .await
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    serde_json::from_str(&text).unwrap_or_else(|_| panic!("no answer: {text:?}"))
}

#[tokio::test]
async fn a_blind_or_seeing_from_below_the_run_is_ignored() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    rig.event(&id, "UserPromptSubmit", json!({})).await;
    let _yard = rig.yard(&id).await;
    let notice =
        |payload: Value| json!({"session_id": id, "event": "Notification", "payload": payload});
    let blind = json!({"notification_type": "blind"});
    let seeing = json!({"notification_type": "seeing"});
    let said = from_below(&rig, notice(blind.clone())).await;
    assert!(said.get("error").is_none(), "{said}");
    assert!(rig.session(&id).await["failure_reason"].is_null());
    rig.event(&id, "Notification", blind).await;
    assert_eq!(rig.session(&id).await["failure_reason"], BLIND);
    from_below(&rig, notice(seeing.clone())).await;
    assert_eq!(rig.session(&id).await["failure_reason"], BLIND);
    rig.event(&id, "Notification", seeing).await;
    assert!(rig.session(&id).await["failure_reason"].is_null());
}

#[tokio::test]
async fn parameters_given_as_a_list_are_judged_like_the_object_from_below() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    rig.event(&id, "UserPromptSubmit", json!({})).await;
    let _yard = rig.yard(&id).await;
    rig.event(&id, "Notification", json!({"notification_type": "blind"}))
        .await;
    let seeing_object = json!({"session_id": id, "event": "Notification", "payload": {"notification_type": "seeing"}});
    let seeing_list = json!([id, "Notification", {"notification_type": "seeing"}]);
    let by_object = from_below(&rig, seeing_object).await;
    let by_list = from_below(&rig, seeing_list).await;
    assert_eq!(by_list, by_object, "a list is answered differently");
    assert_eq!(rig.session(&id).await["failure_reason"], BLIND);
    let question = ask(&mut rig, &id, bash("one")).await;
    let object_answer = from_below_method(
        &rig,
        "hook.answer",
        json!({"session_id": id, "question_id": question, "over": true}),
    )
    .await;
    let list_answer = from_below_method(&rig, "hook.answer", json!([id, question, true])).await;
    assert_eq!(
        list_answer, object_answer,
        "a list answer is judged differently"
    );
}

fn totals(conversation: &str, input: u64, cost: Option<f64>) -> Value {
    let mut payload = json!({"conversation_id": conversation, "model": "acme/large",
        "input_tokens": input, "output_tokens": input / 10, "cache_read_tokens": input * 2,
        "cache_write_tokens": 0});
    if let Some(cost) = cost {
        payload["cost_usd"] = json!(cost);
    }
    payload
}

async fn used(rig: &mut Rig, id: &str) -> (u64, u64, u64, f64) {
    let usage = rig.session(id).await["usage"].clone();
    let n = |key: &str| usage[key].as_u64().unwrap();
    (
        n("input_tokens"),
        n("output_tokens"),
        n("cache_read_tokens"),
        usage["estimated_cost_usd"].as_f64().unwrap(),
    )
}

#[tokio::test]
async fn usage_counts_growth_once() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    for _ in 0..2 {
        rig.event(&id, "Usage", totals("ses_1", 100, Some(0.5)))
            .await;
    }
    assert_eq!(used(&mut rig, &id).await, (100, 10, 200, 0.5));
    rig.event(&id, "Usage", totals("ses_1", 300, Some(1.5)))
        .await;
    assert_eq!(used(&mut rig, &id).await, (300, 30, 600, 1.5));
    // lower totals are a new base
    rig.event(&id, "Usage", totals("ses_1", 200, Some(1.0)))
        .await;
    assert_eq!(used(&mut rig, &id).await, (300, 30, 600, 1.5));
    rig.event(&id, "Usage", totals("ses_1", 250, Some(1.25)))
        .await;
    assert_eq!(used(&mut rig, &id).await, (350, 35, 700, 1.75));

    rig.stop_core().await;
    rig.start_core().await;
    rig.event(&id, "Usage", totals("ses_1", 250, Some(1.25)))
        .await;
    assert_eq!(used(&mut rig, &id).await, (350, 35, 700, 1.75));
    // a child's conversation is counted beside it
    rig.event(&id, "Usage", by_child(totals("ses_child", 10, None)))
        .await;
    assert_eq!(used(&mut rig, &id).await, (360, 36, 720, 1.75));
}

#[tokio::test]
async fn a_paused_opencode_still_counts_what_it_reports() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    let store = rig.store();
    let mut session = store.get_session(&id).unwrap().unwrap();
    session.agent = AgentKind::Claude;
    session.engines = vec![switchyard_proto::EngineTab {
        agent: AgentKind::Opencode,
        conversation_id: Some("ses_1".into()),
        earlier_conversations: Vec::new(),
        agent_started: true,
        paused_at: None,
        limit_resets_at: None,
        by_itself: false,
        told_until: None,
    }];
    store.upsert_session(&session).unwrap();
    rig.event(&id, "Usage", totals("ses_1", 100, None)).await;
    assert_eq!(used(&mut rig, &id).await.0, 100);
}

#[tokio::test]
async fn usage_across_midnight_goes_to_two_days() {
    let mut rig = rig().await;
    let engine = rig.core.as_ref().unwrap().engine.clone();
    engine.set_usage_zone(Arc::new(OffsetZone::fixed(0)));
    let id = agent(&mut rig).await;
    rig.event(&id, "Usage", totals("ses_1", 100, None)).await;
    rig.cfg.clock_ahead.store(24 * 3600, Ordering::SeqCst);
    rig.event(&id, "Usage", totals("ses_1", 130, None)).await;
    let history = rig.ok("usage.history", json!({"days": 3})).await;
    let entries = history["entries"].as_array().unwrap();
    let mut days: Vec<(&str, u64)> = entries
        .iter()
        .map(|e| {
            let day = e["day"].as_str().unwrap();
            (day, e["usage"]["input_tokens"].as_u64().unwrap())
        })
        .collect();
    days.sort();
    let tokens: Vec<u64> = days.iter().map(|d| d.1).collect();
    assert_eq!(tokens, [100, 30], "{history}");
    assert_ne!(days[0].0, days[1].0);
}

#[tokio::test]
async fn a_resume_into_a_new_conversation_starts_from_zero() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    rig.event(&id, "Usage", totals("ses_1", 100, None)).await;
    rig.event(&id, "Usage", totals("ses_2", 40, None)).await;
    assert_eq!(used(&mut rig, &id).await.0, 140);
}

#[tokio::test]
async fn cost_is_opencodes_figure_and_zero_without_one() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    rig.event(&id, "Usage", totals("ses_1", 1_000_000, None))
        .await;
    assert_eq!(used(&mut rig, &id).await.3, 0.0);
    rig.event(&id, "Usage", totals("ses_2", 1, Some(0.25)))
        .await;
    assert_eq!(used(&mut rig, &id).await.3, 0.25);
    // one report without a figure does not make the next count it all again
    rig.event(&id, "Usage", totals("ses_2", 2, None)).await;
    rig.event(&id, "Usage", totals("ses_2", 3, Some(0.5))).await;
    assert_eq!(used(&mut rig, &id).await.3, 0.5);
}

#[tokio::test]
async fn figures_beyond_belief_are_capped() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    rig.event(&id, "Usage", totals("ses_1", 100, Some(-5.0)))
        .await;
    assert_eq!(used(&mut rig, &id).await, (100, 10, 200, 0.0));
    let mut huge = totals("ses_2", 1, Some(1e300));
    huge["input_tokens"] = json!(u64::MAX);
    huge["cache_read_tokens"] = json!(u64::MAX);
    rig.event(&id, "Usage", huge).await;
    let most = 1_000_000_000_000_000;
    let (input, _, read, cost) = used(&mut rig, &id).await;
    assert_eq!((input, read, cost), (most + 100, most + 200, 1e9));
}

#[tokio::test]
async fn usage_history_lists_an_opencode_agent_like_any_other() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    rig.event(&id, "Usage", totals("ses_1", 100, Some(0.5)))
        .await;
    let history = rig.ok("usage.history", json!({"days": 1})).await;
    let entry = &history["entries"][0];
    assert_eq!(entry["session_id"], id.as_str(), "{history}");
    assert_eq!(entry["model"], "acme/large", "{history}");
    assert_eq!(entry["usage"]["input_tokens"], 100, "{history}");
    assert_eq!(history["sessions"][0]["agent"], "opencode", "{history}");
    let summary = rig.ok("usage.summary", Value::Null).await;
    assert_eq!(summary["total"]["estimated_cost_usd"], 0.5, "{summary}");
}

/// The programs of the check are stand-ins of the test's own; OpenCode's names `list` as the
/// connected providers.
async fn providers(rig: &mut Rig, list: &str) {
    let program = rig.root.join("check.sh");
    let script =
        format!("#!/bin/sh\ncase \"$1\" in --version) echo 2.6.7 ;; *) echo '{list}' ;; esac\n");
    std::fs::write(&program, script).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut settings = rig.ok("settings.get", Value::Null).await;
    for key in ["claude_path", "codex_path", "opencode_path"] {
        settings[key] = json!(program);
    }
    rig.ok("settings.save", json!({"settings": settings})).await;
}

#[tokio::test]
async fn a_connected_hosted_provider_is_not_warned_of_and_the_notice_is_kept() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    providers(&mut rig, r#"[{"id":"opencode"}]"#).await;
    let mut listener = Client::connect(&rig.cfg.socket_path).await;
    listener.call(1, "events.subscribe", Value::Null).await;
    let hosted = json!({"model": "opencode/big-pickle"});
    // no check is known yet: Core asks for one by itself
    rig.event(&id, "PostToolUse", hosted.clone()).await;
    let said = common::direct::notices(&mut listener, "agent_in_circles", 0).await;
    assert!(said.is_empty(), "{said:?}");

    providers(&mut rig, "[]").await;
    rig.ok("hosts.check", json!({"name": "local"})).await;
    rig.event(&id, "PostToolUse", hosted).await;
    let said = common::direct::notices(&mut listener, "agent_in_circles", 1).await;
    assert_eq!(said, [HOSTED]);
}

#[tokio::test]
async fn a_turn_at_the_hosted_model_is_said_once() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    providers(&mut rig, "[]").await;
    let mut listener = Client::connect(&rig.cfg.socket_path).await;
    listener.call(1, "events.subscribe", Value::Null).await;
    rig.event(&id, "UserPromptSubmit", json!({"model": "acme/large"}))
        .await;
    for _ in 0..2 {
        rig.event(&id, "PostToolUse", json!({"model": "opencode/big-pickle"}))
            .await;
    }
    let mut usage = totals("ses_1", 1, None);
    usage["model"] = json!("opencode/big-pickle");
    rig.event(&id, "Usage", usage.clone()).await;
    let said = common::direct::notices(&mut listener, "agent_in_circles", 1).await;
    assert_eq!(said, [HOSTED]);
    rig.stop_core().await;

    // also not after a restart of Core
    rig.start_core().await;
    let mut listener = Client::connect(&rig.cfg.socket_path).await;
    listener.call(1, "events.subscribe", Value::Null).await;
    rig.event(&id, "Usage", usage).await;
    let said = common::direct::notices(&mut listener, "agent_in_circles", 0).await;
    assert!(said.is_empty(), "{said:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reply_that_could_not_be_posted_leaves_it_to_the_terminal() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    let question = ask(&mut rig, &id, bash("ls")).await;
    let hook = waiting(&rig, &id, &question).await;
    answer(&mut rig, &id, &question, json!({"yes": {}})).await;
    told(hook).await;
    let prompt = json!({"notification_type": "permission_prompt"});
    rig.event(&id, "Notification", prompt).await;
    let s = rig.session(&id).await;
    assert!(waits(&s, "terminal"), "{s}");
    assert!(s.get("question").is_none(), "{s}");
}

#[tokio::test]
async fn usage_of_an_unknown_model_is_counted() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    let mut usage = totals("ses_1", 100, None);
    usage["model"] = json!("unknown");
    rig.event(&id, "Usage", usage).await;
    assert_eq!(used(&mut rig, &id).await.0, 100);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_yes_on_the_screen_leaves_an_interruption_to_be_told() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    rig.event(&id, "UserPromptSubmit", json!({})).await;
    let question = ask(&mut rig, &id, bash("ls")).await;
    let over = json!({"session_id": id, "question_id": question, "over": true});
    rig.ok("hook.answer", over).await;
    let mut listener = Client::connect(&rig.cfg.socket_path).await;
    listener.call(1, "events.subscribe", Value::Null).await;
    rig.event(&id, "Interrupt", json!({})).await;
    let said = common::direct::notices(&mut listener, "waiting_on_you", 1).await;
    assert_eq!(said, ["Interrupted."]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_permission_for_something_else_whose_resources_are_unknown_takes_no_yes() {
    let mut rig = rig().await;
    // What is known of the resources is shown: the text ones, one `For:` line each.
    let unknown = [
        (json!({"action": "external_directory"}), "make"),
        (
            json!({"action": "external_directory", "resources": []}),
            "make",
        ),
        (
            json!({"action": "external_directory", "resources": "/outside/*"}),
            "make",
        ),
        (
            json!({"action": "external_directory", "resources": ["/outside/*", 5]}),
            "For: /outside/*\n\nmake",
        ),
    ];
    for (permission, detail) in unknown {
        let id = agent(&mut rig).await;
        let payload = json!({"tool_name": "shell", "tool_input": {"command": "make"},
            "session_id": "ses_1", "permission": permission});
        ask(&mut rig, &id, payload).await;
        let shown = rig.session(&id).await["question"].clone();
        assert_eq!(
            shown["title"], "Wants permission: external_directory; not all of it is known",
            "{shown}"
        );
        assert_eq!(shown["yes_no"], false, "{shown}");
        assert_eq!(shown["incomplete"], true, "{shown}");
        assert_eq!(shown["detail"], detail, "{shown}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_permission_for_something_else_whose_title_is_cut_takes_no_yes() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    let action = "x".repeat(17 << 10);
    ask(
        &mut rig,
        &id,
        requested(
            "shell",
            json!({"command": "make"}),
            &action,
            json!(["/o/*"]),
        ),
    )
    .await;
    let shown = rig.session(&id).await["question"].clone();
    assert_eq!(shown["incomplete"], true, "{shown}");
    assert_eq!(shown["yes_no"], false, "{shown}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_permission_known_in_parts_for_something_else_names_it_first() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    let mut payload = in_parts("shell");
    payload["permission"] = json!({"action": "external_directory", "resources": ["/outside/*"]});
    ask(&mut rig, &id, payload).await;
    let shown = rig.session(&id).await["question"].clone();
    assert_eq!(
        shown["title"], "Wants permission: external_directory; not all of it is known",
        "{shown}"
    );
    assert_eq!(
        shown["detail"], "For: /outside/*\n\ntest -n x\necho A\necho B",
        "{shown}"
    );
    assert_eq!(shown["incomplete"], true, "{shown}");
    assert_eq!(shown["yes_no"], false, "{shown}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_line_break_in_a_resource_is_written_out() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    ask(
        &mut rig,
        &id,
        requested(
            "shell",
            json!({"command": "make"}),
            "external_directory",
            json!(["/out\nside/*"]),
        ),
    )
    .await;
    let shown = rig.session(&id).await["question"].clone();
    assert_eq!(shown["detail"], "For: /out\\nside/*\n\nmake", "{shown}");
}
