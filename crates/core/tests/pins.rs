//! Pinned agents and project colours (docs/api.md, "Pins and project colours"): stored by Core, so
//! every app of the owner shows the same. Real Core behind its socket.

mod common;
use common::direct::{id_of, rig, Rig};
use common::Client;
use serde_json::{json, Value};

async fn listener(rig: &Rig) -> Client {
    let mut listener = Client::connect(&rig.cfg.socket_path).await;
    listener.call(1, "events.subscribe", Value::Null).await;
    listener
}

/// The data of the next event of this type.
async fn next(listener: &mut Client, kind: &str) -> Value {
    loop {
        let line = listener.recv().await.expect("no event");
        if line["params"]["type"] == kind {
            return line["params"]["data"].clone();
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pin_is_kept_over_a_restart_and_goes_when_the_agent_is_finished() {
    let mut rig = rig().await;
    let id = id_of(&rig.scratch(json!({})).await);
    assert!(rig.session(&id).await.get("pinned").is_none());

    let mut events = listener(&rig).await;
    let pin = json!({"id": id, "pinned": true});
    assert_eq!(rig.ok("sessions.pin", pin.clone()).await["pinned"], true);
    loop {
        let session = next(&mut events, "session_changed").await;
        if session["id"] == id.as_str() && session["pinned"] == true {
            break;
        }
    }

    rig.stop_core().await;
    rig.start_core().await;
    assert_eq!(rig.session(&id).await["pinned"], true);
    let unpinned = rig
        .ok("sessions.pin", json!({"id": id, "pinned": false}))
        .await;
    assert!(unpinned.get("pinned").is_none(), "{unpinned}");

    rig.ok("sessions.pin", pin).await;
    rig.ok("sessions.finish", json!({"id": id, "steps": {}}))
        .await;
    let session = rig.session(&id).await;
    assert_eq!(session["state"], "done", "{session}");
    assert!(session.get("pinned").is_none(), "{session}");

    let unknown = json!({"id": "nobody", "pinned": true});
    assert_eq!(rig.err("sessions.pin", unknown).await.0, -32001);
}

#[tokio::test(flavor = "multi_thread")]
async fn project_colours_are_set_changed_removed_and_kept() {
    let mut rig = rig().await;
    assert_eq!(rig.ok("projects.list", Value::Null).await, json!([]));
    let mut events = listener(&rig).await;

    let set = json!({"path": "/srv/shop", "color": "blue"});
    let list = rig.ok("projects.set_color", set).await;
    assert_eq!(list, json!([{"path": "/srv/shop", "color": "blue"}]));
    assert_eq!(next(&mut events, "projects_changed").await, json!({}));

    // "" is Scratch.
    let set = json!({"path": "", "color": "grey"});
    rig.ok("projects.set_color", set).await;
    let set = json!({"path": "/srv/shop", "color": "pink"});
    rig.ok("projects.set_color", set).await;
    let both = json!([{"path": "", "color": "grey"}, {"path": "/srv/shop", "color": "pink"}]);

    for wrong in [json!("orange"), json!("Blue"), json!(3)] {
        let set = json!({"path": "/srv/shop", "color": wrong});
        assert_eq!(rig.err("projects.set_color", set).await.0, -32602);
    }

    rig.stop_core().await;
    // Pins and colours need no migration: the newest one is usage for each engine.
    assert_eq!(rig.store().schema_version().unwrap(), 4);
    rig.start_core().await;
    assert_eq!(rig.ok("projects.list", Value::Null).await, both);

    let remove = json!({"path": "", "color": null});
    let list = rig.ok("projects.set_color", remove).await;
    assert_eq!(list, json!([{"path": "/srv/shop", "color": "pink"}]));
    let remove = json!({"path": "/srv/shop"});
    assert_eq!(rig.ok("projects.set_color", remove).await, json!([]));
}
