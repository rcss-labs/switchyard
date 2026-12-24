//! Marked Slack messages in the inbox and their summary. Slack and the programs are stand-ins.

mod common;
use common::direct::{config, until};
use common::{private_tempdir, Client};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use switchyard_core::app::{self, CoreHandle};
use switchyard_core::config::CoreConfig;
use switchyard_intake::{FakeHttp, HttpRequest, HttpResponse};
use switchyard_proto::{DigestState, SourceItem, SourceKind};
use switchyard_secrets::{
    Broker, CommandOutput, CommandRunner, CommandSpec, KeychainBackend, KeychainError, Platform,
    Secret,
};
use switchyard_store::Store;

const TOKEN: &str = "xoxp-invented-token";
const LOG: &str = "https://ci.example.com/job/41";
const TICKET: &str = "https://example.atlassian.net/browse/OPS-21";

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
impl CommandRunner for NoCommands {
    fn run(&self, _: &CommandSpec) -> std::io::Result<CommandOutput> {
        Ok(CommandOutput {
            code: Some(44),
            stdout: Secret::new(String::new()),
            stderr: String::new(),
        })
    }
}

/// What the owner (U1) marked in the workspace.
#[derive(Default)]
struct Marks {
    /// With the trigger emoji, the newest last.
    robot: Vec<u64>,
    eyes: Vec<u64>,
    /// `reactions.list` answers an error.
    fails: bool,
}

fn slack(request: &HttpRequest, marks: &Marks) -> Value {
    let url = request.url.as_str();
    let ts = |n: u64| format!("{}.000100", 1_766_000_000 + n * 100);
    let message = |n: u64| {
        let by = |marked: &[u64]| {
            if marked.contains(&n) {
                vec!["U1"]
            } else {
                vec![]
            }
        };
        json!({"ts": ts(n), "user": "U2", "text": format!("Please fix export {n}, <{TICKET}|OPS-21>"),
               "reactions": [{"name": "robot_face", "users": by(&marks.robot)},
                             {"name": "eyes", "users": by(&marks.eyes)}],
               "permalink": format!("https://example.slack.com/archives/C1/p{n}")})
    };
    let asked = |key: &str| {
        let after = url.split(&format!("{key}=")).nth(1).unwrap_or("");
        let value = after.split('&').next().unwrap_or("").to_string();
        (1..=9).find(|n| ts(*n) == value).unwrap_or(1)
    };
    if url.contains("auth.test") {
        json!({"ok": true, "user_id": "U1"})
    } else if url.contains("reactions.list") && marks.fails {
        json!({"ok": false, "error": "internal_error"})
    } else if url.contains("reactions.list") {
        let items: Vec<Value> = (1..=9)
            .filter(|n| marks.robot.contains(n) || marks.eyes.contains(n))
            .map(|n| json!({"type": "message", "channel": "C1", "message": message(n)}))
            .collect();
        json!({"ok": true, "items": items})
    } else if url.contains("users.info") {
        json!({"ok": true, "user": {"profile": {"display_name": "Dana"}}})
    } else if url.contains("conversations.info") {
        json!({"ok": true, "channel": {"name": "ops-billing"}})
    } else if url.contains("conversations.replies") {
        json!({"ok": true, "messages": [message(asked("ts"))]})
    } else if url.contains("conversations.history") {
        json!({"ok": true, "messages": [
            {"ts": "1765000000.000100", "user": "U2", "text": format!("It failed again: <{LOG}>")}
        ]})
    } else {
        json!({"ok": false, "error": "unknown_method"})
    }
}

/// Stands in for Claude Code. `answer.json` is what it answers, `fail` makes it fail, and while
/// `hold` exists it waits for that file to go.
fn fake_claude(dir: &Path) -> String {
    script(
        &dir.join("claude"),
        &format!(
            r#"d='{d}'
echo "$@" > "$d/args.txt"
cat > "$d/stdin.$$"
cp "$d/stdin.$$" "$d/stdin.txt"
grep -o 'fix export [0-9]*' "$d/stdin.$$" | tail -1 >> "$d/runs"
while [ -e "$d/hold" ]; do sleep 0.05; done
[ -e "$d/fail" ] && exit 7
printf '{{"type":"result","is_error":false,"structured_output":'
cat "$d/answer.json"
printf '}}'"#,
            d = dir.display()
        ),
    )
}

