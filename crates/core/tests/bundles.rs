//! Log bundles given to an agent: unpacked into its folder, on the computer it runs on, and named
//! to it. The Jira service and the Keychain are stand-ins.

mod common;

use async_trait::async_trait;
use common::direct::*;
use common::private_tempdir;
use common::Client;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use switchyard_core::app;
use switchyard_intake::{HttpClient, HttpRequest, HttpResponse, IntakeError};
use switchyard_proto::{error_code, ItemDetail, ItemLink, ItemSection, SourceItem, SourceKind};
use switchyard_secrets::{Broker, KeychainBackend, KeychainError, Platform, Secret};
use switchyard_store::Store;

/// A tar archive the owner has, outside every workspace.
fn archive(root: &Path, name: &str, files: &[(&str, &[u8])]) -> String {
    let dir = root.join("picked");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(name), tar_of(files)).unwrap();
    dir.join(name).to_string_lossy().into_owned()
}

fn tar_of(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut builder = tar::Builder::new(Vec::new());
    for (name, data) in files {
        let mut header = tar::Header::new_gnu();
        header.set_mode(0o644);
        header.set_size(data.len() as u64);
        builder.append_data(&mut header, name, *data).unwrap();
    }
    builder.into_inner().unwrap()
}

fn prompt_of(argv: &[String]) -> &str {
    let at = argv.iter().position(|a| a == "--").expect("a prompt");
    &argv[at + 1]
}

fn folder(session: &Value) -> PathBuf {
    PathBuf::from(session["path"].as_str().unwrap())
}

async fn bundles(rig: &mut Rig, id: &str) -> Vec<Value> {
    let list = rig.ok("bundles.list", json!({"session_id": id})).await;
    list.as_array().unwrap().clone()
}

/// Waits until the first bundle of the agent is in one of the end states.
async fn settled(rig: &mut Rig, id: &str) -> Value {
    for _ in 0..600 {
        if let Some(b) = bundles(rig, id).await.first() {
            if !matches!(b["state"].as_str().unwrap(), "unpacking" | "counting") {
                return b.clone();
            }
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("never settled: {:?}", bundles(rig, id).await);
}

#[tokio::test]
async fn a_new_agent_is_told_the_folder_and_the_summary() {
    let mut rig = rig().await;
    let ping = rig.ok("system.ping", Value::Null).await;
    assert!(ping["capabilities"]
        .as_array()
        .unwrap()
        .contains(&json!("bundles")));
    let file = archive(
        &rig.root,
        "support.tar",
        &[("var/api.log", b"2026-03-01T10:00:00Z ERROR x\n")],
    );
    let s = rig
        .scratch(json!({"first_prompt": "look", "bundles": [file]}))
        .await;
    assert_eq!(s["state"], "running", "{s}");
    let dir = folder(&s).join(".switchyard/bundles/support");
    assert!(dir.join("var/api.log").is_file());
    assert!(dir.join("SUMMARY.md").is_file());
    let launch = rig.yard(&id_of(&s)).await.launch();
    let prompt = prompt_of(&launch.argv);
    assert!(prompt.starts_with("look\n\n"), "{prompt}");
    assert!(prompt.contains(&format!("'{}'", dir.display())), "{prompt}");
    assert!(
        prompt.contains(&format!("'{}'", dir.join("SUMMARY.md").display())),
        "{prompt}"
    );
    assert!(prompt.contains("1 file,"), "{prompt}");
    assert!(prompt.contains("2026-03-01 10:00"), "{prompt}");
    let listed = bundles(&mut rig, &id_of(&s)).await;
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0]["state"], "ready");
    assert_eq!(listed[0]["path"], ".switchyard/bundles/support");
    let status = std::process::Command::new("git")
        .args(["status", "--porcelain", "--untracked-files=all"])
        .current_dir(folder(&s))
        .output()
        .unwrap();
    assert!(!String::from_utf8_lossy(&status.stdout).contains("bundles"));
}

