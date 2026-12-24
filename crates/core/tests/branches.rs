//! The branches of all agents. Real git repositories in temporary folders.

mod common;

use common::direct::{id_of, rig, Rig};
use common::Client;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(out.status.success(), "{args:?}: {out:?}");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn commit(dir: &Path, name: &str) {
    std::fs::write(dir.join(name), name).unwrap();
    git(dir, &["add", "."]);
    git(dir, &["commit", "-q", "-m", name]);
}

/// `home/shop`, a clone of `home/remote.git`, both with one commit on `main`.
fn repository(rig: &Rig) -> PathBuf {
    let home = rig.root.join("home");
    git(&home, &["init", "-q", "--bare", "-b", "main", "remote.git"]);
    git(&home, &["clone", "-q", "remote.git", "shop"]);
    let repo = home.join("shop");
    git(&repo, &["checkout", "-q", "-B", "main"]);
    commit(&repo, "one");
    git(&repo, &["push", "-q", "origin", "main"]);
    repo
}

async fn agent(rig: &mut Rig, workspace: Value) -> String {
    let s = rig.create(workspace, json!({"first_prompt": "x"})).await;
    id_of(&s)
}

fn rows(list: &Value) -> Vec<&Value> {
    list["repos"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|r| r["rows"].as_array().unwrap())
        .collect()
}

#[tokio::test]
async fn two_agents_on_one_branch_name_each_other() {
    let mut rig = rig().await;
    let repo = repository(&rig);
    let ping = rig.ok("system.ping", json!({})).await;
    assert!(ping["capabilities"]
        .as_array()
        .unwrap()
        .contains(&json!("branches")));
    let first = agent(&mut rig, json!({"kind": "folder", "path": repo})).await;
    let second = agent(&mut rig, json!({"kind": "folder", "path": repo})).await;
    let other = agent(
        &mut rig,
        json!({"kind": "worktree", "repo_path": repo, "branch": "feat", "base_branch": "main"}),
    )
    .await;
    commit(&repo, "two");
    let list = rig.ok("branches.list", json!({})).await;
    let rows = rows(&list);
    let of = |id: &str| *rows.iter().find(|r| r["session_id"] == id).unwrap();
    assert_eq!(of(&first)["same_branch_as"], json!([second]), "{list}");
    assert_eq!(of(&second)["same_branch_as"], json!([first]));
    assert_eq!(of(&first)["branch"], "main");
    assert_eq!(of(&first)["unpushed"], 1);
    assert_eq!(of(&other)["same_branch_as"], Value::Null);
    assert_eq!(of(&other)["has_remote"], false);
    assert_eq!(of(&other)["behind"], 0);
}

#[tokio::test]
async fn nothing_is_read_while_nobody_asks() {
    let mut rig = rig().await;
    let repo = repository(&rig);
    agent(&mut rig, json!({"kind": "folder", "path": repo})).await;
    let mut listener = Client::connect(&rig.cfg.socket_path).await;
    listener.send(1, "events.subscribe", json!({})).await;
    listener.recv().await;
    commit(&repo, "two");
    let changed = tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            let line = listener.recv_forever().await.unwrap();
            if line["params"]["type"] == "branches_changed" {
                return;
            }
        }
    })
    .await;
    assert!(changed.is_err(), "read without being asked");
}

#[tokio::test]
async fn fetch_runs_only_when_called() {
    let mut rig = rig().await;
    let repo = repository(&rig);
    let id = agent(&mut rig, json!({"kind": "folder", "path": repo})).await;
    // Somebody else pushes.
    let home = rig.root.join("home");
    git(&home, &["clone", "-q", "remote.git", "theirs"]);
    commit(&home.join("theirs"), "two");
    git(&home.join("theirs"), &["push", "-q", "origin", "HEAD:main"]);
    let list = rig.ok("branches.list", json!({})).await;
    assert_eq!(rows(&list)[0]["behind"], 0, "{list}");
    assert_eq!(list["repos"][0]["fetched_at"], Value::Null);
    let repo_name = list["repos"][0]["repo"].as_str().unwrap().to_string();

    let (code, _) = rig.err("branches.fetch", json!({"repo": "/nowhere"})).await;
    assert_eq!(code, -32001);
    let mut listener = Client::connect(&rig.cfg.socket_path).await;
    listener.send(1, "events.subscribe", json!({})).await;
    listener.recv().await;
    let started = rig.ok("branches.fetch", json!({"repo": repo_name})).await;
    assert_eq!(started["repos"][0]["fetching"], true, "{started}");
    loop {
        let line = listener.recv().await.unwrap();
        if line["params"]["type"] == "branches_changed" {
            break;
        }
    }
    let list = rig.ok("branches.list", json!({})).await;
    assert_eq!(rows(&list)[0]["behind"], 1, "{list}");
    assert_eq!(rows(&list)[0]["session_id"], id.as_str());
    assert!(list["repos"][0]["fetched_at"].is_string());
    assert_eq!(list["repos"][0]["fetching"], Value::Null);
}