fn script(path: &Path, body: &str) -> String {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path.display().to_string()
}

fn good_answer() -> Value {
    json!({
        "title": "Restore the **export** permission\nfor the `billing` bucket",
        "asked": format!("Restore the permission and rerun the export. See https://evil.example.com/x now\n[click](javascript:alert) www.evil.example.com HTTPS://evil.example.com ftp://evil.example.com {LOG}|/../../evil\n- then run `make export_all`\n- tell **Dana**"),
        "context": "The export failed again.\n# not a heading",
        "links": [TICKET, "https://evil.example.com/x", LOG, "file:///etc/passwd", TICKET]
    })
}

struct Rig {
    _dir: tempfile::TempDir,
    dir: PathBuf,
    cfg: CoreConfig,
    core: Option<CoreHandle>,
    client: Client,
    keychain: Arc<Keychain>,
    marks: Arc<Mutex<Marks>>,
    next: u64,
}

async fn start_core(
    cfg: &CoreConfig,
    keychain: Arc<Keychain>,
    marks: Arc<Mutex<Marks>>,
) -> CoreHandle {
    let store = Arc::new(Store::open(cfg.db_path()).unwrap());
    let broker = Arc::new(
        Broker::new(Arc::new(NoCommands))
            .with_platform(Platform::MacOs)
            .with_keychain(keychain),
    );
    let http = Arc::new(FakeHttp::new(move |request| {
        if request.url.contains("chat.postMessage") {
            return HttpResponse::json(200, &json!({"ok": true}));
        }
        let scopes = "reactions:read,channels:history,groups:history,im:history,mpim:history,\
                      users:read";
        let answer = slack(request, &marks.lock().unwrap());
        HttpResponse::json(200, &answer).with_header("x-oauth-scopes", scopes)
    }));
    app::start(cfg.clone(), store, broker, http)
        .await
        .unwrap_or_else(|e| panic!("{e}"))
}

/// The owner marks `marked` messages after the first look at their workspace.
async fn rig_with(marked: u64, tweak: impl FnOnce(&Path, &mut CoreConfig)) -> Rig {
    let mut rig = unseen_rig(0, tweak).await;
    rig.refresh().await;
    rig.mark(1..=marked);
    rig
}

/// `marked` messages are marked already, and Core has not looked at the workspace yet.
async fn unseen_rig(marked: u64, tweak: impl FnOnce(&Path, &mut CoreConfig)) -> Rig {
    let dir = private_tempdir();
    let root = dir.path().to_path_buf();
    std::fs::create_dir_all(root.join("home")).unwrap();
    let mut cfg = config(&root);
    cfg.claude_executable = Some(fake_claude(&root));
    tweak(&root, &mut cfg);
    std::fs::create_dir_all(&cfg.data_dir).unwrap();
    std::fs::write(root.join("answer.json"), good_answer().to_string()).unwrap();
    let keychain = Arc::new(Keychain::default());
    let marks = Arc::new(Mutex::new(Marks {
        robot: (1..=marked).collect(),
        ..Default::default()
    }));
    let core = start_core(&cfg, keychain.clone(), marks.clone()).await;
    let client = Client::connect(&cfg.socket_path).await;
    let mut rig = Rig {
        _dir: dir,
        dir: root,
        cfg,
        core: Some(core),
        client,
        keychain,
        marks,
        next: 0,
    };
    rig.ok(
        "connectors.set_token",
        json!({"name": "slack", "token": TOKEN}),
    )
    .await;
    rig.ok(
        "settings.save",
        json!({"settings": {"enabled_sources": ["slack"]}}),
    )
    .await;
    rig
}

async fn rig(marked: u64) -> Rig {
    rig_with(marked, |_, _| {}).await
}

fn id(n: u64) -> String {
    format!("slack:C1:{}.000100", 1_766_000_000 + n * 100)
}

fn state(item: &SourceItem) -> Option<DigestState> {
    Some(item.detail.as_ref()?.digest.as_ref()?.state)
}

fn titles(item: &SourceItem) -> Vec<&str> {
    let detail = item.detail.as_ref().unwrap();
    detail.sections.iter().map(|s| s.title.as_str()).collect()
}

