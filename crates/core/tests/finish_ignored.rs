//! "Remove the worktree" of `sessions.finish` loses nothing git ignores without a word.

mod common;

use common::direct::{id_of, rig};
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

#[tokio::test]
async fn finish_keeps_a_worktree_with_an_ignored_file() {
    let mut rig = rig().await;
    let repo = rig.root.join("home/shop");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    std::fs::write(repo.join(".gitignore"), ".env\ntarget/\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "init"]);
    let steps = json!({"open_draft_pr": false, "comment_back": false,
                       "export_to_obsidian": false, "remove_worktree": true});
    for (name, file, warnings) in [
        (
            "keeps",
            ".env",
            json!(["worktree kept: 1 file git ignores: .env"]),
        ),
        ("goes", "target/x", json!([])),
    ] {
        let workspace = json!({"kind": "worktree", "repo_path": repo, "branch": name,
                               "base_branch": "main"});
        let s = rig.create(workspace, json!({"first_prompt": "x"})).await;
        let path = PathBuf::from(s["path"].as_str().unwrap());
        std::fs::create_dir_all(path.join(file).parent().unwrap()).unwrap();
        std::fs::write(path.join(file), "mine").unwrap();
        let params = json!({"id": id_of(&s), "steps": steps});
        let done: Value = rig.ok("sessions.finish", params).await;
        assert_eq!(done["warnings"], warnings, "{name}");
        assert_eq!(path.join(file).exists(), name == "keeps", "{name}");
    }
}
