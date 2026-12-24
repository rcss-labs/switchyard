//! Which files an agent read and changed, from its own hook events.

mod common;

use common::direct::{id_of, rig, Rig};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Command;

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(out.status.success(), "{args:?}: {out:?}");
}

/// A repository with a few files, one agent working in it.
async fn agent(rig: &mut Rig, tool: &str) -> (String, PathBuf) {
    let repo = rig.root.join("home/shop");
    for file in [
        "readme.md",
        "src/pay.rs",
        "src/refund.rs",
        "src/money.rs",
        "src/deep/below.rs",
        "docs/other.md",
    ] {
        std::fs::create_dir_all(repo.join(file).parent().unwrap()).unwrap();
        std::fs::write(repo.join(file), "x\n").unwrap();
    }
    git(&repo, &["init", "-q", "-b", "main"]);
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "init"]);
    let workspace = json!({"kind": "folder", "path": repo});
    let s = rig
        .create(workspace, json!({"first_prompt": "x", "agent": tool}))
        .await;
    (id_of(&s), PathBuf::from(s["path"].as_str().unwrap()))
}

async fn used(rig: &mut Rig, id: &str, tool: &str, input: Value, more: Value) {
    let mut payload = json!({"tool_name": tool, "tool_input": input});
    payload
        .as_object_mut()
        .unwrap()
        .extend(more.as_object().unwrap().clone());
    rig.event(id, "PostToolUse", payload).await;
}

async fn read(rig: &mut Rig, id: &str, file: &Path) {
    used(rig, id, "Read", json!({"file_path": file}), json!({})).await;
}

async fn files(rig: &mut Rig, id: &str, more: Value) -> Value {
    let mut params = json!({"id": id});
    params
        .as_object_mut()
        .unwrap()
        .extend(more.as_object().unwrap().clone());
    rig.ok("sessions.files", params).await
}

fn paths(list: &Value) -> Vec<&str> {
    list.as_array()
        .unwrap()
        .iter()
        .map(|f| f.as_str().unwrap_or_else(|| f["path"].as_str().unwrap()))
        .collect()
}

#[tokio::test]
async fn a_read_is_counted_with_its_worker() {
    let mut rig = rig().await;
    let ping = rig.ok("system.ping", json!({})).await;
    assert!(ping["capabilities"]
        .as_array()
        .unwrap()
        .contains(&json!("files_seen")));
    let (id, folder) = agent(&mut rig, "claude").await;
    read(&mut rig, &id, &folder.join("src/pay.rs")).await;
    let by = json!({"agent_id": "a1", "agent_type": "Explore"});
    let input = json!({"file_path": folder.join("src/pay.rs")});
    used(&mut rig, &id, "Read", input, by).await;
    read(&mut rig, &id, Path::new("/etc/hosts")).await;
    let seen = files(&mut rig, &id, json!({})).await;
    assert_eq!(paths(&seen["read"]), ["src/pay.rs", "/etc/hosts"], "{seen}");
    assert_eq!(seen["read"][0]["times"], 2);
    assert_eq!(seen["read"][0]["workers"], json!(["Explore"]));
    assert_eq!(seen["reads_known"], true);
    let session = rig.ok("sessions.get", json!({"id": id})).await;
    assert_eq!(session["files"], json!({"read": 2, "changed": 0}));
    let found = files(&mut rig, &id, json!({"query": "PAY"})).await;
    assert_eq!(paths(&found["read"]), ["src/pay.rs"]);
}

#[tokio::test]
async fn a_ranged_read_is_partial_until_a_whole_one() {
    let mut rig = rig().await;
    let (id, folder) = agent(&mut rig, "claude").await;
    let part = json!({"file_path": folder.join("readme.md"), "offset": 10, "limit": 5});
    used(&mut rig, &id, "Read", part.clone(), json!({})).await;
    let seen = files(&mut rig, &id, json!({})).await;
    assert_eq!(seen["read"][0]["partial"], true, "{seen}");
    read(&mut rig, &id, &folder.join("readme.md")).await;
    used(&mut rig, &id, "Read", part, json!({})).await;
    let seen = files(&mut rig, &id, json!({})).await;
    assert_eq!(seen["read"][0]["partial"], Value::Null, "{seen}");
}

