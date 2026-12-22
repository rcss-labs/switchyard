//! Folders the owner opens for an agent on another computer: the real Core and the real Runner,
//! with a fake ssh. Whatever is said about a folder is what that computer shows.

mod common;

use common::direct::{id_of, rig_with, until, RemoteHost, Rig};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Command;
use switchyard_proto::error_code;

async fn remote() -> (Rig, RemoteHost) {
    let mut host = None;
    let mut rig = rig_with(|c| {
        let root = c.home.parent().unwrap().to_path_buf();
        c.ssh_binary = RemoteHost::ssh(&root);
        host = Some(RemoteHost::start(&root, "/usr/bin/false"));
    })
    .await;
    rig.add_host("box").await;
    (rig, host.unwrap())
}

fn make_repo(path: &Path) -> PathBuf {
    std::fs::create_dir_all(path).unwrap();
    let mut command = Command::new("git");
    command.current_dir(path).args(["init", "-q"]);
    switchyard_proto::process::close_inherited_fds(&mut command);
    assert!(command.output().unwrap().status.success());
    std::fs::canonicalize(path).unwrap()
}

/// An agent at work on the other computer.
async fn working(rig: &mut Rig, host: &RemoteHost, extra: Value) -> String {
    let mut request = json!({"host": "box", "first_prompt": "x"});
    for (key, value) in extra.as_object().unwrap() {
        request[key] = value.clone();
    }
    let id = id_of(&rig.scratch(request).await);
    // what Claude has written by then; a restart goes on with it
    let conversations = host.home.join(".claude/projects/p");
    std::fs::create_dir_all(&conversations).unwrap();
    std::fs::write(conversations.join(format!("{id}.jsonl")), "{}\n").unwrap();
    rig.event(&id, "UserPromptSubmit", json!({"prompt": "x"}))
        .await;
    id
}

fn sandbox_list(host: &RemoteHost, id: &str, key: &str) -> Vec<String> {
    let dir = host.home.join(".local/share/switchyard/sessions").join(id);
    let text = std::fs::read_to_string(dir.join(".switchyard/claude-settings.json")).unwrap();
    let settings: Value = serde_json::from_str(&text).unwrap();
    let list = settings["sandbox"]["filesystem"][key].as_array().unwrap();
    list.iter().map(|p| p.as_str().unwrap().into()).collect()
}

async fn asked(rig: &mut Rig, id: &str, command: &str) -> Value {
    let verdict = rig.bash(id, command).await;
    assert_eq!(verdict["mode"], "ask", "{command}: {verdict}");
    let list = rig.ok("approvals.list", json!({"session_id": id})).await;
    let mut found = list.as_array().unwrap().iter();
    let found = found.find(|a| a["id"] == verdict["approval_id"]);
    found.cloned().unwrap()
}

fn open(approval: &Value) -> Value {
    json!({"id": approval["id"], "decision": "session", "answered_from": "app", "open_folder": true})
}

#[tokio::test]
#[ignore = "opening folders on another computer is switched off until 0.1.3"]
async fn an_approval_opens_a_folder_on_the_agents_computer_and_says_which_one_it_is() {
    let (mut rig, host) = remote().await;
    let repo = make_repo(&host.home.join("other-repo"));
    std::fs::write(repo.join("wip.txt"), "uncommitted").unwrap();
    let id = working(&mut rig, &host, json!({})).await;

    let command = format!("touch {}/deep/new.txt", repo.display());
    let approval = asked(&mut rig, &id, &command).await;
    let offered = &approval["folder"];
    let shown = repo.display().to_string();
    for (field, value) in [
        ("path", json!(shown)),
        ("name", json!("other-repo on box")),
        ("is_repo", json!(true)),
        ("dirty", json!(true)),
        // the host's sandbox would refuse the one file as well
        ("only_whole_folder", json!(true)),
    ] {
        assert_eq!(offered[field], value, "{field}: {approval}");
    }
    let access = offered["access"].as_str().unwrap();
    assert!(
        access.contains(&format!("full access to {shown} on box")),
        "{access}"
    );

    rig.ok("approvals.decide", open(&approval)).await;
    until("the next launch has the folder", || {
        sandbox_list(&host, &id, "allowWrite").contains(&shown)
    })
    .await;
    let session = rig.session(&id).await;
    assert_eq!(session["extra_folders"], json!([shown]));
    assert!(
        session["known_gaps"].to_string().contains("full access to"),
        "{session}"
    );
    for command in [
        command,
        format!("echo x > {shown}/.git/hooks/pre-commit"),
        format!("rm -rf {shown}"),
    ] {
        assert_eq!(rig.bash(&id, &command).await["mode"], "allow", "{command}");
    }
}

