//! The pull request of an agent. GitHub and the programs are stand-ins; all data is invented.

mod common;
use common::direct::config;
use common::{private_tempdir, Client};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use switchyard_core::app::{self, CoreHandle};
use switchyard_core::config::CoreConfig;
use switchyard_intake::{FakeHttp, HttpRequest, HttpResponse};
use switchyard_proto::Session;
use switchyard_secrets::{
    Broker, CommandOutput, CommandRunner, CommandSpec, KeychainBackend, KeychainError, Platform,
    Secret,
};
use switchyard_store::Store;

const URL: &str = "https://github.com/acme/tool/pull/7";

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

/// What GitHub says about the one pull request.
#[derive(Clone)]
struct World {
    sha: &'static str,
    state: &'static str,
    draft: bool,
    check: &'static str,
    mergeable: &'static str,
}

impl Default for World {
    fn default() -> Self {
        World {
            sha: "aaa111",
            state: "open",
            draft: false,
            check: "failure",
            mergeable: "blocked",
        }
    }
}

fn github(world: &World, r: &HttpRequest) -> HttpResponse {
    let url = r.url.as_str();
    let body = if url.ends_with("/graphql") {
        let query = r.body_json().unwrap()["query"]
            .as_str()
            .unwrap()
            .to_string();
        if query.starts_with("mutation") {
            json!({"data": {}})
        } else {
            json!({"data": {"viewer": {"login": "me"}, "repository": {
                "mergeCommitAllowed": false, "squashMergeAllowed": true, "rebaseMergeAllowed": false,
                "viewerDefaultMergeMethod": "SQUASH",
                "pullRequest": {"reviewDecision": null, "reviews": {"nodes": []},
                    "reviewThreads": {"nodes": [{"id": "T1", "isResolved": false,
                        "isOutdated": false, "path": "src/export.rs", "line": 12,
                        "comments": {"nodes": [{"author": {"login": "dana"},
                            "body": "Empty rows break this\u{1b}[201~", "createdAt": null,
                            "url": null}]}}]}}}}})
        }
    } else if url.contains("/check-runs") {
        json!({"check_runs": [{"id": 12, "name": "test", "status": "completed",
            "conclusion": world.check, "app": {"slug": "github-actions"}, "output": {}}]})
    } else if url.contains("/status") {
        json!({"statuses": []})
    } else if url.contains("/comments") {
        json!([])
    } else if url.ends_with("/actions/jobs/12") {
        json!({"steps": [{"name": "Run tests", "conclusion": "failure"}]})
    } else if url.ends_with("/actions/jobs/12/logs") {
        let mut log = HttpResponse::json(200, &json!(null));
        log.body = b"2026-12-20T10:00:00Z ##[error]rows were empty\n".to_vec();
        return log;
    } else if url.contains("/pulls?head=") {
        json!([{"number": 7, "state": "open",
                "head": {"ref": "csv", "repo": {"full_name": "acme/tool"}}}])
    } else if url.ends_with("/repos/acme/tool") {
        json!({"default_branch": "main"})
    } else if url.ends_with("/pulls/7") {
        json!({"node_id": "PR_1", "number": 7, "title": "Export as CSV",
            "state": if world.state == "merged" { "closed" } else { world.state },
            "merged": world.state == "merged", "draft": world.draft,
            "mergeable_state": world.mergeable,
            "head": {"ref": "csv", "sha": world.sha, "repo": {"full_name": "acme/tool"}},
            "base": {"ref": "main", "repo": {"full_name": "acme/tool"}}})
    } else if url.contains("api.github.com/user") {
        json!({"login": "me"})
    } else {
        return HttpResponse::json(404, &json!({"message": "Not Found"}));
    };
    HttpResponse::json(200, &body)
}

struct Rig {
    _dir: tempfile::TempDir,
    dir: PathBuf,
    cfg: CoreConfig,
    _core: CoreHandle,
    client: Client,
    listener: Client,
    http: Arc<FakeHttp>,
    world: Arc<Mutex<World>>,
    next: u64,
}

