//! `machine.status` through a running Core: a real session shows up with its processes, and the
//! answer has the shape of the contract.

mod common;
use common::direct::rig_with;
use serde_json::{json, Value};
use std::time::Duration;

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