#[tokio::test]
async fn a_running_agent_gets_a_paste_without_return() {
    let mut rig = rig().await;
    let file = archive(&rig.root, "dump.tar", &[("a.log", b"one\n")]);
    let s = rig.scratch(json!({"first_prompt": "x"})).await;
    let id = id_of(&s);
    let mut listener = Client::connect(&rig.cfg.socket_path).await;
    listener.call(1, "events.subscribe", json!({})).await;

    let begun = rig
        .ok("bundles.add", json!({"session_id": id, "path": file}))
        .await;
    assert_eq!(begun["state"], "unpacking", "{begun}");
    assert_eq!(begun["name"], "dump");
    let done = settled(&mut rig, &id).await;
    assert_eq!(done["state"], "ready", "{done}");
    assert_eq!(done["files"], 1);
    // The app hears of it without asking.
    loop {
        let line = listener.recv().await.unwrap();
        let data = &line["params"]["data"];
        if line.to_string().contains("bundle_changed") && data["bundle"]["state"] == "ready" {
            assert_eq!(data["session_id"], id.as_str());
            break;
        }
    }
    let told = rig
        .ok("bundles.told", json!({"session_id": id, "id": done["id"]}))
        .await;
    let steps = told["type"].as_array().unwrap();
    assert_eq!(steps.len(), 1, "{told}");
    let paste = steps[0]["paste"].as_str().unwrap();
    let dir = folder(&s).join(".switchyard/bundles/dump");
    assert!(paste.contains(&dir.join("SUMMARY.md").display().to_string()));
    assert!(!paste.contains('\n') && !paste.contains('\r'), "{paste}");

    let left = rig
        .ok(
            "bundles.remove",
            json!({"session_id": id, "id": done["id"]}),
        )
        .await;
    assert_eq!(left, json!([]));
    assert!(!folder(&s).join(".switchyard/bundles").exists());
}

#[tokio::test]
async fn a_bundle_that_is_refused_is_said() {
    let mut rig = rig().await;
    let s = rig.scratch(json!({"first_prompt": "x"})).await;
    let id = id_of(&s);
    let r = rig
        .client
        .call(
            1,
            "bundles.add",
            json!({"session_id": id, "path": "/no/such.zip"}),
        )
        .await;
    assert_eq!(r["error"]["code"], error_code::INVALID_PARAMS, "{r}");
    assert_eq!(r["error"]["data"]["path"], "/no/such.zip");
    assert!(r["error"]["data"]["reason"].is_string(), "{r}");
    assert!(bundles(&mut rig, &id).await.is_empty());
}

#[tokio::test]
async fn a_failed_bundle_does_not_stop_the_start() {
    let mut rig = rig().await;
    let mut listener = Client::connect(&rig.cfg.socket_path).await;
    listener.call(1, "events.subscribe", json!({})).await;
    let s = rig
        .scratch(json!({"first_prompt": "look", "bundles": ["/no/such.zip"]}))
        .await;
    assert_eq!(s["state"], "running", "{s}");
    let said = notices(&mut listener, "agent_failed", 1).await;
    assert!(said[0].contains("there is no such file"), "{said:?}");
    let launch = rig.yard(&id_of(&s)).await.launch();
    assert_eq!(prompt_of(&launch.argv), "look");
    let listed = bundles(&mut rig, &id_of(&s)).await;
    assert_eq!(listed[0]["state"], "failed", "{listed:?}");
}

