//! The reader for big logs (docs/api.md, "Logs"): opened on this computer or a host, and given to
//! an agent as a file.

mod common;

use common::direct::*;
use common::Client;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::Duration;
use switchyard_proto::error_code;

fn write(dir: &Path, name: &str, content: &str) -> String {
    std::fs::create_dir_all(dir).unwrap();
    let path = dir.join(name);
    std::fs::write(&path, content).unwrap();
    path.to_string_lossy().into_owned()
}

fn lines(count: usize, pad: usize) -> String {
    (1..=count)
        .map(|n| format!("2026-12-23 10:00:00 INFO line {n} {}\n", "x".repeat(pad)))
        .collect()
}

async fn until_ready(rig: &mut Rig, id: &str, filter_id: Option<&str>) -> Value {
    for _ in 0..1200 {
        let now = rig
            .ok("logs.get", json!({"id": id, "filter_id": filter_id}))
            .await;
        let done = match filter_id {
            Some(_) => now["filter"]["state"] != "searching",
            None => now["file"]["state"] != "reading",
        };
        if done {
            return now;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the log was never read");
}

async fn open(rig: &mut Rig, path: &str, host: Option<&str>) -> String {
    let file = rig
        .ok("logs.open", json!({"path": path, "host": host}))
        .await;
    let id = file["id"].as_str().unwrap().to_string();
    until_ready(rig, &id, None).await;
    id
}

fn folder(session: &Value) -> PathBuf {
    PathBuf::from(session["path"].as_str().unwrap())
}

#[tokio::test]
async fn given_lines_become_an_attachment_and_a_paste_without_return() {
    let mut rig = rig().await;
    let ping = rig.ok("system.ping", Value::Null).await;
    assert!(ping["capabilities"]
        .as_array()
        .unwrap()
        .contains(&json!("logs")));
    let path = write(&rig.root.join("picked"), "api.log", &lines(20, 0));
    let s = rig.scratch(json!({"first_prompt": "x"})).await;
    let id = open(&mut rig, &path, None).await;
    let given = rig
        .ok(
            "logs.give",
            json!({"id": id, "session_id": id_of(&s), "from_line": 3, "to_line": 5}),
        )
        .await;
    let file = folder(&s).join(".switchyard/attachments/api-lines-3-5.log");
    assert_eq!(given["file"]["path"], file.to_str().unwrap(), "{given}");
    assert_eq!(given["file"]["kind"], "text");
    let written = std::fs::read_to_string(&file).unwrap();
    assert_eq!(written.lines().count(), 3);
    assert!(written.starts_with("2026-12-23 10:00:00 INFO line 3 "));
    assert_eq!(given["file"]["bytes"], written.len());
    assert!(given.get("cut").is_none(), "{given}");
    let steps = given["type"].as_array().unwrap();
    assert_eq!(steps.len(), 1);
    let paste = steps[0]["paste"].as_str().unwrap();
    assert_eq!(paste, format!("'{}'", file.display()));

    // What a filter matches, and again under a name of its own.
    let filter = rig
        .ok("logs.filter", json!({"id": id, "pattern": "line 1"}))
        .await;
    let filter_id = filter["filter_id"].as_str().unwrap();
    until_ready(&mut rig, &id, Some(filter_id)).await;
    let ask = json!({"id": id, "session_id": id_of(&s), "filter_id": filter_id});
    let first = rig.ok("logs.give", ask.clone()).await;
    let second = rig.ok("logs.give", ask).await;
    assert_eq!(first["file"]["name"], "api-filtered.log");
    assert_eq!(second["file"]["name"], "api-filtered-2.log");
    let written = std::fs::read_to_string(first["file"]["path"].as_str().unwrap()).unwrap();
    assert_eq!(written.lines().count(), 11);
}

#[tokio::test]
async fn giving_over_25_mb_is_cut_and_says_so() {
    let mut rig = rig().await;
    let path = write(&rig.root.join("picked"), "big.log", &lines(30_000, 1000));
    let s = rig.scratch(json!({"first_prompt": "x"})).await;
    let id = open(&mut rig, &path, None).await;
    let given = rig
        .ok("logs.give", json!({"id": id, "session_id": id_of(&s)}))
        .await;
    assert_eq!(given["cut"], true, "{given}");
    let bytes = given["file"]["bytes"].as_u64().unwrap();
    assert!(
        bytes <= 25 * 1024 * 1024 && bytes > 24 * 1024 * 1024,
        "{bytes}"
    );
    let written = std::fs::read(given["file"]["path"].as_str().unwrap()).unwrap();
    assert_eq!(written.len() as u64, bytes);
    assert_eq!(written.last(), Some(&b'\n'), "whole lines");
}

#[tokio::test]
async fn a_fifth_log_closes_the_oldest() {
    let mut rig = rig().await;
    let path = write(&rig.root.join("picked"), "a.log", "one\n");
    let mut ids = Vec::new();
    for _ in 0..4 {
        ids.push(open(&mut rig, &path, None).await);
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(
        ids.windows(2).all(|w| w[0] != w[1]),
        "an id of its own each"
    );
    let ask = |id: &str| json!({"id": id, "from_line": 1, "count": 1});
    rig.ok("logs.lines", ask(&ids[0])).await;
    ids.push(open(&mut rig, &path, None).await);
    let (code, _) = rig.err("logs.get", json!({"id": ids[1]})).await;
    assert_eq!(code, error_code::NOT_FOUND);
    for id in [&ids[0], &ids[2], &ids[3], &ids[4]] {
        rig.ok("logs.lines", ask(id)).await;
    }
    rig.ok("logs.close", json!({"id": ids[4]})).await;
    let (code, _) = rig.err("logs.lines", ask(&ids[4])).await;
    assert_eq!(code, error_code::NOT_FOUND);
    rig.ok("logs.lines", ask(&ids[3])).await;
}

#[tokio::test]
async fn the_events_carry_the_file_and_the_filter() {
    let mut rig = rig().await;
    let path = write(&rig.root.join("picked"), "a.log", &lines(5, 0));
    let mut listener = Client::connect(&rig.cfg.socket_path).await;
    listener.call(1, "events.subscribe", json!({})).await;
    let file = rig.ok("logs.open", json!({"path": path})).await;
    let id = file["id"].as_str().unwrap().to_string();
    loop {
        let line = listener.recv().await.unwrap();
        let data = &line["params"]["data"];
        if line["params"]["type"] == "log_changed" && data["file"]["state"] == "ready" {
            assert_eq!(data["file"]["id"], id.as_str());
            assert_eq!(data["file"]["lines"], 5);
            break;
        }
    }
    let filter = rig
        .ok("logs.filter", json!({"id": id, "pattern": "line [12] "}))
        .await;
    loop {
        let line = listener.recv().await.unwrap();
        let data = &line["params"]["data"];
        if line["params"]["type"] == "log_filter_changed" && data["filter"]["state"] == "ready" {
            assert_eq!(data["id"], id.as_str());
            assert_eq!(data["filter"]["filter_id"], filter["filter_id"]);
            assert_eq!(data["filter"]["matches"], 2);
            break;
        }
    }
}

#[tokio::test]
async fn what_cannot_be_read_is_said() {
    let mut rig = rig().await;
    let dir = rig.root.join("picked");
    let binary = write(&dir, "a.bin", "a\0b");
    for (params, expected) in [
        (json!({"path": "/no/such.log"}), error_code::NOT_FOUND),
        (json!({"path": binary}), error_code::INVALID_PARAMS),
        (json!({"path": dir}), error_code::INVALID_PARAMS),
        (
            json!({"path": "/a.log", "host": "nowhere"}),
            error_code::NOT_FOUND,
        ),
    ] {
        let (code, message) = rig.err("logs.open", params.clone()).await;
        assert_eq!(code, expected, "{params}: {message}");
    }
    let path = write(&dir, "a.log", "one\n");
    let id = open(&mut rig, &path, None).await;
    let (code, message) = rig
        .err("logs.filter", json!({"id": id, "pattern": "("}))
        .await;
    assert_eq!(code, error_code::INVALID_PARAMS, "{message}");
}

/// A Core with a host `box` that is this computer's real Runner.
async fn remote_rig() -> (Rig, RemoteHost) {
    let mut host = None;
    let mut rig = rig_with(|c| {
        let root = c.home.parent().unwrap().to_path_buf();
        c.ssh_binary = RemoteHost::ssh(&root);
        host = Some(RemoteHost::start(&root, "/usr/bin/false"));
    })
    .await;
    rig.add_host("box").await;
    (rig, host.unwrap())
}

#[tokio::test]
async fn an_answer_from_a_host_stays_under_the_line_limit() {
    let (mut rig, host) = remote_rig().await;
    // As JSON each of these bytes is several.
    let line = format!("{}\n", "\u{1}".repeat(3000));
    let path = write(&host.home, "api.log", &line.repeat(600));
    let id = open(&mut rig, &path, Some("box")).await;
    let answer = rig
        .ok(
            "logs.lines",
            json!({"id": id, "from_line": 1, "count": 500}),
        )
        .await;
    let size = serde_json::to_vec(&answer).unwrap().len();
    assert!(size <= 512 * 1024, "{size}");
    assert!(!answer["lines"].as_array().unwrap().is_empty());
    let now = rig.ok("logs.get", json!({"id": id})).await;
    assert_eq!(now["file"]["host"], "box");
    assert_eq!(now["file"]["lines"], 600);
}

#[tokio::test]
async fn lines_of_a_host_reach_an_agent_there_and_one_here() {
    let (mut rig, mut host) = remote_rig().await;
    let path = write(&host.home, "api.log", &lines(3000, 500));
    let id = open(&mut rig, &path, Some("box")).await;
    let filter = rig
        .ok("logs.filter", json!({"id": id, "words": "INFO"}))
        .await;
    let filter_id = filter["filter_id"].as_str().unwrap().to_string();
    until_ready(&mut rig, &id, Some(&filter_id)).await;
    for place in [json!({"host": "box"}), json!({})] {
        let mut extra = json!({"first_prompt": "x"});
        extra
            .as_object_mut()
            .unwrap()
            .extend(place.as_object().unwrap().clone());
        let s = rig.scratch(extra).await;
        let given = rig
            .ok(
                "logs.give",
                json!({"id": id, "session_id": id_of(&s), "filter_id": filter_id}),
            )
            .await;
        let written = std::fs::read(given["file"]["path"].as_str().unwrap()).unwrap();
        assert_eq!(written, std::fs::read(&path).unwrap(), "{place}");
    }

    // A Runner that was started again has forgotten the log: it is opened again.
    host.stop_runner().await;
    host.start_runner();
    rig.wait_host("box", "connected").await;
    let answer = rig
        .ok("logs.lines", json!({"id": id, "from_line": 1, "count": 1}))
        .await;
    assert_eq!(answer["lines"][0]["n"], 1, "{answer}");
}

#[tokio::test]
async fn a_silent_host_is_given_up_on_and_closing_waits_for_nobody() {
    let mut host = None;
    let mut rig = rig_with(|c| {
        let root = c.home.parent().unwrap().to_path_buf();
        c.ssh_binary = RemoteHost::ssh(&root);
        host = Some(RemoteHost::start(&root, "/usr/bin/false"));
    })
    .await;
    rig.add_host("box").await;
    let host = host.unwrap();
    let path = write(&host.home, "a.log", "one\ntwo\n");
    let id = open(&mut rig, &path, Some("box")).await;
    host.silent(true);
    let ask = json!({"id": id, "from_line": 1, "count": 1});
    let began = std::time::Instant::now();
    let (code, message) = rig.err("logs.lines", ask).await;
    assert_eq!(code, error_code::CONNECTOR_UNREACHABLE, "{message}");
    assert!(
        began.elapsed() < Duration::from_secs(20),
        "{:?}",
        began.elapsed()
    );
    let began = std::time::Instant::now();
    rig.ok("logs.close", json!({"id": id})).await;
    assert!(
        began.elapsed() < Duration::from_secs(2),
        "{:?}",
        began.elapsed()
    );
    host.silent(false);
}

#[tokio::test]
async fn an_old_generation_is_refused_and_nothing_is_given() {
    let mut host = None;
    let mut rig = rig_with(|c| {
        let root = c.home.parent().unwrap().to_path_buf();
        c.ssh_binary = RemoteHost::ssh(&root);
        host = Some(RemoteHost::start(&root, "/usr/bin/false"));
    })
    .await;
    rig.add_host("box").await;
    let mut host = host.unwrap();
    let dir = rig.root.join("picked");
    let path = write(&dir, "a.log", "one\n");
    let s = rig.scratch(json!({"first_prompt": "x"})).await;
    let id = open(&mut rig, &path, None).await;
    let file = rig.ok("logs.get", json!({"id": id})).await["file"].clone();
    assert_eq!(file["generation"], 1);
    write(&dir, "a.log", "two\nthree\n");
    let old = json!({"id": id, "session_id": id_of(&s), "generation": 1});
    let (code, message) = rig.err("logs.give", old).await;
    assert_eq!(code, error_code::LOG_REPLACED, "{message}");
    let given = folder(&s).join(".switchyard/attachments");
    let count = std::fs::read_dir(given).map_or(0, |d| d.count());
    assert_eq!(count, 0, "nothing is given");
    let old = json!({"id": id, "from_line": 1, "count": 1, "generation": 1});
    let (code, message) = rig.err("logs.lines", old).await;
    assert_eq!(code, error_code::LOG_REPLACED, "{message}");

    // A Runner that was started again reads the file anew: the number only goes up.
    let there = write(&host.home, "b.log", "one\n");
    let id = open(&mut rig, &there, Some("box")).await;
    host.stop_runner().await;
    // The link to the stopped Runner lives on for a while, and would still answer.
    rig.wait_host_down("box").await;
    host.start_runner();
    rig.wait_host("box", "connected").await;
    let ask = json!({"id": id, "from_line": 1, "count": 1});
    let lines = rig.ok("logs.lines", ask).await;
    assert_eq!(lines["generation"], 2, "{lines}");
    // A small file is read before the first call is answered.
    assert_eq!(lines["lines"][0]["text"], "one", "{lines}");
}

#[tokio::test]
async fn the_first_call_after_a_runner_restart_does_not_wait_for_the_reading() {
    let mut host = None;
    let mut rig = rig_with(|c| {
        let root = c.home.parent().unwrap().to_path_buf();
        c.ssh_binary = RemoteHost::ssh(&root);
        host = Some(RemoteHost::start(&root, "/usr/bin/false"));
    })
    .await;
    rig.add_host("box").await;
    let mut host = host.unwrap();
    // Large enough that a debug build reads it for many seconds.
    let path = write(&host.home, "big.log", &lines(1_500_000, 0));
    let id = open(&mut rig, &path, Some("box")).await;
    host.stop_runner().await;
    rig.wait_host_down("box").await;
    host.start_runner();
    rig.wait_host("box", "connected").await;
    let began = std::time::Instant::now();
    let now = rig.ok("logs.get", json!({"id": id})).await;
    assert!(
        began.elapsed() < Duration::from_secs(8),
        "{:?}",
        began.elapsed()
    );
    assert_eq!(now["file"]["generation"], 2, "{now}");
    assert_eq!(now["file"]["state"], "reading", "{now}");
    // Opened again once: the reading goes on to its end.
    let now = until_ready(&mut rig, &id, None).await;
    assert_eq!(now["file"]["generation"], 2, "{now}");
    assert_eq!(now["file"]["lines"], 1_500_000, "{now}");
}
