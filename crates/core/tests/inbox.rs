//! The Inbox: an item read whole when it is opened, and what an agent gets of it. The service and
//! the Keychain are stand-ins.

mod common;
use async_trait::async_trait;
use common::direct::{config, file, until};
use common::{private_tempdir, Client};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use switchyard_core::app::{self, CoreHandle};
use switchyard_core::config::CoreConfig;
use switchyard_intake::{HttpClient, HttpRequest, HttpResponse, IntakeError};
use switchyard_proto::{ItemChip, ItemDetail, SourceItem, SourceKind};
use switchyard_secrets::{Broker, KeychainBackend, KeychainError, Platform, Secret};
use switchyard_store::Store;

const TOKEN: &str = "jira-token-5e0f";

#[derive(Default)]
struct Jira {
    down: AtomicBool,
    silent: AtomicBool,
    reads: AtomicUsize,
}

#[async_trait]
impl HttpClient for Jira {
    async fn send(&self, request: HttpRequest) -> Result<HttpResponse, IntakeError> {
        let ok = |body: Value| Ok(HttpResponse::json(200, &body));
        if request.url.ends_with("/myself") {
            return ok(json!({"accountId": "1", "displayName": "Ann Example"}));
        }
        if request.url.ends_with("/approximate-count") {
            return ok(json!({"count": 1}));
        }
        // A test with a paused clock reaches the poll.
        if request.url.ends_with("/field") {
            return ok(json!([]));
        }
        if request.url.ends_with("/search/jql") {
            return ok(json!({"issues": [], "isLast": true}));
        }
        assert!(request.url.contains("/issue/DO-7?"), "{}", request.url);
        self.reads.fetch_add(1, Ordering::SeqCst);
        if self.silent.load(Ordering::SeqCst) {
            std::future::pending::<()>().await;
        }
        if self.down.load(Ordering::SeqCst) {
            return Err(IntakeError::Transport(format!("no route with {TOKEN}")));
        }
        let paragraph = |text: &str| {
            json!({"type": "doc", "version": 1, "content": [
                {"type": "paragraph", "content": [{"type": "text", "text": text}]}]})
        };
        ok(json!({"key": "DO-7", "fields": {
            "summary": "Retry uploads",
            "status": {"name": "To Do"},
            "updated": "2026-05-01T10:00:00.000+0000",
            "description": paragraph("the description"),
            "comment": {"total": 1, "comments": [{"author": {"displayName": "Noam"},
                "created": "2026-05-01T10:00:00.000+0000", "body": paragraph("agreed: three times")}]},
        }}))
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

struct Rig {
    _dir: tempfile::TempDir,
    cfg: CoreConfig,
    _core: CoreHandle,
    client: Client,
    jira: Arc<Jira>,
}

fn item(external_id: &str, source: SourceKind, status: &str) -> SourceItem {
    SourceItem {
        id: format!("item:{external_id}"),
        source,
        external_id: external_id.into(),
        url: "https://example.test/1".into(),
        title: "as the poll had it".into(),
        body: "the description".into(),
        status: status.into(),
        seen: false,
        dismissed: false,
        changes: vec![],
        session_id: None,
        detail: Some(ItemDetail {
            type_label: "Story".into(),
            chips: vec![ItemChip {
                text: status.into(),
                ..Default::default()
            }],
            ..Default::default()
        }),
        updated_at: "2026-05-01T10:00:00Z".parse().unwrap(),
    }
}

/// Core with Jira connected.
async fn rig() -> Rig {
    let dir = private_tempdir();
    let root = dir.path().to_path_buf();
    std::fs::create_dir_all(root.join("home")).unwrap();
    let cfg = config(&root);
    std::fs::create_dir_all(&cfg.data_dir).unwrap();
    let jira = Arc::new(Jira::default());
    let store = Arc::new(Store::open(cfg.db_path()).unwrap());
    let broker = Arc::new(
        Broker::new(Arc::new(NoCommands))
            .with_platform(Platform::MacOs)
            .with_keychain(Arc::new(Keychain::default())),
    );
    let core = app::start(cfg.clone(), store, broker, jira.clone())
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let client = Client::connect(&cfg.socket_path).await;
    let mut rig = Rig {
        _dir: dir,
        cfg,
        _core: core,
        client,
        jira,
    };
    let login = json!({"name": "jira", "site": "team.atlassian.net",
        "email": "ann@example.com", "token": TOKEN});
    let entry = rig.ok("connectors.connect", login).await;
    assert_eq!(entry["state"], "connected", "{entry}");
    rig
}

impl Rig {
    async fn ok(&mut self, method: &str, params: Value) -> Value {
        let answer = self.client.call(1, method, params).await;
        assert!(answer.get("error").is_none(), "{method} failed: {answer}");
        answer["result"].clone()
    }

    fn put(&self, item: &SourceItem) {
        let store = Store::open(self.cfg.db_path()).unwrap();
        store.upsert_source_item(item).unwrap();
    }
}

#[tokio::test]
async fn opening_an_item_reads_it_whole_and_the_list_stays_small() {
    let mut rig = rig().await;
    rig.put(&item("DO-7", SourceKind::Jira, "To Do"));
    let mut watcher = Client::connect(&rig.cfg.socket_path).await;
    watcher.call(1, "events.subscribe", Value::Null).await;

    let opened = rig.ok("inbox.open", json!({"id": "item:DO-7"})).await;
    assert_eq!(opened["seen"], true, "{opened}");
    assert_eq!(opened["title"], "Retry uploads");
    assert_eq!(opened.get("detail_error"), None);
    let sections = &opened["detail"]["sections"];
    assert_eq!(sections[1]["comments"][0]["author"], "Noam", "{opened}");
    let line = watcher.recv().await.unwrap();
    assert_eq!(line["params"]["data"]["unseen"], 0, "{line}");

    let listed = rig.ok("inbox.list", json!({})).await;
    assert_eq!(listed[0]["title"], "Retry uploads");
    let detail = &listed[0]["detail"];
    assert_eq!(detail["type_label"], "Issue", "{detail}");
    assert_eq!(detail["chips"][0]["text"], "To Do");
    assert_eq!(detail["sections"], json!([]));
    assert_eq!(detail.get("fetched_at"), None);

    // Opening what was seen tells of nothing, so an app may read it again on any event.
    rig.ok("inbox.open", json!({"id": "item:DO-7"})).await;
    rig.ok("inbox.dismiss", json!({"id": "item:DO-7"})).await;
    let line = watcher.recv().await.unwrap();
    assert_eq!(line["params"]["type"], "inbox_changed");
    let next = tokio::time::timeout(std::time::Duration::from_millis(200), watcher.recv()).await;
    assert!(next.is_err(), "one event only: {next:?}");
}

#[tokio::test]
async fn a_source_that_does_not_answer_gives_the_stored_item_and_says_why() {
    let mut rig = rig().await;
    rig.put(&item("DO-7", SourceKind::Jira, "To Do"));
    rig.jira.down.store(true, Ordering::SeqCst);
    let opened = rig.ok("inbox.open", json!({"id": "item:DO-7"})).await;
    assert_eq!(opened["title"], "as the poll had it");
    assert_eq!(opened["seen"], true);
    let why = opened["detail_error"].as_str().unwrap();
    assert!(why.contains("Jira"), "{why}");
    assert!(!why.contains(TOKEN), "{why}");
    let unknown = rig
        .client
        .call(2, "inbox.open", json!({"id": "nope"}))
        .await;
    assert!(unknown.get("error").is_some(), "{unknown}");
}

#[tokio::test]
async fn a_source_that_stays_silent_is_given_up_after_15_seconds() {
    let mut rig = rig().await;
    rig.put(&item("DO-7", SourceKind::Jira, "To Do"));
    rig.jira.silent.store(true, Ordering::SeqCst);
    // The clock jumps to the next timer whenever nothing else is left to do.
    tokio::time::pause();
    let asked = tokio::time::Instant::now();
    let opened = rig.ok("inbox.open", json!({"id": "item:DO-7"})).await;
    let waited = asked.elapsed().as_secs();
    assert_eq!(opened["detail_error"], "Jira did not answer in time");
    assert!((15..20).contains(&waited), "{waited}");
}

#[tokio::test]
async fn slack_holds_only_marked_messages_and_opening_one_asks_nobody() {
    let mut rig = rig().await;
    for status in ["mention", "saved", "reacted"] {
        rig.put(&item(status, SourceKind::Slack, status));
    }
    let listed = rig.ok("inbox.list", json!({})).await;
    assert_eq!(listed.as_array().unwrap().len(), 1, "{listed}");
    assert_eq!(listed[0]["status"], "reacted");
    let opened = rig.ok("inbox.open", json!({"id": "item:reacted"})).await;
    assert_eq!(opened["seen"], true);
    assert_eq!(opened.get("detail_error"), None);
    assert_eq!(rig.jira.reads.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn an_agent_on_an_item_never_opened_gets_it_read_whole() {
    let mut rig = rig().await;
    rig.put(&item("DO-7", SourceKind::Jira, "To Do"));
    let params = json!({"workspace": {"kind": "scratch"}, "source_item_id": "item:DO-7"});
    let session = rig.ok("sessions.create", params).await;
    let id = session["id"].clone();
    let mut brief = String::new();
    for _ in 0..300 {
        let session = rig.ok("sessions.get", json!({"id": id})).await;
        brief = file(&session, "brief.md");
        if !brief.is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(brief.contains("agreed: three times"), "{brief}");
    let listed = rig.ok("inbox.list", json!({})).await;
    assert_eq!(listed[0]["seen"], false, "the owner has not looked at it");
    until("one read", || rig.jira.reads.load(Ordering::SeqCst) == 1).await;
}