#[tokio::test]
async fn what_cannot_be_unpacked_reaches_the_agent_as_a_file() {
    let mut rig = rig().await;
    let core = rig.root.join("core.7z");
    std::fs::write(&core, b"7z\xbc\xaf\x27\x1cxx").unwrap();
    let own = rig.root.join("home/own");
    std::fs::create_dir_all(&own).unwrap();
    let s = rig
        .create(
            json!({"kind": "folder", "path": own}),
            json!({"first_prompt": "x", "bundles": [core]}),
        )
        .await;
    let id = id_of(&s);
    let copy = folder(&s).join(".switchyard/attachments/core.7z");
    assert!(copy.is_file());
    let launch = rig.yard(&id).await.launch();
    let prompt = prompt_of(&launch.argv);
    assert!(
        prompt.contains(&format!("'{}'", copy.display())),
        "{prompt}"
    );
    assert!(prompt.contains(".7z"), "{prompt}");
    assert_eq!(bundles(&mut rig, &id).await[0]["state"], "given_as_is");
    // A folder of the owner is left as it was.
    rig.ok("sessions.finish", json!({"id": id})).await;
    assert!(!own.join(".switchyard/attachments").exists());
    assert!(!own.join(".switchyard/bundles").exists());
    assert!(bundles(&mut rig, &id).await.is_empty());
}

#[tokio::test]
async fn cancel_leaves_nothing_behind() {
    let mut rig = rig().await;
    let big = vec![b'x'; 8 << 20];
    let files: Vec<(&str, &[u8])> = vec![("a", &big), ("b", &big), ("c", &big), ("d", &big)];
    let file = archive(&rig.root, "big.tar", &files);
    let s = rig.scratch(json!({"first_prompt": "x"})).await;
    let id = id_of(&s);
    let begun = rig
        .ok("bundles.add", json!({"session_id": id, "path": file}))
        .await;
    let left = rig
        .ok(
            "bundles.cancel",
            json!({"session_id": id, "id": begun["id"]}),
        )
        .await;
    assert_eq!(left, json!([]));
    assert!(!folder(&s).join(".switchyard/bundles").exists());
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    assert!(
        bundles(&mut rig, &id).await.is_empty(),
        "it does not come back"
    );
}

#[tokio::test]
async fn a_host_bundle_goes_in_parts() {
    let mut host = None;
    let mut rig = rig_with(|c| {
        let root = c.home.parent().unwrap().to_path_buf();
        c.ssh_binary = RemoteHost::ssh(&root);
        host = Some(RemoteHost::start(&root, "/usr/bin/false"));
    })
    .await;
    rig.add_host("box").await;
    let host = host.unwrap();
    // More than a line of the link holds.
    let big: Vec<u8> = (0..3 * 1024 * 1024u32).map(|n| (n % 251) as u8).collect();
    let file = archive(&rig.root, "far.tar", &[("big.bin", &big)]);
    let s = rig
        .scratch(json!({"host": "box", "first_prompt": "x", "bundles": [file]}))
        .await;
    assert_ne!(s["state"], "failed", "{s}");
    let id = id_of(&s);
    let dir = folder(&s);
    assert!(dir.starts_with(host.home.canonicalize().unwrap()), "{s}");
    let bundle = dir.join(".switchyard/bundles/far");
    assert_eq!(std::fs::read(bundle.join("big.bin")).unwrap(), big);
    assert!(!dir.join(".switchyard/incoming").exists());
    assert_eq!(bundles(&mut rig, &id).await[0]["state"], "ready");

    // A path on that computer is unpacked there.
    let there = archive(&rig.root, "there.tar", &[("a", b"1")]);
    let begun = rig
        .ok(
            "bundles.add",
            json!({"session_id": id, "path": there, "on_host": true}),
        )
        .await;
    assert_eq!(begun["name"], "there");

    // Too large for the link.
    let huge = rig.root.join("huge.tar");
    std::fs::File::create(&huge)
        .unwrap()
        .set_len(200 * 1024 * 1024 + 1)
        .unwrap();
    let r = rig
        .client
        .call(1, "bundles.add", json!({"session_id": id, "path": huge}))
        .await;
    assert_eq!(r["error"]["code"], error_code::INVALID_PARAMS, "{r}");
    assert!(r["error"]["data"]["reason"]
        .as_str()
        .unwrap()
        .contains("Copy it to box"));
}

/// Serves one attachment of one ticket.
struct Jira(Vec<u8>, PathBuf, Arc<Mutex<Vec<u32>>>);