impl Rig {
    async fn call(&mut self, method: &str, params: Value) -> Value {
        self.next += 1;
        self.client.call(self.next, method, params).await
    }

    async fn ok(&mut self, method: &str, params: Value) -> Value {
        let answer = self.call(method, params).await;
        assert!(answer.get("error").is_none(), "{method} failed: {answer}");
        answer["result"].clone()
    }

    async fn refresh(&mut self) {
        let answer = self.ok("inbox.refresh", Value::Null).await;
        assert_eq!(answer["errors"], json!([]), "{answer}");
    }

    fn mark(&self, messages: impl IntoIterator<Item = u64>) {
        self.marks.lock().unwrap().robot = messages.into_iter().collect();
    }

    /// The numbers of the messages in the inbox.
    async fn listed(&mut self) -> Vec<u64> {
        let listed = self.ok("inbox.list", json!({})).await;
        let listed = listed.as_array().unwrap();
        let mut numbers: Vec<u64> = (1..=9)
            .filter(|n| listed.iter().any(|i| i["id"] == id(*n)))
            .collect();
        numbers.sort();
        numbers
    }

    fn store(&self) -> Store {
        Store::open(self.cfg.db_path()).unwrap()
    }

    fn item(&self, id: &str) -> SourceItem {
        self.store().get_source_item(id).unwrap().unwrap()
    }

    async fn settled(&self, id: &str, wanted: DigestState) -> SourceItem {
        let store = self.store();
        until(&format!("{id} is {wanted:?}"), || {
            let item = store.get_source_item(id).unwrap();
            item.as_ref().and_then(state) == Some(wanted)
        })
        .await;
        self.item(id)
    }

    fn runs(&self) -> Vec<String> {
        let text = std::fs::read_to_string(self.dir.join("runs")).unwrap_or_default();
        text.lines().map(str::to_string).collect()
    }

    async fn started(&self, runs: usize) {
        until("the program started", || self.runs().len() >= runs).await;
    }

    fn set(&self, name: &str, on: bool) {
        let path = self.dir.join(name);
        if on {
            std::fs::write(path, "").unwrap();
        } else {
            std::fs::remove_file(path).unwrap();
        }
    }
}

#[tokio::test]
async fn a_marked_message_becomes_a_summary_with_its_conversation() {
    let mut rig = rig(1).await;
    let mut watcher = Client::connect(&rig.cfg.socket_path).await;
    watcher.call(1, "events.subscribe", Value::Null).await;
    rig.set("hold", true);
    rig.refresh().await;
    let item = rig.item(&id(1));
    assert_eq!(state(&item), Some(DigestState::Working));
    assert_eq!(item.title, "Please fix export 1, OPS-21");
    rig.started(1).await;
    rig.set("hold", false);

    let item = rig.settled(&id(1), DigestState::Ready).await;
    assert_eq!(
        item.title,
        "Restore the export permission for the billing bucket"
    );
    let detail = item.detail.as_ref().unwrap();
    assert_eq!(
        titles(&item),
        ["What is asked", "Context", "Links", "Original conversation"]
    );
    assert!(detail.chips.is_empty());
    let facts: Vec<(&str, &str)> = detail
        .facts
        .iter()
        .map(|f| (f.label.as_str(), f.text.as_str()))
        .collect();
    assert_eq!(facts[..2], [("Channel", "#ops-billing"), ("From", "Dana")]);
    let asked = detail.sections[0].markdown.as_deref().unwrap();
    assert!(!asked.to_lowercase().contains("evil"), "{asked}");
    assert!(asked.contains("\\[click\\]"), "{asked}");
    assert!(
        asked.ends_with("\n- then run `make export_all`\n- tell **Dana**"),
        "{asked}"
    );
    let context = detail.sections[1].markdown.as_deref().unwrap();
    assert!(context.ends_with("\\# not a heading"), "{context}");
    let links: Vec<&str> = detail.sections[2]
        .links
        .iter()
        .filter_map(|l| l.url.as_deref())
        .collect();
    assert_eq!(links, [TICKET, LOG]);
    let conversation = &detail.sections[3];
    assert!(conversation.collapsed);
    let marked: Vec<bool> = conversation.comments.iter().map(|c| c.marked).collect();
    assert_eq!(marked, [false, true]);
    assert!(
        item.body.starts_with("## What is asked\n\nRestore"),
        "{}",
        item.body
    );
    assert!(item.body.contains(TICKET) && !item.seen && item.changes.is_empty());

    let args = std::fs::read_to_string(rig.dir.join("args.txt")).unwrap();
    assert!(
        args.contains("--model sonnet") && args.contains("--tools  "),
        "{args}"
    );
    let prompt = std::fs::read_to_string(rig.dir.join("stdin.txt")).unwrap();
    assert!(
        prompt.contains("It failed again") && prompt.contains("#ops-billing"),
        "{prompt}"
    );
    assert!(!prompt.contains(TOKEN));
    // The list is told when the summary is there.
    let mut told = 0;
    while told < 2 {
        let line = tokio::time::timeout(common::PATIENCE, watcher.recv())
            .await
            .expect("no second inbox_changed")
            .unwrap();
        told += usize::from(line["params"]["type"] == "inbox_changed");
    }

    // Another poll brings the raw message again: the summary stays, and nothing became new.
    rig.ok("inbox.mark_seen", json!({"id": id(1)})).await;
    rig.refresh().await;
    let again = rig.item(&id(1));
    assert_eq!((again.title, again.seen), (item.title, true));
    assert_eq!(rig.runs().len(), 1);
}

