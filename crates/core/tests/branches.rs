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

/// The list as soon as it has been read.
async fn listed(rig: &mut Rig) -> Value {
    for _ in 0..400 {
        let list = rig.ok("branches.list", json!({})).await;
        if !rows(&list).is_empty() {
            return list;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("never read");
}

fn row<'a>(list: &'a Value, id: &str) -> &'a Value {
    rows(list)
        .into_iter()
        .find(|r| r["session_id"] == id)
        .unwrap_or_else(|| panic!("no row of {id}: {list}"))
}

async fn worktree(rig: &mut Rig, repo: &Path, branch: &str) -> (String, PathBuf) {
    let id = agent(
        rig,
        json!({"kind": "worktree", "repo_path": repo, "branch": branch, "base_branch": "main"}),
    )
    .await;
    let session = rig.ok("sessions.get", json!({"id": id})).await;
    (id, PathBuf::from(session["path"].as_str().unwrap()))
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
    let list = listed(&mut rig).await;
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
    let list = listed(&mut rig).await;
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

#[tokio::test]
async fn a_fetch_is_dated_for_an_agent_in_a_worktree() {
    let mut rig = rig().await;
    let repo = repository(&rig);
    let (id, _) = worktree(&mut rig, &repo, "feat").await;
    let list = listed(&mut rig).await;
    let repo_name = list["repos"][0]["repo"].as_str().unwrap().to_string();
    let mut listener = Client::connect(&rig.cfg.socket_path).await;
    listener.send(1, "events.subscribe", json!({})).await;
    listener.recv().await;
    rig.ok("branches.fetch", json!({"repo": repo_name})).await;
    loop {
        let line = listener.recv().await.unwrap();
        if line["params"]["type"] == "branches_changed" {
            let list = rig.ok("branches.list", json!({})).await;
            if list["repos"][0]["fetching"].is_null() {
                assert!(list["repos"][0]["fetched_at"].is_string(), "{list}");
                assert_eq!(row(&list, &id)["branch"], "feat");
                return;
            }
        }
    }
}

#[tokio::test]
async fn an_upstream_of_another_name_is_not_the_branch_on_the_remote() {
    let mut rig = rig().await;
    let repo = repository(&rig);
    let (id, path) = worktree(&mut rig, &repo, "feat").await;
    git(&path, &["branch", "-q", "--set-upstream-to=origin/main"]);
    commit(&path, "two");
    let list = listed(&mut rig).await;
    assert_eq!(row(&list, &id)["has_remote"], false, "{list}");
    assert_eq!(row(&list, &id)["unpushed"], Value::Null);
}

#[tokio::test]
async fn a_worktree_that_is_gone_keeps_its_row() {
    let mut rig = rig().await;
    let repo = repository(&rig);
    let (id, path) = worktree(&mut rig, &repo, "feat").await;
    std::fs::remove_dir_all(path).unwrap();
    let list = listed(&mut rig).await;
    assert_eq!(
        *row(&list, &id),
        json!({"session_id": id, "has_remote": false}),
        "{list}"
    );
    // Gone, not late.
    assert_eq!(list["repos"][0]["error"], Value::Null, "{list}");
}

#[tokio::test]
async fn a_branch_keeps_its_name_during_a_rebase() {
    let mut rig = rig().await;
    let repo = repository(&rig);
    let (id, path) = worktree(&mut rig, &repo, "feat").await;
    commit(&path, "same");
    std::fs::write(repo.join("same"), "other").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "other"]);
    let rebase = Command::new("git")
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.com",
            "rebase",
            "main",
        ])
        .current_dir(&path)
        .output()
        .unwrap();
    assert!(!rebase.status.success(), "a conflict was wanted");
    let list = listed(&mut rig).await;
    assert_eq!(row(&list, &id)["branch"], "feat", "{list}");
    assert_eq!(row(&list, &id)["in_progress"], "a rebase is not finished");
}

/// Fifty agents, ten of them in a repository whose git does not come back.
#[tokio::test]
async fn a_hanging_git_holds_up_neither_the_answer_nor_the_others() {
    let mut rig = rig().await;
    let repo = repository(&rig);
    let home = rig.root.join("home");
    git(&home, &["init", "-q", "-b", "main", "stuck"]);
    let stuck = home.join("stuck");
    commit(&stuck, "one");
    let mut hanging = Vec::new();
    for _ in 0..10 {
        hanging.push(agent(&mut rig, json!({"kind": "folder", "path": stuck})).await);
    }
    for _ in 0..40 {
        agent(&mut rig, json!({"kind": "folder", "path": repo})).await;
    }
    // A number of seconds that only this test sleeps for.
    let hook = home.join("hang.sh");
    std::fs::write(&hook, "#!/bin/sh\nsleep 297\n").unwrap();
    std::fs::set_permissions(&hook, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    git(
        &stuck,
        &["config", "core.fsmonitor", hook.to_str().unwrap()],
    );

    let mut listener = Client::connect(&rig.cfg.socket_path).await;
    listener.send(1, "events.subscribe", json!({})).await;
    listener.recv().await;
    let started = std::time::Instant::now();
    rig.ok("branches.list", json!({})).await;
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "the answer waits"
    );
    loop {
        let line = listener.recv_forever().await.unwrap();
        if line["params"]["type"] == "branches_changed" {
            break;
        }
    }
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "{:?}",
        started.elapsed()
    );
    let list = rig.ok("branches.list", json!({})).await;
    assert_eq!(rows(&list).len(), 50, "{list}");
    let error = |name: &str| {
        let repos = list["repos"].as_array().unwrap();
        let repo = repos.iter().find(|r| r["name"] == name).unwrap();
        repo["error"].as_str().unwrap_or_default().to_string()
    };
    assert!(error("stuck").contains("did not answer in time"), "{list}");
    assert_eq!(error(repo.file_name().unwrap().to_str().unwrap()), "");
    assert_eq!(row(&list, &hanging[0])["branch"], Value::Null);
    tokio::time::sleep(Duration::from_secs(1)).await;
    let left = Command::new("pgrep")
        .args(["-f", "sleep 297"])
        .output()
        .unwrap();
    assert!(left.stdout.is_empty(), "git is left hanging");
}

#[tokio::test]
async fn the_first_answer_says_that_it_is_still_reading() {
    let mut rig = rig().await;
    let mut listener = Client::connect(&rig.cfg.socket_path).await;
    listener.send(1, "events.subscribe", json!({})).await;
    listener.recv().await;
    // No agent: nothing will be found.
    let first = rig.ok("branches.list", json!({})).await;
    assert_eq!(first["reading"], true, "{first}");
    loop {
        let line = listener.recv().await.unwrap();
        if line["params"]["type"] == "branches_changed" {
            break;
        }
    }
    let read = rig.ok("branches.list", json!({})).await;
    assert_eq!(read["reading"], Value::Null, "{read}");
    assert_eq!(read["repos"], json!([]), "{read}");
}
