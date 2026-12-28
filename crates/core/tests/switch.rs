//! Switching at a limit: the owner's order of engines for an agent, and who may change it. Real
//! Core behind its socket.

mod common;
use common::direct::{id_of, rig};
use serde_json::{json, Value};
use switchyard_core::api::{Api, Scope};
use switchyard_core::call::Call;
use switchyard_core::peer;
use switchyard_proto::{error_code, RpcError};

const REFUSAL: &str = "Only the owner chooses which engine an agent goes on with.";

/// A call from a process of an agent. Core cannot name the caller here, so it is refused as one.
async fn from_an_agent(api: &impl Api, method: &str, params: Value) -> Result<Value, RpcError> {
    let call = Call::parse(method, &params).unwrap();
    peer::serve(None, api.call(&Scope::Local, call)).await
}

#[tokio::test(flavor = "multi_thread")]
async fn the_owners_order_keeps_the_first_entry_and_names_every_engine() {
    let mut rig = rig().await;
    let id = id_of(&rig.scratch(json!({})).await);
    let sent = json!({"on": true, "order": [
        {"agent": "codex", "use": true},
        {"agent": "codex", "use": false},
        {"agent": "claude", "use": false}
    ]});
    let kept = json!({"on": true, "order": [
        {"agent": "codex", "use": true},
        {"agent": "claude", "use": false},
        {"agent": "opencode", "use": false}
    ]});
    let session = rig
        .ok("sessions.on_limit", json!({"id": id, "on_limit": sent}))
        .await;
    assert_eq!(session["on_limit"], kept, "{session}");

    rig.stop_core().await;
    rig.start_core().await;
    assert_eq!(rig.session(&id).await["on_limit"], kept);
}

#[tokio::test(flavor = "multi_thread")]
async fn without_its_own_order_an_agent_is_back_on_settings() {
    let mut rig = rig().await;
    let id = id_of(&rig.scratch(json!({})).await);
    let own = json!({"on": true, "order": [{"agent": "opencode", "use": true}]});
    rig.ok("sessions.on_limit", json!({"id": id, "on_limit": own}))
        .await;

    let back = rig.ok("sessions.on_limit", json!({"id": id})).await;
    assert!(back.get("on_limit").is_none(), "{back}");
    assert!(rig.session(&id).await.get("on_limit").is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_owner_sets_the_engine_of_an_agent() {
    let mut rig = rig().await;
    let id = id_of(&rig.scratch(json!({})).await);
    let engine = rig.core.as_ref().unwrap().engine.clone();

    let change = json!({"id": id, "on_limit": {"on": true, "order": []}});
    let refused = from_an_agent(&*engine, "sessions.on_limit", change)
        .await
        .unwrap_err();
    assert_eq!(refused.code, error_code::CALLER_REFUSED, "{refused:?}");
    assert_eq!(refused.message, REFUSAL);
    assert!(rig.session(&id).await.get("on_limit").is_none());

    let settings = rig.ok("settings.get", Value::Null).await;
    let mut changed = settings.clone();
    changed["on_limit"] = json!({"on": true, "order": []});
    let refused = from_an_agent(&*engine, "settings.save", json!({"settings": changed}))
        .await
        .unwrap_err();
    assert_eq!(refused.code, error_code::CALLER_REFUSED, "{refused:?}");
    assert_eq!(refused.message, REFUSAL);
    assert_eq!(
        rig.ok("settings.get", Value::Null).await["on_limit"],
        settings["on_limit"]
    );

    from_an_agent(
        &*engine,
        "settings.save",
        json!({"settings": settings.clone()}),
    )
    .await
    .expect("a save that sends the stored order is not refused");
    let mut left_out = settings.clone();
    left_out.as_object_mut().unwrap().remove("on_limit");
    from_an_agent(&*engine, "settings.save", json!({"settings": left_out}))
        .await
        .expect("a save that leaves the order out is not refused");

    let mut by_owner = settings.clone();
    by_owner["on_limit"] = json!({"on": true, "order": []});
    rig.ok("settings.save", json!({"settings": by_owner})).await;
    assert_eq!(
        rig.ok("settings.get", Value::Null).await["on_limit"]["on"],
        true
    );
}
