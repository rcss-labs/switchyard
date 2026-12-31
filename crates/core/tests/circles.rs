//! "This agent seems to go in circles": real Core behind its socket, made-up hook payloads, real
//! git folders. The clock of Core is moved forward instead of waiting.

mod common;
use common::direct::{id_of, notices, rig, Rig};
use common::Client;
use serde_json::{json, Value};
use std::sync::atomic::Ordering;
use std::time::Duration;

async fn agent(rig: &mut Rig) -> String {
    let id = id_of(&rig.scratch(json!({"agent": "claude"})).await);
    rig.event(&id, "UserPromptSubmit", json!({})).await;
    id
}

fn later(rig: &Rig, minutes: i64) {
    rig.cfg
        .clock_ahead
        .fetch_add(minutes * 60, Ordering::SeqCst);
}

async fn fails(rig: &mut Rig, id: &str, error: &str) -> Value {
    let payload = json!({"tool_name": "Bash", "tool_input": {"command": "make   test\necho"},
        "error": format!("Exit code 2\n{error}\n\n")});
    rig.event(id, "PostToolUseFailure", payload).await
}

async fn calls(rig: &mut Rig, id: &str, tool: &str) {
    let payload = json!({"tool_name": tool, "tool_input": {"command": "true"}});
    rig.event(id, "PostToolUse", payload).await;
}

async fn goes_in_circles(rig: &mut Rig, id: &str) -> Value {
    let s = rig
        .wait_for(id, "going in circles", |s| s.get("circles").is_some())
        .await;
    s["circles"].clone()
}

async fn moves_on(rig: &mut Rig, id: &str) {
    rig.wait_for(id, "moving on", |s| s.get("circles").is_none())
        .await;
}