#[tokio::test]
async fn a_change_before_any_read_is_unread_changed() {
    let mut rig = rig().await;
    let (id, folder) = agent(&mut rig, "claude").await;
    let edit = |file: &str| json!({"file_path": folder.join(file)});
    used(&mut rig, &id, "Edit", edit("src/pay.rs"), json!({})).await;
    read(&mut rig, &id, &folder.join("src/refund.rs")).await;
    used(&mut rig, &id, "Edit", edit("src/refund.rs"), json!({})).await;
    let new = json!({"tool_response": {"type": "create"}});
    used(&mut rig, &id, "Write", edit("src/new.rs"), new).await;
    let seen = files(&mut rig, &id, json!({})).await;
    assert_eq!(seen["unread_changed"], json!(["src/pay.rs"]), "{seen}");
    assert_eq!(paths(&seen["created"]), ["src/new.rs"]);
    assert_eq!(paths(&seen["changed"]), ["src/pay.rs", "src/refund.rs"]);
}

#[tokio::test]
async fn a_change_git_sees_and_no_tool_names_is_by_command() {
    let mut rig = rig().await;
    let (id, folder) = agent(&mut rig, "claude").await;
    std::fs::write(folder.join("docs/other.md"), "changed\n").unwrap();
    std::fs::write(folder.join("made.txt"), "new\n").unwrap();
    let edit = json!({"file_path": folder.join("src/pay.rs")});
    used(&mut rig, &id, "Edit", edit, json!({})).await;
    std::fs::write(folder.join("src/pay.rs"), "changed\n").unwrap();
    let seen = files(&mut rig, &id, json!({})).await;
    let by_command: Vec<(&str, bool)> = seen["changed"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| (f["path"].as_str().unwrap(), f["by_command"] == true))
        .collect();
    assert_eq!(
        by_command,
        [
            ("src/pay.rs", false),
            ("docs/other.md", true),
            ("made.txt", true)
        ],
        "{seen}"
    );
}

#[tokio::test]
async fn codex_says_reads_are_not_known() {
    let mut rig = rig().await;
    let (id, _folder) = agent(&mut rig, "codex").await;
    let patch =
        "*** Begin Patch\n*** Update File: src/pay.rs\n*** Add File: src/new.rs\n*** End Patch";
    used(
        &mut rig,
        &id,
        "apply_patch",
        json!({"command": patch}),
        json!({}),
    )
    .await;
    let seen = files(&mut rig, &id, json!({})).await;
    assert_eq!(seen["reads_known"], false, "{seen}");
    assert_eq!(paths(&seen["changed"]), ["src/pay.rs"]);
    assert_eq!(paths(&seen["created"]), ["src/new.rs"]);
    assert_eq!(seen["unread_changed"], json!([]));
}

#[tokio::test]
async fn never_opened_near_lists_siblings_only() {
    let mut rig = rig().await;
    let (id, folder) = agent(&mut rig, "claude").await;
    read(&mut rig, &id, &folder.join("src/pay.rs")).await;
    let near = files(&mut rig, &id, json!({})).await;
    assert_eq!(
        paths(&near["never"]),
        ["src/money.rs", "src/refund.rs"],
        "{near}"
    );
    assert_eq!(near["never_total"], 2);
    let all = files(&mut rig, &id, json!({"against": "all"})).await;
    assert_eq!(all["never_total"], 5, "{all}");
    let found = files(&mut rig, &id, json!({"against": "all", "query": "deep"})).await;
    assert_eq!(paths(&found["never"]), ["src/deep/below.rs"]);
    let prompt = json!({"prompt": "look at docs/other.md and https://x.example/?token=MARKER"});
    rig.event(&id, "UserPromptSubmit", prompt).await;
    let given = files(&mut rig, &id, json!({"against": "given"})).await;
    assert_eq!(paths(&given["never"]), ["docs/other.md"], "{given}");
}

#[tokio::test]
async fn five_thousand_paths_drop_the_oldest_reads() {
    let mut rig = rig().await;
    let (id, folder) = agent(&mut rig, "claude").await;
    let edit = json!({"file_path": folder.join("src/pay.rs")});
    used(&mut rig, &id, "Edit", edit, json!({})).await;
    for n in 0..5001 {
        read(&mut rig, &id, &folder.join(format!("f{n}"))).await;
    }
    let seen = files(&mut rig, &id, json!({})).await;
    assert_eq!(seen["read"].as_array().unwrap().len(), 500);
    assert_eq!(seen["read"][0]["path"], "f4501", "the newest are sent");
    // Two dropped for the limit, and those not sent.
    assert_eq!(seen["more"]["read"], 4501);
    assert_eq!(paths(&seen["changed"]), ["src/pay.rs"]);
}

#[tokio::test]
async fn the_list_survives_a_restart() {
    let mut rig = rig().await;
    let (id, folder) = agent(&mut rig, "claude").await;
    read(&mut rig, &id, &folder.join("readme.md")).await;
    read(&mut rig, &id, &folder.join("src/pay.rs")).await;
    rig.event(&id, "Stop", json!({})).await;
    rig.stop_core().await;
    rig.start_core().await;
    let seen = files(&mut rig, &id, json!({})).await;
    assert_eq!(paths(&seen["read"]), ["readme.md", "src/pay.rs"], "{seen}");
}