#[tokio::test]
async fn a_failed_summary_shows_the_conversation_and_can_be_tried_again() {
    let mut rig = rig(1).await;
    rig.set("fail", true);
    rig.refresh().await;
    let item = rig.settled(&id(1), DigestState::Failed).await;
    let digest = item.detail.as_ref().unwrap().digest.clone().unwrap();
    assert_eq!(
        digest.problem.as_deref(),
        Some("Claude Code: exited with status 7")
    );
    assert_eq!(titles(&item), ["Original conversation"]);
    let section = &item.detail.as_ref().unwrap().sections[0];
    assert!(!section.collapsed && section.comments.len() == 2);
    // Not by itself.
    rig.refresh().await;
    assert_eq!(state(&rig.item(&id(1))), Some(DigestState::Failed));

    rig.set("fail", false);
    rig.set("hold", true);
    let answer = rig.ok("inbox.digest", json!({"id": id(1)})).await;
    assert_eq!(answer["detail"]["digest"], json!({"state": "working"}));
    rig.set("hold", false);
    rig.settled(&id(1), DigestState::Ready).await;
    assert_eq!(rig.runs().len(), 2);
}

#[tokio::test]
async fn only_slack_items_have_a_summary() {
    let mut rig = rig(0).await;
    let mut issue = old_item("github:x", "open");
    issue.source = SourceKind::Github;
    rig.store().upsert_source_item(&issue).unwrap();
    for (asked, code) in [
        ("github:x", switchyard_proto::error_code::INVALID_PARAMS),
        ("slack:nope", switchyard_proto::error_code::NOT_FOUND),
    ] {
        let answer = rig.call("inbox.digest", json!({"id": asked})).await;
        assert_eq!(answer["error"]["code"], code, "{answer}");
    }
}

#[tokio::test]
async fn two_run_at_a_time_newest_first_and_what_was_put_away_is_left_alone() {
    let mut rig = rig(4).await;
    rig.set("hold", true);
    rig.refresh().await;
    rig.started(2).await;
    // Both places are taken, so the two older ones wait.
    rig.ok("inbox.dismiss", json!({"id": id(2)})).await;
    rig.store()
        .set_source_item_session(&id(1), Some("a-session"))
        .unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    let mut running = rig.runs();
    running.sort();
    assert_eq!(running, ["fix export 3", "fix export 4"]);
    rig.set("hold", false);
    rig.settled(&id(4), DigestState::Ready).await;
    rig.settled(&id(3), DigestState::Ready).await;
    let store = rig.store();
    until("the two others stop waiting", || {
        [1, 2].iter().all(|n| {
            let item = store.get_source_item(&id(*n)).unwrap().unwrap();
            state(&item).is_none()
        })
    })
    .await;
    assert_eq!(rig.runs().len(), 2);
    // Asked for, it is made all the same.
    rig.ok("inbox.digest", json!({"id": id(1)})).await;
    rig.settled(&id(1), DigestState::Ready).await;
}

