//! `sessions.workers` and `sessions.worker`: the logs are read on the computer of the agent.

mod common;

use common::direct::{id_of, rig_with, RemoteHost, Rig};
use serde_json::{json, Value};
use std::path::Path;

/// Made-up logs in a Claude home, written now: an agent with one subagent at work.
fn write_logs(home: &Path, id: &str) {
    let now = chrono::Utc::now().to_rfc3339();
    // Where the fake CLI keeps its conversation.
    let project = home.join(".claude/projects/fake");
    let subagents = project.join(id).join("subagents");
    std::fs::create_dir_all(&subagents).unwrap();
    let asked = |text: &str| {
        let line = json!({"type": "user", "timestamp": now, "message": {"content": text}});
        format!("{line}\n")
    };
    std::fs::write(project.join(format!("{id}.jsonl")), asked("the job")).unwrap();
    std::fs::write(subagents.join("agent-a1.jsonl"), asked("a part of it")).unwrap();
    let meta = json!({"description": "Look around", "agentType": "Explore"});
    std::fs::write(subagents.join("agent-a1.meta.json"), meta.to_string()).unwrap();
}

async fn workers(rig: &mut Rig, id: &str) -> Vec<Value> {
    let found = rig.ok("sessions.workers", json!({"id": id})).await;
    assert_eq!(found["supported"], true, "{found}");
    found["workers"].as_array().unwrap().clone()
}

async fn task(rig: &mut Rig, id: &str) -> Value {
    let asked = json!({"id": id, "worker": "a1"});
    rig.ok("sessions.worker", asked).await["task"].clone()
}

#[tokio::test]
async fn the_workers_of_an_agent_on_this_computer() {
    let mut rig = rig_with(|_| {}).await;
    let s = rig.scratch(json!({"first_prompt": "x"})).await;
    let id = id_of(&s);
    let alone = workers(&mut rig, &id).await;
    assert_eq!(alone.len(), 1, "no log yet: {alone:?}");
    let yard = rig.yard(&id).await;
    rig.wait_terminal(&id, "elsewhere").await;
    write_logs(&rig.cfg.home, &id);

    let found = workers(&mut rig, &id).await;
    assert_eq!(found.len(), 2, "{found:?}");
    assert_eq!(found[0]["id"], "main");
    assert_eq!(found[0]["parent"], Value::Null);
    assert_eq!(found[0]["kind"], "main");
    assert_eq!(found[0]["title"], "t");
    assert_eq!(found[1]["parent"], "main");
    assert_eq!(found[1]["role"], "Explore");
    assert_eq!(found[1]["state"], "running", "{found:?}");
    assert_eq!(task(&mut rig, &id).await, "a part of it");

    rig.event(&id, "Stop", json!({})).await;
    let found = workers(&mut rig, &id).await;
    assert_eq!(found[0]["state"], "waiting", "{found:?}");

    yard.close_terminal();
    rig.wait_terminal(&id, "none").await;
    let found = workers(&mut rig, &id).await;
    assert_eq!(found[1]["state"], "stopped", "{found:?}");
}

#[tokio::test]
async fn the_workers_of_an_agent_on_another_computer_are_read_there() {
    let mut host = None;
    let mut rig = rig_with(|c| {
        let root = c.home.parent().unwrap().to_path_buf();
        c.ssh_binary = RemoteHost::ssh(&root);
        host = Some(RemoteHost::start(&root, "/usr/bin/false"));
    })
    .await;
    rig.add_host("box").await;
    let host = host.unwrap();
    let s = rig
        .scratch(json!({"host": "box", "first_prompt": "x"}))
        .await;
    let id = id_of(&s);
    write_logs(&host.home, &id);
    let found = workers(&mut rig, &id).await;
    assert_eq!(found.len(), 2, "{found:?}");
    assert_eq!(found[1]["title"], "Look around");
    assert_eq!(task(&mut rig, &id).await, "a part of it");
    let (code, _) = rig.err("sessions.workers", json!({"id": "nobody"})).await;
    assert_eq!(code, switchyard_proto::error_code::NOT_FOUND);
}

/// The workers are those of the working engine: a paused engine of another agent adds none.
#[tokio::test]
async fn workers_of_the_working_engine_only() {
    let mut rig = rig_with(|_| {}).await;
    let id = id_of(&rig.scratch(json!({"first_prompt": "x"})).await);
    write_logs(&rig.cfg.home, &id);
    let before = workers(&mut rig, &id).await;
    assert_eq!(before.len(), 2, "{before:?}");

    let store = rig.store();
    let mut session = store
        .list_sessions()
        .unwrap()
        .into_iter()
        .find(|s| s.id == id)
        .unwrap();
    let paused = json!({"agent": "codex", "conversation_id": "paused-codex"});
    session
        .engines
        .push(serde_json::from_value(paused).unwrap());
    store.upsert_session(&session).unwrap();
    assert_eq!(workers(&mut rig, &id).await, before);
}