#[tokio::test]
#[ignore = "opening folders on another computer is switched off until 0.1.3"]
async fn special_folders_of_the_agents_computer_are_named_and_the_runners_own_stay_closed() {
    let (mut rig, host) = remote().await;
    let id = working(&mut rig, &host, json!({})).await;
    let home = std::fs::canonicalize(&host.home).unwrap();
    let approval = asked(&mut rig, &id, &format!("touch {}/new.txt", home.display())).await;
    let folder = &approval["folder"];
    assert_eq!(folder["name"], "home folder on box", "{approval}");
    assert!(
        folder["about"].as_str().unwrap().contains("home folder"),
        "{approval}"
    );
    assert!(
        folder["access"].as_str().unwrap().contains("stay closed"),
        "{approval}"
    );
    rig.ok("approvals.decide", open(&approval)).await;
    let own = [home.join(".local/share/switchyard"), host.run_dir.clone()];
    until("the next launch has the folder", || {
        sandbox_list(&host, &id, "allowWrite").contains(&home.display().to_string())
    })
    .await;
    let closed = own[0].display().to_string();
    assert!(
        sandbox_list(&host, &id, "denyWrite")
            .iter()
            .any(|p| p.ends_with(".local/share/switchyard")),
        "{closed}"
    );
    for place in &own {
        let write = format!("echo x > {}/x", place.display());
        let verdict = rig.bash(&id, &write).await;
        assert_ne!(verdict["mode"], "allow", "{write}: {verdict}");
    }

    // nor can they be asked for
    for place in &own {
        let request =
            json!({"workspace": {"kind": "scratch"}, "host": "box", "extra_folders": [place]});
        let r = rig.client.call(2, "sessions.create", request).await;
        assert_eq!(r["error"]["code"], error_code::INVALID_PARAMS, "{r}");
        assert!(
            r["error"]["message"]
                .as_str()
                .unwrap()
                .contains("Switchyard itself"),
            "{r}"
        );
    }
}

#[tokio::test]
#[ignore = "opening folders on another computer is switched off until 0.1.3"]
async fn folders_named_at_creation_are_resolved_on_the_agents_computer() {
    let (mut rig, host) = remote().await;
    let repo = make_repo(&host.home.join("second"));
    let id = working(&mut rig, &host, json!({"extra_folders": ["~/second"]})).await;
    let shown = repo.display().to_string();
    assert_eq!(rig.session(&id).await["extra_folders"], json!([shown]));
    assert!(sandbox_list(&host, &id, "allowWrite").contains(&shown));

    let here = make_repo(&rig.cfg.home.join("only-here"));
    let request =
        json!({"workspace": {"kind": "scratch"}, "host": "box", "extra_folders": ["~/only-here"]});
    let r = rig.client.call(2, "sessions.create", request).await;
    assert!(here.is_dir());
    assert!(
        r["error"]["message"]
            .as_str()
            .unwrap()
            .contains("does not exist"),
        "{r}"
    );
}

#[tokio::test]
#[ignore = "opening folders on another computer is switched off until 0.1.3"]
async fn a_folder_nobody_opened_stays_closed_next_to_an_opened_one() {
    let (mut rig, host) = remote().await;
    let opened = make_repo(&host.home.join("second"));
    let other = make_repo(&host.home.join("third"));
    let shown = other.display().to_string();
    let id = working(&mut rig, &host, json!({"extra_folders": ["~/second"]})).await;
    let write = format!("touch {}/x", opened.display());
    assert_eq!(rig.bash(&id, &write).await["mode"], "allow");

    let approval = asked(&mut rig, &id, &format!("touch {shown}/x")).await;
    assert_eq!(approval["capability"], "files_outside_workspace");
    let deny = json!({"id": approval["id"], "decision": "deny", "answered_from": "app"});
    rig.ok("approvals.decide", deny).await;
    asked(&mut rig, &id, &format!("touch {shown}/y")).await;
    assert!(!sandbox_list(&host, &id, "allowWrite").contains(&shown));
}