#[tokio::test]
async fn a_summary_that_a_stop_cut_off_is_made_after_the_next_start() {
    let mut rig = rig(1).await;
    rig.set("hold", true);
    rig.refresh().await;
    rig.started(1).await;
    let asked = std::time::Instant::now();
    rig.core.take().unwrap().stop().await;
    assert!(asked.elapsed() < std::time::Duration::from_secs(20));
    assert_eq!(state(&rig.item(&id(1))), Some(DigestState::Working));

    rig.set("hold", false);
    rig.core = Some(start_core(&rig.cfg, rig.keychain.clone(), rig.marks.clone()).await);
    rig.settled(&id(1), DigestState::Ready).await;
}

#[tokio::test]
async fn without_claude_code_the_summary_is_made_by_codex() {
    let mut rig = rig_with(1, |dir, cfg| {
        cfg.claude_executable = None;
        let answer = json!({"title": "From Codex", "asked": "a", "context": "", "links": []});
        let line = json!({"type": "item.completed",
            "item": {"type": "agent_message", "text": answer.to_string()}});
        cfg.codex_executable = Some(script(
            &dir.join("codex"),
            &format!("[ \"$1\" = features ] && exit 1\ncat >/dev/null\ncat <<'JSON'\n{line}\nJSON"),
        ));
    })
    .await;
    rig.refresh().await;
    until("the summary is made or failed", || {
        state(&rig.item(&id(1))) != Some(DigestState::Working)
    })
    .await;
    let item = rig.item(&id(1));
    let digest = item.detail.as_ref().unwrap().digest.as_ref().unwrap();
    assert_eq!(digest.problem, None);
    assert_eq!(item.title, "From Codex");
    assert_eq!(titles(&item), ["What is asked", "Original conversation"]);
}

fn old_item(id: &str, status: &str) -> SourceItem {
    serde_json::from_value(json!({"id": id, "source": "slack", "external_id": id,
        "url": "", "title": "t", "body": "b", "status": status, "seen": true,
        "dismissed": false, "updated_at": "2026-12-01T10:00:00Z"}))
    .unwrap()
}

#[tokio::test]
async fn old_mentions_and_saved_items_go_unless_a_session_works_on_them() {
    let mut rig = rig(0).await;
    let store = rig.store();
    for (item, status) in [
        ("slack:m", "mention"),
        ("slack:s", "saved"),
        ("slack:linked", "mention"),
    ] {
        store.upsert_source_item(&old_item(item, status)).unwrap();
    }
    store
        .set_source_item_session("slack:linked", Some("a-session"))
        .unwrap();
    rig.refresh().await;
    let left: Vec<String> = store
        .list_source_items()
        .unwrap()
        .into_iter()
        .map(|i| i.id)
        .collect();
    assert_eq!(left, ["slack:linked"]);
}

#[tokio::test]
async fn a_message_marked_before_this_version_is_reworded_without_becoming_new() {
    let mut rig = unseen_rig(1, |_, _| {}).await;
    let mut old = old_item(&id(1), "reacted");
    old.external_id = id(1).trim_start_matches("slack:").to_string();
    old.title = "Please fix <@U1>".into();
    rig.store().upsert_source_item(&old).unwrap();
    rig.refresh().await;
    let item = rig.settled(&id(1), DigestState::Ready).await;
    assert!(item.seen && item.changes.is_empty(), "{item:?}");
}

