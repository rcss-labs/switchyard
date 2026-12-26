//! The launch of an OpenCode agent, as Core offers it: the real Core behind its socket, and for a
//! host the real Runner. The programs are stand-ins.

mod common;

use common::direct::{id_of, rig_with, RemoteHost, Rig, Yard};
use common::Client;
use serde_json::{json, Value};
use std::path::Path;
use std::time::Duration;
use switchyard_proto::{error_code, Launch};

const UPDATE: &str = "Update Switchyard on this computer to use OpenCode.";

async fn rig() -> Rig {
    rig_with(|_| {}).await
}

/// The program of the test rig, which Core's configuration names for every kind.
fn program(rig: &Rig) -> String {
    rig.cfg.opencode_executable.clone().unwrap()
}

async fn launched(rig: &mut Rig, extra: Value) -> (String, Yard, Launch) {
    let mut asked = json!({"agent": "opencode"});
    for (key, value) in extra.as_object().unwrap() {
        asked[key] = value.clone();
    }
    let id = id_of(&rig.scratch(asked).await);
    let yard = rig.yard(&id).await;
    let launch = yard.launch();
    (id, yard, launch)
}

async fn conversation(rig: &mut Rig, id: &str) -> String {
    let session = rig.session(id).await;
    session["conversation_id"].as_str().unwrap().to_string()
}

fn assert_is_an_id(conversation: &str) {
    let hex = conversation.strip_prefix("ses_").expect(conversation);
    assert_eq!(hex.len(), 32, "{conversation}");
    assert!(hex.bytes().all(|b| b.is_ascii_hexdigit()), "{conversation}");
}

/// What the agent said of itself once it had worked: from now on it has a conversation.
async fn has_worked(rig: &mut Rig, id: &str) {
    rig.event(id, "SessionStart", json!({})).await;
    rig.event(id, "UserPromptSubmit", json!({"prompt": "x"}))
        .await;
    rig.event(id, "Stop", json!({})).await;
}

async fn closed(rig: &mut Rig, id: &str, yard: Yard) {
    yard.close_terminal();
    yard.ended().await;
    rig.wait_terminal(id, "none").await;
}

#[tokio::test]
async fn the_launch_is_the_screen_and_a_helper_for_the_server() {
    let mut rig = rig().await;
    let (id, _yard, launch) = launched(&mut rig, json!({"first_prompt": "hello"})).await;
    let conversation = conversation(&mut rig, &id).await;
    assert_is_an_id(&conversation);
    let program = program(&rig);
    assert_eq!(launch.argv, [&program, "--session", &conversation]);
    let helper = launch.helper.expect("no helper");
    assert_eq!(helper.kind, switchyard_proto::HELPER_OPENCODE_SERVER);
    assert_eq!(helper.argv, [&program, "serve", "--hostname", "127.0.0.1"]);
    assert_eq!(launch.env["SWITCHYARD_SESSION_ID"], id);
}

#[tokio::test]
async fn the_first_message_rides_in_the_helper_not_in_argv() {
    let mut rig = rig().await;
    let (_, _yard, launch) = launched(&mut rig, json!({"first_prompt": "hello there"})).await;
    let helper = launch.helper.unwrap();
    assert_eq!(helper.next_message, None);
    let message = helper.first_message.expect("no message");
    let told = message.strip_suffix("\n\nhello there").expect(&message);
    assert!(told.contains("/usr/bin/true plan set"), "{message}");
    let argv = launch.argv.join("\n");
    assert!(
        !argv.contains("hello there") && !argv.contains("plan set"),
        "{argv}"
    );
}

#[tokio::test]
async fn a_start_without_a_message_sends_nothing() {
    let mut rig = rig().await;
    let (_, _yard, launch) = launched(&mut rig, json!({})).await;
    let helper = launch.helper.unwrap();
    assert_eq!((helper.first_message, helper.next_message), (None, None));
}