#[tokio::test]
#[ignore = "opening folders on another computer is switched off until 0.1.3"]
async fn a_folder_that_became_a_link_there_is_not_opened() {
    let (mut rig, host) = remote().await;
    let repo = make_repo(&host.home.join("other-repo"));
    let secret = make_repo(&host.home.join("elsewhere"));
    let id = working(&mut rig, &host, json!({})).await;
    let approval = asked(&mut rig, &id, &format!("touch {}/x", repo.display())).await;
    std::fs::remove_dir_all(&repo).unwrap();
    std::os::unix::fs::symlink(&secret, &repo).unwrap();
    let r = rig
        .client
        .call(2, "approvals.decide", open(&approval))
        .await;
    assert_eq!(r["error"]["code"], error_code::CONFLICT, "{r}");
    assert!(
        r["error"]["message"]
            .as_str()
            .unwrap()
            .contains("now leads to"),
        "{r}"
    );
    assert_eq!(rig.session(&id).await["extra_folders"], Value::Null);
}

#[tokio::test]
#[ignore = "opening folders on another computer is switched off until 0.1.3"]
async fn only_agents_on_the_same_computer_count_as_others_in_a_folder() {
    let (mut rig, host) = remote().await;
    let repo = make_repo(&host.home.join("shared"));
    let shown = repo.display().to_string();
    // the same path here: another folder, on another computer
    rig.scratch(json!({"name": "Local one", "extra_folders": [shown]}))
        .await;
    let alone = working(
        &mut rig,
        &host,
        json!({"name": "Far one", "extra_folders": [shown]}),
    )
    .await;
    assert_eq!(rig.session(&alone).await["other_agents"], Value::Null);
    let second = working(&mut rig, &host, json!({"name": "Far two"})).await;
    let approval = asked(&mut rig, &second, &format!("touch {shown}/x")).await;
    assert_eq!(
        approval["folder"]["other_agents"],
        json!(["Far one"]),
        "{approval}"
    );
}

#[tokio::test]
#[ignore = "opening folders on another computer is switched off until 0.1.3"]
async fn a_folder_on_a_computer_that_cannot_be_asked_is_refused() {
    let (mut rig, mut host) = remote().await;
    host.stop_runner().await;
    rig.wait_host("box", "disconnected").await;
    let request =
        json!({"workspace": {"kind": "scratch"}, "host": "box", "extra_folders": ["/srv/x"]});
    let r = rig.client.call(2, "sessions.create", request).await;
    assert_eq!(r["error"]["code"], error_code::CONFLICT, "{r}");
    assert!(
        r["error"]["message"]
            .as_str()
            .unwrap()
            .contains("could not be looked at"),
        "{r}"
    );
}

/// Until 0.1.3. Closed on every way in: named at creation, asked for by a write, and left over in
/// a session that is stored already.
#[tokio::test]
async fn nothing_outside_the_workspace_can_be_opened_or_written_on_another_computer() {
    let (mut rig, host) = remote().await;
    let repo = make_repo(&host.home.join("second"));
    let says_so = |r: &Value| {
        r.to_string()
            .contains("Agents on other computers can't open other folders yet")
    };
    let request = json!({"workspace": {"kind": "scratch"}, "host": "box", "extra_folders": [repo]});
    let r = rig.client.call(2, "sessions.create", request).await;
    assert_eq!(r["error"]["code"], error_code::INVALID_PARAMS, "{r}");
    assert!(says_so(&r), "{r}");

    let id = working(&mut rig, &host, json!({})).await;
    let inside = rig.bash(&id, "touch here.txt").await;
    assert_eq!(inside["mode"], "allow", "{inside}");
    // As an earlier build may have stored it.
    rig.stop_core().await;
    let store = rig.store();
    let mut session = store.get_session(&id).unwrap().unwrap();
    session.extra_folders = vec![repo.display().to_string()];
    store.upsert_session(&session).unwrap();
    drop(store);
    rig.start_core().await;
    rig.wait_host("box", "connected").await;
    let write = json!({"session_id": id, "tool_name": "Write",
        "tool_input": {"file_path": repo.join("a.txt"), "content": "x"}});
    for verdict in [
        rig.bash(&id, &format!("touch {}/a.txt", repo.display()))
            .await,
        rig.bash(&id, &format!("ls; echo x > {}/a.txt", repo.display()))
            .await,
        rig.ok("hook.check", write).await,
    ] {
        assert_eq!(verdict["mode"], "block", "{verdict}");
        assert!(says_so(&verdict), "{verdict}");
    }
    let asked = rig.ok("approvals.list", json!({"session_id": id})).await;
    assert_eq!(asked, json!([]), "nothing is offered");
}
