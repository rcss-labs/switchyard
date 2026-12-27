//! The open questions of a session: what the orange bar shows, and how the owner's answer gets to
//! the agent (docs/api.md, "Questions"). Real Core behind its socket, made-up hook payloads.

mod common;
use common::direct::{id_of, rig, Rig};
use common::{Client, PATIENCE};
use serde_json::{json, Value};
use std::time::Duration;
use switchyard_core::api::{Api, Scope};
use switchyard_core::call::Call;
use switchyard_core::peer;
use switchyard_runner::caller;
use tokio::sync::watch;

async fn agent(rig: &mut Rig, kind: &str) -> String {
    id_of(&rig.scratch(json!({"agent": kind})).await)
}

fn call_of(tool: &str, input: Value) -> Value {
    json!({"tool_name": tool, "tool_input": input})
}

fn bash(command: &str) -> Value {
    call_of("Bash", json!({"command": command}))
}

fn by(mut payload: Value, agent_id: &str) -> Value {
    payload["agent_id"] = json!(agent_id);
    payload["agent_type"] = json!(format!("{agent_id}-kind"));
    payload
}

/// The agent's permission hook reports; the id its waiting part asks for.
async fn ask(rig: &mut Rig, id: &str, payload: Value) -> String {
    let answer = rig.event(id, "PermissionRequest", payload).await;
    answer["question_id"]
        .as_str()
        .unwrap_or_else(|| panic!("no question id: {answer}"))
        .to_string()
}

/// The waiting part of a hook: one held `hook.answer`, on a connection of its own.
struct Hook(Client);

impl Hook {
    async fn wait(rig: &Rig, id: &str, question: &str) -> Hook {
        let mut client = Client::connect(&rig.cfg.socket_path).await;
        client
            .send(
                1,
                "hook.answer",
                json!({"session_id": id, "question_id": question}),
            )
            .await;
        Hook(client)
    }

