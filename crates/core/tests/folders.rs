//! More than one folder per session (docs/workspaces.md, Part 2) against the engine, real git and
//! real processes of a fake agent. Nothing here touches the real home or accounts.

mod common;
use common::direct::*;
use common::Client;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;
use switchyard_proto::{error_code, Launch};

const RETRY: &str = "Retry the same call now.";

fn git(dir: &Path, args: &[&str]) {
    let mut command = Command::new("git");
    command.current_dir(dir).args(args);
    switchyard_proto::process::close_inherited_fds(&mut command);
    let out = command.output().unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// A repository next to the workspace, the kind of folder an agent may need.
fn make_repo(path: &Path) -> PathBuf {
    std::fs::create_dir_all(path).unwrap();
    git(path, &["init", "-q", "--initial-branch=main"]);
    git(path, &["config", "user.email", "t@example.com"]);
    git(path, &["config", "user.name", "t"]);
    std::fs::write(path.join("a.txt"), "a\n").unwrap();
    git(path, &["add", "."]);
    git(path, &["commit", "-q", "-m", "init"]);
    std::fs::canonicalize(path).unwrap()
}

/// An agent at work in its terminal.
async fn working(rig: &mut Rig, extra: Value) -> (String, Yard) {
    let s = rig.scratch(extra).await;
    let id = id_of(&s);
    let yard = rig.yard(&id).await;
    if s["agent"] == "codex" {
        codex_conversation(rig, &id);
    }
    rig.event(
        &id,
        "UserPromptSubmit",
        json!({"prompt": "x", "session_id": "conv-1"}),
    )
    .await;
    (id, yard)
}

/// What a real Codex has written by the time it reports its first event.
fn codex_conversation(rig: &Rig, id: &str) {
    let dir = codex_home(rig, id).join("sessions/2026/01/02");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("rollout-2026-01-02T03-04-05-conv-1.jsonl"), "{}").unwrap();
}

fn codex_home(rig: &Rig, id: &str) -> PathBuf {
    rig.cfg
        .data_dir
        .join("sessions")
        .join(id)
        .join(".switchyard")
}

/// The Codex profile the newest launch was built with.
fn codex_profile_text(rig: &Rig, id: &str) -> String {
    std::fs::read_dir(codex_home(rig, id))
        .unwrap()
        .flatten()
        .find(|e| e.file_name().to_string_lossy().ends_with(".config.toml"))
        .map(|e| std::fs::read_to_string(e.path()).unwrap())
        .unwrap_or_default()
}

/// A list of the sandbox that the newest launch of a Claude agent was built with.
fn sandbox_list(rig: &Rig, id: &str, key: &str) -> Vec<String> {
    let path = codex_home(rig, id).join("claude-settings.json");
    let settings: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    settings["sandbox"]["filesystem"][key]
        .as_array()
        .map(|a| a.iter().map(|d| d.as_str().unwrap().to_string()).collect())
        .unwrap_or_default()
}

/// The agent was started again with its conversation, and this is what it was told.
fn told(launch: &Launch) -> String {
    assert!(
        launch.argv.iter().any(|a| a == "--resume" || a == "resume"),
        "with its conversation: {:?}",
        launch.argv
    );
    let at = launch.argv.iter().position(|a| a == "--");
    at.map(|at| launch.argv[at + 1].clone()).unwrap_or_default()
}

/// The pending approval a command asked for.
async fn pending(rig: &mut Rig, id: &str, verdict: &Value) -> Value {
    assert_eq!(verdict["mode"], "ask", "{verdict}");
    let list = rig.ok("approvals.list", json!({"session_id": id})).await;
    let found = list.as_array().unwrap().iter();
    let mut found = found.filter(|a| a["id"] == verdict["approval_id"]);
    found.next().cloned().unwrap()
}

fn open_folder(approval: &Value) -> Value {
    json!({"id": approval["id"], "decision": "session", "answered_from": "app", "open_folder": true})
}

/// Asks to write one file in `repo` and decides it the way an owner opening the folder would.
async fn open_through_an_approval(rig: &mut Rig, id: &str, repo: &Path) {
    let verdict = rig
        .bash(id, &format!("touch {}/new.txt", repo.display()))
        .await;
    let approval = pending(rig, id, &verdict).await;
    rig.ok("approvals.decide", open_folder(&approval)).await;
}

// ---------- the approval and its decision ----------

#[tokio::test]
async fn an_outside_write_offers_its_repository_and_opening_it_allows_the_whole_folder() {
    let mut rig = rig().await;
    let repo = make_repo(&rig.root.join("other-repo"));
    std::fs::write(repo.join("wip.txt"), "uncommitted").unwrap();
    let sibling = make_repo(&rig.root.join("sibling-repo"));
    let (id, yard) = working(&mut rig, json!({})).await;

    // a file that does not exist yet, in a folder that does not exist yet
    let verdict = rig
        .bash(&id, &format!("touch {}/deep/er/new.txt", repo.display()))
        .await;
    let approval = pending(&mut rig, &id, &verdict).await;
    let offered = &approval["folder"];
    let shown = repo.display().to_string();
    for (field, value) in [
        ("path", json!(shown)),
        ("shown_path", json!(shown)),
        ("name", json!("other-repo")),
        ("is_repo", json!(true)),
        ("dirty", json!(true)),
        ("about", Value::Null),
    ] {
        assert_eq!(offered[field], value, "{field}: {approval}");
    }
    let access = offered["access"].as_str().unwrap();
    for words in [
        "full access",
        &shown,
        "for this session",
        "delete",
        "git hooks",
    ] {
        assert!(access.contains(words), "{words}: {access}");
    }
    rig.ok("approvals.decide", open_folder(&approval)).await;

    // in its own terminal the agent is started again with its conversation and told to retry; its
    // sandbox has the folder
    let folder = repo.display().to_string();
    let message = told(&yard.start_number(2).await);
    assert!(
        message.contains(RETRY) && message.contains(&folder),
        "{message}"
    );
    assert!(sandbox_list(&rig, &id, "allowWrite").contains(&folder));
    // that was no interruption and no end
    assert_eq!(*yard.causes.lock().unwrap(), ["restart"]);
    let now = rig.wait_terminal(&id, "elsewhere").await;
    assert_eq!(now["state"], "running", "{now}");
    assert!(now.get("interruption").is_none(), "{now}");
    let held_back = sandbox_list(&rig, &id, "denyWrite");
    assert!(
        !held_back.iter().any(|e| e.contains("other-repo")),
        "{held_back:?}"
    );
    let gaps = rig.session(&id).await["known_gaps"].to_string();
    assert!(gaps.contains("full access"), "{gaps}");
    assert!(
        !sandbox_list(&rig, &id, "allowWrite")
            .iter()
            .any(|e| e.contains("sibling-repo")),
        "exactly that folder"
    );
    assert_eq!(rig.session(&id).await["extra_folders"], json!([folder]));

    // the retried call and a second file there are not asked about; a sibling still is
    for command in [
        format!("touch {folder}/deep/er/new.txt"),
        format!("echo x > {folder}/src/second.txt"),
    ] {
        assert_eq!(rig.bash(&id, &command).await["mode"], "allow", "{command}");
    }
    let outside = rig
        .bash(&id, &format!("touch {}/new.txt", sibling.display()))
        .await;
    assert_eq!(outside["mode"], "ask", "{outside}");
    // nothing in it is held back, and nothing there asks again
    for command in [
        format!("touch {folder}/.claude/settings.json"),
        format!("echo '{{}}' > {folder}/.mcp.json"),
        format!("echo x > {folder}/.git/hooks/pre-commit"),
        format!("echo x >> {folder}/.git/config"),
        format!("git -C {folder} reset --hard"),
        format!("rm -rf {folder}"),
    ] {
        assert_eq!(rig.bash(&id, &command).await["mode"], "allow", "{command}");
    }
    // pushing from it still asks: the session owns no branch there
    let push = rig
        .ok(
            "hook.check",
            json!({"session_id": id, "tool_name": "Bash", "cwd": folder,
                   "tool_input": {"command": "git push origin main"}}),
        )
        .await;
    assert_ne!(push["mode"], "allow", "{push}");
}