#[async_trait]
impl HttpClient for Jira {
    async fn send(&self, request: HttpRequest) -> Result<HttpResponse, IntakeError> {
        if request.url.ends_with("/myself") {
            return Ok(HttpResponse::json(200, &json!({"accountId": "1"})));
        }
        if request.url.contains("/attachment/content/10001") {
            // The file that waits for the bytes is there already.
            use std::os::unix::fs::PermissionsExt;
            for dir in std::fs::read_dir(&self.1).unwrap() {
                let file = dir.unwrap().path().join("download");
                let mode = std::fs::metadata(file).unwrap().permissions().mode();
                self.2.lock().unwrap().push(mode & 0o777);
            }
            return Ok(HttpResponse {
                status: 200,
                headers: Vec::new(),
                body: self.0.clone(),
            });
        }
        if request.url.contains("/attachment/content/") {
            return Ok(HttpResponse::json(404, &json!({"errorMessages": ["gone"]})));
        }
        if request.url.contains("/issue/DO-7?") {
            let ticket = json!({"key": "DO-7", "fields": {"summary": "Uploads fail"}});
            return Ok(HttpResponse::json(200, &ticket));
        }
        Ok(HttpResponse::json(
            200,
            &json!({"count": 1, "issues": [], "isLast": true}),
        ))
    }
}

#[derive(Default)]
struct Keychain(Mutex<HashMap<String, Secret>>);

impl KeychainBackend for Keychain {
    fn get(&self, _: &str, account: &str) -> Result<Option<Secret>, KeychainError> {
        Ok(self.0.lock().unwrap().get(account).cloned())
    }
    fn exists(&self, s: &str, account: &str) -> Result<bool, KeychainError> {
        self.get(s, account).map(|v| v.is_some())
    }
    fn set(&self, _: &str, account: &str, value: &Secret) -> Result<(), KeychainError> {
        self.0.lock().unwrap().insert(account.into(), value.clone());
        Ok(())
    }
    fn delete(&self, _: &str, account: &str) -> Result<(), KeychainError> {
        self.0.lock().unwrap().remove(account);
        Ok(())
    }
}

struct NoCommands;
impl switchyard_secrets::CommandRunner for NoCommands {
    fn run(
        &self,
        _: &switchyard_secrets::CommandSpec,
    ) -> std::io::Result<switchyard_secrets::CommandOutput> {
        Err(std::io::ErrorKind::NotFound.into())
    }
}

fn ticket(ids: &[&str]) -> SourceItem {
    SourceItem {
        id: "item:DO-7".into(),
        source: SourceKind::Jira,
        external_id: "DO-7".into(),
        url: "https://team.atlassian.net/browse/DO-7".into(),
        title: "Uploads fail".into(),
        body: String::new(),
        status: "To Do".into(),
        seen: false,
        dismissed: false,
        changes: vec![],
        session_id: None,
        detail: Some(ItemDetail {
            sections: vec![ItemSection {
                title: "Attachments".into(),
                links: ids
                    .iter()
                    .map(|id| ItemLink {
                        attachment_id: Some(id.to_string()),
                        title: format!("logs-{id}.tar"),
                        ..Default::default()
                    })
                    .collect(),
                ..Default::default()
            }],
            ..Default::default()
        }),
        updated_at: "2026-05-01T10:00:00Z".parse().unwrap(),
    }
}

