//! The real `yard hook event` of Claude's permission hook, against the real Core: it waits, and
//! prints only what the owner clicked.

#[path = "../../core/tests/common/mod.rs"]
mod common;

use common::direct::{id_of, rig, RemoteHost, Rig};
use common::PATIENCE;
use serde_json::json;
use std::io::Write;
use std::path::Path;
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

const PAYLOAD: &str = r#"{"hook_event_name":"PermissionRequest","tool_name":"Bash",
    "tool_input":{"command":"printf 'a\nb' \"c\""}}"#;

fn hook(socket: &Path, session: &str) -> Child {
    let mut child = Command::new(env!("CARGO_BIN_EXE_yard"))
        .args(["hook", "event", "--agent", "claude", "--session", session])
        .env("SWITCHYARD_SOCKET", socket)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(PAYLOAD.as_bytes()).unwrap();
    child
}

async fn question(rig: &mut Rig, session: &str) -> String {
    let s = rig
        .wait_for(session, "asked", |s| s.get("question").is_some())
        .await;
    s["question"]["id"].as_str().unwrap().to_string()
}

/// Clicks `Yes`; refused with -32010 until Core has seen the hook wait.
async fn say_yes(rig: &mut Rig, session: &str, question: &str) {
    let params = json!({"id": session, "question_id": question, "answer": {"yes": {}}});
    let until = Instant::now() + PATIENCE;
    loop {
        let r = rig.client.call(1, "sessions.answer", params.clone()).await;
        if r["error"]["code"] != -32010 || Instant::now() > until {
            assert!(r.get("error").is_none(), "{r}");
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

async fn ended(mut child: Child) -> Output {
    let until = Instant::now() + PATIENCE;
    while child.try_wait().unwrap().is_none() {
        assert!(Instant::now() < until, "the hook still runs");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    child.wait_with_output().unwrap()
}

fn allows(out: &Output) {
    assert!(out.status.success(), "{out:?}");
    let stdout = String::from_utf8(out.stdout.clone()).unwrap();
    assert_eq!(
        stdout,
        "{\"hookSpecificOutput\":{\"decision\":{\"behavior\":\"allow\"},\
         \"hookEventName\":\"PermissionRequest\"}}\n"
    );
}

fn says_nothing(out: &Output) {
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert!(out.stdout.is_empty(), "{out:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_hook_waits_for_the_owner_and_prints_the_answer() {
    let mut rig = rig().await;
    let id = id_of(&rig.scratch(json!({"agent": "claude"})).await);
    let mut child = hook(&rig.cfg.socket_path, &id);
    let q = question(&mut rig, &id).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(child.try_wait().unwrap().is_none(), "it should wait");
    say_yes(&mut rig, &id, &q).await;
    allows(&ended(child).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_hook_that_is_ended_says_that_the_question_is_over() {
    let mut rig = rig().await;
    let id = id_of(&rig.scratch(json!({"agent": "claude"})).await);
    let child = hook(&rig.cfg.socket_path, &id);
    question(&mut rig, &id).await;
    // SAFETY: the child is alive and ours.
    unsafe { libc::kill(child.id() as libc::pid_t, libc::SIGTERM) };
    says_nothing(&ended(child).await);
    let s = rig.session(&id).await;
    assert!(
        s.get("question").is_none() && s["state"] == "running",
        "{s}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_core_that_goes_away_leaves_the_hook_silent() {
    let mut rig = rig().await;
    let id = id_of(&rig.scratch(json!({"agent": "claude"})).await);
    let child = hook(&rig.cfg.socket_path, &id);
    question(&mut rig, &id).await;
    rig.stop_core().await;
    says_nothing(&ended(child).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_hook_on_another_computer_is_answered_from_here() {
    let host = std::sync::Mutex::new(None);
    let mut rig = common::direct::rig_with(|cfg| {
        let root = cfg.home.parent().unwrap().to_path_buf();
        cfg.ssh_binary = RemoteHost::ssh(&root);
        *host.lock().unwrap() = Some(RemoteHost::start(&root, env!("CARGO_BIN_EXE_yard")));
    })
    .await;
    let host = host.into_inner().unwrap().unwrap();
    rig.add_host("box").await;
    let id = id_of(&rig.scratch(json!({"agent": "claude", "host": "box"})).await);
    let child = hook(&host.run_dir.join("agent.sock"), &id);
    let q = question(&mut rig, &id).await;
    say_yes(&mut rig, &id, &q).await;
    allows(&ended(child).await);
}

/// A `yard hook event` of a Stop, as a hook of a CLI that runs in the run `run_id`.
fn stop_of_run(socket: &Path, session: &str, run_id: &str) -> Child {
    let mut child = Command::new(env!("CARGO_BIN_EXE_yard"))
        .args(["hook", "event", "--agent", "claude", "--session", session])
        .env("SWITCHYARD_SOCKET", socket)
        .env("SWITCHYARD_RUN_ID", run_id)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(br#"{"hook_event_name":"Stop"}"#).unwrap();
    child
}

#[tokio::test(flavor = "multi_thread")]
async fn the_hook_sends_the_run_of_its_environment() {
    let mut rig = rig().await;
    let id = id_of(
        &rig.scratch(json!({"agent": "claude", "first_prompt": "x"}))
            .await,
    );
    let run = rig.yard(&id).await.launch().run_id;
    rig.event(&id, "UserPromptSubmit", json!({})).await;

    says_nothing(&ended(stop_of_run(&rig.cfg.socket_path, &id, "a-run-that-is-over")).await);
    assert_eq!(rig.session(&id).await["state"], "running");

    says_nothing(&ended(stop_of_run(&rig.cfg.socket_path, &id, &run)).await);
    assert_ne!(rig.session(&id).await["state"], "running");
}