#[tokio::test]
async fn a_session_decision_without_open_folder_still_means_exactly_that_file() {
    let mut rig = rig().await;
    let repo = make_repo(&rig.root.join("other-repo"));
    // Only Claude's file tools can be allowed one file, and only while some folder is open.
    let open = make_repo(&rig.root.join("open-repo"));
    let (id, yard) = working(&mut rig, json!({"extra_folders": [open]})).await;
    let file = repo.join("one.txt");
    let verdict = write_tool(&mut rig, &id, "Write", &file).await;
    let approval = pending(&mut rig, &id, &verdict).await;
    assert!(approval["folder"].is_object(), "offered all the same");
    rig.ok(
        "approvals.decide",
        json!({"id": approval["id"], "decision": "session", "answered_from": "app"}),
    )
    .await;
    // nothing is started again and no folder is opened
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert_eq!(yard.starts(), 1);
    assert_eq!(rig.session(&id).await["extra_folders"], json!([open]));
    assert!(!sandbox_list(&rig, &id, "allowWrite")
        .iter()
        .any(|e| e.contains("other-repo")));
    assert_eq!(
        write_tool(&mut rig, &id, "Write", &file).await["mode"],
        "allow",
        "that exact file"
    );
    let other = write_tool(&mut rig, &id, "Write", &repo.join("two.txt")).await;
    assert_eq!(other["mode"], "ask", "another file is another question");
}

/// The hook could say yes to one file, but the sandbox around the command would refuse the write.
#[tokio::test]
async fn a_shell_command_outside_can_only_be_allowed_the_whole_folder() {
    let mut rig = rig().await;
    let repo = make_repo(&rig.root.join("other-repo"));
    let open = make_repo(&rig.root.join("open-repo"));
    for agent in ["claude", "codex"] {
        for folders in [json!([]), json!([open])] {
            let ask = json!({"agent": agent, "extra_folders": folders});
            let (id, _yard) = working(&mut rig, ask).await;
            let case = format!("{agent} with {folders}");
            let command = format!("touch {}/one.txt", repo.display());
            let verdict = rig.bash(&id, &command).await;
            let approval = pending(&mut rig, &id, &verdict).await;
            assert_eq!(approval["folder"]["only_whole_folder"], true, "{case}");
            assert_eq!(verdict["no_dialog"], Value::Null, "its hook waits: {case}");
            for decision in ["once", "session"] {
                let answer =
                    json!({"id": approval["id"], "decision": decision, "answered_from": "app"});
                let code = rig.err("approvals.decide", answer).await.0;
                assert_eq!(code, error_code::INVALID_PARAMS, "{decision}, {case}");
            }
        }
    }
}

/// A command's hook waits for the answer, a file tool's does not: they are not one question, and
/// only the one nobody waits for outlives the turn.
#[tokio::test]
async fn the_question_of_a_shell_command_is_its_own_and_ends_with_the_turn() {
    let mut rig = rig().await;
    let repo = make_repo(&rig.root.join("other-repo"));
    let (id, _yard) = working(&mut rig, json!({"first_prompt": "x"})).await;
    let command = format!("touch {}/one.txt", repo.display());
    let shell = rig.bash(&id, &command).await;
    pending(&mut rig, &id, &shell).await;
    let file = write_tool(&mut rig, &id, "Write", &repo.join("two.txt")).await;
    assert_ne!(file["approval_id"], shell["approval_id"]);

    rig.event(&id, "Stop", json!({})).await;
    let decision = pending(&mut rig, &id, &shell).await["decision"].clone();
    assert_eq!(decision, "deny", "the command is not made any more");
    let decision = pending(&mut rig, &id, &file).await["decision"].clone();
    assert_eq!(decision, Value::Null, "still waits for the owner");
}

#[tokio::test]
async fn open_folder_needs_session_and_an_approval_that_has_a_folder() {
    let mut rig = rig().await;
    let repo = make_repo(&rig.root.join("other-repo"));
    let (id, _yard) = working(&mut rig, json!({})).await;
    let with_folder = rig
        .bash(&id, &format!("touch {}/one.txt", repo.display()))
        .await;
    let with_folder = pending(&mut rig, &id, &with_folder).await;
    let without = rig.bash(&id, "curl https://nofolder.example/x").await;
    let without = pending(&mut rig, &id, &without).await;
    assert!(without["folder"].is_null());
    for (approval, decision) in [
        (&with_folder, "once"),
        (&with_folder, "deny"),
        (&without, "session"),
    ] {
        let (code, _) = rig
            .err(
                "approvals.decide",
                json!({"id": approval["id"], "decision": decision, "answered_from": "app",
                       "open_folder": true}),
            )
            .await;
        assert_eq!(code, error_code::INVALID_PARAMS, "{decision}");
    }
    assert_eq!(rig.session(&id).await["extra_folders"], Value::Null);
}

#[tokio::test]
async fn a_compound_command_with_other_gated_parts_offers_no_folder() {
    let mut rig = rig().await;
    let repo = make_repo(&rig.root.join("other-repo"));
    let (id, _yard) = working(&mut rig, json!({})).await;
    for command in [
        format!(
            "touch {}/a.txt && curl https://other.example/x",
            repo.display()
        ),
        format!("touch {}/a.txt {}/b.txt", repo.display(), repo.display()),
    ] {
        let v = rig.bash(&id, &command).await;
        let approval = pending(&mut rig, &id, &v).await;
        assert!(approval["folder"].is_null(), "{command}: {approval}");
    }
}

