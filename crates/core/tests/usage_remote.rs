//! Token usage of agents on another computer: the real Core and the real Runner, with a fake ssh.
//! The Runner reads the logs there and sends totals; Core replaces what it has.

mod common;

use common::direct::{id_of, rig_with, RemoteHost, Rig};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use switchyard_intake::usage::{DayZone, OffsetZone};
use switchyard_proto::{AgentKind, EngineTab};
use switchyard_store::Store;

async fn remote() -> (Rig, RemoteHost) {
    let mut host = None;
    let mut rig = rig_with(|c| {
        let root = c.home.parent().unwrap().to_path_buf();
        c.ssh_binary = RemoteHost::ssh(&root);
        c.usage_interval = Duration::from_millis(200);
        host = Some(RemoteHost::start(&root, "/usr/bin/false"));
    })
    .await;
    rig.add_host("box").await;
    (rig, host.unwrap())
}

fn log_of(host: &RemoteHost, id: &str) -> PathBuf {
    let conversations = host.home.join(".claude/projects/p");
    std::fs::create_dir_all(&conversations).unwrap();
    conversations.join(format!("{id}.jsonl"))
}

fn answers(tokens: &[u64]) -> String {
    let line = |(n, tokens): (usize, &u64)| {
        let said = json!({"type": "assistant", "timestamp": chrono::Utc::now().to_rfc3339(),
            "requestId": format!("r{n}"), "message": {"id": format!("m{n}"),
            "model": "claude-opus-5-5", "content": [{"type": "text", "text": "a private word"}],
            "usage": {"input_tokens": tokens, "output_tokens": 0}}});
        format!("{said}\n")
    };
    tokens.iter().enumerate().map(line).collect()
}

async fn counted(rig: &mut Rig, id: &str, tokens: u64) {
    rig.wait_for(id, "its usage", |s| s["usage"]["input_tokens"] == tokens)
        .await;
}

async fn agent(rig: &mut Rig) -> String {
    let ask = json!({"host": "box", "first_prompt": "x"});
    id_of(&rig.scratch(ask).await)
}

fn entries(history: &Value) -> Vec<(String, u64)> {
    let entry = |e: &Value| {
        let tokens = e["usage"]["input_tokens"].as_u64().unwrap();
        (e["day"].as_str().unwrap().to_string(), tokens)
    };
    history["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(entry)
        .collect()
}

async fn finish(rig: &mut Rig, id: &str) {
    let steps = json!({"open_draft_pr": false, "comment_back": false,
        "export_to_obsidian": false, "remove_worktree": false});
    rig.ok("sessions.finish", json!({"id": id, "steps": steps}))
        .await;
}

#[tokio::test]
async fn usage_on_a_host_is_counted_once_in_the_days_of_this_computer() {
    let (mut rig, host) = remote().await;
    // a zone the other computer knows nothing about, in which it is another day than in UTC
    let hours = if chrono::Timelike::hour(&chrono::Utc::now()) >= 12 {
        13
    } else {
        -13
    };
    let zone = OffsetZone::fixed(hours * 3600);
    let today = zone.day_of(chrono::Utc::now()).to_string();
    let core = rig.core.as_ref().unwrap();
    core.engine.set_usage_zone(Arc::new(zone));
    let id = agent(&mut rig).await;
    let log = log_of(&host, &id);
    std::fs::write(&log, answers(&[100])).unwrap();
    counted(&mut rig, &id, 100).await;
    std::fs::write(&log, answers(&[100, 20])).unwrap();
    counted(&mut rig, &id, 120).await;

    let history = rig.ok("usage.history", json!({"days": 3})).await;
    assert_eq!(history["to"], *today, "{history}");
    assert_eq!(entries(&history), [(today, 120)], "{history}");
}

#[tokio::test]
async fn every_engine_of_a_switched_agent_on_a_host_is_read() {
    let (mut rig, host) = remote().await;
    let id = agent(&mut rig).await;
    let store = Store::open(rig.cfg.data_dir.join("switchyard.db")).unwrap();
    let mut switched = store.get_session(&id).unwrap().unwrap();
    switched.agent = AgentKind::Codex;
    switched.conversation_id = Some("c1".into());
    switched.engines = vec![EngineTab {
        agent: AgentKind::Claude,
        conversation_id: None,
        earlier_conversations: Vec::new(),
        agent_started: true,
        paused_at: None,
        limit_resets_at: None,
        by_itself: false,
        told_until: None,
    }];
    store.upsert_session(&switched).unwrap();

    std::fs::write(log_of(&host, &id), answers(&[100])).unwrap();
    let dir = host.home.join(".codex/sessions/2026/12/22");
    std::fs::create_dir_all(&dir).unwrap();
    let count = json!({"type": "event_msg", "timestamp": chrono::Utc::now().to_rfc3339(),
        "payload": {"type": "token_count", "info": {
            "total_token_usage": {"input_tokens": 7, "cached_input_tokens": 0, "output_tokens": 1},
            "last_token_usage": {"input_tokens": 7}}}});
    std::fs::write(dir.join("rollout-a-c1.jsonl"), format!("{count}\n")).unwrap();
    counted(&mut rig, &id, 107).await;
}

#[tokio::test]
async fn what_an_agent_used_while_its_host_was_away_is_counted_afterwards() {
    let (mut rig, mut host) = remote().await;
    let id = agent(&mut rig).await;
    let log = log_of(&host, &id);
    std::fs::write(&log, answers(&[100])).unwrap();
    counted(&mut rig, &id, 100).await;

    host.stop_runner().await;
    rig.wait_host("box", "disconnected").await;
    std::fs::write(&log, answers(&[100, 20])).unwrap();
    host.start_runner();
    rig.wait_host("box", "connected").await;
    counted(&mut rig, &id, 120).await;

    // a Core that has forgotten what it read
    rig.stop_core().await;
    std::fs::write(&log, answers(&[100, 20, 3])).unwrap();
    rig.start_core().await;
    counted(&mut rig, &id, 123).await;
}

#[tokio::test]
async fn an_ended_agents_usage_is_read_and_again_before_it_is_removed() {
    let (mut rig, host) = remote().await;
    let id = agent(&mut rig).await;
    let log = log_of(&host, &id);
    finish(&mut rig, &id).await;
    std::fs::write(&log, answers(&[100])).unwrap();
    // whether the regular question still found it or not, removing asks once more
    tokio::time::sleep(Duration::from_millis(600)).await;
    std::fs::write(&log, answers(&[100, 20])).unwrap();
    let removed = rig.ok("sessions.remove", json!({"ids": [id]})).await;
    assert_eq!(removed["removed"][0], *id, "{removed}");
    let history = rig.ok("usage.history", json!({"days": 3})).await;
    let total: u64 = entries(&history).iter().map(|(_, tokens)| tokens).sum();
    assert_eq!(total, 120, "{history}");
}