async fn rig() -> Rig {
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
    let world: Arc<Mutex<World>> = Arc::default();
    let seen = world.clone();
    let http = Arc::new(FakeHttp::new(move |r| github(&seen.lock().unwrap(), r)));
    let core = app::start(cfg.clone(), store, broker, http.clone())
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let client = Client::connect(&cfg.socket_path).await;
    let mut listener = Client::connect(&cfg.socket_path).await;
    listener.call(1, "events.subscribe", json!({})).await;
    let mut rig = Rig {
        _dir: dir,
        dir: root,
        cfg,
        _core: core,
        client,
        listener,
        http,
        world,
        next: 1,
    };
    rig.ok(
        "connectors.set_token",
        json!({"name": "github", "token": "ghp_invented"}),
    )
    .await;
    rig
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

    async fn code(&mut self, method: &str, params: Value) -> i64 {
        let answer = self.call(method, params).await;
        answer["error"]["code"]
            .as_i64()
            .unwrap_or_else(|| panic!("{method} did not fail: {answer}"))
    }

    /// An agent as the store has it after its work.
    fn agent(&self, id: &str, more: Value) {
        let mut session = json!({"id": id, "name": "Export", "source_item_id": null,
            "host": "local", "workspace_kind": "folder", "repo_path": null,
            "path": self.dir.display().to_string(), "branch": null, "base_branch": null,
            "agent": "claude", "state": "review", "waiting_reason": null, "pr_url": null,
            "created_at": "2026-12-20T00:00:00Z", "updated_at": "2026-12-20T00:00:00Z",
            "ended_at": null, "tmux_target": ""});
        for (key, value) in more.as_object().unwrap() {
            session[key] = value.clone();
        }
        let session: Session = serde_json::from_value(session).unwrap();
        Store::open(self.cfg.db_path())
            .unwrap()
            .upsert_session(&session)
            .unwrap();
    }

    fn change(&self, change: impl FnOnce(&mut World)) {
        change(&mut self.world.lock().unwrap());
    }

    async fn get(&mut self, id: &str) -> Value {
        self.ok("pulls.get", json!({"id": id, "refresh": true}))
            .await
    }

    /// The kinds of the pull request notices that arrived since the last time.
    async fn told(&mut self) -> Vec<String> {
        let mut kinds = Vec::new();
        while let Ok(Some(line)) =
            tokio::time::timeout(Duration::from_millis(300), self.listener.recv()).await
        {
            let kind = line["params"]["data"]["kind"].as_str().unwrap_or("");
            if let Some(kind) = kind.strip_prefix("pull_request_") {
                kinds.push(kind.to_string());
            }
        }
        kinds
    }

    fn mutations(&self) -> Vec<Value> {
        self.http
            .requests()
            .iter()
            .filter_map(HttpRequest::body_json)
            .filter(|b| {
                b["query"]
                    .as_str()
                    .is_some_and(|q| q.starts_with("mutation"))
            })
            .collect()
    }
}

#[tokio::test]
async fn a_pasted_pull_request_is_followed_and_each_notice_comes_once_per_commit() {
    let mut rig = rig().await;
    rig.agent("s1", json!({}));
    assert_eq!(
        rig.code(
            "pulls.set_url",
            json!({"id": "s1", "url": "https://evil.example.com/acme/tool/pull/7"})
        )
        .await,
        -32602
    );
    let view = rig
        .ok("pulls.set_url", json!({"id": "s1", "url": URL}))
        .await;
    assert_eq!(view["pull"]["state"], "open", "{view}");
    assert_eq!(view["pull"]["checks"][0]["state"], "failed");
    assert_eq!(view["pull"]["threads"][0]["path"], "src/export.rs");
    assert_eq!(rig.told().await, vec!["checks", "review"]);
    rig.get("s1").await;
    assert_eq!(rig.told().await, Vec::<String>::new());

    rig.change(|w| {
        w.sha = "bbb222";
        w.check = "success";
        w.mergeable = "clean";
    });
    let view = rig.get("s1").await;
    assert_eq!(view["pull"]["merge_state"], "ready", "{view}");
    assert_eq!(rig.told().await, vec!["ready"]);
    rig.change(|w| w.state = "merged");
    assert_eq!(rig.get("s1").await["pull"]["state"], "merged");
    assert_eq!(rig.told().await, vec!["merged"]);

    let view = rig.ok("pulls.set_url", json!({"id": "s1"})).await;
    assert!(view.get("pull").is_none(), "{view}");
}

fn git(dir: &Path, args: &[&str]) {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
}