#[tokio::test]
async fn every_folder_the_owner_names_is_opened_except_switchyards_own_places() {
    let mut rig = rig().await;
    let home = rig.cfg.home.clone();
    for dir in [".ssh", ".claude/skills", "Documents"] {
        std::fs::create_dir_all(home.join(dir)).unwrap();
    }
    make_repo(&rig.root.join("projects/a"));
    let to_data = rig.root.join("alias-to-data");
    std::os::unix::fs::symlink(&rig.cfg.data_dir, &to_data).unwrap();
    let data = rig.cfg.data_dir.clone();
    std::fs::create_dir_all(data.join("sessions")).unwrap();
    for folder in [
        data.clone(),
        data.join("sessions"),
        to_data,
        rig.cfg.agent_socket_dir.clone(),
        PathBuf::from("relative/folder"),
        home.join("does-not-exist"),
    ] {
        let (code, _) = rig
            .err(
                "sessions.create",
                json!({"workspace": {"kind": "scratch"}, "extra_folders": [folder]}),
            )
            .await;
        assert_eq!(code, error_code::INVALID_PARAMS, "{}", folder.display());
    }
    for folder in [
        home.clone(),
        home.join(".ssh"),
        home.join(".claude/skills"),
        rig.root.join("projects"),
        rig.root.clone(),
    ] {
        let folder = std::fs::canonicalize(folder).unwrap();
        let (id, _yard) = working(&mut rig, json!({"extra_folders": [folder]})).await;
        let command = format!("touch {}/x", folder.display());
        assert_eq!(rig.bash(&id, &command).await["mode"], "allow", "{command}");
        // above Switchyard's own places everything opens except them
        let command = format!("touch {}/x", data.display());
        assert_eq!(rig.bash(&id, &command).await["mode"], "block", "{command}");
        if folder == std::fs::canonicalize(&rig.root).unwrap() {
            let denied = sandbox_list(&rig, &id, "denyWrite");
            for own in [&data, &rig.cfg.agent_socket_dir, &rig.cfg.socket_path] {
                assert!(denied.contains(&own.display().to_string()), "{denied:?}");
            }
        }
    }
}

#[tokio::test]
async fn the_approval_names_a_special_folder_and_shows_hidden_characters() {
    let mut rig = rig().await;
    let home = std::fs::canonicalize(&rig.cfg.home).unwrap();
    std::fs::create_dir_all(home.join(".ssh")).unwrap();
    let tricky = make_repo(&rig.root.join("ab\u{202e}cd"));
    let (id, _yard) = working(&mut rig, json!({})).await;

    let v = rig
        .bash(&id, &format!("touch {}/loose.txt", home.display()))
        .await;
    let folder = pending(&mut rig, &id, &v).await["folder"].clone();
    assert_eq!(folder["path"], home.display().to_string());
    let about = folder["about"].as_str().unwrap();
    assert!(about.contains("home folder"), "{about}");
    // "Allow sam for this session" would read as a person's name
    assert_eq!(folder["name"], "home folder");
    let v = rig.bash(&id, "touch /switchyard-test-file").await;
    let folder = pending(&mut rig, &id, &v).await["folder"].clone();
    assert_eq!(
        (&folder["path"], &folder["name"]),
        (&json!("/"), &json!("whole computer"))
    );

    let v = rig
        .bash(&id, &format!("touch '{}/x'", tricky.display()))
        .await;
    let approval = pending(&mut rig, &id, &v).await;
    let folder = &approval["folder"];
    assert_eq!(folder["path"], tricky.display().to_string(), "exact");
    assert_eq!(folder["name"], "ab\\u{202e}cd");
    assert!(!folder["shown_path"].to_string().contains('\u{202e}'));
    assert!(!folder["access"].to_string().contains('\u{202e}'));
    assert!(!approval["detail"].to_string().contains('\u{202e}'));
}

#[tokio::test]
async fn a_folder_that_is_refused_when_decided_is_not_opened() {
    let mut rig = rig().await;
    let repo = make_repo(&rig.root.join("other-repo"));
    let (id, _yard) = working(&mut rig, json!({})).await;
    let verdict = rig
        .bash(&id, &format!("touch {}/new.txt", repo.display()))
        .await;
    let approval = pending(&mut rig, &id, &verdict).await;
    // between the question and the answer the folder becomes a link to the owner's secrets
    let moved = rig.root.join("moved");
    std::fs::rename(&repo, &moved).unwrap();
    std::fs::create_dir_all(rig.cfg.home.join(".ssh")).unwrap();
    std::os::unix::fs::symlink(rig.cfg.home.join(".ssh"), &repo).unwrap();
    let (code, _) = rig.err("approvals.decide", open_folder(&approval)).await;
    assert!(
        code == error_code::INVALID_PARAMS || code == error_code::CONFLICT,
        "{code}"
    );
    assert_eq!(rig.session(&id).await["extra_folders"], Value::Null);
}

// ---------- creating, resuming, restarting ----------

#[tokio::test]
async fn folders_asked_for_at_creation_are_named_in_the_first_prompt_and_in_the_sandbox() {
    let mut rig = rig().await;
    let repo = make_repo(&rig.root.join("other-repo"));
    let s = rig
        .scratch(json!({"extra_folders": [repo, repo], "first_prompt": "do the thing"}))
        .await;
    let folder = repo.display().to_string();
    assert_eq!(s["extra_folders"], json!([folder]), "once, resolved");
    let id = id_of(&s);
    let argv = rig.yard(&id).await.launch().argv.join("\n");
    assert!(argv.contains(&folder), "{argv}");
    assert!(
        argv.contains("branch before you change another repository"),
        "{argv}"
    );
    assert!(argv.contains("asks the owner once"), "{argv}");
    assert!(sandbox_list(&rig, &id, "allowWrite").contains(&folder));
}

