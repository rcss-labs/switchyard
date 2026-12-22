//! `machine.status` through a running Core: a real session shows up with its processes, and the
//! answer has the shape of the contract.

mod common;
use common::direct::rig_with;
use common::docker_fake::{Answer, FakeDocker};
use serde_json::{json, Value};
use std::time::{Duration, Instant};

#[tokio::test]
async fn a_running_session_appears_with_its_processes_and_folder_size() {
    let mut rig = rig_with(|c| c.machine_interval = Some(Duration::from_millis(300))).await;
    let r = rig
        .client
        .call(1, "machine.status", json!({"period": "hour"}))
        .await;
    let first = &r["result"];
    assert_eq!(
        first["history"],
        json!([]),
        "empty until the first sample: {r}"
    );
    assert!(first["cores"].as_u64().unwrap() > 0);
    assert!(first["memory_total_bytes"].as_u64().unwrap() > 0);

    let id = common::direct::id_of(&rig.scratch(json!({"name": "load"})).await);
    let _yard = rig.yard(&id).await;

    let mut last = Value::Null;
    for n in 0..100u64 {
        tokio::time::sleep(Duration::from_millis(200)).await;
        let r = rig
            .client
            .call(10 + n, "machine.status", json!({"period": "hour"}))
            .await;
        last = r["result"].clone();
        let with_session = last["history"]
            .as_array()
            .is_some_and(|h| h.iter().any(|p| p["sessions"].get(&id).is_some()));
        let folder = last["sessions"]
            .as_array()
            .and_then(|s| s.iter().find(|s| s["session_id"] == id.as_str()))
            .map(|s| s["folder_bytes"].clone());
        // empty until a window in which the processor time could be read
        let today = last["today"].is_object();
        if with_session && today && folder.as_ref().is_some_and(|f| f.is_u64()) {
            break;
        }
    }
    let session = last["sessions"]
        .as_array()
        .and_then(|s| s.iter().find(|s| s["session_id"] == id.as_str()))
        .unwrap_or_else(|| panic!("the session never showed up: {last}"));
    assert!(session["process_count"].as_u64().unwrap() >= 1);
    assert!(session["folder_bytes"].is_u64(), "{session}");
    assert!(!session["processes"].as_array().unwrap().is_empty());
    assert!(last["today"]["peak_memory_bytes"].as_u64().unwrap() > 0);
    assert_eq!(last["interval_seconds"], 1);

    // the day view is the same data as minute averages
    let day = rig
        .client
        .call(500, "machine.status", json!({"period": "day"}))
        .await;
    assert!(!day["result"]["history"].as_array().unwrap().is_empty());
    let bad = rig
        .client
        .call(501, "machine.status", json!({"period": "week"}))
        .await;
    assert!(bad["error"].is_object());
}

async fn status(rig: &mut common::direct::Rig, id: u64, period: &str) -> Value {
    rig.client
        .call(id, "machine.status", json!({"period": period}))
        .await["result"]
        .clone()
}

#[tokio::test]
async fn docker_is_read_only_while_the_owner_looks_and_history_has_one_entry_per_point() {
    let d = FakeDocker::start();
    common::one_container(&d);
    let docker = common::docker_config(&d, Duration::from_millis(1500), Duration::from_millis(500));
    let mut rig = rig_with(|c| {
        c.machine_interval = Some(Duration::from_millis(300));
        c.docker = docker;
    })
    .await;
    // nobody looks: Docker is not asked
    tokio::time::sleep(Duration::from_millis(900)).await;
    assert!(d.asked().is_empty(), "{:?}", d.asked());
    // the first answer does not wait for Docker
    let began = Instant::now();
    let first = status(&mut rig, 1, "hour").await;
    assert!(began.elapsed() < Duration::from_millis(500));
    assert!(first["cores"].as_u64().unwrap() > 0);
    let mut last = Value::Null;
    for n in 0..60u64 {
        tokio::time::sleep(Duration::from_millis(200)).await;
        last = status(&mut rig, 10 + n, "hour").await;
        if last["docker"]["containers"][0]["load"]["cpu_percent"].is_number() {
            break;
        }
    }
    let docker = &last["docker"];
    assert_eq!(docker["state"], "running", "{last}");
    assert_eq!(docker["name"], "Docker Engine - Community");
    assert_eq!(docker["containers"][0]["name"], "web");
    assert_eq!(docker["containers"][0]["memory_limit_bytes"], Value::Null);
    for (n, period) in ["hour", "day"].iter().enumerate() {
        let s = status(&mut rig, 100 + n as u64, period).await;
        let points = s["history"].as_array().unwrap().len();
        assert!(points > 0, "{s}");
        assert_eq!(
            s["docker"]["containers"][0]["cpu_history"]
                .as_array()
                .unwrap()
                .len(),
            points,
            "{period}"
        );
    }
    let everything = last.to_string();
    assert!(!everything.contains("SUPERSECRET") && !everything.contains("SECRETCMD"));

    // after the last look only a light read goes on, at the slow rhythm, while a container runs
    tokio::time::sleep(Duration::from_millis(2300)).await;
    let before = d.asked().len();
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let slow = d.asked().len() - before;
    assert!(
        (2..=12).contains(&slow),
        "{slow} reads in 1.5 s: {:?}",
        d.asked()
    );
    assert!(d.asked().iter().all(|l| l.starts_with("GET ")));

    // with nothing running, a look is followed by no reads at all
    d.route("/containers/json", Answer::json("[]"));
    let _ = status(&mut rig, 200, "hour").await;
    tokio::time::sleep(Duration::from_millis(2600)).await;
    let before = d.asked().len();
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(d.asked().len(), before, "Docker is left alone");
}