#[tokio::test]
async fn an_attachment_of_a_ticket_becomes_a_bundle() {
    let dir = private_tempdir();
    let root = dir.path().to_path_buf();
    std::fs::create_dir_all(root.join("home")).unwrap();
    let cfg = config(&root);
    std::fs::create_dir_all(&cfg.data_dir).unwrap();
    let store = Arc::new(Store::open(cfg.db_path()).unwrap());
    let broker = Arc::new(
        Broker::new(Arc::new(NoCommands))
            .with_platform(Platform::MacOs)
            .with_keychain(Arc::new(Keychain::default())),
    );
    let modes = Arc::new(Mutex::new(Vec::new()));
    let jira = Arc::new(Jira(
        tar_of(&[("a.log", b"ERROR\n")]),
        cfg.data_dir.join("bundles/incoming"),
        modes.clone(),
    ));
    let _core = app::start(cfg.clone(), store, broker, jira)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let mut client = Client::connect(&cfg.socket_path).await;
    let login = json!({"name": "jira", "site": "team.atlassian.net",
        "email": "ann@example.com", "token": "stand-in"});
    let r = client.call(1, "connectors.connect", login).await;
    assert_eq!(r["result"]["state"], "connected", "{r}");
    Store::open(cfg.db_path())
        .unwrap()
        .upsert_source_item(&ticket(&["10001", "10002"]))
        .unwrap();
    let r = client
        .call(
            2,
            "sessions.create",
            json!({"workspace": {"kind": "scratch"}, "name": "t"}),
        )
        .await;
    let id = id_of(&r["result"]);
    for _ in 0..400 {
        let s = client.call(3, "sessions.get", json!({"id": id})).await;
        if s["result"]["state"] != "preparing" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    for (attachment, state, files) in [("10001", "ready", 1), ("10002", "failed", 0)] {
        let r = client
            .call(
                4,
                "bundles.from_ticket",
                json!({"session_id": id, "item_id": "item:DO-7", "attachment_id": attachment}),
            )
            .await;
        let bundle_id = r["result"]["id"].clone();
        assert!(bundle_id.is_string(), "{r}");
        let mut last = Value::Null;
        for _ in 0..400 {
            let list = client
                .call(5, "bundles.list", json!({"session_id": id}))
                .await;
            last = list["result"]
                .as_array()
                .unwrap()
                .iter()
                .find(|b| b["id"] == bundle_id)
                .cloned()
                .unwrap_or_default();
            if last["state"] == state {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        assert_eq!(last["state"], state, "{last}");
        assert_eq!(last["files"], files, "{last}");
        // The folder's name is without the ending; one that never got a folder keeps the file's.
        let name = last["name"].as_str().unwrap();
        assert!(name.starts_with(&format!("logs-{attachment}")), "{last}");
    }
    assert_eq!(*modes.lock().unwrap(), [0o600]);
    // Nothing of the download stays.
    let kept = std::fs::read_dir(cfg.data_dir.join("bundles/incoming"))
        .map(|d| d.count())
        .unwrap_or(0);
    assert_eq!(kept, 0);
    // A file the ticket does not have.
    let r = client
        .call(
            6,
            "bundles.from_ticket",
            json!({"session_id": id, "item_id": "item:DO-7", "attachment_id": "999"}),
        )
        .await;
    assert_eq!(r["error"]["code"], error_code::NOT_FOUND, "{r}");
}

/// An archive that takes a few seconds to unpack.
fn slow_archive(root: &Path, name: &str) -> String {
    let names: Vec<String> = (0..6000).map(|n| format!("d/f{n}")).collect();
    let files: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), &b"x"[..])).collect();
    archive(root, name, &files)
}

/// The settings with a program for Claude Code that is chosen and then gone, so that a start fails.
async fn break_the_program(rig: &mut Rig) -> Value {
    let mut settings = rig.ok("settings.get", Value::Null).await;
    let program = rig.root.join("claude-that-goes");
    std::fs::write(&program, "#!/bin/sh\n").unwrap();
    let executable = std::os::unix::fs::PermissionsExt::from_mode(0o700);
    std::fs::set_permissions(&program, executable).unwrap();
    settings["claude_path"] = json!(program);
    rig.ok("settings.save", json!({"settings": settings})).await;
    std::fs::remove_file(&program).unwrap();
    settings["claude_path"] = json!("");
    settings
}