/// What the switch "Allow all folders" of the new agent form sends.
#[tokio::test]
async fn a_session_created_with_the_root_folder_is_asked_about_no_folder() {
    for agent in ["claude", "codex"] {
        let mut rig = rig().await;
        let repo = make_repo(&rig.root.join("other-repo"));
        let ssh = std::fs::canonicalize(&rig.cfg.home).unwrap().join(".ssh");
        std::fs::create_dir_all(&ssh).unwrap();
        let data = std::fs::canonicalize(&rig.cfg.data_dir).unwrap();
        let (id, _yard) = working(&mut rig, json!({"extra_folders": ["/"], "agent": agent})).await;
        assert_eq!(rig.session(&id).await["extra_folders"], json!(["/"]));
        for command in [
            format!("touch {}/new.txt", repo.display()),
            format!("rm -rf {}/old", repo.display()),
            format!("cat {}/config", ssh.display()),
        ] {
            let verdict = rig.bash(&id, &command).await;
            assert_eq!(verdict["mode"], "allow", "{agent}: {command}: {verdict}");
        }
        if agent == "claude" {
            let verdict = write_tool(&mut rig, &id, "Write", &repo.join("b.txt")).await;
            assert_eq!(verdict["mode"], "allow", "{verdict}");
            assert!(!refuses_outside_writes(&rig, &id));
        }
        // its own workspace has no rules of its own then
        for command in [
            "cat .env",
            "echo x > .git/hooks/pre-commit",
            "git config core.hooksPath hooks",
            "echo {} > .claude/settings.json",
        ] {
            let verdict = rig.bash(&id, command).await;
            assert_eq!(verdict["mode"], "allow", "{agent}: {command}: {verdict}");
        }
        // Switchyard's own data is no exception either: the owner opened everything
        for command in [
            format!("touch {}/x", data.display()),
            format!("rm -rf {}", data.display()),
        ] {
            let verdict = rig.bash(&id, &command).await;
            assert_eq!(verdict["mode"], "allow", "{agent}: {command}: {verdict}");
        }
        // and the sandbox closes no path that the hook lets through
        if agent == "claude" {
            for key in ["denyRead", "denyWrite"] {
                assert_eq!(sandbox_list(&rig, &id, key), Vec::<String>::new(), "{key}");
            }
            let path = codex_home(&rig, &id).join("claude-settings.json");
            let settings: Value =
                serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
            assert_eq!(settings["permissions"]["deny"], json!([]));
        } else {
            let profile = codex_profile_text(&rig, &id);
            assert!(profile.contains("\n\"/\" = \"write\"\n"), "{profile}");
            for closed in ["= \"deny\"", "= \"read\""] {
                assert!(!profile.contains(closed), "{closed}: {profile}");
            }
        }
    }
}

#[tokio::test]
async fn an_opened_folder_survives_a_core_restart_and_a_lost_terminal() {
    let mut rig = rig().await;
    let repo = make_repo(&rig.root.join("other-repo"));
    let (id, yard) = working(&mut rig, json!({})).await;
    open_through_an_approval(&mut rig, &id, &repo).await;
    let folder = repo.display().to_string();
    yard.start_number(2).await;

    // The terminal goes on while Core is away, and nothing is done twice when it is back.
    let cli = yard.vanish().await;
    rig.stop_core().await;
    rig.start_core().await;
    let mut conn = adopt(&rig, &id, &yard.launch(), &cli).await;
    assert_eq!(rig.session(&id).await["extra_folders"], json!([folder]));
    assert_eq!(
        rig.bash(&id, &format!("touch {folder}/after-restart.txt"))
            .await["mode"],
        "allow"
    );
    let pushed = tokio::time::timeout(Duration::from_millis(800), conn.recv_forever()).await;
    assert!(pushed.is_err(), "nothing was left to do: {pushed:?}");
    // the terminal is lost: the agent resumes with the folder still open
    drop((conn, cli));
    rig.wait_terminal(&id, "none").await;
    std::fs::remove_file(codex_home(&rig, &id).join("claude-settings.json")).unwrap();
    told(&rig.yard(&id).await.launch());
    assert!(sandbox_list(&rig, &id, "allowWrite").contains(&folder));
}

#[tokio::test]
async fn a_folder_replaced_by_a_link_before_a_resume_is_not_opened_and_is_a_known_gap() {
    let mut rig = rig().await;
    let repo = make_repo(&rig.root.join("other-repo"));
    let (id, yard) = working(&mut rig, json!({})).await;
    open_through_an_approval(&mut rig, &id, &repo).await;
    let folder = repo.display().to_string();
    yard.start_number(2).await;
    assert!(sandbox_list(&rig, &id, "allowWrite").contains(&folder));

    // the folder is replaced by a link to somewhere else, then the terminal is lost
    let elsewhere = rig.root.join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::fs::remove_dir_all(&repo).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &repo).unwrap();
    // the hook does not trust it from this moment
    let v = rig.bash(&id, &format!("touch {folder}/x.txt")).await;
    assert_eq!(v["mode"], "ask", "{v}");
    yard.close_terminal();
    yard.ended().await;
    told(&rig.yard(&id).await.launch());
    assert!(!sandbox_list(&rig, &id, "allowWrite").contains(&folder));
    let after = rig.session(&id).await;
    let gaps = after["known_gaps"].to_string();
    assert!(
        gaps.contains(&folder) && gaps.contains("closed now"),
        "{gaps}"
    );
    assert!(
        !sandbox_list(&rig, &id, "allowWrite")
            .iter()
            .any(|e| e.contains("elsewhere")),
        "the link's target is not opened either"
    );
}

#[tokio::test]
async fn discarding_a_session_leaves_its_extra_folders_alone() {
    let mut rig = rig().await;
    let repo = make_repo(&rig.root.join("other-repo"));
    let s = rig.scratch(json!({"extra_folders": [repo]})).await;
    std::fs::write(repo.join("mine.txt"), "keep").unwrap();
    let _yard = rig.yard(&id_of(&s)).await;
    rig.ok("sessions.discard", json!({"id": s["id"]})).await;
    assert!(!Path::new(s["path"].as_str().unwrap()).exists());
    assert_eq!(
        std::fs::read_to_string(repo.join("mine.txt")).unwrap(),
        "keep"
    );
    assert!(repo.join(".git").exists());
}

// ---------- the gate, Codex, the agent's socket ----------

#[tokio::test]
async fn the_plan_gate_stays_closed_in_extra_folders_until_the_plan_is_approved() {
    let mut rig = rig().await;
    let repo = make_repo(&rig.root.join("other-repo"));
    let folder = repo.display().to_string();
    let s = rig
        .scratch(json!({"extra_folders": [repo], "first_prompt": "go", "plan_first": true}))
        .await;
    let id = s["id"].as_str().unwrap().to_string();
    assert_eq!(s["state"], "planning");
    let v = rig.bash(&id, &format!("touch {folder}/early.txt")).await;
    assert_eq!(v["mode"], "block", "{v}");

    // Codex: read-only until the plan is approved, then the folder is writable
    let (c, yard) = working(
        &mut rig,
        json!({"agent": "codex", "extra_folders": [repo], "first_prompt": "go", "plan_first": true}),
    )
    .await;
    let line = format!("\"{folder}\" = \"write\"");
    let profile = codex_profile_text(&rig, &c);
    assert!(!profile.contains(&line), "{profile}");
    rig.event(&c, "Stop", json!({"last_assistant_message": "# Plan"}))
        .await;
    rig.wait_for(&c, "plan ready", |s| s["waiting_reason"] == "plan_ready")
        .await;
    rig.ok("sessions.approve_plan", json!({"id": c})).await;
    yard.start_number(2).await;
    let profile = codex_profile_text(&rig, &c);
    assert!(profile.contains(&line), "{profile}");
}