/// Makes the same failing call until its try, as `sessions.circles` shows it, says `wanted` of
/// the folder: the looks run beside the hooks, and this is where their result shows.
async fn fail_until(rig: &mut Rig, id: &str, tool: &str, wanted: impl Fn(&Value) -> bool) {
    for _ in 0..1200 {
        let payload = json!({"tool_name": tool, "tool_input": {"command": "make   test\necho"},
            "error": "Exit code 2\nboom\n\n"});
        rig.event(id, "PostToolUseFailure", payload).await;
        let tries = rig.ok("sessions.circles", json!({"id": id})).await;
        let last = tries["tries"].as_array().and_then(|t| t.last()).cloned();
        if last.is_some_and(|t| wanted(&t["changed_before"])) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the folder was never looked at");
}

async fn listener(rig: &Rig) -> Client {
    let mut client = Client::connect(&rig.cfg.socket_path).await;
    client.call(1, "events.subscribe", Value::Null).await;
    client
}

#[tokio::test(flavor = "multi_thread")]
async fn the_same_error_four_times_in_ten_minutes_is_said_once() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    let mut listener = listener(&rig).await;
    // A test that fails all the time, but not yet for ten minutes.
    for _ in 0..40 {
        fails(&mut rig, &id, "assertion failed: left == right").await;
    }
    later(&rig, 9);
    fails(&mut rig, &id, "assertion failed: left == right").await;
    assert!(rig.session(&id).await.get("circles").is_none());
    later(&rig, 2);
    fails(&mut rig, &id, "assertion failed: left == right").await;

    // The last try is counted beside the hook.
    let s = rig
        .wait_for(&id, "at 42 tries", |s| s["circles"]["tries"] == 42)
        .await;
    let circles = &s["circles"];
    assert_eq!(circles["kind"], "same_error", "{circles}");
    assert_eq!(circles["sample"], "assertion failed: left == right");
    assert_eq!(circles["command"], "make test");
    fails(&mut rig, &id, "assertion failed: left == right").await;
    // Said when it was first seen, maybe before the last try was counted.
    let said = notices(&mut listener, "agent_in_circles", 1).await;
    let of = |tries| format!("The same command failed {tries} times with the same error.");
    assert!(said == [of(41)] || said == [of(42)], "{said:?}");
    let tries = rig.ok("sessions.circles", json!({"id": id})).await["tries"].clone();
    assert_eq!(tries.as_array().unwrap().len(), 20);
    assert_eq!(tries[19]["command"], "make test");

    // The owner's next message ends it.
    rig.event(&id, "UserPromptSubmit", json!({})).await;
    moves_on(&mut rig, &id).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn numbers_and_paths_in_an_error_do_not_make_it_new() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    for run in [
        "after 1.25s at /tmp/run-81/x.rs:14, id 9f3a2c4be1, 0x7ffee4",
        "after 310ms at /var/folders/a/b/T/q:2, id 00aa11bb22, 0x10",
        "after 7s at /private/tmp/z/y:999, id deadbeef01, 0xab12",
        "after 12.5s at /tmp/other:1, id 1234567, 0x0",
    ] {
        let error = format!("error: timed out {run}");
        let error = error.replace("310ms", "310.0s").replace("7s", "7.0s");
        fails(&mut rig, &id, &error).await;
        later(&rig, 4);
    }
    // 1.25s, 310.0s, 7.0s and 12.5s are the same duration to the mark.
    assert_eq!(goes_in_circles(&mut rig, &id).await["tries"], 4);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_change_of_a_file_ends_it() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    let mut listener = listener(&rig).await;
    for _ in 0..4 {
        later(&rig, 4);
        fails(&mut rig, &id, "boom").await;
    }
    goes_in_circles(&mut rig, &id).await;
    let path = rig.session(&id).await["path"].as_str().unwrap().to_string();
    std::fs::write(std::path::Path::new(&path).join("fix.txt"), "x").unwrap();
    later(&rig, 2);
    calls(&mut rig, &id, "Edit").await;
    moves_on(&mut rig, &id).await;
    // The same again in the same turn: the bar comes back, without a second notice.
    for _ in 0..4 {
        later(&rig, 4);
        fails(&mut rig, &id, "boom").await;
    }
    goes_in_circles(&mut rig, &id).await;
    assert_eq!(notices(&mut listener, "agent_in_circles", 1).await.len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn quiet_stays_quiet_after_a_restart() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    let quiet = json!({"id": id, "quiet": true});
    let s = rig.ok("sessions.circles_quiet", quiet).await;
    assert_eq!(s["circles_quiet"], true, "{s}");
    rig.stop_core().await;
    rig.start_core().await;
    assert_eq!(rig.session(&id).await["circles_quiet"], true);
    for _ in 0..6 {
        later(&rig, 4);
        fails(&mut rig, &id, "boom").await;
    }
    assert!(rig.session(&id).await.get("circles").is_none());
    let watch = json!({"id": id, "quiet": false});
    let s = rig.ok("sessions.circles_quiet", watch).await;
    assert!(s.get("circles_quiet").is_none(), "{s}");
}

#[tokio::test(flavor = "multi_thread")]
async fn no_change_needs_thirty_minutes_and_thirty_calls() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    for _ in 0..30 {
        calls(&mut rig, &id, "Read").await;
    }
    assert!(rig.session(&id).await.get("circles").is_none());
    later(&rig, 31);
    calls(&mut rig, &id, "Read").await;
    let circles = goes_in_circles(&mut rig, &id).await;
    assert_eq!(circles["kind"], "no_change", "{circles}");
    assert_eq!(circles["calls"], 31);
    assert_eq!(circles["tries"], 0);
    rig.event(&id, "Stop", json!({})).await;
    moves_on(&mut rig, &id).await;

    // Thirty minutes with fewer calls are no sign.
    rig.event(&id, "UserPromptSubmit", json!({})).await;
    later(&rig, 31);
    for _ in 0..29 {
        calls(&mut rig, &id, "Read").await;
    }
    assert!(rig.session(&id).await.get("circles").is_none());
    calls(&mut rig, &id, "Read").await;
    assert_eq!(goes_in_circles(&mut rig, &id).await["calls"], 30);
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_ever_sent_or_stopped() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    let _yard = rig.yard(&id).await;
    let mut listener = listener(&rig).await;
    listener
        .call(2, "terminals.register", json!({"client_id": "app"}))
        .await;
    for _ in 0..5 {
        later(&rig, 4);
        let answer = fails(&mut rig, &id, "boom").await;
        assert_eq!(answer, json!({}));
    }
    goes_in_circles(&mut rig, &id).await;
    let s = rig.session(&id).await;
    assert_eq!(
        (&s["state"], &s["terminal"]),
        (&json!("running"), &json!("elsewhere"))
    );
    let wait = Duration::from_millis(300);
    while let Ok(Some(line)) = tokio::time::timeout(wait, listener.recv_forever()).await {
        assert_ne!(line["params"]["type"], "terminal_type", "{line}");
    }
}

