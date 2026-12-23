//! "Two agents, one file": real Core behind its socket, real worktrees of one repository. The
//! clock of Core is moved forward instead of waiting.

mod common;
use common::direct::{id_of, notices, rig, Rig};
use common::Client;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::Duration;

fn git(dir: &Path, args: &[&str]) -> String {
    let mut command = std::process::Command::new("git");
    command.arg("-C").arg(dir);
    command.args(["-c", "user.name=t", "-c", "user.email=t@example.com"]);
    command.args(args);
    switchyard_proto::process::close_inherited_fds(&mut command);
    let done = command.output().unwrap();
    assert!(done.status.success(), "{args:?}: {done:?}");
    String::from_utf8(done.stdout).unwrap().trim().to_string()
}

fn lines() -> String {
    (1..=30).map(|n| format!("line {n}\n")).collect()
}

fn repo(rig: &Rig) -> PathBuf {
    let repo = rig.root.join("app");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    for name in ["code.rs", "Cargo.lock"] {
        std::fs::write(repo.join(name), lines()).unwrap();
    }
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "one"]);
    std::fs::canonicalize(repo).unwrap()
}

/// An agent with a worktree of its own.
async fn agent(rig: &mut Rig, repo: &Path, name: &str) -> (String, PathBuf) {
    let workspace = json!({"kind": "worktree", "repo_path": repo,
        "branch": format!("feat/{name}"), "base_branch": "main"});
    let s = rig.create(workspace, json!({"name": name})).await;
    assert_ne!(s["state"], "failed", "{s}");
    (id_of(&s), PathBuf::from(s["path"].as_str().unwrap()))
}

/// Replaces one line of a file of the worktree.
fn change(worktree: &Path, file: &str, line: u32) {
    let path = worktree.join(file);
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let text = text.replace(&format!("line {line}\n"), &format!("changed {line}\n"));
    std::fs::write(path, text).unwrap();
}

fn later(rig: &Rig, minutes: i64) {
    rig.cfg
        .clock_ahead
        .fetch_add(minutes * 60, Ordering::SeqCst);
}

/// The agents report an edit, and the two minutes pass.
async fn edited(rig: &mut Rig, ids: &[&str]) {
    for id in ids {
        let payload = json!({"tool_name": "Edit", "tool_input": {}});
        rig.event(id, "PostToolUse", payload).await;
    }
    later(rig, 3);
}

async fn cards(rig: &mut Rig, what: &str, check: impl Fn(&Value) -> bool) -> Value {
    for _ in 0..200 {
        let cards = rig.ok("collisions.list", Value::Null).await;
        if check(&cards) {
            return cards;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!(
        "never {what}: {}",
        rig.ok("collisions.list", Value::Null).await
    );
}

fn of<'a>(cards: &'a Value, path: &str) -> &'a Value {
    let all = cards.as_array().unwrap();
    all.iter()
        .find(|c| c["path"] == path)
        .unwrap_or_else(|| panic!("no card for {path}: {cards}"))
}

fn count(n: usize) -> impl Fn(&Value) -> bool {
    move |cards| cards.as_array().unwrap().len() == n
}

async fn listener(rig: &Rig) -> Client {
    let mut client = Client::connect(&rig.cfg.socket_path).await;
    client.call(1, "events.subscribe", Value::Null).await;
    client
}