#[tokio::test]
async fn codex_asks_in_words_and_gets_the_folder_through_its_profile() {
    let mut rig = rig().await;
    let repo = make_repo(&rig.root.join("other-repo"));
    let folder = repo.display().to_string();
    let (id, yard) = working(&mut rig, json!({"agent": "codex", "first_prompt": "x"})).await;
    open_through_an_approval(&mut rig, &id, &repo).await;
    let line = format!("\"{folder}\" = \"write\"");
    let message = told(&yard.start_number(2).await);
    assert!(message.contains(RETRY), "{message}");
    let profile = codex_profile_text(&rig, &id);
    assert!(profile.contains(&line), "{profile}");
    let held_back =
        |l: &&str| l.contains(&folder) && (l.ends_with("= \"read\"") || l.ends_with("= \"deny\""));
    assert_eq!(profile.lines().find(held_back), None, "{profile}");
    assert_eq!(
        rig.bash(&id, &format!("touch {folder}/new.txt")).await["mode"],
        "allow"
    );
}

#[tokio::test]
async fn the_agents_own_socket_can_neither_decide_an_approval_nor_open_a_folder() {
    let mut rig = rig().await;
    let repo = make_repo(&rig.root.join("other-repo"));
    let (id, yard) = working(&mut rig, json!({})).await;
    let verdict = rig
        .bash(&id, &format!("touch {}/new.txt", repo.display()))
        .await;
    let approval = pending(&mut rig, &id, &verdict).await;
    let mut agent = agent_of(&yard).await;
    for (method, params) in [
        (
            "approvals.decide",
            json!({"id": approval["id"], "decision": "session", "answered_from": "terminal",
                   "open_folder": true}),
        ),
        (
            "sessions.create",
            json!({"workspace": {"kind": "scratch"}, "extra_folders": [repo]}),
        ),
        ("sessions.retry", json!({"id": id})),
    ] {
        let r = agent.call(2, method, params).await;
        assert_eq!(
            r["error"]["code"],
            error_code::POLICY_DENIED,
            "{method}: {r}"
        );
    }
    assert_eq!(rig.session(&id).await["extra_folders"], Value::Null);
}

#[tokio::test]
async fn a_second_open_folder_for_the_same_folder_during_the_restart_neither_fails_oddly_nor_repeats_it(
) {
    let mut rig = rig().await;
    let repo = make_repo(&rig.root.join("other-repo"));
    let (id, yard) = working(&mut rig, json!({})).await;
    let mut approvals = Vec::new();
    for name in ["a.txt", "b.txt"] {
        let v = rig
            .bash(&id, &format!("touch {}/{name}", repo.display()))
            .await;
        approvals.push(pending(&mut rig, &id, &v).await);
    }
    rig.ok("approvals.decide", open_folder(&approvals[0])).await;
    // right away, before the restart has finished
    let r = rig
        .client
        .call(3, "approvals.decide", open_folder(&approvals[1]))
        .await;
    if let Some(error) = r.get("error") {
        let code = error["code"].as_i64().unwrap();
        assert!(
            code == error_code::CONFLICT,
            "only a plain conflict is acceptable: {r}"
        );
    }
    assert!(told(&yard.start_number(2).await).contains(RETRY));
    let folder = repo.display().to_string();
    assert_eq!(rig.session(&id).await["extra_folders"], json!([folder]));
    let count = sandbox_list(&rig, &id, "allowWrite")
        .iter()
        .filter(|e| **e == folder)
        .count();
    assert_eq!(count, 1);
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert_eq!(yard.starts(), 2, "one restart brings the folder once");
}

#[tokio::test]
async fn a_second_agent_in_a_folder_is_allowed_and_the_owner_is_told_who_else_is_there() {
    let mut rig = rig().await;
    let repo = make_repo(&rig.root.join("shared-repo"));
    let first = rig
        .ok(
            "sessions.create",
            json!({"workspace": {"kind": "folder", "path": repo}, "name": "Fix the login"}),
        )
        .await;
    assert!(first.get("other_agents").is_none(), "{first}");
    let first_id = first["id"].as_str().unwrap().to_string();
    rig.wait_for(&first_id, "prepared", |s| s["state"] != "preparing")
        .await;
    let second = rig
        .ok(
            "sessions.create",
            json!({"workspace": {"kind": "folder", "path": repo}, "name": "Other"}),
        )
        .await;
    assert_eq!(second["other_agents"], json!(["Fix the login"]));
    // the first agent's workspace may also be an extra folder of a third session, said the same
    let third = rig
        .ok(
            "sessions.create",
            json!({"workspace": {"kind": "scratch"}, "extra_folders": [repo], "name": "Third"}),
        )
        .await;
    let names = third["other_agents"].as_array().unwrap();
    assert!(names.contains(&json!("Fix the login")), "{third}");
    // an approval for writing in a folder another agent works in names that agent
    let id = third["id"].as_str().unwrap().to_string();
    let other_repo = make_repo(&rig.root.join("held-elsewhere"));
    let holder = rig
        .ok(
            "sessions.create",
            json!({"workspace": {"kind": "folder", "path": other_repo}, "name": "Holder"}),
        )
        .await;
    let _ = holder;
    rig.wait_for(&id, "prepared", |s| s["state"] != "preparing")
        .await;
    let v = rig
        .bash(&id, &format!("touch {}/x.txt", other_repo.display()))
        .await;
    let approval = pending(&mut rig, &id, &v).await;
    assert_eq!(
        approval["folder"]["other_agents"],
        json!(["Holder"]),
        "{approval}"
    );
}

#[tokio::test]
async fn a_folder_added_before_core_stopped_but_never_restarted_for_is_restarted_for_at_start() {
    let mut rig = rig().await;
    let repo = make_repo(&rig.root.join("other-repo"));
    let (id, yard) = working(&mut rig, json!({})).await;
    open_through_an_approval(&mut rig, &id, &repo).await;
    let folder = repo.display().to_string();
    yard.start_number(2).await;
    let cli = yard.vanish().await;
    rig.stop_core().await;
    // as if Core had stopped right after adding the folder: the agent's sandbox lacks it
    let mut session = rig.store().get_session(&id).unwrap().unwrap();
    session.folders_in_agent.clear();
    rig.store().upsert_session(&session).unwrap();
    rig.start_core().await;
    let mut conn = adopt(&rig, &id, &yard.launch(), &cli).await;
    assert_eq!(conn.recv().await.unwrap()["method"], "restart");
    let r = conn.call(2, "runs.claim", json!({"session_id": id})).await;
    let launch: Launch = serde_json::from_value(r["result"].clone()).unwrap();
    assert!(told(&launch).contains(RETRY), "{:?}", launch.argv);
    assert_eq!(rig.session(&id).await["folders_in_agent"], json!([folder]));
}