#[tokio::test]
async fn a_resume_names_the_conversation_and_no_prompt() {
    let mut rig = rig().await;
    let (id, yard, first) = launched(&mut rig, json!({"first_prompt": "hello"})).await;
    has_worked(&mut rig, &id).await;
    closed(&mut rig, &id, yard).await;

    let again = rig.yard(&id).await.launch();
    assert_eq!(again.argv, first.argv);
    let helper = again.helper.expect("no helper");
    assert_eq!((helper.first_message, helper.next_message), (None, None));
}

#[tokio::test]
async fn a_resume_with_a_prompt_carries_next_message_and_no_first_message() {
    let mut rig = rig().await;
    let (id, yard, first) = launched(&mut rig, json!({"first_prompt": "hello"})).await;
    rig.event(&id, "SessionStart", json!({})).await;
    rig.event(&id, "UserPromptSubmit", json!({"prompt": "hello"}))
        .await;
    closed(&mut rig, &id, yard).await;

    rig.ok("sessions.continue", json!({"id": id})).await;
    let again = rig.yard(&id).await.launch();
    assert_eq!(again.argv, first.argv);
    let helper = again.helper.unwrap();
    assert_eq!(helper.first_message, None);
    let next = helper.next_message.expect("no message");
    assert!(next.starts_with("You were interrupted."), "{next}");
}

#[tokio::test]
async fn a_message_the_owner_was_told_about_is_not_sent_again() {
    for unsent in [false, true] {
        let mut rig = rig().await;
        let (id, yard, _) = launched(&mut rig, json!({"first_prompt": "hello"})).await;
        rig.event(&id, "SessionStart", json!({})).await;
        rig.event(&id, "UserPromptSubmit", json!({"prompt": "hello"}))
            .await;
        closed(&mut rig, &id, yard).await;
        rig.ok("sessions.continue", json!({"id": id})).await;
        let yard = rig.yard(&id).await;
        assert!(yard.launch().helper.unwrap().next_message.is_some());

        let blind = json!({"notification_type": "blind", "unsent": unsent});
        rig.event(&id, "Notification", blind).await;
        closed(&mut rig, &id, yard).await;
        // also not after a restart of Core
        rig.stop_core().await;
        rig.start_core().await;
        let again = rig.yard(&id).await.launch();
        assert_eq!(again.helper.unwrap().next_message, None, "{unsent}");
    }
}

#[tokio::test]
async fn a_message_is_not_offered_again_after_a_run_that_ended_without_a_turn() {
    let mut rig = rig().await;
    let (id, yard, _) = launched(&mut rig, json!({"first_prompt": "hello"})).await;
    rig.event(&id, "SessionStart", json!({})).await;
    rig.event(&id, "UserPromptSubmit", json!({"prompt": "hello"}))
        .await;
    closed(&mut rig, &id, yard).await;

    rig.ok("sessions.continue", json!({"id": id})).await;
    let yard = rig.yard(&id).await;
    let first = yard.launch().helper.unwrap().next_message;
    assert!(first.is_some(), "the follow-up was not offered at all");

    closed(&mut rig, &id, yard).await;
    let again = rig.yard(&id).await.launch();
    let second = again.helper.unwrap().next_message;
    assert_eq!(
        second, None,
        "the second launch offers the same message again: {first:?}"
    );
}

const UNSURE: &str = "Your last message may not have reached the agent. Look at the \
                      conversation before you send it again.";

async fn listener(rig: &Rig) -> Client {
    let mut listener = Client::connect(&rig.cfg.socket_path).await;
    listener.call(1, "events.subscribe", Value::Null).await;
    listener
}

/// What was said of messages that may not have arrived.
async fn said_unsure(listener: &mut Client, expected: usize) -> usize {
    let said = common::direct::notices(listener, "waiting_on_you", expected).await;
    said.iter().filter(|body| *body == UNSURE).count()
}

/// What the owner wrote, for the tests that follow a message of theirs.
const WORDS: &str = "please rename it";