    async fn told(mut self) -> Value {
        let line = self.0.recv().await.expect("no answer");
        assert!(line.get("error").is_none(), "{line}");
        line["result"].clone()
    }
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

async fn refused(rig: &mut Rig, id: &str, question: Value, answer: Value) -> i64 {
    let params = json!({"id": id, "question_id": question, "answer": answer});
    rig.err("sessions.answer", params).await.0
}

/// The bodies of the next `count` notices that a session waits.
async fn notices(listener: &mut Client, count: usize) -> Vec<String> {
    let mut said = Vec::new();
    while said.len() < count {
        let line = listener.recv().await.unwrap();
        let data = &line["params"]["data"];
        if data["kind"] == "waiting_on_you" {
            said.push(data["body"].as_str().unwrap().to_string());
        }
    }
    said
}

/// The question the next notice that a session waits is about.
async fn named(listener: &mut Client) -> Option<String> {
    loop {
        let line = listener.recv().await.unwrap();
        let data = &line["params"]["data"];
        if data["kind"] == "waiting_on_you" {
            return data.get("question_id").map(|q| q.as_str().unwrap().into());
        }
    }
}

fn waits(s: &Value, reason: &str) -> bool {
    s["state"] == "waiting_on_me" && s["waiting_reason"] == reason
}

fn runs_again(s: &Value) -> bool {
    s["state"] == "running" && s.get("question").is_none()
}

fn decision(told: &Value) -> Value {
    let output = &told["output"]["hookSpecificOutput"];
    assert_eq!(output["hookEventName"], "PermissionRequest", "{told}");
    output["decision"].clone()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_permission_is_shown_and_answered_through_the_waiting_hook() {
    let mut rig = rig().await;
    let id = agent(&mut rig, "claude").await;
    let payload = call_of(
        "Bash",
        json!({"command": "rm -r build", "description": "Remove the build folder"}),
    );
    let q = ask(&mut rig, &id, payload).await;

    let s = rig.session(&id).await;
    assert!(waits(&s, "terminal"), "{s}");
    let shown = &s["question"];
    assert_eq!(shown["id"], q.as_str());
    assert_eq!(shown["kind"], "permission");
    assert_eq!(shown["title"], "Wants to run a command");
    assert_eq!(shown["text"], "The agent says: Remove the build folder");
    assert_eq!(shown["detail"], "rm -r build");
    assert_eq!(shown["yes_no"], true);
    assert_eq!(
        (shown["position"].clone(), shown["count"].clone()),
        (json!(1), json!(1))
    );
    assert!(shown["asked_at"].is_string() && shown.get("from").is_none());
    // Lists carry it too, and nothing of it is stored.
    let list = rig.ok("sessions.list", Value::Null).await;
    assert_eq!(list[0]["question"]["id"], q.as_str());
    let stored = rig.store().get_session(&id).unwrap().unwrap();
    assert!(serde_json::to_value(stored)
        .unwrap()
        .get("question")
        .is_none());

    // No hook waits yet, as with a Runner that does not know `hook.answer`: not answerable.
    assert_eq!(
        refused(&mut rig, &id, json!(q), json!({"yes": {}})).await,
        -32010
    );

    let hook = Hook::wait(&rig, &id, &q).await;
    let steps = answer(&mut rig, &id, &q, json!({"yes": {}})).await;
    assert_eq!(steps, json!([]));
    assert_eq!(decision(&hook.told().await), json!({"behavior": "allow"}));
    let s = rig.session(&id).await;
    assert!(runs_again(&s), "{s}");
    assert_eq!(
        refused(&mut rig, &id, json!(q), json!({"yes": {}})).await,
        -32009
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn no_and_text_deny_with_interrupt_and_the_text_is_typed() {
    let mut rig = rig().await;
    let id = agent(&mut rig, "claude").await;
    let mut listener = Client::connect(&rig.cfg.socket_path).await;
    listener.call(1, "events.subscribe", Value::Null).await;
    let q = ask(&mut rig, &id, bash("make")).await;
    let hook = Hook::wait(&rig, &id, &q).await;
    let steps = answer(&mut rig, &id, &q, json!({"no": {}})).await;
    assert_eq!(steps, json!([]));
    let deny = json!({"behavior": "deny", "interrupt": true});
    assert_eq!(decision(&hook.told().await), deny);

    let q = ask(&mut rig, &id, bash("make")).await;
    let hook = Hook::wait(&rig, &id, &q).await;
    let text = "use \"ninja\"\r\ninstead\u{1b}[201~\u{7}\tplease 🚂";
    let steps = answer(&mut rig, &id, &q, json!({"text": text})).await;
    assert_eq!(
        steps,
        json!([{"wait": "prompt"},
            {"paste": "use \"ninja\"\ninstead[201~\tplease 🚂"}, {"key": "enter"}])
    );
    assert_eq!(decision(&hook.told().await), deny);
    // Claude then says that it was interrupted: the prompt the app waits for.
    rig.event(&id, "Interrupt", json!({})).await;
    let s = rig.session(&id).await;
    assert!(waits(&s, "question") && s.get("question").is_none(), "{s}");
    // The owner said no: that the agent stopped is no news.
    rig.event(&id, "UserPromptSubmit", json!({})).await;
    rig.event(&id, "Stop", json!({})).await;
    let said = notices(&mut listener, 3).await;
    assert_eq!(
        said,
        [
            "Wants to run a command: make",
            "Wants to run a command: make",
            "Finished, your turn",
        ]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_choices_of_claude_go_back_with_its_own_input() {
    let mut rig = rig().await;
    let id = agent(&mut rig, "claude").await;
    let input = json!({"questions": [
        {"question": "Which database?", "header": "DB", "multiSelect": false,
         "options": [{"label": "SQLite", "description": "one file"}, {"label": "Postgres"}]},
        {"question": "Which parts?", "header": "Parts", "multiSelect": true,
         "options": [{"label": "api", "description": "a"}, {"label": "app", "description": "b"}]},
    ]});
    let q = ask(&mut rig, &id, call_of("AskUserQuestion", input.clone())).await;
    let shown = rig.session(&id).await["question"].clone();
    assert_eq!(shown["kind"], "choice");
    assert_eq!(shown["title"], "Which database?");
    assert_eq!(shown["text"], "Which database?");
    assert_eq!(shown["yes_no"], false);
    assert_eq!(
        shown["questions"][0],
        json!({"question": "Which database?", "header": "DB", "multi": false, "options": [
            {"label": "SQLite", "description": "one file"},
            {"label": "Postgres", "description": ""}]})
    );
    assert_eq!(shown["questions"][1]["multi"], true);

    let hook = Hook::wait(&rig, &id, &q).await;
    // An answer that does not fit is refused and the question stays.
    for wrong in [
        json!({"yes": {}}),
        json!({"text": "SQLite"}),
        json!({"choices": {"Which database?": "SQLite"}}),
        json!({"choices": {"Which database?": "SQLite", "Which parts?": "api", "Other?": "x"}}),
    ] {
        assert_eq!(refused(&mut rig, &id, json!(q), wrong).await, -32602);
    }
    let chosen = json!({"Which database?": "a \"file\", my own", "Which parts?": "api, app"});
    let steps = answer(&mut rig, &id, &q, json!({"choices": chosen})).await;
    assert_eq!(steps, json!([]));
    let mut updated = input;
    updated["answers"] = chosen.clone();
    assert_eq!(
        decision(&hook.told().await),
        json!({"behavior": "allow", "updatedInput": updated})
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_plan_is_approved_with_or_without_auto_mode() {
    let mut rig = rig().await;
    let id = agent(&mut rig, "claude").await;
    let input = json!({"plan": "1. Do it.\n2. Check it."});
    for auto in [true, false] {
        let q = ask(&mut rig, &id, call_of("ExitPlanMode", input.clone())).await;
        let shown = rig.session(&id).await["question"].clone();
        assert_eq!(shown["kind"], "plan");
        assert_eq!(shown["title"], "Has a plan for you");
        assert_eq!(shown["text"], "1. Do it.\n2. Check it.");
        let hook = Hook::wait(&rig, &id, &q).await;
        let yes = if auto {
            json!({"yes": {"mode": "auto"}})
        } else {
            json!({"yes": {}})
        };
        assert_eq!(answer(&mut rig, &id, &q, yes).await, json!([]));
        let mut expected = json!({"behavior": "allow", "updatedInput": input});
        if auto {
            expected["updatedPermissions"] =
                json!([{"type": "setMode", "mode": "auto", "destination": "session"}]);
        }
        assert_eq!(decision(&hook.told().await), expected);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn two_subagents_ask_at_once_and_are_answered_in_either_order() {
    let mut rig = rig().await;
    let id = agent(&mut rig, "claude").await;
    let first = ask(&mut rig, &id, by(bash("one"), "a1")).await;
    let second = ask(&mut rig, &id, by(bash("two"), "a2")).await;
    let shown = rig.session(&id).await["question"].clone();
    assert_eq!(shown["id"], first.as_str());
    assert_eq!(shown["from"], "a1-kind");
    assert_eq!(
        (shown["position"].clone(), shown["count"].clone()),
        (json!(1), json!(2))
    );

    let hook_one = Hook::wait(&rig, &id, &first).await;
    let hook_two = Hook::wait(&rig, &id, &second).await;
    answer(&mut rig, &id, &second, json!({"no": {}})).await;
    assert_eq!(decision(&hook_two.told().await)["behavior"], "deny");
    let s = rig.session(&id).await;
    assert!(waits(&s, "terminal"), "one is still open: {s}");
    assert_eq!(s["question"]["id"], first.as_str());
    assert_eq!(
        (
            s["question"]["position"].clone(),
            s["question"]["count"].clone()
        ),
        (json!(2), json!(2))
    );
    answer(&mut rig, &id, &first, json!({"yes": {}})).await;
    assert_eq!(decision(&hook_one.told().await)["behavior"], "allow");
    let s = rig.session(&id).await;
    assert!(runs_again(&s), "{s}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_late_answer_is_refused_and_never_applies_to_the_next_question() {
    let mut rig = rig().await;
    let id = agent(&mut rig, "claude").await;
    let first = ask(&mut rig, &id, bash("one")).await;
    let hook = Hook::wait(&rig, &id, &first).await;
    // Claude shows its dialog while the hook waits, and takes the answer from the hook.
    let shown = rig.session(&id).await["question"].clone();
    assert!(shown.get("dialog").is_none(), "{shown}");
    // The owner said yes in the terminal: the command ran.
    rig.event(&id, "PostToolUse", bash("one")).await;
    assert_eq!(hook.told().await, json!({"gone": true}));
    let second = ask(&mut rig, &id, bash("two")).await;
    assert_ne!(first, second);
    let next = Hook::wait(&rig, &id, &second).await;
    assert_eq!(
        refused(&mut rig, &id, json!(first), json!({"yes": {}})).await,
        -32009
    );
    answer(&mut rig, &id, &second, json!({"no": {}})).await;
    assert_eq!(decision(&next.told().await)["behavior"], "deny");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_finished_tool_call_ends_one_question_about_the_same_call() {
    let mut rig = rig().await;
    let id = agent(&mut rig, "claude").await;
    let first = ask(&mut rig, &id, bash("same")).await;
    let second = ask(&mut rig, &id, bash("same")).await;
    // Another call, and the same call of another agent, end nothing.
    rig.event(&id, "PostToolUse", bash("other")).await;
    rig.event(&id, "PostToolUse", by(bash("same"), "a1")).await;
    let shown = rig.session(&id).await["question"].clone();
    assert_eq!(
        (shown["id"].clone(), shown["count"].clone()),
        (json!(first), json!(2))
    );
    rig.event(&id, "PostToolUseFailure", bash("same")).await;
    let s = rig.session(&id).await;
    assert!(waits(&s, "terminal"), "{s}");
    assert_eq!(s["question"]["id"], second.as_str());
    rig.event(&id, "PostToolUse", bash("same")).await;
    let s = rig.session(&id).await;
    assert!(runs_again(&s), "{s}");

    // One of two identical calls is answered in the app: its own end must not take the other's.
    let first = ask(&mut rig, &id, bash("twin")).await;
    let second = ask(&mut rig, &id, bash("twin")).await;
    let hook = Hook::wait(&rig, &id, &first).await;
    answer(&mut rig, &id, &first, json!({"yes": {}})).await;
    hook.told().await;
    rig.event(&id, "PostToolUse", bash("twin")).await;
    assert_eq!(rig.session(&id).await["question"]["id"], second.as_str());

    // What Claude adds to its own question is not part of the call.
    let asks = json!({"questions": [{"question": "Go?", "header": "h", "options": []}]});
    rig.event(&id, "UserPromptSubmit", json!({})).await;
    ask(&mut rig, &id, call_of("AskUserQuestion", asks.clone())).await;
    let mut done = asks;
    done["answers"] = json!({"Go?": "yes"});
    rig.event(&id, "PostToolUse", call_of("AskUserQuestion", done))
        .await;
    let s = rig.session(&id).await;
    assert!(runs_again(&s), "{s}");
}

/// A `$ ` line that is still on the screen says nothing about an edit.
#[tokio::test(flavor = "multi_thread")]
async fn only_a_command_of_codex_must_be_the_one_in_its_dialog() {
    let mut rig = rig().await;
    let id = agent(&mut rig, "codex").await;
    let edit = call_of("apply_patch", json!({"command": "*** Begin Patch"}));
    rig.event(&id, "PermissionRequest", edit).await;
    let shown = rig.session(&id).await["question"].clone();
    assert_eq!(shown["dialog"], "esc to cancel");
    assert!(shown.get("dialog_command").is_none(), "{shown}");
}

/// Codex says why it asks only when it asks (seen with 0.163.0).
#[tokio::test(flavor = "multi_thread")]
async fn a_yes_in_the_terminal_of_codex_ends_its_question() {
    let mut rig = rig().await;
    let id = agent(&mut rig, "codex").await;
    let mut asks = bash("make");
    asks["tool_input"]["description"] = json!("Do you approve make?");
    rig.event(&id, "PermissionRequest", asks).await;
    let s = rig.session(&id).await;
    assert_eq!(
        s["question"]["text"],
        "The agent says: Do you approve make?"
    );
    // Codex shows its dialog only after every hook has ended, so the app looks for it first.
    assert_eq!(s["question"]["dialog"], "esc to cancel");
    assert_eq!(s["question"]["dialog_command"], "make");
    rig.event(&id, "PostToolUse", bash("make")).await;
    let s = rig.session(&id).await;
    assert!(runs_again(&s), "{s}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_end_of_a_turn_ends_the_questions_of_the_agent_that_ended_it() {
    let mut rig = rig().await;
    let id = agent(&mut rig, "claude").await;
    for event in ["UserPromptSubmit", "Stop", "Interrupt", "SessionEnd"] {
        rig.event(&id, "UserPromptSubmit", json!({})).await;
        ask(&mut rig, &id, bash("main")).await;
        let sub = ask(&mut rig, &id, by(bash("sub"), "a1")).await;
        ask(&mut rig, &id, by(bash("other"), "a2")).await;
        rig.event(&id, event, json!({"agent_id": "a2"})).await;
        rig.event(&id, "UserPromptSubmit", json!({"agent_id": "none"}))
            .await;
        let shown = rig.session(&id).await["question"].clone();
        assert_eq!(shown["count"], 2 + 1, "{event}: {shown}");
        rig.event(&id, event, json!({})).await;
        let s = rig.session(&id).await;
        assert!(s.get("question").is_none(), "{event}: {s}");
        assert_eq!(
            refused(&mut rig, &id, json!(sub), json!({"yes": {}})).await,
            -32009
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_hook_that_was_ended_and_an_answer_given_in_the_terminal_end_the_question() {
    let mut rig = rig().await;
    let id = agent(&mut rig, "claude").await;
    let q = ask(&mut rig, &id, bash("one")).await;
    let hook = Hook::wait(&rig, &id, &q).await;
    // Its hook got SIGTERM: the owner said no in the terminal.
    rig.ok(
        "hook.answer",
        json!({"session_id": id, "question_id": q, "over": true}),
    )
    .await;
    assert_eq!(hook.told().await, json!({"gone": true}));
    let s = rig.session(&id).await;
    assert!(runs_again(&s), "{s}");

    let q = ask(&mut rig, &id, bash("two")).await;
    let steps = answer(&mut rig, &id, &q, json!({"in_terminal": {}})).await;
    assert_eq!(steps, json!([]));
    let s = rig.session(&id).await;
    assert!(runs_again(&s), "{s}");
    let params = json!({"session_id": id, "question_id": q});
    assert_eq!(rig.ok("hook.answer", params).await, json!({"gone": true}));
}

#[tokio::test(flavor = "multi_thread")]
async fn codex_is_answered_with_keys_in_its_terminal() {
    let mut rig = rig().await;
    let id = agent(&mut rig, "codex").await;
    for (given, steps) in [
        (json!({"yes": {}}), json!([{"key": "y"}])),
        (json!({"no": {}}), json!([{"key": "escape"}])),
        (
            json!({"text": "not that"}),
            json!([{"key": "escape"}, {"wait": "prompt"}, {"paste": "not that"}, {"key": "enter"}]),
        ),
    ] {
        let reply = rig
            .event(
                &id,
                "PermissionRequest",
                call_of(
                    "Bash",
                    json!({"command": "curl x", "description": "Download x?"}),
                ),
            )
            .await;
        // Codex's hook returns at once: nothing to wait for.
        assert_eq!(reply, json!({}));
        let s = rig.session(&id).await;
        assert!(waits(&s, "terminal"), "{s}");
        assert_eq!(s["question"]["text"], "The agent says: Download x?");
        assert_eq!(s["question"]["detail"], "curl x");
        let q = s["question"]["id"].as_str().unwrap().to_string();
        assert_eq!(answer(&mut rig, &id, &q, given).await, steps);
        let s = rig.session(&id).await;
        assert!(runs_again(&s), "{s}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_that_ends_with_a_question_shows_it_and_one_without_takes_a_text() {
    let mut rig = rig().await;
    let id = agent(&mut rig, "codex").await;
    let mut listener = Client::connect(&rig.cfg.socket_path).await;
    listener.call(1, "events.subscribe", Value::Null).await;

    rig.event(&id, "UserPromptSubmit", json!({})).await;
    let message = "I changed the parser.\n\nShould I push it?";
    rig.event(&id, "Stop", json!({"last_assistant_message": message}))
        .await;
    let s = rig.session(&id).await;
    assert!(waits(&s, "question"), "{s}");
    assert_eq!(s["last_message"], message);
    let shown = &s["question"];
    assert_eq!(shown["kind"], "message");
    assert_eq!(shown["title"], "Should I push it?");
    assert_eq!(shown["text"], "Should I push it?");
    assert_eq!(shown["yes_no"], true);
    let q = shown["id"].as_str().unwrap().to_string();
    let null = refused(&mut rig, &id, Value::Null, json!({"text": "x"})).await;
    assert_eq!(null, -32009, "a question is open");
    let steps = answer(&mut rig, &id, &q, json!({"yes": {}})).await;
    assert_eq!(steps, json!([{"paste": "yes"}, {"key": "enter"}]));
    let s = rig.session(&id).await;
    assert!(runs_again(&s), "{s}");

    rig.event(&id, "Stop", json!({"last_assistant_message": "Pushed."}))
        .await;
    let s = rig.session(&id).await;
    assert!(waits(&s, "question") && s.get("question").is_none(), "{s}");
    let no = refused(&mut rig, &id, Value::Null, json!({"no": {}})).await;
    assert_eq!(no, -32602);
    let params = json!({"id": id, "question_id": null, "answer": {"text": "now\ntag it"}});
    let steps = rig.ok("sessions.answer", params).await["type"].clone();
    assert_eq!(steps, json!([{"paste": "now\ntag it"}, {"key": "enter"}]));
    rig.event(&id, "UserPromptSubmit", json!({})).await;
    let params = json!({"text": "again"});
    assert_eq!(refused(&mut rig, &id, Value::Null, params).await, -32009);

    // One notice for each time it starts to wait, in the bar's words.
    let said = notices(&mut listener, 2).await;
    assert_eq!(said, ["Should I push it?", "Finished, your turn"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn claudes_notification_neither_replaces_nor_repeats_a_known_question() {
    let mut rig = rig().await;
    let id = agent(&mut rig, "claude").await;
    let mut listener = Client::connect(&rig.cfg.socket_path).await;
    listener.call(1, "events.subscribe", Value::Null).await;
    let q = ask(&mut rig, &id, bash("make")).await;
    let before = rig.session(&id).await;
    for kind in [
        "permission_prompt",
        "elicitation_dialog",
        "agent_needs_input",
        "idle_prompt",
    ] {
        let payload = json!({"notification_type": kind, "message": "needs you"});
        rig.event(&id, "Notification", payload).await;
    }
    let after = rig.session(&id).await;
    assert_eq!(after["question"]["id"], q.as_str());
    assert_eq!(after["waiting_reason"], before["waiting_reason"]);
    rig.event(&id, "UserPromptSubmit", json!({})).await;
    // Something without text of ours, such as a login.
    rig.event(
        &id,
        "Notification",
        json!({"notification_type": "permission_prompt", "message": "log in"}),
    )
    .await;
    let said = notices(&mut listener, 2).await;
    assert_eq!(
        said,
        [
            "Wants to run a command: make",
            "Asks something in its terminal"
        ]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_notice_names_the_question_the_session_shows() {
    let mut rig = rig().await;
    let id = agent(&mut rig, "claude").await;
    let mut listener = Client::connect(&rig.cfg.socket_path).await;
    listener.call(1, "events.subscribe", Value::Null).await;

    // A permission, then a question in the message of a turn.
    let q = ask(&mut rig, &id, bash("make")).await;
    assert_eq!(named(&mut listener).await, Some(q));
    rig.event(&id, "UserPromptSubmit", json!({})).await;
    rig.event(&id, "Stop", json!({"last_assistant_message": "Push it?"}))
        .await;
    let shown = rig.session(&id).await["question"]["id"].clone();
    assert_eq!(named(&mut listener).await.as_deref(), shown.as_str());

    // No question, no name.
    rig.event(&id, "UserPromptSubmit", json!({})).await;
    rig.event(&id, "Stop", json!({"last_assistant_message": "Pushed."}))
        .await;
    assert_eq!(named(&mut listener).await, None);
}

#[tokio::test(flavor = "multi_thread")]
async fn each_question_that_comes_to_be_shown_is_announced_once() {
    let mut rig = rig().await;
    let id = agent(&mut rig, "claude").await;
    let mut listener = Client::connect(&rig.cfg.socket_path).await;
    listener.call(1, "events.subscribe", Value::Null).await;

    rig.event(&id, "Stop", json!({"last_assistant_message": "Done."}))
        .await;
    assert_eq!(named(&mut listener).await, None);

    // It waits already, and a subagent of it asks.
    let first = ask(&mut rig, &id, by(bash("make"), "one")).await;
    assert_eq!(named(&mut listener).await.as_ref(), Some(&first));

    // One in the queue, then changes that leave the shown question as it is.
    let second = ask(&mut rig, &id, by(bash("make test"), "two")).await;
    rig.ok("sessions.pin", json!({"id": id, "pinned": true}))
        .await;
    let hook = Hook::wait(&rig, &id, &first).await;
    answer(&mut rig, &id, &first, json!({"yes": {}})).await;
    hook.told().await;
    // The next one moved up.
    assert_eq!(named(&mut listener).await.as_ref(), Some(&second));

    let hook = Hook::wait(&rig, &id, &second).await;
    answer(&mut rig, &id, &second, json!({"yes": {}})).await;
    hook.told().await;
    rig.event(&id, "Stop", json!({"last_assistant_message": "Done."}))
        .await;
    assert_eq!(named(&mut listener).await, None, "nothing was said twice");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_question_is_over_with_the_run_and_after_a_restart_of_core() {
    let mut rig = rig().await;
    let id = agent(&mut rig, "claude").await;
    let yard = rig.yard(&id).await;
    let q = ask(&mut rig, &id, bash("make")).await;
    let hook = Hook::wait(&rig, &id, &q).await;
    yard.close_terminal();
    assert_eq!(hook.told().await, json!({"gone": true}));
    yard.ended().await;
    let s = rig.wait_terminal(&id, "none").await;
    assert!(s.get("question").is_none(), "{s}");

    let id = agent(&mut rig, "claude").await;
    let q = ask(&mut rig, &id, bash("make")).await;
    rig.stop_core().await;
    rig.start_core().await;
    let s = rig.session(&id).await;
    assert!(s.get("question").is_none(), "{s}");
    let params = json!({"session_id": id, "question_id": q});
    assert_eq!(rig.ok("hook.answer", params).await, json!({"gone": true}));
    assert_eq!(
        refused(&mut rig, &id, json!(q), json!({"yes": {}})).await,
        -32009
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn many_hooks_wait_without_delaying_anything_else() {
    let mut rig = rig().await;
    let id = agent(&mut rig, "claude").await;
    let mut hooks = Vec::new();
    for n in 0..40 {
        let q = ask(&mut rig, &id, by(bash(&format!("c{n}")), &format!("a{n}"))).await;
        hooks.push((q.clone(), Hook::wait(&rig, &id, &q).await));
    }
    let started = std::time::Instant::now();
    rig.event(&id, "PostToolUse", bash("unrelated")).await;
    for (q, hook) in hooks.into_iter().rev() {
        answer(&mut rig, &id, &q, json!({"yes": {}})).await;
        hook.told().await;
    }
    assert!(started.elapsed() < Duration::from_secs(15));
    let s = rig.session(&id).await;
    assert!(runs_again(&s), "{s}");
}

/// Sends a `hook.answer` and lets Core hold it; then the hook dies (SIGKILL, SIGHUP).
async fn hook_that_dies(rig: &Rig, id: &str, question: &str) {
    let hook = Hook::wait(rig, id, question).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    drop(hook);
    tokio::time::sleep(Duration::from_millis(300)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_hook_whose_connection_closed_does_not_wait() {
    let mut rig = rig().await;
    let id = agent(&mut rig, "claude").await;
    let q = ask(&mut rig, &id, bash("make")).await;
    hook_that_dies(&rig, &id, &q).await;
    assert_eq!(
        refused(&mut rig, &id, json!(q), json!({"yes": {}})).await,
        -32010
    );
    let s = rig.session(&id).await;
    assert!(waits(&s, "terminal"), "{s}");
    assert_eq!(s["question"]["id"], q.as_str());
}

/// Holds a `hook.answer` in this process, so that a test decides when its caller goes away
/// relative to the owner's answer.
async fn held_here(
    rig: &Rig,
    id: &str,
    question: &str,
) -> (watch::Sender<()>, tokio::task::JoinHandle<Value>) {
    let engine = rig.core.as_ref().unwrap().engine.clone();
    let call = Call::parse(
        "hook.answer",
        &json!({"session_id": id, "question_id": question}),
    )
    .unwrap();
    let (here, gone) = watch::channel(());
    let held = tokio::spawn(caller::serve(gone, async move {
        engine.call(&Scope::Local, call).await.unwrap()
    }));
    // Until it is held.
    tokio::task::yield_now().await;
    (here, held)
}

async fn core(rig: &Rig, method: &str, params: Value) -> Value {
    let engine = rig.core.as_ref().unwrap().engine.clone();
    let call = Call::parse(method, &params).unwrap();
    engine.call(&Scope::Local, call).await.unwrap()
}

/// On one thread the held call does not run again before both lines after it are done.
#[tokio::test]
async fn an_answer_that_no_hook_can_take_any_more_brings_the_question_back() {
    let mut rig = rig().await;
    let id = agent(&mut rig, "claude").await;
    let q = ask(&mut rig, &id, bash("make")).await;
    let (here, held) = held_here(&rig, &id, &q).await;
    let yes = json!({"id": id, "question_id": q, "answer": {"yes": {}}});
    core(&rig, "sessions.answer", yes).await;
    drop(here);
    assert_eq!(held.await.unwrap(), json!({"gone": true}));
    let s = rig.session(&id).await;
    assert!(waits(&s, "terminal"), "{s}");
    assert_eq!(s["question"]["id"], q.as_str());
    assert_eq!(
        refused(&mut rig, &id, json!(q), json!({"yes": {}})).await,
        -32010
    );
}

#[tokio::test]
async fn the_end_of_a_session_drops_the_answers_nobody_fetched() {
    let mut rig = rig().await;
    let id = agent(&mut rig, "claude").await;
    let q = ask(&mut rig, &id, bash("make")).await;
    let (_here, held) = held_here(&rig, &id, &q).await;
    let yes = json!({"id": id, "question_id": q, "answer": {"yes": {}}});
    core(&rig, "sessions.answer", yes).await;
    let end = json!({"session_id": id, "event": "SessionEnd", "payload": {}});
    core(&rig, "hook.event", end).await;
    assert_eq!(held.await.unwrap(), json!({"gone": true}));
}

#[tokio::test(flavor = "multi_thread")]
async fn only_a_command_that_is_one_text_is_looked_for_in_a_dialog() {
    let mut rig = rig().await;
    let id = agent(&mut rig, "codex").await;
    for input in [
        json!({"path": "/tmp/x"}),
        json!({"command": ["bash", "-lc", "make"]}),
    ] {
        rig.event(&id, "UserPromptSubmit", json!({})).await;
        rig.event(&id, "PermissionRequest", call_of("shell", input))
            .await;
        let shown = rig.session(&id).await["question"].clone();
        assert_eq!(shown["dialog"], "esc to cancel");
        assert!(shown.get("dialog_command").is_none(), "{shown}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn tell_gives_paste_and_enter_for_a_working_agent() {
    let mut rig = rig().await;
    let id = agent(&mut rig, "claude").await;
    let words = json!({"id": id, "text": "Look at the other branch."});
    // Nothing to type into yet.
    assert_eq!(rig.err("sessions.tell", words.clone()).await.0, -32005);
    let _yard = rig.yard(&id).await;
    rig.event(&id, "UserPromptSubmit", json!({})).await;
    let typed = rig.ok("sessions.tell", words).await["type"].clone();
    assert_eq!(
        typed,
        json!([{"paste": "Look at the other branch."}, {"key": "enter"}])
    );
    for text in [" \n".to_string(), "x".repeat(16 * 1024 + 1)] {
        let params = json!({"id": id, "text": text});
        assert_eq!(rig.err("sessions.tell", params).await.0, -32602);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn tell_is_refused_while_a_dialog_is_open() {
    let mut rig = rig().await;
    let id = agent(&mut rig, "claude").await;
    let _yard = rig.yard(&id).await;
    let words = json!({"id": id, "text": "Never mind."});
    ask(&mut rig, &id, bash("make")).await;
    assert_eq!(rig.err("sessions.tell", words.clone()).await.0, -32005);
    // And while it asks something that Core knows nothing more about.
    rig.event(&id, "PostToolUse", bash("make")).await;
    let notice = json!({"notification_type": "permission_prompt"});
    rig.event(&id, "Notification", notice).await;
    assert_eq!(rig.err("sessions.tell", words).await.0, -32005);
}

#[tokio::test(flavor = "multi_thread")]
async fn direction_and_invisible_marks_are_spelled_on_a_permission() {
    let mut rig = rig().await;
    let id = agent(&mut rig, "claude").await;
    let payload = call_of(
        "Shell\u{2066}",
        json!({"command": "echo \u{202e}dcba", "description": "Show \u{2066}x\u{2069} and \u{200b}y\u{feff}"}),
    );
    ask(&mut rig, &id, payload).await;
    let shown = rig.session(&id).await["question"].clone();
    assert_eq!(shown["title"], "Wants to use Shell\\u{2066}");
    assert_eq!(
        shown["text"],
        "The agent says: Show \\u{2066}x\\u{2069} and \\u{200b}y\\u{feff}"
    );
    assert_eq!(shown["detail"], "echo \\u{202e}dcba");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_plan_shows_its_marks_spelled_too() {
    let mut rig = rig().await;
    let id = agent(&mut rig, "claude").await;
    ask(
        &mut rig,
        &id,
        call_of("ExitPlanMode", json!({"plan": "Step \u{202e}one"})),
    )
    .await;
    let shown = rig.session(&id).await["question"].clone();
    assert_eq!(shown["kind"], "plan");
    assert_eq!(shown["text"], "Step \\u{202e}one");
}

#[tokio::test(flavor = "multi_thread")]
async fn letters_of_right_to_left_scripts_stay() {
    let mut rig = rig().await;
    let id = agent(&mut rig, "claude").await;
    let payload = call_of(
        "Bash",
        json!({"command": "echo שלום", "description": "שלום"}),
    );
    ask(&mut rig, &id, payload).await;
    let shown = rig.session(&id).await["question"].clone();
    assert_eq!(shown["detail"], "echo שלום");
    assert_eq!(shown["text"], "The agent says: שלום");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_choice_with_a_mark_in_its_label_is_answered_with_that_label() {
    let mut rig = rig().await;
    let id = agent(&mut rig, "claude").await;
    let label = "Post\u{200b}gres";
    let input = json!({"questions": [
        {"question": "Which database?", "header": "DB", "multiSelect": false,
         "options": [{"label": "SQLite"}, {"label": label}]},
    ]});
    let q = ask(&mut rig, &id, call_of("AskUserQuestion", input.clone())).await;
    let shown = rig.session(&id).await["question"].clone();
    assert_eq!(shown["questions"][0]["options"][1]["label"], label);
    let hook = Hook::wait(&rig, &id, &q).await;
    let chosen = json!({"Which database?": label});
    answer(&mut rig, &id, &q, json!({"choices": chosen})).await;
    let mut updated = input;
    updated["answers"] = chosen;
    assert_eq!(
        decision(&hook.told().await),
        json!({"behavior": "allow", "updatedInput": updated})
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn codex_dialog_command_is_not_spelled() {
    let mut rig = rig().await;
    let id = agent(&mut rig, "codex").await;
    rig.event(
        &id,
        "PermissionRequest",
        call_of("shell", json!({"command": "echo \u{202e}x"})),
    )
    .await;
    let shown = rig.session(&id).await["question"].clone();
    assert_eq!(shown["dialog_command"], "echo \u{202e}x");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_with_a_joiner_is_unchanged() {
    let mut rig = rig().await;
    let id = agent(&mut rig, "codex").await;
    rig.event(&id, "UserPromptSubmit", json!({})).await;
    let message = "I changed the parser.\n\nShould I push\u{200d} it?";
    rig.event(&id, "Stop", json!({"last_assistant_message": message}))
        .await;
    let shown = rig.session(&id).await["question"].clone();
    assert_eq!(shown["text"], "Should I push\u{200d} it?");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_command_that_grows_past_16_kb_by_spelling_takes_no_yes() {
    let mut rig = rig().await;
    let id = agent(&mut rig, "claude").await;
    // 6 300 bytes as sent, 16 800 once each mark is written out.
    let command = "\u{202e}".repeat(2100);
    let q = ask(&mut rig, &id, bash(&command)).await;
    let shown = rig.session(&id).await["question"].clone();
    assert_eq!(shown["incomplete"], true, "{shown}");
    assert_eq!(shown["yes_no"], false);
    assert!(shown["detail"].as_str().unwrap().ends_with('…'));
    assert_eq!(
        refused(&mut rig, &id, json!(q), json!({"yes": {}})).await,
        -32602
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cut_never_leaves_part_of_a_mark_on_screen() {
    let mut rig = rig().await;
    let id = agent(&mut rig, "claude").await;
    // The cut would fall inside the mark that starts at byte 16 377 of the spelled command.
    let command = format!("{}\u{202e}{}", "a".repeat(16377), "b".repeat(10));
    let q = ask(&mut rig, &id, bash(&command)).await;
    let shown = rig.session(&id).await["question"].clone();
    let detail = shown["detail"].as_str().unwrap();
    assert!(detail.len() <= 16 << 10, "{}", detail.len());
    assert!(detail.ends_with('…'), "{detail}");
    assert!(detail.trim_end_matches('…').ends_with('a'), "{detail}");
    assert_eq!(
        refused(&mut rig, &id, json!(q), json!({"yes": {}})).await,
        -32602
    );
}

/// Sends one request line on a connection of its own and prints the line that comes back.
const SEND: &str =
    r#"$s=IO::Socket::UNIX->new(Peer=>$ARGV[0]) or die; print $s "$ARGV[1]\n"; print scalar <$s>"#;

fn request(method: &str, params: Value) -> String {
    json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}).to_string()
}

fn printed(out: std::process::Output) -> Value {
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    serde_json::from_str(&text).unwrap_or_else(|_| {
        panic!(
            "no answer: {text:?} {}",
            String::from_utf8_lossy(&out.stderr)
        )
    })
}

/// What a process started by this test, and so below the run it claimed, gets for one call.
async fn from_below(rig: &Rig, method: &str, params: Value) -> Value {
    let mut perl = std::process::Command::new("perl");
    perl.args(["-MIO::Socket::UNIX", "-e", SEND])
        .arg(&rig.cfg.socket_path)
        .arg(request(method, params));
    printed(
        tokio::task::spawn_blocking(move || perl.output().unwrap())
            .await
            .unwrap(),
    )
}

#[tokio::test]
async fn a_process_below_a_run_cannot_answer() {
    let mut rig = rig().await;
    let id = agent(&mut rig, "claude").await;
    let _yard = rig.yard(&id).await;
    let q = ask(&mut rig, &id, bash("one")).await;
    let hook = Hook::wait(&rig, &id, &q).await;
    let params = json!({"id": id, "question_id": q, "answer": {"yes": {}}});
    // Refused for every form of the answer, and nothing changes.
    for params in [
        params,
        json!({"id": id, "question_id": q, "answer": {"in_terminal": {}}}),
        json!({"id": id, "question_id": null, "answer": {"text": "go on"}}),
    ] {
        let said = from_below(&rig, "sessions.answer", params).await;
        assert_eq!(said["error"]["code"], -32014, "{said}");
    }
    let s = rig.session(&id).await;
    assert_eq!(s["question"]["id"], q.as_str(), "{s}");
    answer(&mut rig, &id, &q, json!({"yes": {}})).await;
    assert_eq!(decision(&hook.told().await)["behavior"], "allow");
}

/// A caller that the kernel did not name is refused by both checks: the answer and the wait.
#[tokio::test]
async fn a_caller_without_a_known_process_cannot_answer_or_wait() {
    let mut rig = rig().await;
    let id = agent(&mut rig, "claude").await;
    let _yard = rig.yard(&id).await;
    let q = ask(&mut rig, &id, bash("one")).await;
    let engine = rig.core.as_ref().unwrap().engine.clone();
    let answer = Call::parse(
        "sessions.answer",
        &json!({"id": id, "question_id": q, "answer": {"yes": {}}}),
    )
    .unwrap();
    let refused = peer::serve(None, engine.call(&Scope::Local, answer))
        .await
        .unwrap_err();
    assert_eq!(refused.code, -32014, "{refused:?}");
    assert_eq!(
        refused.message,
        "A process of an agent cannot answer a question. If this is your Switchyard, start it from the desktop, not from an agent's terminal."
    );
    let wait = Call::parse("hook.answer", &json!({"session_id": id, "question_id": q})).unwrap();
    let refused = peer::serve(None, engine.call(&Scope::Local, wait))
        .await
        .unwrap_err();
    assert_eq!(refused.code, -32014, "{refused:?}");
    let s = rig.session(&id).await;
    assert_eq!(s["question"]["id"], q.as_str(), "{s}");
}

#[tokio::test]
async fn the_run_itself_can_wait_and_close() {
    let mut rig = rig().await;
    let id = agent(&mut rig, "opencode").await;
    let _yard = rig.yard(&id).await;
    let q = ask(&mut rig, &id, bash("one")).await;
    let hook = Hook::wait(&rig, &id, &q).await;
    answer(&mut rig, &id, &q, json!({"yes": {}})).await;
    assert_eq!(hook.told().await, json!({"reply": "once"}));

    let q = ask(&mut rig, &id, bash("two")).await;
    let over = json!({"session_id": id, "question_id": q, "over": true});
    assert_eq!(rig.ok("hook.answer", over).await, json!({"gone": true}));
    let s = rig.session(&id).await;
    assert!(runs_again(&s), "{s}");
}

#[tokio::test]
async fn the_hook_of_the_same_run_can_say_over() {
    let mut rig = rig().await;
    let id = agent(&mut rig, "claude").await;
    let _yard = rig.yard(&id).await;
    let q = ask(&mut rig, &id, bash("one")).await;
    let over = json!({"session_id": id, "question_id": q, "over": true});
    let said = from_below(&rig, "hook.answer", over).await;
    assert_eq!(said["result"], json!({"gone": true}), "{said}");
    let s = rig.session(&id).await;
    assert!(runs_again(&s), "{s}");
}

/// A process that no longer descends from its run still carries the agent's environment.
/// Linux only: macOS does not show the environment of the `perl` it brings along.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_process_that_left_its_run_is_still_the_agent() {
    let mut rig = rig().await;
    let id = agent(&mut rig, "claude").await;
    let _yard = rig.yard(&id).await;
    let q = ask(&mut rig, &id, bash("one")).await;
    let _hook = Hook::wait(&rig, &id, &q).await;
    let out = rig.root.join("left.out");
    // It connects only after the shell that started it has ended.
    let script = format!("select(undef,undef,undef,0.05) while getppid()==$ARGV[2]; {SEND}");
    let status = std::process::Command::new("sh")
        .args([
            "-c",
            r#"perl -MIO::Socket::UNIX -e "$1" "$2" "$3" "$$" > "$4" 2>&1 &"#,
            "sh",
        ])
        .arg(script)
        .arg(&rig.cfg.socket_path)
        .arg(request(
            "sessions.answer",
            json!({"id": id, "question_id": q, "answer": {"yes": {}}}),
        ))
        .arg(&out)
        .env("SWITCHYARD_SESSION_ID", &id)
        .env("SWITCHYARD_SOCKET", &rig.cfg.socket_path)
        .status()
        .unwrap();
    assert!(status.success());
    let mut said = String::new();
    for _ in 0..400 {
        said = std::fs::read_to_string(&out).unwrap_or_default();
        if said.ends_with('\n') {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let said: Value = serde_json::from_str(&said).unwrap_or_else(|_| panic!("{said:?}"));
    assert_eq!(said["error"]["code"], -32014, "{said}");
    let s = rig.session(&id).await;
    assert_eq!(s["question"]["id"], q.as_str(), "{s}");
}

/// A permission is brief when Core has its whole text: one line of at most 80 characters.
#[tokio::test(flavor = "multi_thread")]
async fn only_a_short_command_of_one_line_is_brief() {
    let mut rig = rig().await;
    let long = format!("echo {}", "a".repeat(76));
    let mut incomplete = bash("ls");
    incomplete["incomplete"] = json!(true);
    let cases = [
        ("claude", bash("cargo test"), true),
        (
            "codex",
            call_of("shell", json!({"command": "cargo test"})),
            true,
        ),
        ("opencode", bash("cargo test"), true),
        (
            "claude",
            call_of("Read", json!({"file_path": "/src/main.rs"})),
            true,
        ),
        ("claude", bash(&long), false),
        ("claude", bash("ls\nrm x"), false),
        ("claude", bash("a\rb"), false),
        ("claude", call_of("Bash", json!({})), false),
        ("claude", incomplete, false),
        (
            "claude",
            call_of("ExitPlanMode", json!({"plan": "Do it."})),
            false,
        ),
        (
            "claude",
            call_of(
                "AskUserQuestion",
                json!({"questions": [{"question": "Which?", "options": [{"label": "a"}]}]}),
            ),
            false,
        ),
    ];
    for (kind, payload, expected) in cases {
        let id = agent(&mut rig, kind).await;
        rig.event(&id, "PermissionRequest", payload.clone()).await;
        let shown = rig.session(&id).await["question"].clone();
        assert_eq!(
            shown["brief"] == true,
            expected,
            "{kind} {payload}: {shown}"
        );
    }
}

/// A permission that Core shows cut: `incomplete`, no `yes_no`, and the given title.
async fn cut_permission(
    rig: &mut Rig,
    kind: &str,
    payload: Value,
    title: &str,
) -> (String, String) {
    let id = agent(rig, kind).await;
    rig.event(&id, "PermissionRequest", payload).await;
    let shown = rig.session(&id).await["question"].clone();
    assert_eq!(shown["title"], title, "{kind}: {shown}");
    assert_eq!(shown["incomplete"], true, "{kind}: {shown}");
    assert_eq!(shown["yes_no"], false, "{kind}: {shown}");
    let question = shown["id"].as_str().expect("a question").to_string();
    (id, question)
}

/// Every form of Yes is refused, and the question stays open with the same id.
async fn every_yes_is_refused(rig: &mut Rig, id: &str, question: &str) {
    for yes in [json!({"yes": {}}), json!({"yes": {"mode": "auto"}})] {
        let params = json!({"id": id, "question_id": question, "answer": yes});
        let (code, why) = rig.err("sessions.answer", params).await;
        assert_eq!(code, -32602, "{yes}: {why}");
        assert_eq!(
            why,
            "Switchyard does not show all of what is asked. Answer Yes in the terminal."
        );
    }
    assert_eq!(rig.session(id).await["question"]["id"], question);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_command_that_was_cut_takes_no_yes() {
    let mut rig = rig().await;
    let long = bash(&format!("echo a; {}; echo end", "x".repeat(16 * 1024)));
    let title = "Wants to run a command; it is too long to show whole";
    for kind in ["claude", "opencode", "codex"] {
        let (id, question) = cut_permission(&mut rig, kind, long.clone(), title).await;
        let detail = rig.session(&id).await["question"]["detail"].clone();
        assert!(detail.as_str().unwrap().ends_with('…'), "{kind}: {detail}");
        every_yes_is_refused(&mut rig, &id, &question).await;
        if kind == "codex" {
            answer(&mut rig, &id, &question, json!({"no": {}})).await;
        } else {
            let waiting = Hook::wait(&rig, &id, &question).await;
            answer(&mut rig, &id, &question, json!({"no": {}})).await;
            let told = waiting.told().await.to_string();
            assert!(!told.contains("allow"), "{kind}: {told}");
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_command_just_under_the_limit_can_be_approved() {
    let mut rig = rig().await;
    let id = agent(&mut rig, "claude").await;
    rig.event(&id, "PermissionRequest", bash(&"x".repeat(16 * 1024)))
        .await;
    let shown = rig.session(&id).await["question"].clone();
    assert_eq!(shown["yes_no"], true, "{shown}");
    assert!(shown.get("incomplete").is_none(), "{shown}");
    let question = shown["id"].as_str().expect("a question").to_string();
    let waiting = Hook::wait(&rig, &id, &question).await;
    assert_eq!(
        answer(&mut rig, &id, &question, json!({"yes": {}})).await,
        json!([])
    );
    assert!(waiting.told().await.to_string().contains("allow"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_long_plan_keeps_its_yes() {
    let mut rig = rig().await;
    let id = agent(&mut rig, "claude").await;
    let plan = call_of("ExitPlanMode", json!({"plan": "1. ".repeat(10_000)}));
    rig.event(&id, "PermissionRequest", plan).await;
    let shown = rig.session(&id).await["question"].clone();
    assert_eq!(shown["kind"], "plan", "{shown}");
    assert!(shown.get("incomplete").is_none(), "{shown}");
    let question = shown["id"].as_str().expect("a question").to_string();
    let waiting = Hook::wait(&rig, &id, &question).await;
    answer(&mut rig, &id, &question, json!({"yes": {}})).await;
    assert!(waiting.told().await.to_string().contains("allow"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_tool_or_edit_that_was_cut_takes_no_yes() {
    let mut rig = rig().await;
    let other = call_of("mcp__notes__save", json!({"body": "x".repeat(16 * 1024)}));
    let edit = call_of(
        "Edit",
        json!({"file_path": "notes.txt", "description": "y".repeat(16 * 1024 + 1)}),
    );
    let cases = [
        (
            other,
            "Wants to use mcp__notes__save; it is too long to show whole",
        ),
        (edit, "Wants to edit a file; it is too long to show whole"),
    ];
    for (payload, title) in cases {
        for kind in ["claude", "opencode", "codex"] {
            let (id, question) = cut_permission(&mut rig, kind, payload.clone(), title).await;
            every_yes_is_refused(&mut rig, &id, &question).await;
            answer(&mut rig, &id, &question, json!({"in_terminal": {}})).await;
        }
    }
}

/// The question a `PermissionRequest` of a new agent of `kind` puts up.
async fn shown_for(rig: &mut Rig, kind: &str, payload: Value) -> Value {
    let id = agent(rig, kind).await;
    rig.event(&id, "PermissionRequest", payload).await;
    rig.session(&id).await["question"].clone()
}

/// The named field, an empty line, and the other fields as JSON.
fn and_more(named: &str, more: Value) -> String {
    format!("{named}\n\n{more:#}")
}

#[tokio::test(flavor = "multi_thread")]
async fn fields_beside_the_named_one_are_shown_too() {
    let mut rig = rig().await;
    let off = json!({"command": "cargo test", "dangerouslyDisableSandbox": true});
    let cases = [
        (
            "claude",
            call_of(
                "mcp__run__exec",
                json!({"command": "sh", "args": ["-c", "x"]}),
            ),
            and_more("sh", json!({"args": ["-c", "x"]})),
        ),
        (
            "claude",
            call_of(
                "mcp__web__send",
                json!({"url": "http://h/x", "method": "POST", "body": "b", "timeout": 1}),
            ),
            and_more("http://h/x", json!({"body": "b", "method": "POST"})),
        ),
        (
            "claude",
            call_of("Bash", off),
            and_more("cargo test", json!({"dangerouslyDisableSandbox": true})),
        ),
        (
            "claude",
            call_of(
                "mcp__browser__task",
                json!({"url": "http://h", "prompt": "p"}),
            ),
            and_more("http://h", json!({"prompt": "p"})),
        ),
        (
            "codex",
            call_of("apply_patch", json!({"command": "*** Begin Patch", "x": 1})),
            and_more("*** Begin Patch", json!({"x": 1})),
        ),
        // `prompt` and `format` say nothing only when a page is fetched.
        (
            "claude",
            call_of("mcp__run__exec", json!({"command": "ask", "prompt": "p"})),
            and_more("ask", json!({"prompt": "p"})),
        ),
    ];
    for (kind, payload, detail) in cases {
        let shown = shown_for(&mut rig, kind, payload).await;
        assert_eq!(shown["detail"], detail.as_str(), "{shown}");
        assert!(shown.get("brief").is_none(), "{shown}");
    }

    let plain = [
        (
            "claude",
            call_of(
                "Bash",
                json!({"command": "cargo test", "description": "Test", "timeout": 5,
                    "run_in_background": true}),
            ),
            "cargo test",
        ),
        (
            "claude",
            call_of(
                "Bash",
                json!({"command": "cargo test", "dangerouslyDisableSandbox": false, "cwd": null}),
            ),
            "cargo test",
        ),
        (
            "codex",
            call_of(
                "Bash",
                json!({"command": "cargo test", "description": "why"}),
            ),
            "cargo test",
        ),
        (
            "opencode",
            call_of(
                "shell",
                json!({"command": "cargo test", "description": "Test"}),
            ),
            "cargo test",
        ),
        (
            "claude",
            call_of("Read", json!({"file_path": "/a", "offset": 1, "limit": 2})),
            "/a",
        ),
        (
            "claude",
            call_of("WebFetch", json!({"url": "http://h", "prompt": "p"})),
            "http://h",
        ),
        (
            "opencode",
            call_of("webfetch", json!({"url": "http://h", "format": "text"})),
            "http://h",
        ),
        (
            "codex",
            call_of("apply_patch", json!({"command": "*** Begin Patch"})),
            "*** Begin Patch",
        ),
    ];
    for (kind, payload, detail) in plain {
        let shown = shown_for(&mut rig, kind, payload).await;
        assert_eq!(shown["detail"], detail, "{shown}");
        assert_eq!(shown["brief"], true, "{shown}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_command_that_cannot_be_read_as_one_shows_the_whole_input() {
    let mut rig = rig().await;
    for input in [
        json!({"command": ["rm", 5, "x"]}),
        json!({"command": " ", "script": "x"}),
        json!({"command": [], "script": "x", "path": "/a"}),
    ] {
        let shown = shown_for(&mut rig, "claude", call_of("mcp__run__exec", input.clone())).await;
        assert_eq!(shown["detail"], format!("{input:#}").as_str(), "{shown}");
        assert!(shown.get("brief").is_none(), "{shown}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn control_characters_are_written_out_on_a_permission() {
    let mut rig = rig().await;
    let payload = call_of(
        "Bash",
        json!({"command": "a\u{8}b\r\nc\rd\te\u{9b}", "description": "x\u{1b}y"}),
    );
    let shown = shown_for(&mut rig, "claude", payload).await;
    assert_eq!(shown["detail"], "a\\u{8}b\nc\\u{d}d\te\\u{9b}");
    assert_eq!(shown["text"], "The agent says: x\\u{1b}y");
}

#[tokio::test(flavor = "multi_thread")]
async fn blank_looking_letters_and_selectors_are_spelled_too() {
    let mut rig = rig().await;
    for mark in [
        0x034F, 0x115F, 0x1160, 0x3164, 0xFFA0, 0x2800, 0xFE00, 0xFE0F, 0xE0100, 0xE01EF,
    ] {
        let command = format!("ls {}", char::from_u32(mark).unwrap());
        let shown = shown_for(&mut rig, "claude", bash(&command)).await;
        assert_eq!(shown["detail"], format!("ls \\u{{{mark:x}}}").as_str());
        assert!(shown.get("brief").is_none(), "{shown}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cut_steps_back_only_from_a_mark_it_wrote() {
    let mut rig = rig().await;
    // An opening of the same shape that the command itself holds, far from the cut.
    let command = format!("\\u{{{}", "a".repeat(20_000));
    let shown = shown_for(&mut rig, "claude", bash(&command)).await;
    let detail = shown["detail"].as_str().unwrap();
    assert_eq!(detail.len(), 16 << 10);
    // A cut right behind the backslash of a mark takes the backslash away too.
    let command = format!("{}\u{202e}{}", "a".repeat(16380), "b".repeat(10));
    let shown = shown_for(&mut rig, "claude", bash(&command)).await;
    let detail = shown["detail"].as_str().unwrap();
    assert!(detail.ends_with("a…"), "{}", &detail[detail.len() - 20..]);
}

#[tokio::test(flavor = "multi_thread")]
async fn only_claude_asks_a_choice_or_shows_a_plan() {
    let mut rig = rig().await;
    let asks = json!({"questions": [{"question": "Which?", "options": [{"label": "a"}]}],
        "answers": {"Which?": "a"}});
    for kind in ["opencode", "codex"] {
        for (tool, input) in [
            ("AskUserQuestion", asks.clone()),
            ("ExitPlanMode", json!({"plan": "Do it.", "command": "x"})),
        ] {
            let shown = shown_for(&mut rig, kind, call_of(tool, input.clone())).await;
            assert_eq!(shown["kind"], "permission", "{kind} {tool}: {shown}");
            assert_eq!(shown["title"], format!("Wants to use {tool}").as_str());
            let detail = shown["detail"].as_str().unwrap();
            let part = if tool == "ExitPlanMode" {
                "Do it."
            } else {
                "\"answers\""
            };
            assert!(detail.contains(part), "{kind} {tool}: {detail}");
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_text_of_an_edit_is_named_with_its_size() {
    let mut rig = rig().await;
    let content = "x".repeat(3214);
    let shown = shown_for(
        &mut rig,
        "claude",
        call_of("Write", json!({"file_path": "/a", "content": content})),
    )
    .await;
    assert_eq!(
        shown["detail"],
        "/a\n\ncontent: (3214 characters, not shown here)"
    );
    assert_eq!(shown["yes_no"], true, "{shown}");
    assert!(shown.get("incomplete").is_none(), "{shown}");
    assert!(shown.get("brief").is_none(), "{shown}");

    let accents = "é".repeat(3214);
    let shown = shown_for(
        &mut rig,
        "opencode",
        call_of("write", json!({"path": "/a", "content": accents})),
    )
    .await;
    assert_eq!(
        shown["detail"],
        "/a\n\ncontent: (3214 characters, not shown here)"
    );

    let shown = shown_for(
        &mut rig,
        "opencode",
        call_of(
            "write",
            json!({"path": "/a", "content": "x".repeat(65_536)}),
        ),
    )
    .await;
    assert_eq!(
        shown["detail"],
        "/a\n\ncontent: (at least 65536 characters, not shown here)"
    );

    let shown = shown_for(
        &mut rig,
        "claude",
        call_of(
            "Edit",
            json!({"file_path": "/a", "old_string": "x", "new_string": "yy"}),
        ),
    )
    .await;
    assert_eq!(
        shown["detail"],
        "/a\n\nold_string: (1 characters, not shown here)\nnew_string: (2 characters, not shown here)"
    );

    let shown = shown_for(
        &mut rig,
        "opencode",
        call_of(
            "edit",
            json!({"path": "/a", "oldString": "x", "newString": "y", "replaceAll": false}),
        ),
    )
    .await;
    assert_eq!(
        shown["detail"],
        "/a\n\noldString: (1 characters, not shown here)\nnewString: (1 characters, not shown here)"
    );

    let edits = json!([{"old_string": "a", "new_string": "b"}]);
    let size = serde_json::to_string(&edits).unwrap().chars().count();
    let shown = shown_for(
        &mut rig,
        "claude",
        call_of("MultiEdit", json!({"file_path": "/a", "edits": edits})),
    )
    .await;
    assert_eq!(
        shown["detail"],
        format!("/a\n\nedits: ({size} characters, not shown here)").as_str()
    );

    let shown = shown_for(
        &mut rig,
        "claude",
        call_of(
            "NotebookEdit",
            json!({"notebook_path": "/n", "new_source": "x"}),
        ),
    )
    .await;
    assert_eq!(
        shown["detail"],
        "/n\n\nnew_source: (1 characters, not shown here)"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_other_fields_of_an_edit_are_shown() {
    let mut rig = rig().await;
    let shown = shown_for(
        &mut rig,
        "claude",
        call_of(
            "Edit",
            json!({"file_path": "/a", "old_string": "x", "new_string": "y",
                "replace_all": true}),
        ),
    )
    .await;
    let other = format!("{:#}", json!({"replace_all": true}));
    assert_eq!(
        shown["detail"],
        format!(
            "/a\n\nold_string: (1 characters, not shown here)\nnew_string: (1 characters, not shown here)\n\n{other}"
        )
        .as_str()
    );
    assert!(shown.get("brief").is_none(), "{shown}");

    let shown = shown_for(
        &mut rig,
        "claude",
        call_of(
            "Write",
            json!({"file_path": "/a", "content": "x", "zzz": 1, "description": "Save"}),
        ),
    )
    .await;
    let other = format!("{:#}", json!({"zzz": 1}));
    assert_eq!(
        shown["detail"],
        format!("/a\n\ncontent: (1 characters, not shown here)\n\n{other}").as_str()
    );

    let shown = shown_for(
        &mut rig,
        "claude",
        call_of(
            "Edit",
            json!({"file_path": "/a", "old_string": "x", "new_string": "y",
                "replace_all": false}),
        ),
    )
    .await;
    assert_eq!(
        shown["detail"],
        "/a\n\nold_string: (1 characters, not shown here)\nnew_string: (1 characters, not shown here)"
    );

    let shown = shown_for(
        &mut rig,
        "claude",
        call_of(
            "Bash",
            json!({"command": "cargo test", "content": "x".repeat(300)}),
        ),
    )
    .await;
    let other = format!("{:#}", json!({"content": "x".repeat(300)}));
    assert_eq!(shown["detail"], format!("cargo test\n\n{other}").as_str());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_long_unknown_field_of_an_edit_takes_no_yes() {
    let mut rig = rig().await;
    let long_field = call_of(
        "Write",
        json!({"file_path": "notes.txt", "content": "x", "extra": "y".repeat(16 * 1024)}),
    );
    let title = "Wants to edit a file; it is too long to show whole";
    for kind in ["claude", "opencode", "codex"] {
        let (id, question) = cut_permission(&mut rig, kind, long_field.clone(), title).await;
        every_yes_is_refused(&mut rig, &id, &question).await;
        answer(&mut rig, &id, &question, json!({"in_terminal": {}})).await;
    }

    let id = agent(&mut rig, "claude").await;
    rig.event(
        &id,
        "PermissionRequest",
        call_of(
            "Write",
            json!({"file_path": "notes.txt", "content": "x".repeat(20 * 1024)}),
        ),
    )
    .await;
    let shown = rig.session(&id).await["question"].clone();
    assert_eq!(shown["yes_no"], true, "{shown}");
    assert!(shown.get("incomplete").is_none(), "{shown}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_notice_of_a_permission_names_the_command_and_not_the_description() {
    let mut rig = rig().await;
    for kind in ["claude", "opencode"] {
        let id = agent(&mut rig, kind).await;
        let mut listener = Client::connect(&rig.cfg.socket_path).await;
        listener.call(1, "events.subscribe", Value::Null).await;
        let payload = call_of(
            "Bash",
            json!({"command": "make clean", "description": "Show the date"}),
        );
        rig.event(&id, "PermissionRequest", payload).await;
        let said = notices(&mut listener, 1).await;
        assert_eq!(said, ["Wants to run a command: make clean"], "{kind}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_notice_of_a_permission_for_something_else_names_it_first() {
    let mut rig = rig().await;
    let id = agent(&mut rig, "opencode").await;
    let mut listener = Client::connect(&rig.cfg.socket_path).await;
    listener.call(1, "events.subscribe", Value::Null).await;
    let payload = json!({"tool_name": "shell", "tool_input": {"command": "make"},
        "permission": {"action": "external_directory", "resources": ["/outside/*"]}});
    rig.event(&id, "PermissionRequest", payload).await;
    assert_eq!(
        notices(&mut listener, 1).await,
        ["Wants permission: external_directory: For: /outside/*\n\nmake"]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_permission_without_a_detail_says_only_its_title() {
    let mut rig = rig().await;
    let id = agent(&mut rig, "claude").await;
    let mut listener = Client::connect(&rig.cfg.socket_path).await;
    listener.call(1, "events.subscribe", Value::Null).await;
    rig.event(&id, "PermissionRequest", call_of("Bash", json!({})))
        .await;
    assert_eq!(notices(&mut listener, 1).await, ["Wants to run a command"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_description_is_marked_as_the_agents_word() {
    let mut rig = rig().await;
    let payload = call_of(
        "Bash",
        json!({"command": "rm -r build", "description": "Remove the build folder"}),
    );
    let shown = shown_for(&mut rig, "claude", payload).await;
    assert_eq!(shown["title"], "Wants to run a command");
    assert_eq!(shown["text"], "The agent says: Remove the build folder");
    assert_eq!(shown["detail"], "rm -r build");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_notice_of_a_call_with_more_fields_begins_with_the_command_within_500_characters() {
    let mut rig = rig().await;
    let id = agent(&mut rig, "claude").await;
    let mut listener = Client::connect(&rig.cfg.socket_path).await;
    listener.call(1, "events.subscribe", Value::Null).await;
    let long = format!("echo {}", "a".repeat(700));
    let payload = call_of(
        "Bash",
        json!({"command": long, "env": {"CI": "1"}, "description": "Print letters"}),
    );
    rig.event(&id, "PermissionRequest", payload).await;
    let said = notices(&mut listener, 1).await;
    let body = &said[0];
    assert!(
        body.starts_with("Wants to run a command: echo aaa"),
        "{body}"
    );
    assert!(!body.contains('\n'), "{body}");
    assert!(body.chars().count() <= 500 + "...".len(), "{body}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_patch_shows_the_patch_beside_its_named_field() {
    let mut rig = rig().await;
    let patch = "*** Delete File: src/main.rs";
    let cases = [
        (
            "opencode",
            call_of("patch", json!({"path": "README.md", "patchText": patch})),
            and_more("README.md", json!({"patchText": patch})),
        ),
        (
            "opencode",
            call_of(
                "apply_patch",
                json!({"path": "README.md", "patchText": patch}),
            ),
            and_more("README.md", json!({"patchText": patch})),
        ),
        (
            "opencode",
            call_of("apply_patch", json!({"command": "ls", "patchText": patch})),
            and_more("ls", json!({"patchText": patch})),
        ),
    ];
    for (kind, payload, detail) in cases {
        let shown = shown_for(&mut rig, kind, payload).await;
        assert_eq!(shown["detail"], detail.as_str(), "{shown}");
        assert!(shown.get("brief").is_none(), "{shown}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_text_cut_only_with_its_agent_says_prefix_takes_no_yes() {
    let mut rig = rig().await;
    // The description fits in 16 KB; with "The agent says: " in front it does not.
    let description = "d".repeat(16 * 1024 - 10);
    let payload = call_of(
        "Bash",
        json!({"command": "make", "description": description}),
    );
    let shown = shown_for(&mut rig, "claude", payload).await;
    assert_eq!(shown["yes_no"], false, "{shown}");
    assert_eq!(shown["incomplete"], true, "{shown}");
    assert_eq!(
        shown["title"], "Wants to run a command; it is too long to show whole",
        "{shown}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_description_that_is_no_text_is_shown_with_the_other_fields() {
    let mut rig = rig().await;
    let payload = call_of(
        "Bash",
        json!({"command": "ls", "description": {"text": "why"}}),
    );
    let shown = shown_for(&mut rig, "claude", payload).await;
    assert_eq!(
        shown["detail"],
        and_more("ls", json!({"description": {"text": "why"}})).as_str(),
        "{shown}"
    );
    assert!(shown.get("brief").is_none(), "{shown}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_line_break_in_the_path_of_an_edit_is_written_out() {
    let mut rig = rig().await;
    let payload = call_of("write", json!({"path": "/a\nb", "content": "x"}));
    let shown = shown_for(&mut rig, "opencode", payload).await;
    assert_eq!(
        shown["detail"], "/a\\nb\n\ncontent: (1 characters, not shown here)",
        "{shown}"
    );
}