/// Core stopped when the next launch was built and before the terminal had taken it: the folder is
/// noted as the agent's, but the agent that runs was started without it.
#[tokio::test]
async fn a_restart_that_core_did_not_live_to_see_is_made_up_for() {
    let mut rig = rig().await;
    let repo = make_repo(&rig.root.join("other-repo"));
    let (id, yard) = working(&mut rig, json!({})).await;
    let first = yard.launch();
    yard.ignore_core();
    tokio::time::sleep(Duration::from_millis(200)).await;
    open_through_an_approval(&mut rig, &id, &repo).await;
    let folder = json!([repo.display().to_string()]);
    rig.wait_for(&id, "built", |s| s["folders_in_agent"] == folder)
        .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let cli = yard.vanish().await;
    rig.stop_core().await;
    rig.start_core().await;
    let mut conn = adopt(&rig, &id, &first, &cli).await;
    let notice = conn.recv().await.unwrap();
    assert_eq!(notice["method"], "restart");
    assert_eq!(notice["params"]["generation"], first.generation, "{notice}");
    let r = conn.call(2, "runs.claim", json!({"session_id": id})).await;
    let launch: Launch = serde_json::from_value(r["result"].clone()).unwrap();
    assert!(told(&launch).contains(RETRY), "{:?}", launch.argv);
}

/// `yard run` finds the new Core again.
async fn adopt(rig: &Rig, id: &str, launch: &Launch, cli: &Cli) -> Client {
    let mut conn = Client::connect(&rig.cfg.socket_path).await;
    let run = json!({"session_id": id, "run_id": launch.run_id, "generation": launch.generation,
                     "pid": cli.pid(), "pgid": cli.pid(), "process_start_time": start_time(cli.pid())});
    let r = conn.call(1, "runs.adopt", run).await;
    assert!(r.get("error").is_none(), "{r}");
    conn
}

/// The agent's side: its own socket.
async fn agent_of(yard: &Yard) -> Client {
    Client::connect(Path::new(&yard.launch().env["SWITCHYARD_SOCKET"])).await
}

/// The call must not run in the old sandbox, and not twice: once now and once after the restart.
#[tokio::test]
async fn a_hook_that_waits_is_denied_when_the_folder_comes_with_a_restart() {
    let mut rig = rig().await;
    let repo = make_repo(&rig.root.join("other-repo"));
    for agent in ["claude", "codex"] {
        let extra = json!({"agent": agent, "first_prompt": "x"});
        let (id, yard) = working(&mut rig, extra).await;
        let call = json!({"session_id": id, "tool_name": "Bash", "cwd": "/w",
                          "tool_input": {"command": format!("touch {}/new.txt", repo.display())}});
        let asked = agent_of(&yard)
            .await
            .call(1, "hook.check", call.clone())
            .await;
        let approval = pending(&mut rig, &id, &asked["result"]).await;
        assert!(approval["folder"].is_object(), "{approval}");
        let mut hook = agent_of(&yard).await;
        let mut wait = call.clone();
        wait["wait_seconds"] = json!(60);
        hook.send(9, "hook.permission", wait).await;
        // It waits as long as the owner needs.
        let early = tokio::time::timeout(Duration::from_secs(3), hook.recv_forever()).await;
        assert!(early.is_err(), "{early:?}");
        assert!(rig.session(&id).await["waiting_reason"] == "approval");
        rig.ok("approvals.decide", open_folder(&approval)).await;
        let r = hook.recv_forever().await.unwrap();
        assert_eq!(r["result"]["answer"], "deny", "{r}");
        let said = r["result"]["message"].as_str().unwrap();
        assert!(said.contains("approved this call") && said.contains("not refused"));
        yard.start_number(2).await;
        let again = agent_of(&yard).await.call(1, "hook.check", call).await;
        assert_eq!(again["result"]["mode"], "allow", "{again}");
    }
}