/// An agent that worked and whose terminal was closed: Continue is offered.
async fn interrupted(rig: &mut Rig) -> String {
    let (id, yard, _) = launched(rig, json!({"first_prompt": "hello"})).await;
    rig.event(&id, "SessionStart", json!({})).await;
    rig.event(&id, "UserPromptSubmit", json!({"prompt": "hello"}))
        .await;
    closed(rig, &id, yard).await;
    id
}

/// An agent that was interrupted, continued, and has the run with the owner's words.
async fn continued(rig: &mut Rig) -> (String, Yard) {
    let id = interrupted(rig).await;
    kept_words(rig, &id, WORDS).await;
    rig.ok("sessions.continue", json!({"id": id})).await;
    let yard = rig.yard(&id).await;
    let next = yard.launch().helper.unwrap().next_message;
    assert_eq!(next.as_deref(), Some(WORDS));
    (id, yard)
}

/// Words of the owner in place of what waits to be sent, written while Core is down.
async fn kept_words(rig: &mut Rig, id: &str, words: &str) {
    rig.stop_core().await;
    let path = rig.cfg.data_dir.join(format!("runs/{id}.json"));
    let mut record: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    record["prompt"] = json!(words);
    std::fs::write(&path, record.to_string()).unwrap();
    rig.start_core().await;
}

async fn next_of(rig: &mut Rig, id: &str) -> Option<String> {
    rig.yard(id).await.launch().helper.unwrap().next_message
}

#[tokio::test]
async fn a_message_reported_not_sent_is_offered_again() {
    let mut rig = rig().await;
    let (id, yard) = continued(&mut rig).await;
    let first = yard.launch().helper.unwrap().next_message;
    let mut listener = listener(&rig).await;
    *yard.message.lock().unwrap() = Some("not_sent");
    closed(&mut rig, &id, yard).await;
    assert_eq!(said_unsure(&mut listener, 0).await, 0);
    assert_eq!(next_of(&mut rig, &id).await, first);
}

#[tokio::test]
async fn continue_sends_the_message_that_did_not_arrive() {
    let mut rig = rig().await;
    let (id, yard) = continued(&mut rig).await;
    *yard.message.lock().unwrap() = Some("not_sent");
    closed(&mut rig, &id, yard).await;
    kept_words(&mut rig, &id, "please rename it").await;

    rig.ok("sessions.continue", json!({"id": id})).await;
    let next = next_of(&mut rig, &id).await;
    assert_eq!(next.as_deref(), Some("please rename it"));
}