#[tokio::test]
async fn one_path_is_one_entry_however_it_is_written() {
    let mut rig = rig().await;
    let (id, folder) = agent(&mut rig, "claude").await;
    let base = folder.display();
    for path in [
        format!("{base}/docs/other.md"),
        format!("{base}/./docs/other.md"),
        format!("{base}/src/../docs/other.md"),
    ] {
        used(&mut rig, &id, "Read", json!({"file_path": path}), json!({})).await;
    }
    let new = format!("{base}/new.rs");
    let create = json!({"tool_response": {"type": "create"}});
    used(&mut rig, &id, "Write", json!({"file_path": new}), create).await;
    used(&mut rig, &id, "Edit", json!({"file_path": new}), json!({})).await;
    let seen = files(&mut rig, &id, json!({})).await;
    assert_eq!(paths(&seen["read"]), ["docs/other.md"], "{seen}");
    assert_eq!(seen["read"][0]["times"], 3);
    assert_eq!(paths(&seen["created"]), ["new.rs"]);
    assert_eq!(seen["created"][0]["times"], 2);
    assert_eq!(seen["changed"], json!([]));
}

#[tokio::test]
async fn a_file_that_is_deleted_is_not_changed_without_reading() {
    let mut rig = rig().await;
    let (id, folder) = agent(&mut rig, "claude").await;
    let file = folder.join("src/pay.rs");
    used(&mut rig, &id, "Edit", json!({"file_path": file}), json!({})).await;
    std::fs::remove_file(file).unwrap();
    let seen = files(&mut rig, &id, json!({})).await;
    assert_eq!(seen["unread_changed"], json!([]), "{seen}");
}

#[tokio::test]
async fn never_opened_says_when_it_is_not_known() {
    let mut rig = rig().await;
    let folder = rig.root.join("home/plain");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("a.txt"), "x").unwrap();
    let s = rig
        .create(
            json!({"kind": "folder", "path": folder}),
            json!({"first_prompt": "x", "agent": "claude"}),
        )
        .await;
    let id = id_of(&s);
    let seen = files(&mut rig, &id, json!({"against": "all"})).await;
    assert_eq!(seen["never_known"], false, "{seen}");
    let (other, _) = agent(&mut rig, "claude").await;
    let seen = files(&mut rig, &other, json!({"against": "all"})).await;
    assert_eq!(seen["never_known"], Value::Null, "{seen}");
}

#[tokio::test]
async fn a_broken_kept_list_is_said_once() {
    let mut rig = rig().await;
    let (id, folder) = agent(&mut rig, "claude").await;
    read(&mut rig, &id, &folder.join("readme.md")).await;
    rig.stop_core().await;
    let kept = rig
        .cfg
        .data_dir
        .join("sessions")
        .join(&id)
        .join("files.json");
    std::fs::write(kept, "not json").unwrap();
    rig.start_core().await;
    let first = files(&mut rig, &id, json!({})).await;
    assert!(first["notes"].to_string().contains("set aside"), "{first}");
    let second = files(&mut rig, &id, json!({})).await;
    assert_eq!(second["notes"], Value::Null, "{second}");
}

/// The paths that are in `files.json` now.
fn kept(rig: &Rig, id: &str) -> Vec<String> {
    let file = rig
        .cfg
        .data_dir
        .join("sessions")
        .join(id)
        .join("files.json");
    let text = std::fs::read_to_string(file).unwrap_or_default();
    let record: Value = serde_json::from_str(&text).unwrap_or_default();
    record["read"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|f| f["path"].as_str().map(str::to_string))
        .collect()
}

#[tokio::test]
async fn the_last_hook_is_written_without_a_later_one() {
    let mut rig = rig().await;
    let (id, folder) = agent(&mut rig, "claude").await;
    read(&mut rig, &id, &folder.join("readme.md")).await;
    read(&mut rig, &id, &folder.join("src/pay.rs")).await;
    tokio::time::sleep(std::time::Duration::from_millis(2600)).await;
    assert_eq!(kept(&rig, &id), ["readme.md", "src/pay.rs"]);
}

#[tokio::test]
async fn what_was_read_is_written_when_core_stops() {
    let mut rig = rig().await;
    let (id, folder) = agent(&mut rig, "claude").await;
    read(&mut rig, &id, &folder.join("readme.md")).await;
    read(&mut rig, &id, &folder.join("src/pay.rs")).await;
    rig.stop_core().await;
    assert_eq!(kept(&rig, &id), ["readme.md", "src/pay.rs"]);
}