/// Two calls wait at once and the owner answers one with a folder. The other one was not refused:
/// both its hook and the message after the restart say that it has to be made again.
#[tokio::test]
async fn a_second_call_that_waits_is_not_called_refused_when_the_agent_is_started_again() {
    let mut rig = rig().await;
    let repo = make_repo(&rig.root.join("other-repo"));
    let (id, yard) = working(&mut rig, json!({"first_prompt": "x"})).await;
    let write = format!("touch {}/new.txt", repo.display());
    let mut hooks = vec![];
    let mut approvals = vec![];
    for command in [write.as_str(), "curl https://second.example/x"] {
        let mut call = json!({"session_id": id, "tool_name": "Bash", "cwd": "/w",
                              "tool_input": {"command": command}});
        let asked = agent_of(&yard)
            .await
            .call(1, "hook.check", call.clone())
            .await;
        approvals.push(asked["result"]["approval_id"].clone());
        call["wait_seconds"] = json!(60);
        let mut hook = agent_of(&yard).await;
        hook.send(9, "hook.permission", call).await;
        hooks.push(hook);
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    rig.ok(
        "approvals.decide",
        json!({"id": approvals[0], "decision": "session", "answered_from": "app",
               "open_folder": true}),
    )
    .await;
    let r = hooks[1].recv_forever().await.unwrap();
    assert_eq!(r["result"]["answer"], "deny", "{r}");
    let said = r["result"]["message"].as_str().unwrap_or("nothing");
    assert!(said.contains("not refused"), "{r}");
    let message = told(&yard.start_number(2).await);
    assert!(message.contains(RETRY), "{message}");
    assert!(message.contains("Any other call"), "{message}");
}

/// `yard hook check` denies when Core has not answered within 5 s, and then nobody waits for the
/// owner's answer.
#[tokio::test]
async fn a_repository_that_is_slow_to_look_at_does_not_refuse_the_call() {
    let mut rig = rig().await;
    let repo = make_repo(&rig.root.join("other-repo"));
    // git has to read this whole file: the index has no size for it. It takes no space on disk.
    let big = std::fs::File::create(repo.join("big.bin")).unwrap();
    big.set_len(200 << 30).unwrap();
    let entry = "100644,e69de29bb2d1d6434b8b29ae775ad8c2e48c5391,big.bin";
    assert!(Command::new("git")
        .arg("-C")
        .arg(&repo)
        .args(["update-index", "--add", "--cacheinfo", entry])
        .status()
        .unwrap()
        .success());
    let (id, _yard) = working(&mut rig, json!({})).await;
    let started = std::time::Instant::now();
    let verdict = rig
        .bash(&id, &format!("touch {}/new.txt", repo.display()))
        .await;
    let took = started.elapsed();
    // Core's shutdown waits for that git.
    big.set_len(0).unwrap();
    assert_eq!(verdict["mode"], "ask", "{verdict}");
    let approval = pending(&mut rig, &id, &verdict).await;
    assert_eq!(approval["folder"]["dirty"], true, "not known is not clean");
    assert!(took > Duration::from_secs(1), "git was not slow: {took:?}");
    assert!(took < Duration::from_secs(4), "{took:?}");
}

/// The turn is over and no hook waits: the folder is opened already, so the agent is only told.
#[tokio::test]
async fn a_late_approval_for_a_folder_that_is_open_still_tells_the_agent_to_go_on() {
    let mut rig = rig().await;
    let repo = make_repo(&rig.root.join("other-repo"));
    let extra = json!({"agent": "codex", "first_prompt": "x"});
    let (id, yard) = working(&mut rig, extra).await;
    let verdict = rig
        .bash(&id, &format!("touch {}/late.txt", repo.display()))
        .await;
    let approval = pending(&mut rig, &id, &verdict).await;
    rig.event(&id, "Stop", json!({"session_id": "conv-1"}))
        .await;
    // As if another approval had opened it and the agent runs with it.
    let folder = repo.display().to_string();
    let mut session = rig.store().get_session(&id).unwrap().unwrap();
    session.extra_folders = vec![folder.clone()];
    session.folders_in_agent = vec![folder.clone()];
    rig.store().upsert_session(&session).unwrap();
    rig.ok("approvals.decide", open_folder(&approval)).await;
    let message = told(&yard.start_number(2).await);
    assert!(message.contains(RETRY) && message.contains(&folder));
}

#[tokio::test]
async fn a_repository_an_earlier_agent_finished_in_can_be_opened_for_another_agent() {
    let mut rig = rig().await;
    let repo = make_repo(&rig.root.join("my-repo"));
    let first = rig
        .ok(
            "sessions.create",
            json!({"workspace": {"kind": "folder", "path": repo}, "name": "Earlier"}),
        )
        .await;
    let first_id = first["id"].as_str().unwrap().to_string();
    rig.wait_for(&first_id, "prepared", |s| s["state"] != "preparing")
        .await;
    let steps = json!({"open_draft_pr": false, "comment_back": false,
                       "export_to_obsidian": false, "remove_worktree": false});
    rig.ok("sessions.finish", json!({"id": first_id, "steps": steps}))
        .await;
    assert!(matches!(
        rig.session(&first_id).await["state"].as_str(),
        Some("done" | "review")
    ));
    // by extra_folders
    let b = rig
        .ok(
            "sessions.create",
            json!({"workspace": {"kind": "scratch"}, "extra_folders": [repo]}),
        )
        .await;
    assert_eq!(b["extra_folders"], json!([repo.display().to_string()]));
    // by approval
    let id = rig.scratch(json!({})).await["id"]
        .as_str()
        .unwrap()
        .to_string();
    let v = rig
        .bash(&id, &format!("touch {}/new.txt", repo.display()))
        .await;
    let approval = pending(&mut rig, &id, &v).await;
    assert_eq!(approval["folder"]["path"], repo.display().to_string());
}

// ---------- Claude's file tools ----------

/// Runs a file tool that writes `path`, in the way Claude's hook reports it.
async fn write_tool(rig: &mut Rig, id: &str, tool: &str, path: &Path) -> Value {
    rig.ok(
        "hook.check",
        json!({"session_id": id, "tool_name": tool,
               "tool_input": {"file_path": path, "content": "x"}}),
    )
    .await
}

/// What the session's Claude is told about writes outside the workspace.
fn refuses_outside_writes(rig: &Rig, id: &str) -> bool {
    let file = codex_home(rig, id).join("claude-settings.json");
    let settings: Value = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
    settings["permissions"]["blockWritesOutsideWorkingDirectories"] == json!(true)
}

#[tokio::test]
async fn a_file_tool_outside_the_workspace_asks_for_the_folder_and_works_there_once_it_is_open() {
    let mut rig = rig().await;
    let repo = make_repo(&rig.root.join("other-repo"));
    let second = make_repo(&rig.root.join("second-repo"));
    let (id, yard) = working(&mut rig, json!({"first_prompt": "x"})).await;
    assert!(refuses_outside_writes(&rig, &id));

    let verdict = write_tool(&mut rig, &id, "Write", &repo.join("new/a.txt")).await;
    let approval = pending(&mut rig, &id, &verdict).await;
    assert_eq!(verdict["no_dialog"], true, "Claude shows none: {verdict}");
    assert_eq!(approval["folder"]["path"], json!(repo));
    assert_eq!(approval["folder"]["only_whole_folder"], true, "{approval}");
    // another file there is the same question
    let again = write_tool(&mut rig, &id, "Edit", &repo.join("a.txt")).await;
    assert_eq!(again["approval_id"], approval["id"]);

    // the agent ends its turn as it was told: the question stays, and is what is waited for
    rig.event(&id, "Stop", json!({})).await;
    assert_eq!(
        pending(&mut rig, &id, &verdict).await["decision"],
        Value::Null
    );
    assert_eq!(rig.session(&id).await["waiting_reason"], "approval");
    // one file is no possible answer, only the folder
    for decision in ["once", "session"] {
        let answer = json!({"id": approval["id"], "decision": decision, "answered_from": "app"});
        let code = rig.err("approvals.decide", answer).await.0;
        assert_eq!(code, error_code::INVALID_PARAMS, "{decision}");
    }
    rig.ok("approvals.decide", open_folder(&approval)).await;
    assert!(told(&yard.start_number(2).await).contains(RETRY));
    assert!(
        !refuses_outside_writes(&rig, &id),
        "Claude would refuse the opened folder too"
    );

    for path in [repo.join("new/a.txt"), repo.join("b.txt")] {
        let verdict = write_tool(&mut rig, &id, "Write", &path).await;
        assert_eq!(verdict["mode"], "allow", "{verdict}");
    }
    // a second folder is still asked for; now Claude shows its dialog, and one file is possible
    let verdict = write_tool(&mut rig, &id, "Write", &second.join("a.txt")).await;
    let approval = pending(&mut rig, &id, &verdict).await;
    assert_eq!(verdict["no_dialog"], Value::Null);
    assert_eq!(approval["folder"]["path"], json!(second));
    assert_eq!(approval["folder"]["only_whole_folder"], Value::Null);
}

#[tokio::test]
async fn a_denied_folder_stays_closed_and_the_session_waits_for_the_owners_next_message() {
    let mut rig = rig().await;
    let repo = make_repo(&rig.root.join("other-repo"));
    let (id, _yard) = working(&mut rig, json!({"first_prompt": "x"})).await;
    let verdict = write_tool(&mut rig, &id, "Write", &repo.join("a.txt")).await;
    let approval = pending(&mut rig, &id, &verdict).await;
    rig.event(&id, "Stop", json!({})).await;
    rig.ok(
        "approvals.decide",
        json!({"id": approval["id"], "decision": "deny", "answered_from": "app"}),
    )
    .await;
    assert!(refuses_outside_writes(&rig, &id));
    let s = rig.session(&id).await;
    assert_eq!(s["state"], "waiting_on_me", "{s}");
    assert_eq!(s["waiting_reason"], "question", "{s}");
}

#[tokio::test]
async fn a_file_tool_is_refused_with_a_reason_where_no_folder_can_be_opened() {
    let mut rig = rig().await;
    let (id, _yard) = working(&mut rig, json!({})).await;
    let data = rig.cfg.data_dir.join("loose.txt");
    let verdict = write_tool(&mut rig, &id, "Write", &data).await;
    assert_eq!(verdict["mode"], "block", "{verdict}");
    let list = rig.ok("approvals.list", json!({"session_id": id})).await;
    assert_eq!(list, json!([]));
}

#[tokio::test]
async fn claude_refuses_outside_writes_again_when_no_opened_folder_is_left() {
    let mut rig = rig().await;
    let repo = make_repo(&rig.root.join("other-repo"));
    let (id, yard) = working(&mut rig, json!({"extra_folders": [repo]})).await;
    assert!(!refuses_outside_writes(&rig, &id));
    std::fs::rename(&repo, rig.root.join("moved")).unwrap();
    yard.vanish().await;
    rig.wait_for(&id, "interrupted", |s| s["waiting_reason"] == "interrupted")
        .await;
    rig.ok("sessions.continue", json!({"id": id})).await;
    rig.yard(&id).await;
    assert!(refuses_outside_writes(&rig, &id));
    // Core knows that Claude would refuse the one file, although the session still names a folder.
    assert_eq!(rig.session(&id).await["extra_folders"], json!([repo]));
    let other = make_repo(&rig.root.join("second-repo"));
    let verdict = write_tool(&mut rig, &id, "Write", &other.join("a.txt")).await;
    let approval = pending(&mut rig, &id, &verdict).await;
    assert_eq!(approval["folder"]["only_whole_folder"], true, "{approval}");
}

/// The restart that opens one folder ends every other question too, also one no hook waits for:
/// it is not refused, the agent has to make the call again.
#[tokio::test]
async fn a_question_about_another_folder_ends_with_the_restart_and_says_why() {
    let mut rig = rig().await;
    let repo = make_repo(&rig.root.join("other-repo"));
    let second = make_repo(&rig.root.join("second-repo"));
    let (id, yard) = working(&mut rig, json!({"first_prompt": "x"})).await;
    let waiting = write_tool(&mut rig, &id, "Write", &repo.join("a.txt")).await;
    pending(&mut rig, &id, &waiting).await;
    open_through_an_approval(&mut rig, &id, &second).await;
    yard.start_number(2).await;
    let ended = pending(&mut rig, &id, &waiting).await;
    assert_eq!(ended["decision"], "deny", "{ended}");
    let note = ended["note"].as_str().unwrap();
    assert!(note.contains("not refused"), "{note}");
}

/// What `yard hook permission` is told: "undecided" at once, or the owner's answer.
async fn own_prompt(yard: &Yard, call: &Value) -> Value {
    let mut call = call.clone();
    call["wait_seconds"] = json!(1);
    let r = agent_of(yard).await.call(1, "hook.permission", call).await;
    r["result"]["answer"].clone()
}

#[tokio::test]
async fn claudes_own_prompt_is_answered_at_once_only_in_an_opened_folder_and_once_per_checked_call()
{
    let mut rig = rig().await;
    let repo = make_repo(&rig.root.join("other-repo"));
    let sibling = make_repo(&rig.root.join("sibling-repo"));
    let (id, yard) = working(&mut rig, json!({"extra_folders": [repo]})).await;
    let workspace = PathBuf::from(rig.session(&id).await["path"].as_str().unwrap());
    let write = |path: PathBuf| {
        json!({"session_id": id, "tool_name": "Write", "cwd": "/w",
               "tool_input": {"file_path": path, "content": "x"}})
    };
    let inside = write(repo.join(".vscode/tasks.json"));
    assert_eq!(
        own_prompt(&yard, &inside).await,
        "undecided",
        "Core never saw it"
    );

    let check = |call: Value| async { agent_of(&yard).await.call(1, "hook.check", call).await };
    assert_eq!(check(inside.clone()).await["result"]["mode"], "allow");
    let mut other = inside.clone();
    other["tool_input"]["content"] = json!("y");
    assert_eq!(own_prompt(&yard, &other).await, "undecided", "another call");
    assert_eq!(own_prompt(&yard, &inside).await, "allow");
    assert_eq!(own_prompt(&yard, &inside).await, "undecided", "used up");

    // one that ran without a prompt leaves nothing behind
    check(inside.clone()).await;
    rig.event(&id, "PostToolUse", inside.clone()).await;
    assert_eq!(own_prompt(&yard, &inside).await, "undecided", "it ran");
    check(inside.clone()).await;
    rig.event(&id, "Stop", json!({})).await;
    assert_eq!(
        own_prompt(&yard, &inside).await,
        "undecided",
        "the turn is over"
    );

    for path in [
        workspace.join(".vscode/tasks.json"),
        sibling.join("a.txt"),
        rig.cfg.data_dir.join("x"),
    ] {
        check(write(path.clone())).await;
        assert_eq!(
            own_prompt(&yard, &write(path.clone())).await,
            "undecided",
            "{}",
            path.display()
        );
    }
    // the folder led there when the call was checked, and does not any more
    check(inside.clone()).await;
    std::fs::rename(&repo, rig.root.join("moved")).unwrap();
    std::os::unix::fs::symlink(&sibling, &repo).unwrap();
    assert_eq!(own_prompt(&yard, &inside).await, "undecided");
}

#[tokio::test]
async fn a_yes_of_an_earlier_check_does_not_answer_a_call_that_needs_approval_now() {
    let mut rig = rig().await;
    let repo = make_repo(&rig.root.join("other-repo"));
    let (id, yard) = working(&mut rig, json!({"extra_folders": [repo]})).await;
    let call = json!({"session_id": id, "tool_name": "Bash", "cwd": "/w",
                      "tool_input": {"command": format!("touch {}/x", repo.display())}});
    let check = |call: Value| async { agent_of(&yard).await.call(1, "hook.check", call).await };
    assert_eq!(check(call.clone()).await["result"]["mode"], "allow");
    let strict = json!({"id": id, "overrides": {"workspace_files": "ask", "local_commands": "ask",
                        "files_outside_workspace": "ask"}});
    rig.ok("sessions.set_overrides", strict).await;
    assert_eq!(check(call.clone()).await["result"]["mode"], "ask");
    assert_eq!(own_prompt(&yard, &call).await, "undecided");
}

/// Codex asks by itself before `rm -rf`, and the same yes would run a command without its sandbox.
#[tokio::test]
async fn codexs_own_prompt_is_never_answered_for_the_owner() {
    let mut rig = rig().await;
    let repo = make_repo(&rig.root.join("other-repo"));
    let extra = json!({"agent": "codex", "extra_folders": [repo]});
    let (id, yard) = working(&mut rig, extra).await;
    let call = json!({"session_id": id, "tool_name": "Bash", "cwd": "/w",
                      "tool_input": {"command": format!("rm -rf {}/x", repo.display())}});
    let seen = agent_of(&yard)
        .await
        .call(1, "hook.check", call.clone())
        .await;
    assert_eq!(seen["result"]["mode"], "allow", "{seen}");
    assert_eq!(own_prompt(&yard, &call).await, "undecided");
}