#[tokio::test]
async fn a_slack_item_takes_a_reply_and_is_put_away() {
    let mut rig = rig(1).await;
    rig.refresh().await;
    rig.settled(&id(1), DigestState::Ready).await;
    let opened = rig.ok("inbox.open", json!({"id": id(1)})).await;
    let actions = &opened["detail"]["actions"];
    assert_eq!(actions[0]["id"], "reply", "{opened}");
    assert_eq!(actions[1]["id"], "done");
    // The stand-in lists the token's permissions, and chat:write is not among them.
    let blocked = actions[0]["blocked"].as_str().unwrap();
    assert!(blocked.contains("chat:write"), "{blocked}");
    let status = rig.ok("connectors.list", Value::Null).await;
    assert!(
        status.to_string().contains(r#""state":"connected""#),
        "{status}"
    );

    let replied = rig
        .ok(
            "inbox.act",
            json!({"id": id(1), "action": "reply", "value": "on it"}),
        )
        .await;
    assert_eq!(titles(&rig.item(&id(1)))[0], "What is asked");
    assert_eq!(replied["detail"]["actions"][0]["id"], "reply");
    let done = rig
        .ok("inbox.act", json!({"id": id(1), "action": "done"}))
        .await;
    assert_eq!(done["dismissed"], true);
    assert!(rig.item(&id(1)).dismissed);
}

#[tokio::test]
async fn an_old_mention_that_is_also_marked_keeps_its_flags() {
    let mut rig = unseen_rig(1, |_, _| {}).await;
    let mut old = old_item(&id(1), "mention");
    old.external_id = id(1).trim_start_matches("slack:").to_string();
    old.dismissed = true;
    rig.store().upsert_source_item(&old).unwrap();
    // As after an update: Core starts before the first poll.
    rig.core.take().unwrap().stop().await;
    rig.core = Some(start_core(&rig.cfg, rig.keychain.clone(), rig.marks.clone()).await);
    rig.client = Client::connect(&rig.cfg.socket_path).await;
    rig.refresh().await;
    let item = rig.item(&id(1));
    assert_eq!(item.status, "reacted");
    assert!(
        item.seen && item.dismissed && item.changes.is_empty(),
        "{item:?}"
    );
}

#[tokio::test]
async fn a_summary_that_was_running_when_the_item_was_dismissed_leaves_no_digest() {
    let mut rig = rig(1).await;
    rig.set("hold", true);
    rig.refresh().await;
    rig.started(1).await;
    rig.ok("inbox.dismiss", json!({"id": id(1)})).await;
    rig.set("hold", false);
    let store = rig.store();
    until("the summary is stored", || {
        let item = store.get_source_item(&id(1)).unwrap().unwrap();
        item.title.starts_with("Restore")
    })
    .await;
    let item = rig.item(&id(1));
    assert_eq!(state(&item), None);
    assert!(item.dismissed && item.changes.is_empty());
}

#[tokio::test]
async fn an_agent_started_before_the_summary_gets_the_whole_conversation() {
    let mut rig = rig(1).await;
    rig.set("hold", true);
    rig.refresh().await;
    rig.started(1).await;
    // The conversation that the summary read is not stored yet.
    assert_eq!(
        rig.item(&id(1)).detail.unwrap().sections[0].comments.len(),
        1
    );
    let params = json!({"workspace": {"kind": "scratch"}, "source_item_id": id(1)});
    let session = rig.ok("sessions.create", params).await;
    let mut brief = String::new();
    for _ in 0..300 {
        let found = rig.ok("sessions.get", json!({"id": session["id"]})).await;
        let path = Path::new(found["path"].as_str().unwrap_or("/nonexistent"));
        brief = std::fs::read_to_string(path.join(".switchyard/brief.md")).unwrap_or_default();
        if !brief.is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(brief.contains("It failed again"), "{brief}");
    assert_eq!(
        rig.item(&id(1)).detail.unwrap().sections[0].comments.len(),
        2
    );
    rig.set("hold", false);
}

#[tokio::test]
async fn what_waits_when_slack_is_turned_off_can_be_tried_again() {
    let mut rig = rig(3).await;
    rig.set("hold", true);
    rig.refresh().await;
    rig.started(2).await;
    rig.ok(
        "settings.save",
        json!({"settings": {"enabled_sources": []}}),
    )
    .await;
    rig.set("hold", false);
    let item = rig.settled(&id(1), DigestState::Failed).await;
    let digest = item.detail.unwrap().digest.unwrap();
    assert_eq!(digest.problem.as_deref(), Some("Slack is turned off."));
    assert_eq!(rig.runs().len(), 2);
    rig.ok("inbox.digest", json!({"id": id(1)})).await;
    rig.settled(&id(1), DigestState::Ready).await;
}

#[tokio::test]
async fn only_messages_marked_after_the_first_look_come_in() {
    let mut rig = unseen_rig(2, |_, _| {}).await;
    // The first look must succeed: what a failed one missed is not taken for new later.
    rig.marks.lock().unwrap().fails = true;
    let failed = rig.ok("inbox.refresh", Value::Null).await;
    assert_ne!(failed["errors"], json!([]));
    rig.marks.lock().unwrap().fails = false;
    rig.refresh().await;
    assert_eq!(rig.listed().await, Vec::<u64>::new());

    // An old message, marked now. What was known is still known after a restart.
    rig.core.take().unwrap().stop().await;
    rig.mark([1, 2, 3]);
    rig.core = Some(start_core(&rig.cfg, rig.keychain.clone(), rig.marks.clone()).await);
    rig.client = Client::connect(&rig.cfg.socket_path).await;
    rig.refresh().await;
    assert_eq!(rig.listed().await, [3]);
    rig.settled(&id(3), DigestState::Ready).await;
    assert_eq!(rig.runs(), ["fix export 3"]);

    // A look that fails forgets nothing and loses nothing.
    rig.mark([1, 2, 3, 4]);
    rig.marks.lock().unwrap().fails = true;
    rig.ok("inbox.refresh", Value::Null).await;
    rig.marks.lock().unwrap().fails = false;
    rig.refresh().await;
    assert_eq!(rig.listed().await, [3, 4]);
}

#[tokio::test]
async fn what_is_marked_is_written_again_when_it_could_not_be() {
    let mut rig = rig(0).await;
    // A folder where the new file is to be written.
    let blocked = rig.cfg.data_dir.join("slack-marks.json.new");
    std::fs::create_dir(&blocked).unwrap();
    rig.mark([1]);
    rig.refresh().await;
    rig.ok("inbox.dismiss", json!({"id": id(1)})).await;
    std::fs::remove_dir(&blocked).unwrap();
    rig.refresh().await;

    rig.core.take().unwrap().stop().await;
    rig.core = Some(start_core(&rig.cfg, rig.keychain.clone(), rig.marks.clone()).await);
    rig.client = Client::connect(&rig.cfg.socket_path).await;
    rig.refresh().await;
    assert_eq!(rig.listed().await, Vec::<u64>::new(), "it was put away");
}

#[tokio::test]
async fn a_summary_made_while_its_message_was_put_away_is_not_made_again() {
    let mut rig = rig(1).await;
    rig.set("hold", true);
    rig.refresh().await;
    rig.started(1).await;
    rig.ok("inbox.dismiss", json!({"id": id(1)})).await;
    rig.set("hold", false);
    until("the summary is stored", || {
        rig.item(&id(1)).title.starts_with("Restore")
    })
    .await;
    rig.mark([]);
    rig.refresh().await;
    rig.mark([1]);
    rig.refresh().await;
    let item = rig.item(&id(1));
    assert!(!item.dismissed);
    assert_eq!(state(&item), Some(DigestState::Ready));
}

#[tokio::test]
async fn a_message_that_is_marked_again_comes_back() {
    let mut rig = rig(1).await;
    rig.refresh().await;
    rig.settled(&id(1), DigestState::Ready).await;
    rig.ok("inbox.mark_seen", json!({"id": id(1)})).await;
    rig.ok("inbox.dismiss", json!({"id": id(1)})).await;
    rig.refresh().await;
    assert_eq!(rig.listed().await, Vec::<u64>::new(), "still marked");

    rig.mark([]);
    rig.refresh().await;
    rig.mark([1]);
    rig.refresh().await;
    assert_eq!(rig.listed().await, [1]);
    assert!(!rig.item(&id(1)).seen);
    // Its summary is still there, and none is asked for.
    assert_eq!(state(&rig.item(&id(1))), Some(DigestState::Ready));
}

#[tokio::test]
async fn another_trigger_emoji_starts_with_a_first_look_again() {
    let mut rig = rig(0).await;
    rig.marks.lock().unwrap().eyes = vec![1, 2];
    let settings = json!({"enabled_sources": ["slack"], "slack_trigger_emoji": "eyes"});
    rig.ok("settings.save", json!({"settings": settings})).await;
    rig.refresh().await;
    assert_eq!(rig.listed().await, Vec::<u64>::new());
    rig.marks.lock().unwrap().eyes = vec![1, 2, 3];
    rig.refresh().await;
    assert_eq!(rig.listed().await, [3]);
}