#[tokio::test]
async fn continue_leaves_a_run_that_has_the_message() {
    let mut rig = rig().await;
    let (id, yard) = continued(&mut rig).await;
    *yard.message.lock().unwrap() = Some("not_sent");
    closed(&mut rig, &id, yard).await;
    // The message goes by itself with the next start, and Continue is still offered.
    let yard = rig.yard(&id).await;
    let next = yard.launch().helper.unwrap().next_message;
    assert_eq!(next.as_deref(), Some(WORDS));
    assert_eq!(rig.session(&id).await["waiting_reason"], "interrupted");

    let after = rig.ok("sessions.continue", json!({"id": id})).await;
    assert_eq!(after["state"], "running", "{after}");
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(yard.launches.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn the_end_of_a_run_leaves_the_message_of_a_newer_launch() {
    let mut rig = rig().await;
    let (id, yard) = continued(&mut rig).await;
    let run_id = yard.launch().run_id;
    // Core stops after it has built a newer launch and before anyone claims it.
    rig.stop_core().await;
    drop(yard);
    let path = rig.cfg.data_dir.join(format!("runs/{id}.json"));
    let mut record: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    record["generation"] = json!(record["generation"].as_u64().unwrap() + 1);
    record["prompt"] = json!("and the tests too");
    std::fs::write(&path, record.to_string()).unwrap();
    rig.start_core().await;

    let mut there = Client::connect(&rig.cfg.socket_path).await;
    let report = json!({"session_id": id, "run_id": run_id, "cause": "terminal_closed",
                        "next_message": "taken"});
    there.call(1, "runs.exited", report).await;
    let next = next_of(&mut rig, &id).await;
    assert_eq!(next.as_deref(), Some("and the tests too"));
}

#[tokio::test]
async fn nothing_is_said_of_the_words_of_continue() {
    let mut rig = rig().await;
    let id = interrupted(&mut rig).await;
    rig.ok("sessions.continue", json!({"id": id})).await;
    let yard = rig.yard(&id).await;
    assert!(yard.launch().helper.unwrap().next_message.is_some());
    // Also a Core that started after the launch knows whose words they were.
    let run_id = yard.launch().run_id;
    rig.stop_core().await;
    drop(yard);
    rig.start_core().await;
    let mut listener = listener(&rig).await;
    let mut there = Client::connect(&rig.cfg.socket_path).await;
    let report = json!({"session_id": id, "run_id": run_id, "cause": "terminal_closed"});
    there.call(1, "runs.exited", report).await;
    assert_eq!(said_unsure(&mut listener, 0).await, 0);
    // Continue is offered again, so the agent does not wait without a word.
    assert_eq!(rig.session(&id).await["waiting_reason"], "interrupted");
    assert_eq!(next_of(&mut rig, &id).await, None);
}

#[tokio::test]
async fn a_message_reported_taken_is_not_offered_again() {
    let mut rig = rig().await;
    let (id, yard) = continued(&mut rig).await;
    let mut listener = listener(&rig).await;
    *yard.message.lock().unwrap() = Some("taken");
    closed(&mut rig, &id, yard).await;
    assert_eq!(said_unsure(&mut listener, 0).await, 0);
    assert_eq!(next_of(&mut rig, &id).await, None);
}

#[tokio::test]
async fn a_run_that_ended_without_a_word_drops_the_message_and_says_so() {
    let mut rig = rig().await;
    let (id, yard) = continued(&mut rig).await;
    let run_id = yard.launch().run_id;
    let mut listener = listener(&rig).await;
    closed(&mut rig, &id, yard).await;
    // The same end told twice says it once.
    let mut again = Client::connect(&rig.cfg.socket_path).await;
    let report = json!({"session_id": id, "run_id": run_id, "cause": "terminal_closed"});
    again.call(1, "runs.exited", report).await;
    assert_eq!(said_unsure(&mut listener, 1).await, 1);
    assert_eq!(next_of(&mut rig, &id).await, None);
}

#[tokio::test]
async fn a_run_whose_turn_was_heard_ends_without_a_notice() {
    let mut rig = rig().await;
    let (id, yard) = continued(&mut rig).await;
    let mut listener = listener(&rig).await;
    rig.event(&id, "UserPromptSubmit", json!({"prompt": "go on"}))
        .await;
    closed(&mut rig, &id, yard).await;
    assert_eq!(said_unsure(&mut listener, 0).await, 0);
}

#[tokio::test]
async fn an_agent_that_is_finished_says_nothing_of_its_message() {
    let mut rig = rig().await;
    let (id, _yard) = continued(&mut rig).await;
    let mut listener = listener(&rig).await;
    rig.ok("sessions.finish", json!({"id": id})).await;
    assert_eq!(said_unsure(&mut listener, 0).await, 0);
}

#[tokio::test]
async fn core_knows_after_its_restart_that_a_run_had_a_message() {
    for fate in [None, Some("not_sent")] {
        let mut rig = rig().await;
        let (id, yard) = continued(&mut rig).await;
        let launch = yard.launch();
        rig.stop_core().await;
        rig.start_core().await;
        let mut listener = listener(&rig).await;
        let mut there = Client::connect(&rig.cfg.socket_path).await;
        let mut report = json!({"session_id": id, "run_id": launch.run_id, "cause": "exited",
                                "exit_code": 1});
        if let Some(fate) = fate {
            report["next_message"] = json!(fate);
        }
        there.call(1, "runs.exited", report).await;
        let expected = usize::from(fate.is_none());
        assert_eq!(
            said_unsure(&mut listener, expected).await,
            expected,
            "{fate:?}"
        );
        let kept = std::fs::read_to_string(rig.cfg.data_dir.join(format!("runs/{id}.json")));
        let kept: Value = serde_json::from_str(&kept.unwrap()).unwrap();
        assert_eq!(kept["prompt"].is_null(), fate.is_none(), "{kept}");
    }
}

#[tokio::test]
async fn blind_is_gone_when_the_run_is_over() {
    for unsent in [false, true] {
        let mut rig = rig().await;
        let (id, yard, _) = launched(&mut rig, json!({"first_prompt": "hello"})).await;
        let blind = json!({"notification_type": "blind", "unsent": unsent});
        rig.event(&id, "Notification", blind).await;
        assert!(rig.session(&id).await["failure_reason"].is_string());
        closed(&mut rig, &id, yard).await;
        let s = rig.session(&id).await;
        assert!(s["failure_reason"].is_null(), "{s}");
    }
}

#[tokio::test]
async fn an_agent_that_never_began_is_given_its_message_again() {
    let mut rig = rig().await;
    let (id, yard, first) = launched(&mut rig, json!({"first_prompt": "hello"})).await;
    rig.event(&id, "SessionStart", json!({})).await;
    closed(&mut rig, &id, yard).await;

    let again = rig.yard(&id).await.launch();
    // The same conversation, so that `yard run` sees a message that did arrive.
    assert_eq!(again.argv, first.argv);
    assert_eq!(again.helper, first.helper);
}

#[tokio::test]
async fn starting_over_makes_a_new_id() {
    let mut rig = rig().await;
    let (id, yard, first) = launched(&mut rig, json!({"first_prompt": "hello"})).await;
    let old = conversation(&mut rig, &id).await;
    has_worked(&mut rig, &id).await;
    closed(&mut rig, &id, yard).await;
    let store = rig.store();
    let mut session = store.get_session(&id).unwrap().unwrap();
    session.state = switchyard_proto::SessionState::Failed;
    store.upsert_session(&session).unwrap();

    rig.ok("sessions.retry", json!({"id": id, "start_over": true}))
        .await;
    let again = rig.yard(&id).await.launch();
    let new = conversation(&mut rig, &id).await;
    assert_is_an_id(&new);
    assert_ne!(new, old);
    assert_eq!(again.argv[1..], ["--session", &new]);
    assert_eq!(again.helper, first.helper, "the first message goes again");
}

#[tokio::test]
async fn graduating_makes_a_new_id() {
    let mut rig = rig().await;
    let (id, yard, _) = launched(&mut rig, json!({"first_prompt": "hello"})).await;
    let old = conversation(&mut rig, &id).await;
    has_worked(&mut rig, &id).await;

    let destination = rig.root.join("projects/idea");
    let asked = json!({"id": id, "destination": destination});
    let graduated = rig.ok("sessions.graduate", asked).await;
    let new = conversation(&mut rig, &id).await;
    assert_is_an_id(&new);
    assert_ne!(new, old);
    assert_eq!(graduated["conversation_id"], new.as_str());
    yard.ended().await;
    let launch = rig.yard(&id).await.launch();
    assert_eq!(launch.argv[1..], ["--session", &new]);
    let helper = launch.helper.unwrap();
    let message = helper.first_message.expect("no message");
    assert!(message.contains("This folder moved to"), "{message}");
}

#[tokio::test]
async fn the_message_of_graduating_outlives_a_restart_of_core() {
    let mut rig = rig().await;
    let (id, yard, _) = launched(&mut rig, json!({"first_prompt": "hello"})).await;
    has_worked(&mut rig, &id).await;
    let destination = rig.root.join("projects/idea");
    let asked = json!({"id": id, "destination": destination});
    rig.ok("sessions.graduate", asked).await;
    let new = conversation(&mut rig, &id).await;
    yard.ended().await;
    // Nobody has claimed the launch: it goes with this Core.
    rig.stop_core().await;
    rig.start_core().await;

    let yard = rig.yard(&id).await;
    let launch = yard.launch();
    assert_eq!(launch.argv[1..], ["--session", &new]);
    let helper = launch.helper.unwrap();
    assert_eq!(helper.next_message, None);
    let message = helper.first_message.expect("no message");
    assert!(message.contains("This folder moved to"), "{message}");
    assert!(!message.contains("hello"), "{message}");

    has_worked(&mut rig, &id).await;
    closed(&mut rig, &id, yard).await;
    let again = rig.yard(&id).await.launch().helper.unwrap();
    assert_eq!((again.first_message, again.next_message), (None, None));
}

#[tokio::test]
async fn nothing_of_the_launch_says_auto_or_model() {
    let mut rig = rig().await;
    let (id, yard, first) = launched(&mut rig, json!({"first_prompt": "hello"})).await;
    has_worked(&mut rig, &id).await;
    closed(&mut rig, &id, yard).await;
    let again = rig.yard(&id).await.launch();
    for launch in [first, again] {
        let helper = launch.helper.unwrap();
        for word in launch.argv.iter().chain(&helper.argv) {
            assert!(
                !["--auto", "--model", "--prompt", "--port"]
                    .iter()
                    .any(|flag| word.starts_with(flag)),
                "{word}"
            );
        }
    }
}

#[tokio::test]
async fn pictures_are_not_passed_and_the_agent_is_told_so() {
    let mut rig = rig().await;
    let picture = rig.root.join("shot.png");
    std::fs::write(&picture, b"\x89PNG\r\n\x1a\n").unwrap();
    let extra = json!({"first_prompt": "look", "attachments": [picture]});
    let (_, _yard, launch) = launched(&mut rig, extra).await;
    assert_eq!(launch.argv.len(), 3, "{:?}", launch.argv);
    let message = launch.helper.unwrap().first_message.unwrap();
    assert!(
        message.contains(".switchyard/attachments/shot.png"),
        "{message}"
    );
    assert!(
        message.contains("Pictures are not passed to you"),
        "{message}"
    );
}

// ---- on a host ----

async fn remote() -> (Rig, RemoteHost) {
    let mut host = None;
    let mut rig = rig_with(|c| {
        let root = c.home.parent().unwrap().to_path_buf();
        c.ssh_binary = RemoteHost::ssh(&root);
        host = Some(RemoteHost::start(&root, "/usr/bin/false"));
    })
    .await;
    rig.add_host("box").await;
    let host = host.unwrap();
    host.install("opencode", "exit 0");
    (rig, host)
}

/// The launch as the `yard run --host` there claims it.
async fn launch_there(rig: &Rig, host: &RemoteHost, id: &str) -> Launch {
    let mut here = Client::connect(&rig.cfg.socket_path).await;
    let answer = here.call(1, "runs.claim", json!({"session_id": id})).await;
    assert!(answer.get("error").is_none(), "{answer}");
    let mut there = host.run_socket().await;
    let answer = there.call(1, "runs.claim", json!({"session_id": id})).await;
    serde_json::from_value(answer["result"].clone()).unwrap_or_else(|e| panic!("{e}: {answer}"))
}

/// The Runner there says it is of the last version that knows nothing of OpenCode.
async fn make_older(rig: &mut Rig, host: &mut RemoteHost) {
    host.stop_runner().await;
    rig.wait_host_down("box").await;
    host.version = Some("0.1.22".into());
    host.start_runner();
    for _ in 0..600 {
        let hosts = rig.ok("hosts.list", Value::Null).await;
        if hosts[0]["daemon_version"] == "0.1.22" && hosts[0]["status"] == "connected" {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the older Runner never connected");
}

fn names_in(folder: &Path) -> std::collections::BTreeSet<std::ffi::OsString> {
    let entries = std::fs::read_dir(folder).unwrap();
    entries.map(|e| e.unwrap().file_name()).collect()
}

#[tokio::test]
async fn an_older_runner_gets_no_opencode_launch() {
    let (mut rig, mut host) = remote().await;
    make_older(&mut rig, &mut host).await;
    let before = names_in(&host.home);
    let asked = json!({"name": "o", "agent": "opencode", "host": "box",
        "first_prompt": "x", "workspace": {"kind": "scratch"}});
    let (code, why) = rig.err("sessions.create", asked).await;
    assert_eq!((code, why.as_str()), (error_code::CONFLICT, UPDATE));
    assert_eq!(rig.ok("sessions.list", Value::Null).await, json!([]));
    assert_eq!(names_in(&host.home), before);
}

#[tokio::test]
async fn a_refused_host_leaves_nothing_half_made() {
    let (mut rig, mut host) = remote().await;
    let asked = json!({"agent": "opencode", "host": "box", "first_prompt": "x"});
    let id = id_of(&rig.scratch(asked).await);
    launch_there(&rig, &host, &id).await;
    make_older(&mut rig, &mut host).await;
    let before = rig.session(&id).await;

    let asked = json!({"id": id, "destination": host.home.join("projects/idea")});
    let (code, why) = rig.err("sessions.graduate", asked).await;
    assert_eq!((code, why.as_str()), (error_code::CONFLICT, UPDATE));
    let store = rig.store();
    let mut session = store.get_session(&id).unwrap().unwrap();
    session.state = switchyard_proto::SessionState::Failed;
    store.upsert_session(&session).unwrap();
    let asked = json!({"id": id, "start_over": true});
    let (code, why) = rig.err("sessions.retry", asked).await;
    assert_eq!((code, why.as_str()), (error_code::CONFLICT, UPDATE));

    let after = rig.session(&id).await;
    for key in ["conversation_id", "path", "workspace_kind", "graduated_to"] {
        assert_eq!(after[key], before[key], "{key}");
    }
    assert!(Path::new(after["path"].as_str().unwrap()).is_dir());
    assert!(!host.home.join("projects/idea").exists());
}

#[tokio::test]
async fn the_path_of_the_setting_wins_here_and_on_a_host() {
    let (mut rig, host) = remote().await;
    let own = rig.root.join("home/own-opencode");
    std::fs::copy(program(&rig), &own).unwrap();
    let own = own.display().to_string();
    let mut settings = rig.ok("settings.get", Value::Null).await;
    settings["opencode_path"] = json!(own);
    rig.ok("settings.save", json!({"settings": settings})).await;
    let (_, _yard, launch) = launched(&mut rig, json!({})).await;
    assert_eq!(launch.argv[0], own);
    assert_eq!(launch.helper.unwrap().argv[0], own);

    host.install("own-opencode", "exit 0");
    let theirs = host
        .home
        .join(".local/bin/own-opencode")
        .display()
        .to_string();
    let add = json!({"name": "box", "ssh_target": "u@box", "opencode_path": theirs});
    assert_eq!(
        rig.ok("hosts.add", add).await["opencode_path"],
        theirs.as_str()
    );
    let listed = rig.ok("hosts.list", Value::Null).await;
    assert_eq!(listed[0]["opencode_path"], theirs.as_str(), "{listed}");
    // Left out by another app, and by a restart of Core, it stays.
    let add = json!({"name": "box", "ssh_target": "u@box"});
    assert_eq!(
        rig.ok("hosts.add", add).await["opencode_path"],
        theirs.as_str()
    );
    rig.stop_core().await;
    rig.start_core().await;
    rig.wait_host("box", "connected").await;
    let listed = rig.ok("hosts.list", Value::Null).await;
    assert_eq!(listed[0]["opencode_path"], theirs.as_str(), "{listed}");

    let asked = json!({"agent": "opencode", "host": "box", "first_prompt": "x"});
    let id = id_of(&rig.scratch(asked).await);
    let launch = launch_there(&rig, &host, &id).await;
    assert_eq!(launch.argv[0], theirs);
    let helper = launch.helper.expect("no helper on the host");
    assert_eq!(helper.argv[0], theirs);
    assert!(helper.first_message.unwrap().ends_with("\n\nx"));

    let add = json!({"name": "box", "ssh_target": "u@box", "opencode_path": ""});
    let cleared = rig.ok("hosts.add", add).await;
    assert!(cleared.get("opencode_path").is_none(), "{cleared}");
}

#[tokio::test]
async fn a_host_is_asked_for_its_opencode_and_for_the_owners_choice_there() {
    let (mut rig, host) = remote().await;
    let stand_in = "case \"$1\" in --version) echo 2.6.7 ;; *) echo '[]' ;; esac";
    host.install("opencode", stand_in);
    host.install("own-opencode", stand_in);
    let bin = host.home.join(".local/bin");

    let check = rig.ok("hosts.check", json!({"name": "box"})).await;
    let found = bin.join("opencode").display().to_string();
    assert_eq!(check["clis"][2]["agent"], "opencode", "{check}");
    assert_eq!(check["clis"][2]["path"], found.as_str(), "{check}");

    let own = bin.join("own-opencode").display().to_string();
    let add = json!({"name": "box", "ssh_target": "u@box", "opencode_path": own});
    rig.ok("hosts.add", add).await;
    let check = rig.ok("hosts.check", json!({"name": "box"})).await;
    assert_eq!(check["clis"][2]["path"], own.as_str(), "{check}");
}

/// Both sides of `yard run` claim: this side's ssh, then the one on the host.
async fn both_claim(rig: &Rig, host: &RemoteHost, id: &str) -> (Client, Client, Launch) {
    let mut here = Client::connect(&rig.cfg.socket_path).await;
    let answer = here.call(1, "runs.claim", json!({"session_id": id})).await;
    assert!(answer.get("error").is_none(), "{answer}");
    let mut there = host.run_socket().await;
    let answer = there.call(1, "runs.claim", json!({"session_id": id})).await;
    let launch = serde_json::from_value(answer["result"].clone())
        .unwrap_or_else(|e| panic!("{e}: {answer}"));
    (here, there, launch)
}

#[tokio::test]
async fn the_hosts_word_on_the_message_counts_though_ssh_ends_first() {
    let (mut rig, host) = remote().await;
    let asked = json!({"agent": "opencode", "host": "box", "first_prompt": "hello"});
    let id = id_of(&rig.scratch(asked).await);
    let (_here, mut there, launch) = both_claim(&rig, &host, &id).await;
    rig.event(&id, "SessionStart", json!({})).await;
    rig.event(&id, "UserPromptSubmit", json!({"prompt": "hello"}))
        .await;
    let report = json!({"session_id": id, "run_id": launch.run_id, "cause": "terminal_closed"});
    there.call(2, "runs.exited", report).await;
    rig.wait_terminal(&id, "none").await;
    rig.ok("sessions.continue", json!({"id": id})).await;

    let (mut here, mut there, launch) = both_claim(&rig, &host, &id).await;
    let first = launch.helper.unwrap().next_message;
    assert!(first.is_some());
    let mut listener = listener(&rig).await;
    let mut report = json!({"session_id": id, "run_id": launch.run_id, "cause": "connection"});
    // ssh has ended and says so before the Runner's word is here.
    here.send(2, "runs.exited", report.clone()).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    report["cause"] = json!("terminal_closed");
    report["next_message"] = json!("not_sent");
    there.call(2, "runs.exited", report).await;
    rig.wait_terminal(&id, "none").await;
    assert_eq!(said_unsure(&mut listener, 0).await, 0);
    let (_here, _there, launch) = both_claim(&rig, &host, &id).await;
    assert_eq!(launch.helper.unwrap().next_message, first);
}
