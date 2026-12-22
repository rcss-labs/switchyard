//! Not part of the suite: Core reads this computer's real Docker, and the figures of one
//! container named in the environment are printed, to be compared with `docker stats`.
//!
//! SWITCHYARD_REAL_NAME=<container> SWITCHYARD_REAL_DIR=<its compose folder> \
//!   cargo test -p switchyard-core --test docker_real -- --ignored --nocapture

mod common;
use common::direct::*;
use serde_json::{json, Value};
use std::time::Duration;

#[tokio::test]
#[ignore = "reads the real Docker of this computer"]
async fn the_real_docker_is_read_and_one_container_is_tied_to_an_agent() {
    let name = std::env::var("SWITCHYARD_REAL_NAME").expect("SWITCHYARD_REAL_NAME");
    let dir = std::env::var("SWITCHYARD_REAL_DIR").expect("SWITCHYARD_REAL_DIR");
    let mut rig = rig_with(|c| {
        c.machine_interval = Some(Duration::from_secs(2));
        c.docker = switchyard_core::config::DockerConfig::standard();
    })
    .await;
    let session = rig
        .create(json!({"kind": "folder", "path": dir}), json!({}))
        .await;
    let id = id_of(&session);
    let started = std::time::Instant::now();
    let mut mine = Value::Null;
    let mut others = 0;
    let mut last = Value::Null;
    for n in 0..60u64 {
        let r = rig
            .client
            .call(10 + n, "machine.status", json!({"period": "hour"}))
            .await;
        last = r["result"].clone();
        let containers = last["docker"]["containers"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        others = containers
            .iter()
            .filter(|c| c["name"] != name.as_str())
            .count();
        mine = containers
            .into_iter()
            .find(|c| c["name"] == name.as_str())
            .unwrap_or(Value::Null);
        if n == 0 {
            println!(
                "first answer after {:?}: docker = {}",
                started.elapsed(),
                last["docker"]["state"]
            );
        }
        if mine["load"]["cpu_percent"].is_number() && last["docker"]["images_bytes"].is_number() {
            break;
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    println!(
        "state {} name {} version {}",
        last["docker"]["state"], last["docker"]["name"], last["docker"]["version"]
    );
    println!(
        "images_bytes {} volumes_bytes {}",
        last["docker"]["images_bytes"], last["docker"]["volumes_bytes"]
    );
    println!("other containers: {others}");
    println!("mine: {}", serde_json::to_string_pretty(&mine).unwrap());
    println!("cores {}", last["cores"]);
    assert_eq!(mine["session_id"], id.as_str(), "{mine}");
    assert_eq!(mine["relation"], "own_folder");
}
