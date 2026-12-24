//! Freeing the disk from old copies. Real git repositories in temporary folders.

mod common;

use common::direct::{id_of, rig, rig_with, Rig};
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

/// A repository with a remote of its own.
fn repository(rig: &Rig) -> PathBuf {
    let home = rig.root.join("home");
    let remote = home.join("remote.git");
    git(&home, &["init", "-q", "--bare", "-b", "main", "remote.git"]);
    let repo = home.join("shop");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    std::fs::write(repo.join(".gitignore"), ".env\ntarget/\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "init"]);
    git(
        &repo,
        &["remote", "add", "origin", remote.to_str().unwrap()],
    );
    git(&repo, &["push", "-q", "origin", "main"]);
    repo
}

struct Agent {
    id: String,
    path: PathBuf,
}

/// An agent on a branch of its own that is left waiting for a terminal.
async fn agent(rig: &mut Rig, repo: &Path, branch: &str) -> Agent {
    let workspace = json!({"kind": "worktree", "repo_path": repo, "branch": branch,
                           "base_branch": "main"});
    let s = rig.create(workspace, json!({"first_prompt": "x"})).await;
    Agent {
        id: id_of(&s),
        path: s["path"].as_str().unwrap().into(),
    }
}

async fn finish(rig: &mut Rig, id: &str) {
    let steps = json!({"open_draft_pr": false, "comment_back": false,
                       "export_to_obsidian": false, "remove_worktree": false});
    rig.ok("sessions.finish", json!({"id": id, "steps": steps}))
        .await;
}

/// The agent's work, merged into `main` on the remote.
fn merge(repo: &Path, agent: &Agent, branch: &str) {
    std::fs::write(agent.path.join(format!("{branch}.txt")), branch).unwrap();
    git(&agent.path, &["add", "."]);
    git(&agent.path, &["commit", "-q", "-m", branch]);
    git(repo, &["merge", "-q", "--no-ff", "-m", "merge", branch]);
    git(repo, &["push", "-q", "origin", "main"]);
}

/// A finished agent whose branch is merged: its copy can go.
async fn old(rig: &mut Rig, repo: &Path, branch: &str) -> Agent {
    let a = agent(rig, repo, branch).await;
    merge(repo, &a, branch);
    finish(rig, &a.id).await;
    a
}

fn copy<'a>(list: &'a Value, path: &Path) -> &'a Value {
    list["copies"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["path"] == path.to_str().unwrap())
        .unwrap_or_else(|| panic!("no copy at {path:?}: {list}"))
}

fn id(list: &Value, a: &Agent) -> Value {
    copy(list, &a.path)["id"].clone()
}