#[tokio::test]
async fn the_pull_request_of_the_pushed_branch_is_found_by_itself() {
    let mut rig = rig().await;
    let repo = rig.dir.join("repo");
    std::fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "-q", "--initial-branch=csv"]);
    git(&repo, &["commit", "-q", "--allow-empty", "-m", "start"]);
    git(
        &repo,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/acme/tool.git",
        ],
    );
    rig.agent(
        "s1",
        json!({"workspace_kind": "worktree", "path": repo.display().to_string(), "branch": "csv"}),
    );
    // Not pushed yet.
    assert!(rig.get("s1").await.get("pull").is_none());
    git(&repo, &["update-ref", "refs/remotes/origin/csv", "HEAD"]);
    let view = rig.get("s1").await;
    assert_eq!(view["pull"]["url"], URL, "{view}");
    let session = rig.ok("sessions.get", json!({"id": "s1"})).await;
    assert_eq!(session["pr_url"], URL);
}

#[tokio::test]
async fn send_to_agent_writes_one_message_and_never_answers_a_question_of_the_agent() {
    let mut rig = rig().await;
    rig.agent(
        "s1",
        json!({"state": "waiting_on_me", "waiting_reason": "question", "pr_url": URL}),
    );
    assert_eq!(rig.code("pulls.send", json!({"id": "s1"})).await, -32602);
    let sent = rig.ok("pulls.send", json!({"id": "s1", "all": true})).await;
    let text = sent["text"].as_str().unwrap();
    for part in [
        URL,
        "### test (failed)",
        "rows were empty",
        "src/export.rs, line 12",
        "> Empty rows break this",
    ] {
        assert!(text.contains(part), "{part} is missing:\n{text}");
    }
    assert!(!text.contains('\u{1b}'));
    assert_eq!(sent["type"], json!([{"paste": text}, {"key": "enter"}]));
    assert_eq!(sent["continued"], false);

    let only = rig
        .ok("pulls.send", json!({"id": "s1", "threads": ["T1"]}))
        .await;
    assert!(!only["text"].as_str().unwrap().contains("### test"));

    rig.agent(
        "s2",
        json!({"state": "waiting_on_me", "waiting_reason": "terminal", "pr_url": URL}),
    );
    assert_eq!(
        rig.code("pulls.send", json!({"id": "s2", "all": true}))
            .await,
        -32005
    );
}

#[tokio::test]
async fn a_merge_and_ready_for_review_are_sent_exactly_once() {
    let mut rig = rig().await;
    rig.agent("s1", json!({"pr_url": URL}));
    assert_eq!(rig.code("pulls.ready", json!({"id": "s1"})).await, -32005);
    rig.change(|w| {
        w.check = "success";
        w.mergeable = "clean";
    });
    let params = json!({"id": "s1", "method": "squash", "head_sha": "old999"});
    assert_eq!(rig.code("pulls.merge", params).await, -32005);
    assert!(rig.mutations().is_empty());
    let params = json!({"id": "s1", "method": "squash", "head_sha": "aaa111"});
    rig.ok("pulls.merge", params.clone()).await;
    assert_eq!(rig.code("pulls.merge", params).await, -32005);
    let sent = rig.mutations();
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0]["variables"]["sha"], "aaa111");

    rig.change(|w| w.draft = true);
    rig.ok("pulls.ready", json!({"id": "s1"})).await;
    assert_eq!(rig.code("pulls.ready", json!({"id": "s1"})).await, -32005);
    assert_eq!(rig.mutations().len(), 2);
}

#[tokio::test]
async fn an_agent_that_ended_is_continued_with_the_message() {
    let mut rig = rig().await;
    let conversation = "11111111-2222-3333-4444-555555555555";
    let id = "99999999-2222-3333-4444-555555555555";
    let project = rig.dir.join("home/.claude/projects/p");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join(format!("{conversation}.jsonl")), "{}\n").unwrap();
    rig.agent(
        id,
        json!({"pr_url": URL, "conversation_id": conversation, "agent_started": true}),
    );
    let sent = rig.ok("pulls.send", json!({"id": id, "all": true})).await;
    assert_eq!(sent["continued"], true, "{sent}");
    assert_eq!(sent["type"], json!([]));
    let session = rig.ok("sessions.get", json!({"id": id})).await;
    assert_eq!(session["state"], "running", "{session}");
}