#[tokio::test]
async fn a_start_answers_at_once_while_the_bundles_are_unpacked() {
    let mut rig = rig().await;
    let file = slow_archive(&rig.root, "slow.tar");
    let mut ids = Vec::new();
    for _ in 0..3 {
        let asked = std::time::Instant::now();
        let s = rig
            .ok(
                "sessions.create",
                json!({"workspace": {"kind": "scratch"}, "name": "t", "bundles": [file]}),
            )
            .await;
        assert!(asked.elapsed().as_secs() < 5, "{:?}", asked.elapsed());
        assert_eq!(s["state"], "preparing", "{s}");
        ids.push(id_of(&s));
    }
    // Its bundle can be seen while it is prepared.
    let mut seen = Value::Null;
    for _ in 0..2000 {
        if let Some(b) = bundles(&mut rig, &ids[2]).await.first() {
            seen = b.clone();
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert_eq!(seen["state"], "unpacking", "{seen}");
    assert_eq!(rig.session(&ids[2]).await["state"], "preparing");
    for id in ids {
        let s = rig
            .wait_for(&id, "started", |s| s["state"] != "preparing")
            .await;
        assert_eq!(s["state"], "running", "{s}");
        let b = settled(&mut rig, &id).await;
        assert_eq!(
            (b["state"].as_str(), b["files"].as_u64()),
            (Some("ready"), Some(6000))
        );
        assert!(prompt_of(&rig.yard(&id).await.launch().argv).contains("6000 files"));
    }
}

#[tokio::test]
async fn a_retry_after_an_interrupted_start_leaves_one_folder_and_answers_at_once() {
    let mut rig = rig().await;
    let settings = break_the_program(&mut rig).await;
    let own = rig.root.join("home/own");
    std::fs::create_dir_all(&own).unwrap();
    let file = slow_archive(&rig.root, "support.tar");
    let s = rig
        .create(
            json!({"kind": "folder", "path": own}),
            json!({"first_prompt": "x", "bundles": [file]}),
        )
        .await;
    assert_eq!(s["state"], "failed", "{s}");
    let id = id_of(&s);
    // What a start that was cut off leaves: a folder that is not complete, and its record.
    let left = own.join(".switchyard/bundles/support");
    std::fs::create_dir_all(&left).unwrap();
    std::fs::write(left.join("part"), "x").unwrap();
    let record = json!([{"id": "old", "name": "support", "path": ".switchyard/bundles/support",
        "state": "unpacking", "files": 0, "bytes": 0, "at_start": file}]);
    let list = rig.cfg.data_dir.join(format!("bundles/{id}.json"));
    std::fs::write(&list, record.to_string()).unwrap();
    rig.ok("settings.save", json!({"settings": settings})).await;

    let asked = std::time::Instant::now();
    let answer = rig.ok("sessions.retry", json!({"id": id})).await;
    assert!(asked.elapsed().as_secs() < 5, "{:?}", asked.elapsed());
    assert_eq!(answer["state"], "preparing", "{answer}");
    let s = rig
        .wait_for(&id, "started", |s| s["state"] != "preparing")
        .await;
    assert_eq!(s["state"], "running", "{s}");
    let listed = bundles(&mut rig, &id).await;
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!(listed[0]["path"], ".switchyard/bundles/support");
    assert!(!own.join(".switchyard/bundles/support-2").exists());
    assert!(!left.join("part").exists());
}

#[tokio::test]
async fn a_bundle_that_the_owner_removed_is_not_unpacked_again() {
    let mut rig = rig().await;
    let settings = break_the_program(&mut rig).await;
    let own = rig.root.join("home/own");
    std::fs::create_dir_all(&own).unwrap();
    let file = slow_archive(&rig.root, "support.tar");
    let s = rig
        .ok(
            "sessions.create",
            json!({"workspace": {"kind": "folder", "path": own}, "name": "t",
                "first_prompt": "x", "bundles": [file]}),
        )
        .await;
    let id = id_of(&s);
    let mut bundle = Value::Null;
    for _ in 0..200 {
        if let Some(b) = bundles(&mut rig, &id).await.first() {
            bundle = b["id"].clone();
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    let left = rig
        .ok("bundles.cancel", json!({"session_id": id, "id": bundle}))
        .await;
    assert_eq!(left, json!([]));
    rig.wait_for(&id, "failed", |s| s["state"] == "failed")
        .await;
    rig.ok("settings.save", json!({"settings": settings})).await;
    rig.ok("sessions.retry", json!({"id": id})).await;
    rig.wait_for(&id, "started", |s| s["state"] != "preparing")
        .await;
    assert!(bundles(&mut rig, &id).await.is_empty());
    assert!(!own.join(".switchyard/bundles").exists());
}

#[tokio::test]
async fn a_damaged_list_is_kept_and_made_anew_from_the_folders() {
    use std::os::unix::fs::PermissionsExt;
    let mut rig = rig().await;
    let file = archive(&rig.root, "dump.tar", &[("var/a.log", b"one\n")]);
    let s = rig
        .scratch(json!({"first_prompt": "x", "bundles": [file]}))
        .await;
    let id = id_of(&s);
    let list = rig.cfg.data_dir.join(format!("bundles/{id}.json"));
    let mode = std::fs::metadata(&list).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    std::fs::write(&list, "[{\"id\": ").unwrap();

    let listed = bundles(&mut rig, &id).await;
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!(listed[0]["name"], "dump");
    assert_eq!(listed[0]["path"], ".switchyard/bundles/dump");
    assert_eq!(listed[0]["state"], "ready");
    assert_eq!(
        (listed[0]["files"].as_u64(), listed[0]["bytes"].as_u64()),
        (Some(1), Some(4))
    );
    let broken = rig.cfg.data_dir.join(format!("bundles/{id}.json.broken"));
    assert_eq!(std::fs::read_to_string(broken).unwrap(), "[{\"id\": ");
    // It can be removed as any other.
    let left = rig
        .ok(
            "bundles.remove",
            json!({"session_id": id, "id": listed[0]["id"]}),
        )
        .await;
    assert_eq!(left, json!([]));
    assert!(!folder(&s).join(".switchyard/bundles").exists());
}

#[tokio::test]
async fn an_unpacking_that_a_restart_cut_off_is_cleaned_at_the_start() {
    let mut rig = rig().await;
    let s = rig.scratch(json!({"first_prompt": "x"})).await;
    let id = id_of(&s);
    rig.stop_core().await;
    // As a Core that died in the middle of it leaves them.
    let dir = folder(&s).join(".switchyard/bundles");
    std::fs::create_dir_all(dir.join("cut")).unwrap();
    std::fs::write(dir.join(".gitignore"), "*\n").unwrap();
    std::fs::write(dir.join("cut/part"), "x").unwrap();
    std::fs::write(dir.join(".unfinished-old"), "cut").unwrap();
    std::fs::create_dir_all(rig.cfg.data_dir.join("bundles")).unwrap();
    let record = json!([{"id": "old", "name": "cut", "path": "", "state": "unpacking",
        "files": 0, "bytes": 0}]);
    let list = rig.cfg.data_dir.join(format!("bundles/{id}.json"));
    std::fs::write(&list, record.to_string()).unwrap();
    rig.start_core().await;
    // Nobody has to ask.
    until("the folder is gone", || !dir.exists()).await;
    until("it is noted", || {
        std::fs::read_to_string(&list).is_ok_and(|t| t.contains("interrupted"))
    })
    .await;
    let listed = bundles(&mut rig, &id).await;
    assert_eq!(listed[0]["state"], "failed", "{listed:?}");
}

/// The list of an agent's bundles, made unreadable.
fn damage(rig: &Rig, id: &str) -> PathBuf {
    let list = rig.cfg.data_dir.join(format!("bundles/{id}.json"));
    std::fs::write(&list, "[{\"id\": ").unwrap();
    list
}

#[tokio::test]
async fn a_damaged_list_is_still_made_anew_after_a_restart_before_anyone_looked() {
    let mut rig = rig().await;
    let file = archive(&rig.root, "dump.tar", &[("a.log", b"one\n")]);
    let s = rig
        .scratch(json!({"first_prompt": "x", "bundles": [file]}))
        .await;
    let id = id_of(&s);
    rig.stop_core().await;
    let list = rig.cfg.data_dir.join(format!("bundles/{id}.json"));
    // As a Core leaves it that moved the damaged list aside and was stopped.
    std::fs::rename(&list, list.with_extension("json.broken")).unwrap();
    rig.start_core().await;
    let listed = bundles(&mut rig, &id).await;
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!(listed[0]["path"], ".switchyard/bundles/dump");
    // Once made, it is not made again: what is removed stays removed.
    let left = rig
        .ok(
            "bundles.remove",
            json!({"session_id": id, "id": listed[0]["id"]}),
        )
        .await;
    assert_eq!(left, json!([]));
    rig.stop_core().await;
    rig.start_core().await;
    assert!(bundles(&mut rig, &id).await.is_empty());
}

#[tokio::test]
async fn the_list_made_anew_has_what_was_given_as_it_is_and_no_attachment() {
    let mut rig = rig().await;
    let sealed = rig.root.join("core.7z");
    std::fs::write(&sealed, b"7z\xbc\xaf\x27\x1c rest").unwrap();
    let note = rig.root.join("note.txt");
    std::fs::write(&note, "n").unwrap();
    let s = rig
        .scratch(json!({"first_prompt": "x", "bundles": [sealed], "attachments": [note]}))
        .await;
    assert_eq!(s["state"], "running", "{s}");
    let id = id_of(&s);
    damage(&rig, &id);
    let listed = bundles(&mut rig, &id).await;
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!(listed[0]["state"], "given_as_is");
    assert_eq!(listed[0]["path"], ".switchyard/attachments/core.7z");
}

#[tokio::test]
async fn a_bundle_that_unpacks_while_the_list_is_damaged_is_listed_when_it_ends() {
    let mut rig = rig().await;
    let s = rig.scratch(json!({"first_prompt": "x"})).await;
    let id = id_of(&s);
    let file = slow_archive(&rig.root, "slow.tar");
    let begun = rig
        .ok("bundles.add", json!({"session_id": id, "path": file}))
        .await;
    assert_eq!(begun["state"], "unpacking");
    damage(&rig, &id);
    for _ in 0..1200 {
        let listed = bundles(&mut rig, &id).await;
        if listed.first().is_some_and(|b| b["state"] == "ready") {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    let listed = bundles(&mut rig, &id).await;
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!(listed[0]["id"], begun["id"]);
    assert_eq!(listed[0]["files"], 6000);
}

#[tokio::test]
async fn a_terminal_for_an_agent_without_its_bundle_is_answered_at_once() {
    let mut rig = rig().await;
    let file = slow_archive(&rig.root, "slow.tar");
    let s = rig
        .scratch(json!({"first_prompt": "x", "bundles": [file]}))
        .await;
    let id = id_of(&s);
    // Never started, its launch lost with Core, and the bundle not ready.
    rig.stop_core().await;
    let list = rig.cfg.data_dir.join(format!("bundles/{id}.json"));
    let mut records: Value = serde_json::from_slice(&std::fs::read(&list).unwrap()).unwrap();
    records[0]["state"] = json!("failed");
    std::fs::write(&list, records.to_string()).unwrap();
    rig.start_core().await;
    let asked = std::time::Instant::now();
    let (code, why) = rig.claim_error(&id, json!({})).await;
    assert!(asked.elapsed().as_secs() < 2, "{:?}", asked.elapsed());
    assert_eq!(code, error_code::CONFLICT);
    assert!(why.contains("log bundle"), "{why}");
    assert_eq!(rig.session(&id).await["state"], "preparing");
    let s = rig
        .wait_for(&id, "started", |s| s["state"] != "preparing")
        .await;
    assert_eq!(s["state"], "running", "{s}");
    let launch = rig.yard(&id).await.launch();
    assert!(prompt_of(&launch.argv).contains("6000 files"));
}