/// The list once nothing is measured any more.
async fn measured(rig: &mut Rig) -> Value {
    for _ in 0..300 {
        let list = rig.ok("copies.list", json!({})).await;
        if list["state"] == "ready" {
            return list;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("never measured");
}

/// Frees and waits for the job's end.
async fn free(rig: &mut Rig, ids: Value) -> Value {
    rig.ok("copies.free", json!({"ids": ids})).await;
    over(rig).await
}

async fn over(rig: &mut Rig) -> Value {
    for _ in 0..600 {
        let list = rig.ok("copies.list", json!({})).await;
        if list["job"].get("current").is_none() {
            return list;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the job does not end");
}

fn stored(rig: &Rig) -> Value {
    let text = std::fs::read(rig.cfg.data_dir.join("copies.json")).unwrap_or_default();
    serde_json::from_slice(&text).unwrap_or(Value::Null)
}

#[tokio::test]
async fn the_list_says_what_each_copy_holds() {
    let mut rig = rig().await;
    let repo = repository(&rig);
    let done = old(&mut rig, &repo, "done").await;
    let secret = old(&mut rig, &repo, "secret").await;
    std::fs::write(secret.path.join(".env"), "KEY=1").unwrap();
    let waiting = agent(&mut rig, &repo, "waiting").await;
    // A worktree of an agent that was removed from the list is still one of Switchyard's.
    let forgotten = old(&mut rig, &repo, "forgotten").await;
    rig.ok("sessions.remove", json!({"ids": [forgotten.id]}))
        .await;
    // The owner's own worktree elsewhere is not.
    let own = rig.root.join("home/own");
    git(
        &repo,
        &["worktree", "add", "-q", "-b", "own", own.to_str().unwrap()],
    );

    let list = measured(&mut rig).await;
    assert_eq!(list["count"], 4, "{list}");
    let c = copy(&list, &done.path);
    assert_eq!(
        (&c["merged"], &c["removable"], &c["finishes_agent"]),
        (&json!("merged"), &json!(true), &json!(false)),
        "{c}"
    );
    assert_eq!(c["session_id"], done.id);
    assert_eq!(c["project"], repo.to_str().unwrap());
    assert_eq!(c["branch"], "done");
    assert!(c["bytes"].as_u64().unwrap() > 0, "{c}");
    let c = copy(&list, &secret.path);
    assert_eq!(
        c["only_here"],
        json!([{"kind": "ignored", "count": 1, "names": [".env"]}])
    );
    assert_eq!(c["removable"], false);
    // Its agent has not finished, and nothing says its pull request is merged.
    assert_eq!(copy(&list, &waiting.path)["removable"], false);
    assert_eq!(copy(&list, &forgotten.path)["removable"], true);
    assert_eq!(list["removable_count"], 2, "{list}");
}

#[tokio::test]
async fn nothing_is_measured_before_the_card_was_opened() {
    let mut rig = rig().await;
    let repo = repository(&rig);
    old(&mut rig, &repo, "done").await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(stored(&rig), Value::Null);
}

#[tokio::test]
async fn sizes_are_kept_and_measured_again_after_a_day_of_work() {
    let mut rig = rig().await;
    let repo = repository(&rig);
    let a = agent(&mut rig, &repo, "done").await;
    rig.event(&a.id, "Stop", json!({})).await;
    finish(&mut rig, &a.id).await;
    let size = |list: &Value| copy(list, &a.path)["bytes"].as_u64().unwrap();
    let first = size(&measured(&mut rig).await);
    std::fs::create_dir(a.path.join("target")).unwrap();
    std::fs::write(a.path.join("target/big"), vec![1u8; 500_000]).unwrap();
    assert_eq!(size(&measured(&mut rig).await), first, "kept");
    rig.ok("copies.list", json!({"measure": true})).await;
    let second = size(&measured(&mut rig).await);
    assert!(second >= first + 500_000, "{first} {second}");

    std::fs::write(a.path.join("target/more"), vec![1u8; 500_000]).unwrap();
    // A day old, and the agent did something since.
    rig.stop_core().await;
    let mut kept = stored(&rig);
    let before = chrono::Utc::now() - chrono::Duration::days(2);
    for size in kept["sizes"].as_object_mut().unwrap().values_mut() {
        size["measured_at"] = json!(before);
    }
    std::fs::write(rig.cfg.data_dir.join("copies.json"), kept.to_string()).unwrap();
    rig.start_core().await;
    let third = size(&measured(&mut rig).await);
    assert!(third >= second + 500_000, "{second} {third}");
}

#[tokio::test]
async fn a_copy_over_its_time_shows_at_least() {
    let mut rig = rig_with(|c| c.copy_measure_limit = Duration::ZERO).await;
    let repo = repository(&rig);
    let a = old(&mut rig, &repo, "done").await;
    let list = measured(&mut rig).await;
    let c = copy(&list, &a.path);
    assert_eq!(c["at_least"], true, "{c}");
    assert!(c["bytes"].is_u64(), "{c}");
}

#[tokio::test]
async fn free_removes_only_what_is_still_removable_and_the_branch_stays() {
    let mut rig = rig().await;
    let repo = repository(&rig);
    let done = old(&mut rig, &repo, "done").await;
    let ahead = agent(&mut rig, &repo, "ahead").await;
    std::fs::write(ahead.path.join("new.txt"), "x").unwrap();
    git(&ahead.path, &["add", "."]);
    git(&ahead.path, &["commit", "-q", "-m", "mine"]);
    finish(&mut rig, &ahead.id).await;
    std::fs::create_dir(done.path.join("target")).unwrap();
    std::fs::write(done.path.join("target/x"), vec![1u8; 100_000]).unwrap();
    let list = measured(&mut rig).await;

    let ids = json!([id(&list, &done), id(&list, &ahead)]);
    let after = free(&mut rig, ids).await;
    let job = &after["job"];
    assert_eq!(
        (&job["results"][0]["state"], &job["results"][1]["state"]),
        (&json!("removed"), &json!("kept")),
        "{job}"
    );
    assert!(job["finished_at"].is_string(), "{job}");
    assert!(after["removed"][0].get("not_known").is_none(), "{after}");
    assert_eq!(
        (&job["total"], &job["done"]),
        (&json!(2), &json!(2)),
        "{job}"
    );
    assert_eq!(job["results"][0]["removed"], true, "{job}");
    assert_eq!(job["results"][1]["removed"], false);
    assert_eq!(job["results"][1]["reason"], "1 commit only here");
    assert!(job["freed_bytes"].as_u64().unwrap() >= 100_000, "{job}");
    assert!(!done.path.exists() && ahead.path.join("new.txt").exists());
    assert!(!git(&repo, &["branch", "--list", "done"]).is_empty());
    assert_eq!(after["count"], 1, "{after}");
    assert_eq!(after["removed"][0]["branch"], "done");
    assert_eq!(after["removed"][0]["session_id"], done.id);
    assert!(rig.session(&done.id).await["copy_removed_at"].is_string());
    let (code, _) = rig.err("copies.free", json!({"ids": ["nothing"]})).await;
    assert_eq!(code, -32001);
    let many: Vec<String> = (0..1001).map(|n| n.to_string()).collect();
    assert_eq!(rig.err("copies.free", json!({"ids": many})).await.0, -32602);
}

#[tokio::test]
async fn a_file_made_after_the_list_keeps_the_copy() {
    let mut rig = rig().await;
    let repo = repository(&rig);
    let done = old(&mut rig, &repo, "done").await;
    let list = measured(&mut rig).await;
    std::fs::write(done.path.join(".env"), "KEY=1").unwrap();
    let after = free(&mut rig, json!([id(&list, &done)])).await;
    assert_eq!(
        after["job"]["results"][0]["reason"],
        "1 file git ignores: .env"
    );
    assert!(done.path.join(".env").exists() && done.path.join("done.txt").exists());
    assert_eq!(after["removed"], json!([]));
}

#[tokio::test]
async fn a_running_agent_is_never_touched() {
    let mut rig = rig().await;
    let repo = repository(&rig);
    let a = agent(&mut rig, &repo, "busy").await;
    merge(&repo, &a, "busy");
    let _yard = rig.yard(&a.id).await;
    let list = measured(&mut rig).await;
    let c = copy(&list, &a.path);
    assert_eq!(c["only_here"], json!([{"kind": "agent"}]), "{c}");
    assert_eq!(c["removable"], false);
    let after = free(&mut rig, json!([c["id"]])).await;
    assert_eq!(
        after["job"]["results"][0]["reason"],
        "an agent is working here"
    );
    assert!(a.path.join("busy.txt").exists());

    // Nor a finished one's copy while another agent works in that folder.
    let done = old(&mut rig, &repo, "done").await;
    let folder = json!({"kind": "folder", "path": done.path});
    let other = rig.create(folder, json!({"first_prompt": "x"})).await;
    let _other = rig.yard(&id_of(&other)).await;
    let list = measured(&mut rig).await;
    assert_eq!(copy(&list, &done.path)["removable"], false);
    // The folder the owner chose is no copy of Switchyard's.
    assert_eq!(list["count"], 2, "{list}");
}

/// Makes every look at a copy of `repo` take a while, so that a job is seen at work.
fn slow(repo: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let hook = repo.join("slow.sh");
    std::fs::write(&hook, "#!/bin/sh\nsleep 0.3\nexit 1\n").unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    git(repo, &["config", "core.fsmonitor", hook.to_str().unwrap()]);
}

#[tokio::test]
async fn stop_ends_after_the_present_copy_and_one_job_runs_at_a_time() {
    let mut rig = rig().await;
    let repo = repository(&rig);
    let a = old(&mut rig, &repo, "a").await;
    let b = old(&mut rig, &repo, "b").await;
    let list = measured(&mut rig).await;
    let ids = json!([id(&list, &a), id(&list, &b)]);
    slow(&repo);
    let started = rig.ok("copies.free", json!({"ids": ids})).await;
    assert!(started["job"].get("finished_at").is_none(), "{started}");
    assert_eq!(started["job"]["current"], id(&list, &a), "{started}");
    assert_eq!(rig.err("copies.free", json!({"ids": ids})).await.0, -32005);
    let stopping = rig.ok("copies.stop", json!({})).await;
    assert_eq!(stopping["job"]["stopping"], true, "{stopping}");
    let after = over(&mut rig).await;
    assert_eq!(after["job"]["done"], 1, "{after}");
    assert!(!a.path.exists() && b.path.exists());
}

#[tokio::test]
async fn bring_back_makes_the_worktree_again() {
    let mut rig = rig().await;
    let repo = repository(&rig);
    let done = old(&mut rig, &repo, "done").await;
    let list = measured(&mut rig).await;
    let copy_id = id(&list, &done);
    let mut listener = Client::connect(&rig.cfg.socket_path).await;
    listener.call(1, "events.subscribe", json!({})).await;
    free(&mut rig, json!([copy_id])).await;
    // The apps are told; the last one of a job has the list.
    let last = loop {
        let line = tokio::time::timeout(Duration::from_secs(5), listener.recv());
        let line = line.await.expect("no copies_changed").unwrap();
        let text = line["params"].to_string();
        if text.contains("copies_changed") && text.contains(r#""copies":[]"#) {
            break text;
        }
    };
    assert!(last.contains(r#""done":1"#), "{last}");

    std::fs::create_dir(&done.path).unwrap();
    let (code, why) = rig.err("copies.restore", json!({"id": copy_id})).await;
    assert_eq!(code, -32005);
    assert!(why.contains("taken"), "{why}");
    std::fs::remove_dir(&done.path).unwrap();
    let back = rig.ok("copies.restore", json!({"id": copy_id})).await;
    assert_eq!(back["removed"], json!([]), "{back}");
    assert_eq!(back["count"], 1);
    assert_eq!(
        std::fs::read_to_string(done.path.join("done.txt")).unwrap(),
        "done"
    );
    assert!(rig.session(&done.id).await.get("copy_removed_at").is_none());
    assert_eq!(
        rig.err("copies.restore", json!({"id": copy_id})).await.0,
        -32001
    );

    free(&mut rig, json!([copy_id])).await;
    git(&repo, &["branch", "-q", "-D", "done"]);
    let (code, why) = rig.err("copies.restore", json!({"id": copy_id})).await;
    assert_eq!(code, -32005);
    assert!(why.contains("branch done is gone"), "{why}");
}

#[tokio::test]
async fn names_the_owner_adds_are_build_output() {
    let mut rig = rig().await;
    let repo = repository(&rig);
    std::fs::write(repo.join(".git/info/exclude"), ".cache/\n").unwrap();
    let done = old(&mut rig, &repo, "done").await;
    std::fs::create_dir(done.path.join(".cache")).unwrap();
    std::fs::write(done.path.join(".cache/x"), "x").unwrap();
    let list = measured(&mut rig).await;
    assert_eq!(copy(&list, &done.path)["removable"], false);
    let set = |names: Value| json!({"project": repo, "names": names});
    assert_eq!(
        rig.err("copies.build_names", set(json!(["a/b"]))).await.0,
        -32602
    );
    let list = rig.ok("copies.build_names", set(json!([".cache"]))).await;
    let mut names = serde_json::Map::new();
    names.insert(repo.to_str().unwrap().into(), json!([".cache"]));
    assert_eq!(list["build_names"], Value::Object(names), "{list}");
    assert_eq!(copy(&list, &done.path)["removable"], true, "{list}");
}

#[tokio::test]
async fn an_agent_whose_folder_is_spelled_another_way_keeps_the_copy() {
    let mut rig = rig().await;
    let repo = repository(&rig);
    let done = old(&mut rig, &repo, "done").await;
    std::fs::create_dir(done.path.join("target")).unwrap();
    let link = rig.root.join("home/alias");
    std::os::unix::fs::symlink(&done.path, &link).unwrap();
    // One that only waits for its terminal, and one below the folder, by another name.
    let folder = json!({"kind": "folder", "path": link.join("target")});
    let other = rig.create(folder, json!({"first_prompt": "x"})).await;
    let list = measured(&mut rig).await;
    let c = copy(&list, &done.path);
    assert_eq!(c["removable"], false, "{c}");
    let _yard = rig.yard(&id_of(&other)).await;
    let after = free(&mut rig, json!([c["id"]])).await;
    assert_eq!(after["job"]["results"][0]["removed"], false, "{after}");
    assert!(done.path.join("done.txt").exists());
}

#[tokio::test]
async fn a_broken_file_is_moved_aside_and_said() {
    use std::os::unix::fs::PermissionsExt;
    let mut rig = rig().await;
    let repo = repository(&rig);
    old(&mut rig, &repo, "done").await;
    let file = rig.cfg.data_dir.join("copies.json");
    rig.stop_core().await;
    std::fs::write(&file, "{ not this").unwrap();
    rig.start_core().await;
    let list = measured(&mut rig).await;
    let aside = rig.cfg.data_dir.join("copies.json.broken");
    assert_eq!(std::fs::read_to_string(aside).unwrap(), "{ not this");
    assert!(
        list["not_listed"]
            .to_string()
            .contains("copies.json.broken"),
        "{list}"
    );
    let mode = std::fs::metadata(&file).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
}

/// What a Core leaves that stops after git removed the folder and before it wrote that down.
#[tokio::test]
async fn a_removal_cut_off_by_a_stop_is_finished_at_the_next_start() {
    let mut rig = rig().await;
    let repo = repository(&rig);
    let a = agent(&mut rig, &repo, "cut").await;
    let head = git(&a.path, &["rev-parse", "HEAD"]);
    rig.stop_core().await;
    git(&repo, &["worktree", "remove", a.path.to_str().unwrap()]);
    let at = chrono::Utc::now();
    let root = a.path.parent().unwrap();
    let kept = json!({"removed": [{"pending": true, "owners": [a.id],
        "copy": {"id": "cut1", "host": "local", "project": repo, "path": a.path,
                 "branch": "cut", "head": head, "removed_at": at, "session_id": a.id},
        "ask": {"kind": "worktree", "repo": repo, "path": a.path, "root": root}}]});
    std::fs::write(rig.cfg.data_dir.join("copies.json"), kept.to_string()).unwrap();
    rig.start_core().await;
    let s = rig
        .wait_for(&a.id, "finished", |s| s["copy_removed_at"].is_string())
        .await;
    assert_eq!(s["state"], "done", "{s}");
    let list = measured(&mut rig).await;
    assert_eq!(list["removed"][0]["id"], "cut1", "{list}");
}
