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
use switchyard_intake::http::Method;
use switchyard_intake::{HttpClient, HttpRequest, HttpResponse, IntakeError};
use switchyard_proto::{error_code, ItemChip, ItemDetail, SessionState, SourceItem, SourceKind};
use switchyard_secrets::{Broker, KeychainBackend, KeychainError, Platform, Secret};
use switchyard_store::Store;

const TOKEN: &str = "jira-token-5e0f";

#[derive(Default)]
struct Jira {
    down: AtomicBool,
    silent: AtomicBool,
    reads: AtomicUsize,
    /// The paths that were written to.
    writes: Mutex<Vec<String>>,
    /// What a write is answered with; 0 is success.
    write_status: AtomicUsize,
    /// A write waits while this is set.
    hold: AtomicBool,
    /// Key, status and its category of the tickets that Jira has; the search returns those with
    /// `true`.
    tickets: Mutex<Vec<(&'static str, &'static str, &'static str, bool)>>,
    /// The keys whose status was asked for.
    asked: Mutex<Vec<String>>,
}

impl Jira {
    fn issues(&self, wanted: impl Fn(&str, bool) -> bool) -> Vec<Value> {
        let tickets = self.tickets.lock().unwrap();
        let wanted = tickets.iter().filter(|t| wanted(t.0, t.3));
        wanted
            .map(|(key, status, category, _)| {
                json!({"id": "1", "key": key, "fields": {"summary": format!("title of {key}"),
                    "status": {"name": status, "statusCategory": {"key": category}},
                    "updated": "2026-05-01T10:00:00.000+0000"}})
            })
            .collect()
    }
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
            let issues = self.issues(|_, found| found);
            return ok(json!({"issues": issues, "isLast": true}));
        }
        if request.url.ends_with("/issue/bulkfetch") {
            if self.down.load(Ordering::SeqCst) {
                return Ok(HttpResponse::json(502, &json!({})));
            }
            let body: Value = serde_json::from_slice(request.body.as_deref().unwrap()).unwrap();
            let keys: Vec<String> = serde_json::from_value(body["issueIdsOrKeys"].clone()).unwrap();
            let issues = self.issues(|key, _| keys.iter().any(|k| k == key));
            *self.asked.lock().unwrap() = keys;
            return ok(json!({"issues": issues, "issueErrors": []}));
        }
        if request.method != Method::Get {
            let path = request.url.split("/issue/").nth(1).unwrap().to_string();
            self.writes.lock().unwrap().push(path);
            while self.hold.load(Ordering::SeqCst) {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
            return Ok(match self.write_status.load(Ordering::SeqCst) {
                0 => HttpResponse::json(201, &json!({})),
                status => HttpResponse::json(
                    status as u16,
                    &json!({"errorMessages": [format!("No, {TOKEN}")]}),
                ),
            });
        }
        if request.url.contains("/transitions?") {
            return ok(json!({"transitions": [{"id": "31", "name": "Done"}]}));
        }
        if request.url.contains("/mypermissions?") {
            return ok(json!({"permissions": {}}));
        }
        if request.url.contains("/assignable/search?") {
            return ok(json!([{"accountId": "a1", "displayName": "Dana"}]));
        }
        if request.url.ends_with("?fields=status") {
            if self.down.load(Ordering::SeqCst) {
                return Ok(HttpResponse::json(502, &json!({})));
            }
            return ok(json!({"fields": {"status": {"name": "To Do"}}}));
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

/// Stands in for Claude Code: it keeps what it was asked and writes a comment.
fn fake_claude(dir: &std::path::Path) -> String {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join("claude");
    let body = format!(
        r#"#!/bin/sh
cat > '{}/stdin.txt'
printf '{{"type":"result","is_error":false,"structured_output":{{"text":" Done in **main**. "}}}}'
"#,
        dir.display()
    );
    std::fs::write(&path, body).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path.display().to_string()
}

/// Core with Jira connected.
async fn rig() -> Rig {
    let dir = private_tempdir();
    let root = dir.path().to_path_buf();
    std::fs::create_dir_all(root.join("home")).unwrap();
    let mut cfg = config(&root);
    cfg.claude_executable = Some(fake_claude(&root));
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

impl Rig {
    fn writes(&self) -> Vec<String> {
        self.jira.writes.lock().unwrap().clone()
    }

    async fn error(&mut self, method: &str, params: Value) -> Value {
        let answer = self.client.call(1, method, params).await;
        assert!(answer.get("error").is_some(), "{method} passed: {answer}");
        answer["error"].clone()
    }
}

fn act(action: &str, value: &str) -> Value {
    json!({"id": "item:DO-7", "action": action, "value": value})
}

#[tokio::test]
async fn an_action_is_sent_once_and_answers_the_item_as_jira_then_has_it() {
    let mut rig = rig().await;
    rig.put(&item("DO-7", SourceKind::Jira, "To Do"));
    let opened = rig.ok("inbox.open", json!({"id": "item:DO-7"})).await;
    let ids: Vec<&str> = opened["detail"]["actions"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|a| a["id"].as_str())
        .collect();
    assert_eq!(ids, ["status", "assign", "comment"]);

    let answer = rig.ok("inbox.act", act("comment", "ok")).await;
    assert_eq!(rig.writes(), ["DO-7/comment"]);
    assert_eq!(answer["title"], "Retry uploads");
    assert_eq!(answer["detail"]["actions"][0]["id"], "status");
    rig.ok("inbox.act", act("status", "31")).await;
    assert_eq!(rig.writes(), ["DO-7/comment", "DO-7/transitions"]);
    let people = rig
        .ok("inbox.people", json!({"id": "item:DO-7", "query": "da"}))
        .await;
    assert_eq!(people, json!([{"id": "a1", "name": "Dana"}]));
    let listed = rig.ok("inbox.list", json!({})).await;
    assert!(listed[0]["detail"].get("actions").is_none(), "{listed}");
}

#[tokio::test]
async fn a_refusal_and_an_unclear_answer_are_told_apart_and_never_sent_again() {
    let mut rig = rig().await;
    rig.put(&item("DO-7", SourceKind::Jira, "To Do"));
    rig.jira.write_status.store(403, Ordering::SeqCst);
    let error = rig.error("inbox.act", act("comment", "ok")).await;
    assert_eq!(error["code"], error_code::CONNECTOR_REFUSED);
    let reason = error["data"]["reason"].as_str().unwrap();
    assert!(reason.contains("No, [token]"), "{reason}");
    assert!(!error.to_string().contains(TOKEN));

    rig.jira.write_status.store(502, Ordering::SeqCst);
    let reads = rig.jira.reads.load(Ordering::SeqCst);
    let error = rig.error("inbox.act", act("comment", "ok")).await;
    assert_eq!(error["code"], error_code::CONNECTOR_UNREACHABLE);
    let words = error["message"].as_str().unwrap();
    assert!(words.contains("before you try again"), "{words}");
    assert_eq!(rig.jira.reads.load(Ordering::SeqCst), reads + 1);
    assert_eq!(rig.writes().len(), 2);

    let error = rig.error("inbox.act", act("launch", "")).await;
    assert_eq!(error["code"], error_code::INVALID_PARAMS);
    let error = rig
        .error("inbox.act", json!({"id": "item:none", "action": "comment"}))
        .await;
    assert_eq!(error["code"], error_code::NOT_FOUND);
}

#[tokio::test]
async fn a_second_click_while_one_is_being_sent_sends_nothing() {
    let mut rig = rig().await;
    rig.put(&item("DO-7", SourceKind::Jira, "To Do"));
    rig.jira.hold.store(true, Ordering::SeqCst);
    let mut second = Client::connect(&rig.cfg.socket_path).await;
    let jira = rig.jira.clone();
    let clicks = async {
        until("the first write is under way", || {
            !jira.writes.lock().unwrap().is_empty()
        })
        .await;
        let answer = second.call(2, "inbox.act", act("comment", "ok")).await;
        jira.hold.store(false, Ordering::SeqCst);
        answer
    };
    let (first, refused) = tokio::join!(rig.ok("inbox.act", act("comment", "ok")), clicks);
    assert_eq!(first["title"], "Retry uploads");
    assert_eq!(
        refused["error"]["code"],
        error_code::CONNECTOR_REFUSED,
        "{refused}"
    );
    assert_eq!(rig.writes().len(), 1);
}

#[tokio::test]
async fn a_draft_is_written_from_the_ticket_and_the_agents_last_message_and_sent_nowhere() {
    let mut rig = rig().await;
    rig.put(&item("DO-7", SourceKind::Jira, "To Do"));
    let session = rig
        .ok(
            "sessions.create",
            json!({"workspace": {"kind": "scratch"}, "source_item_id": "item:DO-7"}),
        )
        .await;
    let store = Store::open(rig.cfg.db_path()).unwrap();
    let id = session["id"].as_str().unwrap().to_string();
    // The preparation may still be changing the session.
    until("the session is past preparing", || {
        store.get_session(&id).unwrap().unwrap().state != SessionState::Preparing
    })
    .await;
    let mut session = store.get_session(&id).unwrap().unwrap();
    session.last_message = Some("I raised the retry count to three.".into());
    store.upsert_session(&session).unwrap();

    let draft = rig
        .ok("inbox.draft_comment", json!({"id": "item:DO-7"}))
        .await;
    assert_eq!(draft, json!({"text": "Done in **main**."}));
    let prompt = std::fs::read_to_string(rig.cfg.home.parent().unwrap().join("stdin.txt")).unwrap();
    for part in [
        "Retry uploads",
        "agreed: three times",
        "I raised the retry count to three.",
    ] {
        assert!(prompt.contains(part), "{part} is not in {prompt}");
    }
    assert!(!prompt.contains(TOKEN));
    assert!(rig.writes().is_empty());
}

#[tokio::test]
async fn an_action_ends_within_25_seconds_also_when_jira_stays_silent() {
    let mut rig = rig().await;
    rig.put(&item("DO-7", SourceKind::Jira, "To Do"));
    rig.jira.hold.store(true, Ordering::SeqCst);
    rig.jira.silent.store(true, Ordering::SeqCst);
    tokio::time::pause();
    let asked = tokio::time::Instant::now();
    let error = rig.error("inbox.act", act("comment", "ok")).await;
    let waited = asked.elapsed().as_secs();
    assert_eq!(error["code"], error_code::CONNECTOR_UNREACHABLE, "{error}");
    assert!((10..25).contains(&waited), "{waited}");
    assert_eq!(rig.writes().len(), 1);
}

#[tokio::test]
async fn a_failed_read_before_a_write_says_that_nothing_was_sent() {
    let mut rig = rig().await;
    rig.put(&item("DO-7", SourceKind::Jira, "To Do"));
    rig.jira.down.store(true, Ordering::SeqCst);
    let error = rig.error("inbox.act", act("status", "31")).await;
    assert_eq!(error["code"], error_code::CONNECTOR_UNREACHABLE, "{error}");
    let words = error["message"].as_str().unwrap();
    assert!(words.contains("Nothing was sent"), "{words}");
    assert!(rig.writes().is_empty());
}

impl Rig {
    /// Asks Jira again, and answers the keys that the Inbox then lists.
    async fn listed(&mut self) -> Vec<String> {
        self.refresh().await;
        self.keys().await
    }

    async fn refresh(&mut self) {
        self.ok("inbox.refresh", json!({})).await;
    }

    async fn keys(&mut self) -> Vec<String> {
        let listed = self
            .ok("inbox.list", json!({"include_dismissed": true}))
            .await;
        let listed = listed.as_array().unwrap().iter();
        let mut keys: Vec<String> = listed
            .map(|item| item["external_id"].as_str().unwrap().to_string())
            .collect();
        keys.sort();
        keys
    }
}

#[tokio::test]
async fn a_ticket_that_is_done_or_cancelled_leaves_the_inbox() {
    let mut rig = rig().await;
    let set = |rig: &Rig, tickets: &[(&'static str, &'static str, &'static str, bool)]| {
        *rig.jira.tickets.lock().unwrap() = tickets.to_vec();
    };
    set(
        &rig,
        &[
            ("DO-1", "To Do", "new", true),
            ("DO-2", "To Do", "new", true),
            ("DO-3", "To Do", "new", true),
            ("DO-4", "To Do", "new", true),
        ],
    );
    assert_eq!(rig.listed().await, ["DO-1", "DO-2", "DO-3", "DO-4"]);

    // Finished tickets are no longer found by the search, so nothing tells of them. One that is
    // only no longer found, for example given to somebody else, stays; so does a deleted one.
    set(
        &rig,
        &[
            ("DO-1", "Fertig", "done", false),
            ("DO-2", "Cancelled", "indeterminate", false),
            ("DO-3", "In Progress", "indeterminate", false),
        ],
    );
    assert_eq!(rig.listed().await, ["DO-3", "DO-4"]);
    // What is over is not asked for again, and what the search returned neither.
    rig.refresh().await;
    let mut asked = rig.jira.asked.lock().unwrap().clone();
    asked.sort();
    assert_eq!(asked, ["DO-3", "DO-4"]);

    // A ticket that is opened again comes back, and a query that asks for finished ones does not
    // bring them in.
    set(
        &rig,
        &[
            ("DO-1", "To Do", "new", true),
            ("DO-9", "Done", "done", true),
        ],
    );
    assert_eq!(rig.listed().await, ["DO-1", "DO-3", "DO-4"]);
}

#[tokio::test]
async fn a_status_that_cannot_be_read_hides_nothing_and_leaves_jira_connected() {
    let mut rig = rig().await;
    *rig.jira.tickets.lock().unwrap() = vec![("DO-1", "To Do", "new", true)];
    assert_eq!(rig.listed().await, ["DO-1"]);
    *rig.jira.tickets.lock().unwrap() = vec![("DO-1", "Done", "done", false)];
    rig.jira.down.store(true, Ordering::SeqCst);
    assert_eq!(rig.listed().await, ["DO-1"]);
    let entries = rig.ok("connectors.list", json!({})).await;
    let mut entries = entries.as_array().unwrap().iter();
    let jira = entries.find(|entry| entry["name"] == "jira").unwrap();
    assert_eq!(jira["state"], "connected", "{jira}");
}

#[tokio::test]
async fn a_finished_ticket_with_an_agent_leaves_the_inbox_and_the_agent_stays() {
    let mut rig = rig().await;
    rig.put(&item("DO-7", SourceKind::Jira, "To Do"));
    let folder = rig.cfg.home.clone();
    let session = rig
        .ok(
            "sessions.create",
            json!({"source_item_id": "item:DO-7",
                "workspace": {"kind": "folder", "path": folder}}),
        )
        .await;
    // Its brief reads the ticket once more, and this Jira has another status for that.
    for _ in 0..400 {
        if rig.ok("sessions.list", json!({})).await[0]["state"] != "preparing" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    *rig.jira.tickets.lock().unwrap() = vec![("DO-7", "Done", "done", false)];
    assert!(rig.listed().await.is_empty());
    let sessions = rig.ok("sessions.list", json!({})).await;
    assert_eq!(sessions[0]["id"], session["id"]);
}