#[tokio::test(flavor = "multi_thread")]
async fn touching_ranges_collide_and_distant_ones_are_apart() {
    let mut rig = rig().await;
    let repo = repo(&rig);
    let (a, a_tree) = agent(&mut rig, &repo, "one").await;
    let (b, b_tree) = agent(&mut rig, &repo, "two").await;
    let mut listener = listener(&rig).await;
    change(&a_tree, "code.rs", 5);
    change(&b_tree, "code.rs", 20);
    edited(&mut rig, &[&a, &b]).await;
    let found = cards(&mut rig, "a card", count(1)).await;
    let card = of(&found, "code.rs");
    assert_eq!(card["lines"], "apart", "{card}");
    assert_eq!(card["second"], b.as_str());
    assert_eq!(card["sides"][0]["ranges"], json!([[5, 5]]));
    assert_eq!(card["sides"][1]["branch"], "feat/two");
    assert_eq!(rig.session(&a).await["collisions"], 1);
    assert!(notices(&mut listener, "agents_same_file", 0)
        .await
        .is_empty());

    // The next line: git cannot merge changes that touch.
    change(&b_tree, "code.rs", 6);
    edited(&mut rig, &[&b]).await;
    cards(&mut rig, "colliding", |c| c[0]["lines"] == "collide").await;
    assert_eq!(
        notices(&mut listener, "agents_same_file", 1).await,
        ["code.rs is changed by one and two"]
    );

    let diff = rig.ok("collisions.diff", json!({"id": card["id"]})).await;
    assert!(
        diff["sides"][1]["patch"]
            .as_str()
            .unwrap()
            .contains("+changed 6"),
        "{diff}"
    );

    // One of them no longer changes the file: the card goes.
    git(&b_tree, &["checkout", "-q", "--", "code.rs"]);
    edited(&mut rig, &[&b]).await;
    cards(&mut rig, "gone", count(0)).await;
    assert!(rig.session(&a).await.get("collisions").is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn different_starts_are_compared_only_when_the_base_left_the_file_alone() {
    let mut rig = rig().await;
    let repo = repo(&rig);
    let (a, a_tree) = agent(&mut rig, &repo, "one").await;
    // The base moves on in code.rs, not in Cargo.lock.
    change(&repo, "code.rs", 30);
    git(&repo, &["commit", "-q", "-am", "two"]);
    let (b, b_tree) = agent(&mut rig, &repo, "two").await;
    for tree in [&a_tree, &b_tree] {
        change(tree, "code.rs", 5);
        change(tree, "Cargo.lock", 5);
    }
    edited(&mut rig, &[&a, &b]).await;
    let found = cards(&mut rig, "two cards", count(2)).await;
    assert_eq!(of(&found, "code.rs")["lines"], "unknown", "{found}");
    assert_eq!(of(&found, "Cargo.lock")["lines"], "collide", "{found}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_file_in_both_collides_whole() {
    let mut rig = rig().await;
    let repo = repo(&rig);
    let (a, a_tree) = agent(&mut rig, &repo, "one").await;
    let (b, b_tree) = agent(&mut rig, &repo, "two").await;
    for tree in [&a_tree, &b_tree] {
        std::fs::write(tree.join("new file.rs"), "x").unwrap();
    }
    edited(&mut rig, &[&a, &b]).await;
    let found = cards(&mut rig, "a card", count(1)).await;
    let card = of(&found, "new file.rs");
    assert_eq!(card["lines"], "collide");
    assert_eq!(card["sides"][0]["whole"], true);
}

#[tokio::test(flavor = "multi_thread")]
async fn lock_files_make_no_notice() {
    let mut rig = rig().await;
    let repo = repo(&rig);
    let (a, a_tree) = agent(&mut rig, &repo, "one").await;
    let (b, b_tree) = agent(&mut rig, &repo, "two").await;
    let mut listener = listener(&rig).await;
    for tree in [&a_tree, &b_tree] {
        change(tree, "Cargo.lock", 5);
    }
    edited(&mut rig, &[&a, &b]).await;
    let found = cards(&mut rig, "a card", count(1)).await;
    assert_eq!(of(&found, "Cargo.lock")["generated"], true);
    assert!(notices(&mut listener, "agents_same_file", 0)
        .await
        .is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn quiet_for_a_pair_and_for_a_file() {
    let mut rig = rig().await;
    let repo = repo(&rig);
    let (a, a_tree) = agent(&mut rig, &repo, "one").await;
    let (b, b_tree) = agent(&mut rig, &repo, "two").await;
    for tree in [&a_tree, &b_tree] {
        change(tree, "code.rs", 5);
    }
    edited(&mut rig, &[&a, &b]).await;
    let found = cards(&mut rig, "a card", count(1)).await;
    let id = found[0]["id"].clone();
    let quiet = |scope: &str| json!({"id": id, "scope": scope});
    let now = rig.ok("collisions.quiet", quiet("pair")).await;
    assert_eq!(now[0]["quiet"], true, "{now}");
    assert!(rig.session(&a).await.get("collisions").is_none());

    // A third agent is not one of the pair; "never for this file" covers it too.
    let (c, c_tree) = agent(&mut rig, &repo, "three").await;
    change(&c_tree, "code.rs", 5);
    edited(&mut rig, &[&c]).await;
    cards(&mut rig, "three sides", |x| {
        x[0]["sides"].as_array().is_some_and(|s| s.len() == 3) && x[0]["quiet"] == false
    })
    .await;
    let now = rig.ok("collisions.quiet", quiet("file")).await;
    assert_eq!(now[0]["quiet"], true, "{now}");

    // Also after a restart of Core.
    rig.stop_core().await;
    rig.start_core().await;
    edited(&mut rig, &[&a, &b, &c]).await;
    let found = cards(&mut rig, "the card again", count(1)).await;
    assert_eq!(found[0]["quiet"], true);
    let now = rig.ok("collisions.quiet", quiet("undo")).await;
    assert_eq!(now[0]["quiet"], false, "{now}");
    let gone = json!({"id": "nothing", "scope": "undo"});
    assert_eq!(rig.err("collisions.quiet", gone).await.0, -32001);
}

/// A look that fails is made again, though the agent writes nothing more.
#[tokio::test(flavor = "multi_thread")]
async fn a_failed_look_is_made_again() {
    let mut rig = rig().await;
    let repo = repo(&rig);
    let (a, a_tree) = agent(&mut rig, &repo, "one").await;
    let (b, b_tree) = agent(&mut rig, &repo, "two").await;
    for tree in [&a_tree, &b_tree] {
        change(tree, "code.rs", 5);
    }
    // The base is not there for this look.
    git(&repo, &["branch", "-m", "main", "away"]);
    edited(&mut rig, &[&a, &b]).await;
    for _ in 0..200 {
        let notes = rig.ok("collisions.notes", Value::Null).await;
        if notes.as_array().unwrap().len() == 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    git(&repo, &["branch", "-m", "away", "main"]);
    later(&rig, 3);
    cards(&mut rig, "a card", count(1)).await;
}

/// Git merges lines added after one line with a change of the line before it, not of the next.
#[tokio::test(flavor = "multi_thread")]
async fn added_lines_next_to_a_change_merge_as_git_merges_them() {
    let mut rig = rig().await;
    let repo = repo(&rig);
    let (a, a_tree) = agent(&mut rig, &repo, "one").await;
    let (b, b_tree) = agent(&mut rig, &repo, "two").await;
    let code = a_tree.join("code.rs");
    let text = std::fs::read_to_string(&code).unwrap();
    std::fs::write(&code, text.replace("line 5\n", "line 5\nadded\n")).unwrap();
    change(&b_tree, "code.rs", 4);
    edited(&mut rig, &[&a, &b]).await;
    let found = cards(&mut rig, "a card", count(1)).await;
    assert_eq!(found[0]["lines"], "apart", "{found}");

    change(&b_tree, "code.rs", 6);
    edited(&mut rig, &[&b]).await;
    cards(&mut rig, "colliding", |c| c[0]["lines"] == "collide").await;
}

/// A file that cannot be understood may hold the owner's choices: it is kept beside the new one.
#[tokio::test(flavor = "multi_thread")]
async fn a_broken_file_is_not_written_over() {
    use std::os::unix::fs::PermissionsExt;
    let mut rig = rig().await;
    let repo = repo(&rig);
    let file = rig.cfg.data_dir.join("collisions.json");
    rig.stop_core().await;
    std::fs::write(&file, "{\"files\": [\"half").unwrap();
    rig.start_core().await;
    let (a, a_tree) = agent(&mut rig, &repo, "one").await;
    let (b, b_tree) = agent(&mut rig, &repo, "two").await;
    for tree in [&a_tree, &b_tree] {
        change(tree, "code.rs", 5);
    }
    edited(&mut rig, &[&a, &b]).await;
    let found = cards(&mut rig, "a card", count(1)).await;
    let params = json!({"id": found[0]["id"], "scope": "file"});
    rig.ok("collisions.quiet", params).await;
    let aside = rig.cfg.data_dir.join("collisions.json.broken");
    assert_eq!(
        std::fs::read_to_string(aside).unwrap(),
        "{\"files\": [\"half"
    );
    let mode = std::fs::metadata(&file).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
}