/// Keeping the list of steps is neither work on the task nor a try at it.
#[tokio::test(flavor = "multi_thread")]
async fn the_calls_that_keep_the_step_list_do_not_count() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    for _ in 0..5 {
        later(&rig, 4);
        for tool in ["TaskUpdate", "TodoWrite"] {
            let payload = json!({"tool_name": tool, "tool_input": {}, "error": "no such task"});
            rig.event(&id, "PostToolUseFailure", payload).await;
        }
    }
    later(&rig, 31);
    for _ in 0..8 {
        for tool in [
            "TaskCreate",
            "TaskUpdate",
            "TaskList",
            "TaskGet",
            "TodoWrite",
        ] {
            calls(&mut rig, &id, tool).await;
        }
        calls(&mut rig, &id, "update_plan").await;
    }
    for _ in 0..29 {
        calls(&mut rig, &id, "Read").await;
    }
    assert!(rig.session(&id).await.get("circles").is_none());
    calls(&mut rig, &id, "Read").await;
    let circles = goes_in_circles(&mut rig, &id).await;
    assert_eq!(
        (&circles["kind"], &circles["calls"]),
        (&json!("no_change"), &json!(30))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn four_different_addresses_are_not_the_same_call() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    // Once the folder is known, a call that writes nothing is judged before its hook returns.
    fail_until(&mut rig, &id, "Read", |changed| !changed.is_null()).await;
    for page in ["a", "b", "c", "d"] {
        later(&rig, 4);
        let payload = json!({"tool_name": "WebFetch",
            "tool_input": {"url": format!("https://example.com/{page}")},
            "error": "Request failed with status code 404"});
        rig.event(&id, "PostToolUseFailure", payload).await;
    }
    assert!(rig.session(&id).await.get("circles").is_none());
    // The words that an agent says about a command are not a part of it.
    for said in ["Run it", "Try again", "Once more", "Last try"] {
        later(&rig, 4);
        let payload = json!({"tool_name": "Bash",
            "tool_input": {"command": "make", "description": said}, "error": "Exit code 2\nboom"});
        rig.event(&id, "PostToolUseFailure", payload).await;
    }
    let circles = goes_in_circles(&mut rig, &id).await;
    assert_eq!(
        (&circles["command"], &circles["tries"]),
        (&json!("make"), &json!(4))
    );
}

/// Tries before the folder last changed were at another state of the work.
#[tokio::test(flavor = "multi_thread")]
async fn tries_are_counted_since_the_folder_last_changed() {
    let mut rig = rig().await;
    let s = rig.scratch(json!({"agent": "claude"})).await;
    let (id, folder) = (id_of(&s), s["path"].as_str().unwrap().to_string());
    rig.event(&id, "UserPromptSubmit", json!({})).await;
    // The first look is taken before the file is there.
    fail_until(&mut rig, &id, "Bash", |changed| !changed.is_null()).await;
    std::fs::write(std::path::Path::new(&folder).join("new.rs"), "x").unwrap();
    later(&rig, 2);
    let edit = json!({"tool_name": "Edit", "tool_input": {}});
    rig.event(&id, "PostToolUse", edit).await;
    // This try is the first since the change.
    fail_until(&mut rig, &id, "Bash", |changed| *changed == json!(true)).await;
    assert!(rig.session(&id).await.get("circles").is_none());
    for _ in 0..3 {
        later(&rig, 4);
        fails(&mut rig, &id, "boom").await;
    }
    assert_eq!(goes_in_circles(&mut rig, &id).await["tries"], 4);
}
