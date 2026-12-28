//! The pull request of an agent. GitHub and the programs are stand-ins; all data is invented.

mod common;
use common::direct::{config, App, Yard};
use common::{private_tempdir, Client};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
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
    limited: bool,
    /// The pull request whose answers take this long.
    slow: Option<(u64, u64)>,
    /// What one review says.
    review: &'static str,
    /// Holds one answer until the test lets it go.
    hold: Option<Arc<Hold>>,
    /// The answers to requests whose address ends like this wait until two have arrived.
    together: Option<(&'static str, Arc<AtomicUsize>)>,
    /// The commit that the merge made.
    merged_as: String,
    /// The tags that have a release.
    releases: Vec<&'static str>,
    /// Pull request 8, where it differs from 7.
    eight: Option<Box<World>>,
    /// Pull request 9, where it differs from 7.
    nine: Option<Box<World>>,
    /// Pull requests that are not opened yet.
    unopened: Vec<u64>,
    /// When GitHub says it was opened.
    opened: Option<&'static str>,
}

/// The first request whose address ends like this says that it arrived, and waits to be released.
struct Hold {
    at: &'static str,
    taken: AtomicBool,
    arrived: tokio::sync::mpsc::UnboundedSender<()>,
    release: Mutex<std::sync::mpsc::Receiver<()>>,
}

impl Default for World {
    fn default() -> Self {
        World {
            sha: "aaa111",
            state: "open",
            draft: false,
            check: "failure",
            mergeable: "blocked",
            limited: false,
            slow: None,
            review: "",
            hold: None,
            together: None,
            merged_as: String::new(),
            releases: Vec::new(),
            eight: None,
            nine: None,
            unopened: Vec::new(),
            opened: None,
        }
    }
}

fn github(world: &World, r: &HttpRequest) -> HttpResponse {
    let url = r.url.as_str();
    let number = [7u64, 8, 9]
        .into_iter()
        .find(|n| url.ends_with(&format!("/pulls/{n}")) || url.contains(&format!("/pulls/{n}/")));
    if number.is_some_and(|n| world.unopened.contains(&n)) {
        return HttpResponse::json(404, &json!({"message": "Not Found"}));
    }
    let world = match &world.eight {
        Some(eight) if number == Some(8) || url.contains(eight.sha) => eight,
        _ => match &world.nine {
            Some(nine) if number == Some(9) => nine,
            _ => world,
        },
    };
    if world.limited {
        return HttpResponse::json(403, &json!({"message": "API rate limit exceeded"}))
            .with_header("retry-after", "600");
    }
    let url = r.url.as_str();
    if let Some(hold) = &world.hold {
        if url.contains(hold.at) && !hold.taken.swap(true, Ordering::SeqCst) {
            hold.arrived.send(()).unwrap();
            // Without this the test itself may wait in the worker's slot, and never release.
            tokio::task::block_in_place(|| hold.release.lock().unwrap().recv().unwrap());
        }
    }
    if let Some((at, arrived)) = &world.together {
        if url.ends_with(at) {
            arrived.fetch_add(1, Ordering::SeqCst);
            // The worker's other tasks go elsewhere: the second request may be one of them.
            tokio::task::block_in_place(|| {
                let until = std::time::Instant::now() + common::PATIENCE;
                while arrived.load(Ordering::SeqCst) < 2 && std::time::Instant::now() < until {
                    // No sleep: the one that waits must leave with the one that came last, not
                    // milliseconds later, in which that one would have continued the agent.
                    std::thread::yield_now();
                }
            });
        }
    }
    if let Some((number, millis)) = world.slow {
        if url.ends_with(&format!("/pulls/{number}")) {
            tokio::task::block_in_place(|| std::thread::sleep(Duration::from_millis(millis)));
        }
    }
    let body = if url.ends_with("/graphql") {
        let query = r.body_json().unwrap()["query"]
            .as_str()
            .unwrap()
            .to_string();
        if query.starts_with("mutation") {
            json!({"data": {}})
        } else {
            let reviews: Vec<Value> = match world.review {
                "" => Vec::new(),
                state => vec![json!({"id": "R1", "state": state, "author": {"login": "dana"}})],
            };
            let threads = match world.review {
                "" => json!([{"id": "T1", "isResolved": false,
                    "isOutdated": false, "path": "src/export.rs", "line": 12,
                    "comments": {"nodes": [{"author": {"login": "dana"},
                        "body": "Empty rows break this\u{1b}[201~", "createdAt": null,
                        "url": null}]}}]),
                _ => json!([]),
            };
            json!({"data": {"viewer": {"login": "me"}, "repository": {
                "mergeCommitAllowed": false, "squashMergeAllowed": true, "rebaseMergeAllowed": false,
                "viewerDefaultMergeMethod": "SQUASH",
                "pullRequest": {"reviewDecision": null, "reviews": {"nodes": reviews},
                    "reviewThreads": {"nodes": threads}}}}})
        }
    } else if url.contains("/check-runs") {
        let status = match world.check {
            "" => "in_progress",
            _ => "completed",
        };
        json!({"check_runs": [{"id": 12, "name": "test", "status": status,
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
    } else if url.contains("/releases?") {
        let release = |tag: &&str| {
            json!({"tag_name": tag, "name": "", "draft": false,
                "html_url": format!("https://github.com/acme/tool/releases/tag/{tag}")})
        };
        json!(world.releases.iter().map(release).collect::<Vec<_>>())
    } else if url.contains("/tags?") {
        json!([])
    } else if url.ends_with("/repos/acme/tool") {
        json!({"default_branch": "main"})
    } else if number.is_some_and(|n| url.ends_with(&format!("/pulls/{n}"))) {
        json!({"node_id": "PR_1", "number": number, "title": "Export as CSV",
            "created_at": world.opened,
            "state": if world.state == "merged" { "closed" } else { world.state },
            "merged": world.state == "merged", "draft": world.draft,
            "merge_commit_sha": world.merged_as,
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
    core: Option<CoreHandle>,
    keychain: Arc<Keychain>,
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
    let keychain = Arc::new(Keychain::default());
    let broker = Arc::new(
        Broker::new(Arc::new(NoCommands))
            .with_platform(Platform::MacOs)
            .with_keychain(keychain.clone()),
    );
    let world: Arc<Mutex<World>> = Arc::default();
    let seen = world.clone();
    // Copied, so that a slow answer does not hold the others in the stand-in itself.
    let http = Arc::new(FakeHttp::new(move |r| {
        let world = seen.lock().unwrap().clone();
        github(&world, r)
    }));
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
        core: Some(core),
        keychain,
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
    async fn restart(&mut self) {
        self.core.take().unwrap().stop().await;
        let store = Arc::new(Store::open(self.cfg.db_path()).unwrap());
        let broker = Arc::new(
            Broker::new(Arc::new(NoCommands))
                .with_platform(Platform::MacOs)
                .with_keychain(self.keychain.clone()),
        );
        let core = app::start(self.cfg.clone(), store, broker, self.http.clone()).await;
        self.core = Some(core.unwrap_or_else(|e| panic!("{e}")));
        self.client = Client::connect(&self.cfg.socket_path).await;
    }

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

/// A repository of the agent with its branch `csv` pushed to GitHub.
fn pushed_branch(rig: &Rig) -> String {
    let repo = rig.dir.join("pushed");
    std::fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "-q", "--initial-branch=csv"]);
    git(&repo, &["commit", "-q", "--allow-empty", "-m", "start"]);
    let origin = "https://github.com/acme/tool.git";
    git(&repo, &["remote", "add", "origin", origin]);
    git(&repo, &["update-ref", "refs/remotes/origin/csv", "HEAD"]);
    repo.display().to_string()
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
    // The agent follows another pull request than the one that was shown.
    let shown = "https://github.com/acme/tool/pull/8";
    let refused = rig
        .call("pulls.ready", json!({"id": "s1", "url": shown}))
        .await;
    assert_eq!(refused["error"]["code"], -32005, "{refused}");
    assert_eq!(
        refused["error"]["message"],
        "the pull request is another now; look at it again"
    );
    assert_eq!(rig.mutations().len(), 1);
    rig.ok("pulls.ready", json!({"id": "s1", "url": URL})).await;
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

const TWENTY_OPEN: &str = "Agents on this computer already have 20 open agents that they opened. \
     Go on with those, or ask the owner to open one in Switchyard.";

/// Sends one request line to Core from a child process of the test, which is below its run.
const SEND_BELOW_RUN: &str = r#"$s=IO::Socket::UNIX->new(Peer=>$ARGV[0]) or die; print $s "$ARGV[1]\n"; alarm 20; print scalar <$s>"#;

#[tokio::test]
async fn an_agent_cannot_continue_an_ended_agent_it_opened_here_past_the_twenty() {
    let mut rig = rig().await;
    let conversation = "11111111-2222-3333-4444-555555555555";
    let id = "99999999-2222-3333-4444-555555555555";
    let planner = "aaaaaaaa-2222-3333-4444-555555555555";
    let project = rig.dir.join("home/.claude/projects/p");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join(format!("{conversation}.jsonl")), "{}\n").unwrap();
    let opened_by_planner = json!({"agent": "planner", "host": "local"});
    rig.agent(
        id,
        json!({"pr_url": URL, "conversation_id": conversation, "agent_started": true,
            "state": "done", "opened_by": opened_by_planner}),
    );
    rig.agent(planner, json!({"name": "planner", "state": "running"}));
    for n in 0..20 {
        rig.agent(
            &format!("open-by-planner-{n}"),
            json!({"state": "running", "opened_by": opened_by_planner}),
        );
    }

    let _run = Yard::claim(&rig.cfg, planner, json!({})).await.unwrap();
    let request = json!({"jsonrpc": "2.0", "id": 1, "method": "pulls.send",
        "params": {"id": id, "all": true}});
    let mut perl = std::process::Command::new("perl");
    perl.args(["-MIO::Socket::UNIX", "-e", SEND_BELOW_RUN])
        .arg(&rig.cfg.socket_path)
        .arg(request.to_string());
    let said = tokio::task::spawn_blocking(move || perl.output().unwrap())
        .await
        .unwrap();
    let answer: Value = serde_json::from_slice(&said.stdout).unwrap();
    assert_eq!(
        answer["error"]["message"].as_str(),
        Some(TWENTY_OPEN),
        "the agent's send: {answer}"
    );
    let session = rig.ok("sessions.get", json!({"id": id})).await;
    assert_eq!(session["state"], "done", "{session}");

    // The owner is not held to the twenty.
    let sent = rig.ok("pulls.send", json!({"id": id, "all": true})).await;
    assert_eq!(sent["continued"], true, "{sent}");
}

/// A server with a stored password for an agent that ended and has a pull request, which is in
/// `state` when Core starts again and is then taken up with `pulls.send`. Its servers after that.
async fn servers_after_taking_up(state: &str) -> (Rig, Value) {
    let mut rig = rig().await;
    let conversation = "11111111-2222-3333-4444-555555555555";
    let id = "99999999-2222-3333-4444-555555555555";
    let project = rig.dir.join("home/.claude/projects/p");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join(format!("{conversation}.jsonl")), "{}\n").unwrap();
    let ended = json!({"pr_url": URL, "conversation_id": conversation, "agent_started": true});
    rig.agent(id, ended.clone());
    let server = json!({"name": "db1", "protocol": "ssh", "address": "192.0.2.7",
        "user": "deployer", "auth": "password"});
    let params = json!({"session_id": id, "server": server, "secret": "server-password-9c1e"});
    rig.ok("servers.save", params).await;
    let mut ended = ended;
    ended["state"] = json!(state);
    rig.agent(id, ended);
    rig.restart().await;
    // The start looks at what finished agents left, beside what is asked here.
    tokio::time::sleep(Duration::from_millis(500)).await;
    let sent = rig.ok("pulls.send", json!({"id": id, "all": true})).await;
    assert_eq!(sent["continued"], true, "{sent}");
    let list = rig.ok("servers.list", json!({"session_id": id})).await;
    (rig, list)
}

#[tokio::test]
async fn an_agent_in_review_keeps_its_passwords_and_has_them_when_taken_up() {
    let (rig, list) = servers_after_taking_up("review").await;
    assert_eq!(list["usable"], true, "{list}");
    assert_eq!(list["servers"][0]["has_secret"], true, "{list}");
    // The stored password, and the token of GitHub.
    assert_eq!(rig.keychain.0.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn a_finished_agent_taken_up_again_says_to_type_the_password_again() {
    let (_rig, list) = servers_after_taking_up("done").await;
    assert_eq!(list["usable"], true, "{list}");
    let server = &list["servers"][0];
    assert_eq!(server["has_secret"], false, "{list}");
    assert_eq!(server["state"], "needs_you", "{list}");
    let said = &server["problem"]["text"];
    assert_eq!(
        said, "Its password was deleted when the agent finished. Type it again.",
        "{list}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn two_that_send_at_once_continue_an_ended_agent_once() {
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
    rig.get(id).await;
    let mut other = Client::connect(&rig.cfg.socket_path).await;
    // Both have read the log, the last thing before the agent is looked at, or neither goes on:
    // else one may be done before the other has begun, which is no sending at once.
    rig.change(|w| w.together = Some(("/actions/jobs/12/logs", Arc::default())));
    let params = json!({"id": id, "all": true});
    let (first, second) = tokio::join!(
        rig.call("pulls.send", params.clone()),
        other.call(1, "pulls.send", params.clone())
    );
    let answers = [first, second];
    let continued = answers
        .iter()
        .filter(|a| a["result"]["continued"] == true)
        .count();
    let refused = answers
        .iter()
        .filter(|a| a["error"]["code"] == -32005)
        .count();
    assert_eq!((continued, refused), (1, 1), "{answers:?}");
}

#[tokio::test]
async fn a_finished_agent_is_followed_to_the_end_of_its_pull_request() {
    let mut rig = rig().await;
    rig.agent("s1", json!({"state": "done", "pr_url": URL}));
    // Core looks by itself; nobody has the panel open.
    let mut told = Vec::new();
    for _ in 0..30 {
        told.extend(rig.told().await);
        if !told.is_empty() {
            break;
        }
    }
    assert!(told.contains(&"checks".to_string()), "{told:?}");
}

const NO_STEPS: &str = r#"{"open_draft_pr": false, "comment_back": false,
    "export_to_obsidian": false, "remove_worktree": false}"#;

impl Rig {
    async fn state(&mut self, id: &str) -> Value {
        self.ok("sessions.get", json!({"id": id})).await["state"].clone()
    }

    /// Waits for what Core does by itself.
    async fn is_done_by_itself(&mut self, id: &str) {
        for _ in 0..150 {
            if self.state(id).await == "done" {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("{id} is still in {}", self.state(id).await);
    }
}

#[tokio::test]
async fn finishing_ends_in_review_only_while_the_pull_request_is_open() {
    let mut rig = rig().await;
    let steps: Value = serde_json::from_str(NO_STEPS).unwrap();
    for (id, pull, expected) in [
        ("s1", "open", "review"),
        ("s2", "merged", "done"),
        ("s3", "closed", "done"),
    ] {
        rig.agent(id, json!({"state": "waiting_on_me", "pr_url": URL}));
        rig.change(|w| w.state = pull);
        rig.get(id).await;
        assert_eq!(
            rig.state(id).await,
            "waiting_on_me",
            "{pull}: it still works"
        );
        let params = json!({"id": id, "steps": steps});
        let done = rig.ok("sessions.finish", params).await;
        assert_eq!(done["session"]["state"], expected, "{pull}: {done}");
    }
}

#[tokio::test]
async fn an_agent_in_review_is_done_once_its_pull_request_is_merged_or_closed() {
    let mut rig = rig().await;
    for (id, end) in [("s1", "merged"), ("s2", "closed")] {
        rig.agent(
            id,
            json!({"pr_url": URL, "ended_at": "2026-12-20T01:00:00Z"}),
        );
        rig.change(|w| w.state = "open");
        rig.get(id).await;
        assert_eq!(rig.state(id).await, "review", "{end}");
        rig.change(|w| w.state = end);
        rig.get(id).await;
        let s = rig.ok("sessions.get", json!({"id": id})).await;
        assert_eq!(s["state"], "done", "{end}: {s}");
        assert_eq!(s["ended_at"], "2026-12-20T01:00:00Z", "it ended then: {s}");
        let removed = rig.ok("sessions.remove", json!({"ids": [id]})).await;
        assert_eq!(removed["removed"], json!([id]), "{removed}");
    }
}

/// Core reads a pull request that is over no more, so nothing new comes to move these.
#[tokio::test]
async fn an_agent_left_in_review_by_an_earlier_version_is_done_by_itself() {
    let mut rig = rig().await;
    rig.agent("s1", json!({"state": "done", "pr_url": URL}));
    rig.change(|w| w.state = "merged");
    rig.get("s1").await;
    assert_eq!(rig.mark("s1")["state"], "merged");
    rig.agent("s1", json!({"pr_url": URL}));
    // The merge that is known is of another pull request than this agent has.
    rig.agent("s2", json!({"state": "done", "pr_url": URL}));
    rig.get("s2").await;
    let other = URL.replace("/7", "/8");
    rig.change(|w| {
        w.eight = Some(Box::new(World {
            state: "open",
            ..World::default()
        }))
    });
    rig.agent("s2", json!({"pr_url": other}));
    rig.restart().await;
    rig.is_done_by_itself("s1").await;
    assert_eq!(rig.state("s2").await, "review");
}

#[tokio::test]
async fn after_a_rate_limit_github_is_left_alone_and_it_is_said() {
    let mut rig = rig().await;
    rig.agent("s1", json!({"pr_url": URL}));
    rig.change(|w| w.limited = true);
    let view = rig.get("s1").await;
    let problem = view["problem"].as_str().unwrap().to_string();
    assert!(
        problem.contains("limiting requests") && problem.contains("10 minutes"),
        "{problem}"
    );
    let asked = rig.http.requests().len();
    rig.change(|w| w.limited = false);
    let view = rig.get("s1").await;
    assert_eq!(rig.http.requests().len(), asked, "{view}");
    assert!(view["problem"]
        .as_str()
        .unwrap()
        .contains("limiting requests"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_slow_answer_about_one_pull_request_holds_no_other_agent() {
    let mut rig = rig().await;
    rig.agent("s1", json!({"pr_url": URL}));
    rig.agent(
        "s2",
        json!({"pr_url": "https://github.com/acme/tool/pull/8"}),
    );
    rig.change(|w| {
        w.check = "success";
        w.mergeable = "clean";
        w.slow = Some((8, 3000));
    });
    let mut other = Client::connect(&rig.cfg.socket_path).await;
    let slow = tokio::spawn(async move {
        other
            .call(1, "pulls.get", json!({"id": "s2", "refresh": true}))
            .await
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    let started = std::time::Instant::now();
    let params = json!({"id": "s1", "method": "squash", "head_sha": "aaa111"});
    rig.ok("pulls.merge", params).await;
    assert!(
        started.elapsed() < Duration::from_millis(2000),
        "{:?}",
        started.elapsed()
    );
    slow.await.unwrap();
}

#[tokio::test]
async fn a_merge_made_here_is_not_announced() {
    let mut rig = rig().await;
    rig.agent("s1", json!({"pr_url": URL}));
    rig.change(|w| {
        w.check = "success";
        w.mergeable = "clean";
    });
    rig.get("s1").await;
    rig.told().await;
    let params = json!({"id": "s1", "method": "squash", "head_sha": "aaa111"});
    rig.ok("pulls.merge", params).await;
    rig.change(|w| w.state = "merged");
    assert_eq!(rig.get("s1").await["pull"]["state"], "merged");
    assert_eq!(rig.told().await, Vec::<String>::new());
}

#[tokio::test]
async fn a_removed_agent_leaves_nothing_behind() {
    let mut rig = rig().await;
    rig.agent("gone-agent", json!({"state": "done"}));
    rig.ok("pulls.set_url", json!({"id": "gone-agent", "url": URL}))
        .await;
    let file = rig.cfg.data_dir.join("pulls.json");
    assert!(std::fs::read_to_string(&file)
        .unwrap()
        .contains("gone-agent"));
    let removed = rig
        .ok("sessions.remove", json!({"ids": ["gone-agent"]}))
        .await;
    assert_eq!(removed["removed"], json!(["gone-agent"]), "{removed}");
    let kept = std::fs::read_to_string(&file).unwrap();
    assert!(!kept.contains("gone-agent"), "{kept}");
}

impl Rig {
    /// Makes the next request for `at` wait. Gives what says that it arrived, and what lets it go.
    fn hold(
        &self,
        at: &'static str,
    ) -> (
        tokio::sync::mpsc::UnboundedReceiver<()>,
        std::sync::mpsc::Sender<()>,
    ) {
        let (arrived, seen) = tokio::sync::mpsc::unbounded_channel();
        let (release, held) = std::sync::mpsc::channel();
        self.change(|w| {
            w.hold = Some(Arc::new(Hold {
                at,
                taken: AtomicBool::new(false),
                arrived,
                release: Mutex::new(held),
            }))
        });
        (seen, release)
    }

    async fn connect(&self) -> Client {
        Client::connect(&self.cfg.socket_path).await
    }

    fn stored(&self, id: &str) -> Value {
        let store = Store::open(self.cfg.db_path()).unwrap();
        serde_json::to_value(store.get_session(id).unwrap()).unwrap()
    }

    fn mark(&self, id: &str) -> Value {
        let text = std::fs::read_to_string(self.cfg.data_dir.join("pulls.json")).unwrap();
        serde_json::from_str::<Value>(&text).unwrap()[id].clone()
    }
}

/// Answers of Core that have nothing to do with the held request: by the time they are all here,
/// a request sent before them that waits for nothing has been answered too.
async fn round_trips(rig: &mut Rig) {
    for _ in 0..20 {
        rig.ok("sessions.list", json!({})).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_read_on_its_way_does_not_undo_stop_following() {
    let mut rig = rig().await;
    rig.agent("s1", json!({"pr_url": URL}));
    let (mut arrived, release) = rig.hold("/pulls/7");
    let mut reader = rig.connect().await;
    reader
        .send(1, "pulls.get", json!({"id": "s1", "refresh": true}))
        .await;
    arrived.recv().await.unwrap();
    let mut stopper = rig.connect().await;
    stopper.send(1, "pulls.set_url", json!({"id": "s1"})).await;
    round_trips(&mut rig).await;
    release.send(()).unwrap();
    stopper.recv().await.unwrap();
    reader.recv().await.unwrap();

    let view = rig.ok("pulls.get", json!({"id": "s1"})).await;
    assert!(view.get("pull").is_none(), "{view}");
    assert_eq!(rig.mark("s1")["forgotten"], true);
    assert_eq!(rig.stored("s1")["pr_url"], Value::Null);
    assert!(rig.stored("s1").get("pull_needs_you").is_none());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_search_of_the_branch_on_its_way_does_not_undo_stop_following() {
    let mut rig = rig().await;
    let repo = pushed_branch(&rig);
    rig.agent(
        "s1",
        json!({"workspace_kind": "worktree", "path": repo, "repo_path": repo,
               "branch": "csv", "base_branch": "main", "state": "review"}),
    );
    let (mut arrived, release) = rig.hold("/pulls?head=");
    let mut reader = rig.connect().await;
    reader
        .send(1, "pulls.get", json!({"id": "s1", "refresh": true}))
        .await;
    arrived.recv().await.unwrap();
    let mut stopper = rig.connect().await;
    stopper.send(1, "pulls.set_url", json!({"id": "s1"})).await;
    round_trips(&mut rig).await;
    release.send(()).unwrap();
    stopper.recv().await.unwrap();
    reader.recv().await.unwrap();

    assert_eq!(rig.stored("s1")["pr_url"], Value::Null);
    assert_eq!(rig.mark("s1")["forgotten"], true);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_read_of_another_address_than_the_agent_has_by_then_is_dropped() {
    let mut rig = rig().await;
    rig.agent("s1", json!({"pr_url": URL}));
    let (mut arrived, release) = rig.hold("/pulls/7");
    let mut reader = rig.connect().await;
    reader
        .send(1, "pulls.get", json!({"id": "s1", "refresh": true}))
        .await;
    arrived.recv().await.unwrap();
    // The address changes underneath, as "Finish" with a draft pull request changes it.
    rig.agent("s1", json!({"pr_url": null}));
    release.send(()).unwrap();
    let answer = reader.recv().await.unwrap();
    assert!(answer["result"].get("pull").is_none(), "{answer}");
    assert_eq!(rig.told().await, Vec::<String>::new());
    assert!(rig.stored("s1").get("pull_needs_you").is_none());
}

#[tokio::test]
async fn the_agent_says_when_its_pull_request_needs_the_owner() {
    let mut rig = rig().await;
    rig.agent("s1", json!({"pr_url": URL}));
    // A failed check.
    rig.get("s1").await;
    assert_eq!(rig.stored("s1")["pull_needs_you"], true);
    let listed = rig.ok("sessions.get", json!({"id": "s1"})).await;
    assert_eq!(listed["pull_needs_you"], true, "{listed}");
    rig.ok("pulls.set_url", json!({"id": "s1"})).await;
    assert!(rig.stored("s1").get("pull_needs_you").is_none());
    rig.ok("pulls.set_url", json!({"id": "s1", "url": URL}))
        .await;
    rig.change(|w| w.state = "merged");
    rig.get("s1").await;
    assert!(rig.stored("s1").get("pull_needs_you").is_none());
}

#[tokio::test]
async fn changes_asked_for_without_a_comment_need_the_owner_too() {
    let mut rig = rig().await;
    rig.agent("s1", json!({"pr_url": URL}));
    rig.change(|w| w.check = "success");
    let view = rig.get("s1").await;
    // Only the comment of the stand-in is left to answer.
    assert!(view["pull"].get("changes_requested").is_none(), "{view}");
    rig.change(|w| {
        w.review = "CHANGES_REQUESTED";
        w.sha = "bbb222";
    });
    rig.ok("pulls.set_url", json!({"id": "s1", "url": URL}))
        .await;
    let view = rig.get("s1").await;
    assert_eq!(view["pull"]["changes_requested"], true, "{view}");
    assert_eq!(view["pull"]["threads"], json!([]), "{view}");
    assert_eq!(rig.stored("s1")["pull_needs_you"], true);
}

fn head_of(dir: &Path) -> String {
    let out = std::process::Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(dir)
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// Squashed on GitHub: the branch's commit is on no remote here, and its agent still waits.
#[tokio::test]
async fn a_waiting_agent_with_a_merged_pull_request_is_finished_by_freeing() {
    let mut rig = rig().await;
    let repo = rig.dir.join("home/tool");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    git(&repo, &["commit", "-q", "--allow-empty", "-m", "init"]);
    let copy = rig.dir.join("home/switchyard/worktrees/tool/csv");
    let shown = copy.to_str().unwrap().to_string();
    git(
        &repo,
        &["worktree", "add", "-q", "-b", "csv", &shown, "main"],
    );
    std::fs::write(copy.join("export.rs"), "x").unwrap();
    git(&copy, &["add", "."]);
    git(&copy, &["commit", "-q", "-m", "export"]);
    let head = head_of(&copy);
    let path = std::fs::canonicalize(&copy).unwrap();
    rig.agent(
        "s1",
        json!({"workspace_kind": "worktree", "repo_path": repo, "path": path,
            "branch": "csv", "base_branch": "main", "state": "waiting_on_me"}),
    );
    rig.change(|w| w.sha = head.leak());
    rig.ok("pulls.set_url", json!({"id": "s1", "url": URL}))
        .await;
    let list = rig.ok("copies.list", json!({})).await;
    assert_eq!(list["copies"][0]["removable"], false, "not merged: {list}");

    rig.change(|w| w.state = "merged");
    rig.get("s1").await;
    let list = rig.ok("copies.list", json!({})).await;
    let c = &list["copies"][0];
    assert_eq!(
        (&c["merged"], &c["removable"], &c["finishes_agent"]),
        (&json!("merged"), &json!(true), &json!(true)),
        "{c}"
    );
    rig.ok("copies.free", json!({"ids": [c["id"]]})).await;
    for _ in 0..200 {
        let list = rig.ok("copies.list", json!({})).await;
        if list["job"].get("current").is_none() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(!copy.exists());
    let s = rig.ok("sessions.get", json!({"id": "s1"})).await;
    assert_eq!(s["state"], "done", "{s}");
    assert!(
        s["copy_removed_at"].is_string() && s["ended_at"].is_string(),
        "{s}"
    );
}

/// What the plan screen shows of this agent's work after its own.
async fn after_the_work(rig: &mut Rig) -> Vec<(String, String)> {
    let plan = rig.ok("plan.get", json!({})).await;
    let steps = plan["groups"][0]["goals"][0]["steps"]
        .as_array()
        .unwrap()
        .clone();
    steps
        .iter()
        .filter(|s| s["source"] == "pull" || s["source"] == "check")
        .map(|s| {
            let text = |field: &str| s[field].as_str().unwrap().to_string();
            (text("title"), text("state"))
        })
        .collect()
}

#[tokio::test]
async fn a_pull_request_adds_checks_and_merge() {
    let mut rig = rig().await;
    rig.agent("s1", json!({}));
    assert!(after_the_work(&mut rig).await.is_empty());
    rig.ok("pulls.set_url", json!({"id": "s1", "url": URL}))
        .await;
    let of = |steps: [(&str, &str); 3]| steps.map(|(a, b)| (a.to_string(), b.to_string())).to_vec();
    assert_eq!(
        after_the_work(&mut rig).await,
        of([
            ("Pull request #7", "done"),
            ("Checks", "failed"),
            ("Merge", "todo")
        ])
    );
    let plan = rig.ok("plan.get", json!({})).await;
    let steps = &plan["groups"][0]["goals"][0]["steps"];
    let checks = steps
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["source"] == "check")
        .unwrap();
    assert_eq!(checks["note"], "test failed", "{checks}");
    assert_eq!(checks["link"]["kind"], "check", "{checks}");

    rig.change(|w| {
        w.sha = "bbb222";
        w.check = "success";
        w.mergeable = "clean";
    });
    rig.get("s1").await;
    assert_eq!(
        after_the_work(&mut rig).await,
        of([
            ("Pull request #7", "done"),
            ("Checks", "done"),
            ("Merge", "waiting")
        ])
    );
    // It is ready: that waits for the owner.
    let plan = rig.ok("plan.get", json!({})).await;
    let waits = plan["waits"].as_array().unwrap();
    assert!(
        waits
            .iter()
            .any(|w| w["kind"] == "pull" && w["session_id"] == "s1" && w["url"] == URL),
        "{plan}"
    );

    rig.change(|w| w.state = "merged");
    rig.get("s1").await;
    let shown = after_the_work(&mut rig).await;
    assert_eq!(
        shown[2],
        ("Merged".to_string(), "done".to_string()),
        "{shown:?}"
    );
}

/// A plan whose steps name pull request 7, one by its number and one by its address.
fn names_the_pull_request(state: &str) -> Value {
    json!({"goals": [{"id": "csv", "title": "CSV", "steps": [
        {"id": "number", "title": "Pull request", "state": state, "pull": 7},
        {"id": "address", "title": "The same", "state": state, "pull": URL},
        {"id": "other", "title": "Elsewhere", "state": state,
         "pull": "https://github.com/acme/other/pull/7"}]}]})
}

async fn stated_steps(rig: &mut Rig) -> HashMap<String, Value> {
    let plan = rig.ok("plan.get", json!({})).await;
    let steps = plan["groups"][0]["goals"][0]["steps"]
        .as_array()
        .unwrap()
        .clone();
    steps
        .into_iter()
        .map(|s| (s["id"].as_str().unwrap().to_string(), s))
        .collect()
}

#[tokio::test]
async fn a_step_tied_to_a_pull_request_takes_its_state_from_github() {
    let mut rig = rig().await;
    rig.agent("s1", json!({}));
    rig.ok("pulls.set_url", json!({"id": "s1", "url": URL}))
        .await;
    rig.ok(
        "plan.report",
        json!({"session_id": "s1", "plan": names_the_pull_request("todo")}),
    )
    .await;
    let steps = stated_steps(&mut rig).await;
    for id in ["number", "address"] {
        let step = &steps[id];
        assert_eq!(
            (&step["state"], &step["source"]),
            (&json!("failed"), &json!("check")),
            "{step}"
        );
        assert_eq!(step["note"], "test failed");
        assert_eq!(step["link"]["url"], URL);
    }
    // Of one that Core does not follow, only the agent's word is there.
    assert_eq!(steps["other"]["state"], "todo");
    assert_eq!(steps["other"]["source"], "stated");

    rig.change(|w| w.state = "merged");
    rig.get("s1").await;
    let steps = stated_steps(&mut rig).await;
    assert_eq!(steps["number"]["state"], "done", "{steps:?}");
    assert_eq!(steps["number"]["source"], "pull");
}

#[tokio::test]
async fn the_agents_word_stays_when_it_differs() {
    let mut rig = rig().await;
    rig.agent("s1", json!({}));
    rig.ok("pulls.set_url", json!({"id": "s1", "url": URL}))
        .await;
    let plan = json!({"session_id": "s1", "plan": names_the_pull_request("done")});
    rig.ok("plan.report", plan).await;
    let steps = stated_steps(&mut rig).await;
    assert_eq!(steps["number"]["state"], "failed", "{steps:?}");
    assert_eq!(steps["number"]["said"]["state"], "done");

    // Where both agree, there is nothing to say beside it.
    rig.change(|w| w.state = "merged");
    rig.get("s1").await;
    let steps = stated_steps(&mut rig).await;
    assert!(steps["number"].get("said").is_none(), "{steps:?}");
}

/// A repository with a tag from before the merge and `v4.14.0` on the merged commit.
fn tagged_repository(at: &Path) -> String {
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(at)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    std::fs::create_dir_all(at).unwrap();
    git(&["init", "-q", "--initial-branch=main"]);
    git(&["commit", "-q", "--allow-empty", "-m", "before"]);
    git(&["tag", "v4.13.0"]);
    git(&["commit", "-q", "--allow-empty", "-m", "the merge"]);
    git(&["tag", "v4.14.0"]);
    git(&["rev-parse", "HEAD"])
}

/// An agent whose pull request is merged, in a repository that has the tag.
async fn merged_and_tagged(rig: &mut Rig) {
    let repository = rig.dir.join("tool");
    let merged = tagged_repository(&repository);
    rig.change(|w| {
        w.state = "merged";
        w.merged_as = merged;
    });
    rig.agent(
        "s1",
        json!({"repo_path": repository.display().to_string(), "workspace_kind": "worktree"}),
    );
    rig.ok("pulls.set_url", json!({"id": "s1", "url": URL}))
        .await;
}

/// The steps of the plan once one of them has this title.
async fn steps_with(rig: &mut Rig, title: &str) -> Vec<Value> {
    for _ in 0..600 {
        let plan = rig.ok("plan.get", json!({})).await;
        let steps = plan["groups"][0]["goals"][0]["steps"]
            .as_array()
            .unwrap()
            .clone();
        if steps.iter().any(|s| s["title"] == title) {
            return steps;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("never a step: {title}");
}

#[tokio::test]
async fn a_tag_that_holds_the_merge_is_a_step() {
    let mut rig = rig().await;
    merged_and_tagged(&mut rig).await;
    let steps = steps_with(&mut rig, "Tag v4.14.0").await;
    let tag = steps.last().unwrap();
    assert_eq!(
        (&tag["source"], &tag["state"]),
        (&json!("tag"), &json!("done")),
        "{steps:?}"
    );
    assert!(
        !steps.iter().any(|s| s["title"] == "Tag v4.13.0"),
        "{steps:?}"
    );
    // No release is invented.
    assert!(!steps.iter().any(|s| s["source"] == "release"), "{steps:?}");

    // Stated steps take their state from the tags: the earlier one does not hold the merge.
    let plan = json!({"goals": [{"id": "r", "title": "Release", "steps": [
        {"id": "new", "title": "Tag it", "state": "todo", "tag": "v4.14.0"},
        {"id": "old", "title": "Tag too early", "state": "done", "tag": "v4.13.0", "pull": 7}]}]});
    rig.ok("plan.report", json!({"session_id": "s1", "plan": plan}))
        .await;
    for _ in 0..100 {
        let steps = stated_steps(&mut rig).await;
        if steps["new"]["state"] == "done" && steps["old"]["state"] == "todo" {
            assert_eq!(steps["old"]["said"]["state"], "done");
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("{:?}", stated_steps(&mut rig).await);
}

#[tokio::test]
async fn a_release_of_that_tag_is_a_step() {
    let mut rig = rig().await;
    rig.change(|w| w.releases = vec!["v4.14.0", "v0.1.0"]);
    merged_and_tagged(&mut rig).await;
    let steps = steps_with(&mut rig, "Release v4.14.0").await;
    let release = steps.last().unwrap();
    assert_eq!(
        (&release["source"], &release["state"]),
        (&json!("release"), &json!("done"))
    );
    assert_eq!(
        release["link"]["url"],
        "https://github.com/acme/tool/releases/tag/v4.14.0"
    );
    assert!(
        !steps.iter().any(|s| s["title"] == "Release v0.1.0"),
        "{steps:?}"
    );
}

// ----- one agent through two versions -----

use chrono::{DateTime, Utc};

const STORY_AGENT: &str = "0b9d3c52-6c1e-4f43-9a2e-1f1d6f0e7a11";

/// The story so far: when each stage began, and the agent's Claude logs.
struct Story {
    rig: Rig,
    stages: Vec<DateTime<Utc>>,
    repository: PathBuf,
}

impl Story {
    fn now(&self) -> DateTime<Utc> {
        let ahead = self.rig.cfg.clock_ahead.load(Ordering::SeqCst);
        Utc::now() + chrono::TimeDelta::seconds(ahead)
    }

    /// Looks at what is there, and lets an hour pass.
    async fn next_stage(&mut self) {
        self.rig.ok("plan.seen", json!({})).await;
        self.rig.cfg.clock_ahead.fetch_add(3600, Ordering::SeqCst);
        self.stages.push(self.now());
    }

    fn log(&self) -> PathBuf {
        let project = self.rig.cfg.home.join(".claude/projects/fake");
        project.join(format!("{STORY_AGENT}.jsonl"))
    }

    fn asked(&self, text: &str) -> String {
        let now = self.now().to_rfc3339();
        let line = json!({"type": "user", "timestamp": now, "message": {"content": text}});
        line.to_string() + "\n"
    }

    /// The agent's main log with two subagents at work.
    fn two_subagents(&self) {
        let now = self.now().to_rfc3339();
        let folder = self.log().with_extension("").join("subagents");
        std::fs::create_dir_all(&folder).unwrap();
        let mut main = self.asked("the job");
        for (n, title) in [(1, "write tests"), (2, "read the docs")] {
            std::fs::write(
                folder.join(format!("agent-a{n}.jsonl")),
                self.asked("a part"),
            )
            .unwrap();
            let meta = json!({"description": title, "agentType": "general-purpose",
                "toolUseId": format!("t{n}")});
            let meta_file = folder.join(format!("agent-a{n}.meta.json"));
            std::fs::write(meta_file, meta.to_string()).unwrap();
            let call = json!({"type": "assistant", "timestamp": now, "message": {"content": [
                {"type": "tool_use", "id": format!("t{n}"), "name": "Agent",
                 "input": {"description": title}}]}});
            main += &(call.to_string() + "\n");
        }
        std::fs::write(self.log(), main).unwrap();
    }

    fn subagents_end(&self) {
        let mut main = std::fs::read_to_string(self.log()).unwrap();
        for n in [1, 2] {
            main += &self.asked(&format!(
                "<task-notification><task-id>a{n}</task-id><status>completed</status>\
                 </task-notification>"
            ));
        }
        std::fs::write(self.log(), main).unwrap();
    }

    /// A commit on main, as a squash merge leaves one.
    fn squash(&self, what: &str) -> String {
        git(
            &self.repository,
            &["commit", "-q", "--allow-empty", "-m", what],
        );
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(&self.repository)
            .args(["rev-parse", "HEAD"])
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    fn label(&self, at: &Value) -> String {
        let at: DateTime<Utc> = at.as_str().unwrap().parse().unwrap();
        let stage = self.stages.iter().rposition(|start| *start <= at);
        format!("s{}", stage.unwrap_or(0))
    }

    /// Everything that the plan says, a line each.
    fn picture(&self, plan: &Value) -> Vec<String> {
        let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
        let mut lines = Vec::new();
        for group in plan["groups"].as_array().unwrap() {
            for goal in group["goals"].as_array().unwrap() {
                lines.push(format!(
                    "{} / {}",
                    text(&group["title"]),
                    text(&goal["title"])
                ));
                for step in goal["steps"].as_array().unwrap() {
                    let stale = match step["stale"] == true {
                        true => " stale",
                        false => "",
                    };
                    lines.push(format!(
                        "  {} {} {}{stale} @{}",
                        text(&step["id"]),
                        text(&step["state"]),
                        text(&step["source"]),
                        self.label(&step["since"])
                    ));
                }
            }
        }
        let counts = plan["counts"].as_object().unwrap();
        let counted: Vec<String> = ["done", "running", "waiting", "failed", "todo"]
            .iter()
            .filter(|k| counts[**k] != 0)
            .map(|k| format!("{k}={}", counts[*k]))
            .collect();
        lines.push(counted.join(" "));
        let mut changes: Vec<String> = plan["changes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| {
                let (from, to) = (text(&c["from"]), text(&c["to"]));
                format!("changed {} {from}>{to}", text(&c["step"]))
            })
            .collect();
        changes.sort();
        lines.extend(changes);
        for wait in plan["waits"].as_array().unwrap() {
            let since = self.label(&wait["since"]);
            lines.push(format!("waits {} @{since}", text(&wait["kind"])));
        }
        lines
    }

    /// The plan settles on `expected`: what Core reads for it comes a moment later.
    async fn shows(&mut self, expected: &[&str]) {
        let mut shown = Vec::new();
        for _ in 0..60 {
            let plan = self.rig.ok("plan.get", json!({})).await;
            shown = self.picture(&plan);
            if shown == expected {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let stage = self.stages.len() - 1;
        assert_eq!(shown, expected, "stage {stage}");
    }

    async fn read(&mut self) {
        self.rig.get(STORY_AGENT).await;
    }
}

/// An agent at work in a repository with subagents, before it opened anything.
async fn story() -> Story {
    let rig = rig().await;
    let repository = rig.dir.join("tool");
    std::fs::create_dir_all(&repository).unwrap();
    git(&repository, &["init", "-q", "--initial-branch=main"]);
    git(
        &repository,
        &["commit", "-q", "--allow-empty", "-m", "start"],
    );
    rig.change(|w| w.unopened = vec![7, 8]);
    rig.agent(
        STORY_AGENT,
        json!({"repo_path": repository.display().to_string(), "workspace_kind": "worktree",
            "state": "running", "terminal": "elsewhere"}),
    );
    let mut story = Story {
        rig,
        stages: Vec::new(),
        repository,
    };
    story.stages.push(story.now());
    story.two_subagents();
    story
}

/// #7 opens with a check that fails.
async fn opens_seven(story: &mut Story) {
    story.rig.change(|w| w.unopened = vec![8]);
    story
        .rig
        .ok("pulls.set_url", json!({"id": STORY_AGENT, "url": URL}))
        .await;
}

/// The check passes, and the subagents are done.
async fn passes_seven(story: &mut Story) {
    story.subagents_end();
    story.rig.change(|w| {
        w.sha = "bbb222";
        w.check = "success";
        w.mergeable = "clean";
    });
    story.read().await;
}

async fn merges_seven(story: &mut Story) {
    let merged = story.squash("Export (#7)");
    story.rig.change(|w| {
        w.state = "merged";
        w.merged_as = merged;
    });
    story.read().await;
}

fn releases_seven(story: &mut Story) {
    git(&story.repository, &["tag", "v4.13.0"]);
    story.rig.change(|w| w.releases = vec!["v4.13.0"]);
}

/// The agent goes on: #8 opens with a check that runs.
async fn opens_eight(story: &mut Story) {
    story.rig.change(|w| {
        w.unopened = Vec::new();
        let mut eight = w.clone();
        eight.sha = "ccc333";
        eight.state = "open";
        eight.check = "";
        eight.mergeable = "blocked";
        eight.merged_as = String::new();
        w.eight = Some(Box::new(eight));
    });
    let url = "https://github.com/acme/tool/pull/8";
    story
        .rig
        .ok("pulls.set_url", json!({"id": STORY_AGENT, "url": url}))
        .await;
}

async fn merges_eight(story: &mut Story) {
    let merged = story.squash("Import (#8)");
    story.rig.change(|w| {
        let eight = w.eight.as_mut().unwrap();
        eight.check = "success";
        eight.state = "merged";
        eight.merged_as = merged;
    });
    story.read().await;
}

fn releases_eight(story: &mut Story) {
    git(&story.repository, &["tag", "v4.14.0"]);
    story
        .rig
        .change(|w| w.releases = vec!["v4.13.0", "v4.14.0"]);
}

#[tokio::test]
async fn one_agent_that_states_two_versions_is_followed_to_both_releases() {
    let mut story = story().await;
    let version = |n: &str, goal: &str, title: &str, pull: u64| {
        let step =
            |id: &str, state: &str| json!({"id": format!("{id}{n}"), "title": id, "state": state});
        let mut steps = Vec::new();
        if n == "13" {
            let mut tests = step("t", "running");
            tests["by"] = json!("write tests");
            steps.push(tests);
        }
        let mut pr = step("p", "todo");
        pr["pull"] = json!(pull);
        let mut tag = step("g", "todo");
        tag["tag"] = json!(format!("v4.{n}.0"));
        let mut release = step("r", "todo");
        release["release"] = json!(format!("v4.{n}.0"));
        steps.extend([pr, tag, release]);
        json!({"id": n, "title": title, "goals": [{"id": goal, "title": goal, "steps": steps}]})
    };
    let plan = json!({"groups": [
        version("13", "export", "4.13", 7), version("14", "import", "4.14", 8)]});
    story
        .rig
        .ok(
            "plan.report",
            json!({"session_id": STORY_AGENT, "plan": plan}),
        )
        .await;
    story
        .shows(&[
            "4.13 / export",
            "  t13 running worker @s0",
            "  p13 todo stated @s0",
            "  g13 todo stated @s0",
            "  r13 todo stated @s0",
            "4.13 / Seen by Switchyard",
            "  w:a2 running worker @s0",
            "4.14 / import",
            "  p14 todo stated @s0",
            "  g14 todo stated @s0",
            "  r14 todo stated @s0",
            "running=2 todo=6",
        ])
        .await;

    story.next_stage().await;
    opens_seven(&mut story).await;
    story
        .shows(&[
            "4.13 / export",
            "  t13 running worker @s0",
            "  p13 failed check @s1",
            "  g13 todo stated @s0",
            "  r13 todo stated @s0",
            "4.13 / Seen by Switchyard",
            "  w:a2 running worker @s0",
            "4.14 / import",
            "  p14 todo stated @s0",
            "  g14 todo stated @s0",
            "  r14 todo stated @s0",
            "running=2 failed=1 todo=5",
            "changed p13 todo>failed",
        ])
        .await;

    story.next_stage().await;
    passes_seven(&mut story).await;
    let before_the_tag = |p13: &'static str, counts: &'static str| {
        vec![
            "4.13 / export",
            "  t13 done worker @s2",
            p13,
            "  g13 todo stated @s0",
            "  r13 todo stated @s0",
            "4.13 / Seen by Switchyard",
            "  w:ended done worker @s2",
            "4.14 / import",
            "  p14 todo stated @s0",
            "  g14 todo stated @s0",
            "  r14 todo stated @s0",
            counts,
        ]
    };
    let mut ready = before_the_tag("  p13 waiting pull @s2", "done=2 waiting=1 todo=5");
    ready.extend([
        "changed p13 failed>waiting",
        "changed t13 running>done",
        "changed w:ended >done",
        "waits pull @s2",
    ]);
    story.shows(&ready).await;

    story.next_stage().await;
    merges_seven(&mut story).await;
    let mut merged = before_the_tag("  p13 done pull @s3", "done=3 todo=5");
    merged.push("changed p13 waiting>done");
    story.shows(&merged).await;

    story.next_stage().await;
    releases_seven(&mut story);
    let first_version = [
        "4.13 / export",
        "  t13 done worker @s2",
        "  p13 done pull @s3",
        "  g13 done tag @s4",
        "  r13 done release @s4",
    ];
    // The next version is now the present work.
    let second = |rest: &[&'static str], counts: &'static str| {
        let (steps, news) = rest.split_at(3);
        let seen = [
            "4.14 / Seen by Switchyard",
            "  w:ended done worker @s2",
            counts,
        ];
        [&first_version[..], &["4.14 / import"], steps, &seen, news].concat()
    };
    let todo = [
        "  p14 todo stated @s0",
        "  g14 todo stated @s0",
        "  r14 todo stated @s0",
    ];
    let released = second(&todo, "done=5 todo=3");
    let mut news = released.clone();
    news.extend(["changed g13 todo>done", "changed r13 todo>done"]);
    story.shows(&news).await;

    story.next_stage().await;
    story.rig.restart().await;
    story.shows(&released).await;

    story.next_stage().await;
    opens_eight(&mut story).await;
    story
        .shows(&second(
            &[
                "  p14 running check @s6",
                todo[1],
                todo[2],
                "changed p14 todo>running",
            ],
            "done=5 running=1 todo=2",
        ))
        .await;

    story.next_stage().await;
    merges_eight(&mut story).await;
    story
        .shows(&second(
            &[
                "  p14 done pull @s7",
                todo[1],
                todo[2],
                "changed p14 running>done",
            ],
            "done=6 todo=2",
        ))
        .await;

    story.next_stage().await;
    releases_eight(&mut story);
    story
        .shows(&second(
            &[
                "  p14 done pull @s7",
                "  g14 done tag @s8",
                "  r14 done release @s8",
                "changed g14 todo>done",
                "changed r14 todo>done",
            ],
            "done=8",
        ))
        .await;
}

#[tokio::test]
async fn one_agent_that_states_nothing_is_followed_to_both_releases() {
    let mut story = story().await;
    story
        .shows(&[
            "tool / Export",
            "  work running session @s0",
            "  w:a1 running worker @s0",
            "  w:a2 running worker @s0",
            "running=3",
        ])
        .await;

    story.next_stage().await;
    opens_seven(&mut story).await;
    story
        .shows(&[
            "tool / Export",
            "  work running session @s0",
            "  w:a1 running worker @s0",
            "  w:a2 running worker @s0",
            "  pull:7 done pull @s1",
            "  checks:7 failed check @s1",
            "  merge:7 todo pull @s1",
            "done=1 running=3 failed=1 todo=1",
            "changed checks:7 >failed",
            "changed pull:7 >done",
        ])
        .await;

    story.next_stage().await;
    passes_seven(&mut story).await;
    let so_far = |rest: &[&'static str]| {
        let start = [
            "tool / Export",
            "  work running session @s0",
            "  w:ended done worker @s2",
            "  pull:7 done pull @s1",
        ];
        [&start[..], rest].concat()
    };
    story
        .shows(&so_far(&[
            "  checks:7 done check @s2",
            "  merge:7 waiting pull @s2",
            "done=3 running=1 waiting=1",
            "changed checks:7 failed>done",
            "changed merge:7 todo>waiting",
            "changed w:ended >done",
            "waits pull @s2",
        ]))
        .await;

    story.next_stage().await;
    merges_seven(&mut story).await;
    let seven = ["  checks:7 done check @s2", "  merge:7 done pull @s3"];
    story
        .shows(&so_far(&[
            seven[0],
            seven[1],
            "done=4 running=1",
            "changed merge:7 waiting>done",
        ]))
        .await;

    story.next_stage().await;
    releases_seven(&mut story);
    let tagged = [
        seven[0],
        seven[1],
        "  tag:v4.13.0 done tag @s4",
        "  release:v4.13.0 done release @s4",
        "done=6 running=1",
    ];
    let mut news = so_far(&tagged);
    news.extend(["changed release:v4.13.0 >done", "changed tag:v4.13.0 >done"]);
    story.shows(&news).await;

    story.next_stage().await;
    story.rig.restart().await;
    story.shows(&so_far(&tagged)).await;

    story.next_stage().await;
    opens_eight(&mut story).await;
    story
        .shows(&so_far(&[
            "  pull:8 done pull @s6",
            "  checks:8 running check @s6",
            "  merge:8 todo pull @s6",
            "done=3 running=2 todo=1",
            "changed pull:8 >done",
        ]))
        .await;
    let plan = story.rig.ok("plan.get", json!({})).await;
    let earlier = &plan["groups"][0]["goals"][0]["steps"][2];
    assert_eq!(
        earlier["title"], "Pull request #7: merged, v4.13.0",
        "{plan}"
    );
    assert_eq!(earlier["link"]["url"], URL);

    story.next_stage().await;
    merges_eight(&mut story).await;
    story
        .shows(&so_far(&[
            "  pull:8 done pull @s6",
            "  checks:8 done check @s7",
            "  merge:8 done pull @s7",
            "done=5 running=1",
            "changed checks:8 running>done",
            "changed merge:8 todo>done",
        ]))
        .await;

    story.next_stage().await;
    releases_eight(&mut story);
    story
        .shows(&so_far(&[
            "  pull:8 done pull @s6",
            "  checks:8 done check @s7",
            "  merge:8 done pull @s7",
            "  tag:v4.14.0 done tag @s8",
            "  release:v4.14.0 done release @s8",
            "done=7 running=1",
            "changed release:v4.14.0 >done",
            "changed tag:v4.14.0 >done",
        ]))
        .await;
}

/// The requests to GitHub that ask for tags or releases.
fn lists_asked(rig: &Rig) -> usize {
    let requests = rig.http.requests();
    let list = |r: &&HttpRequest| r.url.contains("/releases?") || r.url.contains("/tags?");
    requests.iter().filter(list).count()
}

/// Looks at the plan a few times, as the open screen does.
async fn looks(rig: &mut Rig) {
    for _ in 0..5 {
        rig.ok("plan.get", json!({})).await;
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

async fn minutes_later(rig: &mut Rig, minutes: i64) {
    rig.cfg
        .clock_ahead
        .fetch_add(minutes * 60, Ordering::SeqCst);
    looks(rig).await;
}

/// Looks until tags and releases were asked for `count` times.
async fn asked(rig: &mut Rig, count: usize) {
    for _ in 0..600 {
        rig.ok("plan.get", json!({})).await;
        if lists_asked(rig) >= count {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("asked {} times, not {count}", lists_asked(rig));
}

#[tokio::test]
async fn the_releases_of_a_repository_are_read_once_and_not_after_they_were_found() {
    let mut rig = rig().await;
    merged_and_tagged(&mut rig).await;
    // Another agent of the same repository, on the same pull request.
    let repository = rig.dir.join("tool").display().to_string();
    rig.agent(
        "s2",
        json!({"repo_path": repository, "workspace_kind": "worktree", "pr_url": URL}),
    );
    rig.get("s2").await;
    asked(&mut rig, 2).await;
    looks(&mut rig).await;
    assert_eq!(lists_asked(&rig), 2, "one of the tags, one of the releases");
    rig.cfg.clock_ahead.fetch_add(120, Ordering::SeqCst);
    asked(&mut rig, 4).await;
    looks(&mut rig).await;
    assert_eq!(lists_asked(&rig), 4, "no release yet: asked again");

    rig.change(|w| w.releases = vec!["v4.14.0"]);
    rig.cfg.clock_ahead.fetch_add(120, Ordering::SeqCst);
    asked(&mut rig, 6).await;
    steps_with(&mut rig, "Release v4.14.0").await;
    let found = lists_asked(&rig);
    minutes_later(&mut rig, 2).await;
    assert_eq!(lists_asked(&rig), found, "found: nothing more to ask");
}

#[tokio::test]
async fn nothing_is_asked_about_work_that_was_finished_a_week_ago() {
    let mut rig = rig().await;
    merged_and_tagged(&mut rig).await;
    // Nor by one that does not look.
    rig.ok("plan.get", json!({"look": false})).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(lists_asked(&rig), 0);
    asked(&mut rig, 2).await;
    looks(&mut rig).await;
    let count = lists_asked(&rig);
    minutes_later(&mut rig, 8 * 24 * 60).await;
    assert_eq!(lists_asked(&rig), count);
}

#[tokio::test]
async fn ready_to_merge_has_the_time_since_when_and_a_read_alone_tells_nothing() {
    let mut rig = rig().await;
    rig.change(|w| {
        w.check = "success";
        w.mergeable = "clean";
    });
    rig.agent("s1", json!({}));
    rig.ok("pulls.set_url", json!({"id": "s1", "url": URL}))
        .await;
    let since = rig.ok("plan.get", json!({})).await["waits"][0]["since"].clone();
    assert!(since.is_string());
    // The first word of the plan, and what the first read brought.
    tokio::time::sleep(Duration::from_millis(2500)).await;
    plan_changes(&mut rig).await;

    rig.cfg.clock_ahead.fetch_add(600, Ordering::SeqCst);
    rig.get("s1").await;
    let plan = rig.ok("plan.get", json!({})).await;
    assert_eq!(plan["waits"][0]["since"], since, "{plan}");
    assert_eq!(plan_changes(&mut rig).await, 0);
}

/// The `plan_changed` notices that arrived.
async fn plan_changes(rig: &mut Rig) -> usize {
    let mut count = 0;
    while let Ok(Some(line)) =
        tokio::time::timeout(Duration::from_millis(500), rig.listener.recv()).await
    {
        count += usize::from(line["params"]["type"] == "plan_changed");
    }
    count
}

#[tokio::test]
async fn a_stated_pull_request_that_is_not_the_present_one_is_read_once_when_it_is_over() {
    let mut rig = rig().await;
    rig.change(|w| {
        let mut eight = w.clone();
        eight.state = "merged";
        eight.sha = "ccc333";
        w.eight = Some(Box::new(eight));
    });
    rig.agent("s1", json!({}));
    rig.ok("pulls.set_url", json!({"id": "s1", "url": URL}))
        .await;
    let plan = json!({"goals": [{"id": "g", "title": "G", "steps": [
        {"id": "other", "title": "The other one", "state": "todo",
         "pull": "https://github.com/acme/tool/pull/8"}]}]});
    rig.ok("plan.report", json!({"session_id": "s1", "plan": plan}))
        .await;
    for _ in 0..600 {
        if stated_steps(&mut rig).await["other"]["state"] == "done" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let steps = stated_steps(&mut rig).await;
    assert_eq!(steps["other"]["state"], "done", "{steps:?}");
    minutes_later(&mut rig, 10).await;
    let read = rig.http.requests();
    let read = read.iter().filter(|r| r.url.ends_with("/pulls/8"));
    assert_eq!(read.count(), 1);

    // No step speaks of the agent's own: it is shown beside them.
    let plan = rig.ok("plan.get", json!({})).await;
    let seen = &plan["groups"][0]["goals"][1];
    assert_eq!(seen["title"], "Seen by Switchyard", "{plan}");
    assert_eq!(seen["steps"][1]["id"], "checks:7", "{plan}");
    assert_eq!(seen["steps"][1]["state"], "failed", "{plan}");
}

/// Looks until the step of this id is as `want` says, and gives it.
async fn step_when(rig: &mut Rig, id: &str, want: impl Fn(&Value) -> bool) -> Value {
    let mut last = Value::Null;
    for _ in 0..300 {
        let plan = rig.ok("plan.get", json!({})).await;
        let goals = plan["groups"].as_array().unwrap().iter();
        let goals = goals.flat_map(|g| g["goals"].as_array().unwrap());
        let mut steps = goals.flat_map(|g| g["steps"].as_array().unwrap());
        last = steps.find(|s| s["id"] == id).cloned().unwrap_or_default();
        if want(&last) {
            return last;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("{id} never was: {last}");
}

/// Three features of one version, merged one after the other, with `v4.13.0` on the commit of
/// the feature `tagged` (0, 1 or 2).
async fn three_features(rig: &mut Rig, tagged: usize) {
    let repo = rig.dir.join("tool");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "--initial-branch=main"]);
    let commits: Vec<String> = (0..3)
        .map(|n| {
            git(
                &repo,
                &[
                    "commit",
                    "-q",
                    "--allow-empty",
                    "-m",
                    &format!("feature {n}"),
                ],
            );
            if n == tagged {
                git(&repo, &["tag", "v4.13.0"]);
            }
            let out = std::process::Command::new("git")
                .arg("-C")
                .arg(&repo)
                .args(["rev-parse", "HEAD"])
                .output()
                .unwrap();
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        })
        .collect();
    rig.change(|w| {
        w.state = "merged";
        w.releases = vec!["v4.13.0"];
        let of = |n: usize| {
            let mut pull = w.clone();
            pull.merged_as = commits[n].clone();
            Box::new(pull)
        };
        let (eight, nine) = (of(1), of(2));
        w.merged_as = commits[0].clone();
        w.eight = Some(eight);
        w.nine = Some(nine);
    });
    rig.agent(
        "s1",
        json!({"repo_path": repo.display().to_string(), "workspace_kind": "worktree"}),
    );
    for number in [7, 8, 9] {
        let url = format!("https://github.com/acme/tool/pull/{number}");
        rig.ok("pulls.set_url", json!({"id": "s1", "url": url}))
            .await;
        rig.ok("plan.get", json!({})).await;
    }
    let feature = |id: &str, pull: u64| {
        json!({"id": id, "title": id, "steps": [
            {"id": format!("pr-{id}"), "title": "Pull request", "state": "done", "pull": pull}]})
    };
    let release = json!({"id": "release", "title": "Release", "steps": [
        {"id": "tag", "title": "Tag", "state": "done", "tag": "v4.13.0"},
        {"id": "rel", "title": "Publish", "state": "done", "release": "v4.13.0"}]});
    let plan = json!({"groups": [{"id": "4.13", "title": "4.13",
        "goals": [feature("a", 7), feature("b", 8), feature("c", 9), release]}]});
    rig.ok("plan.report", json!({"session_id": "s1", "plan": plan}))
        .await;
}

#[tokio::test]
async fn a_tag_that_holds_every_merge_of_its_group_is_done_in_a_goal_of_its_own() {
    let mut rig = rig().await;
    three_features(&mut rig, 2).await;
    for (id, source) in [("tag", "tag"), ("rel", "release")] {
        let step = step_when(&mut rig, id, |s| s["source"] == source).await;
        assert_eq!(step["state"], "done", "{step}");
        assert!(step.get("note").is_none(), "{step}");
    }
}

#[tokio::test]
async fn a_tag_that_misses_a_merge_of_its_group_stays_to_come_and_says_why() {
    let mut rig = rig().await;
    three_features(&mut rig, 1).await;
    for id in ["tag", "rel"] {
        let step = step_when(&mut rig, id, |s| s.get("note").is_some()).await;
        assert_eq!(step["state"], "todo", "{step}");
        assert_eq!(step["note"], "v4.13.0 exists but does not hold #9");
        assert_eq!(step["said"]["state"], "done");
    }
}

#[tokio::test]
async fn a_closed_pull_request_does_not_keep_a_tag_from_being_done() {
    let mut rig = rig().await;
    let repository = rig.dir.join("tool");
    let merged = tagged_repository(&repository);
    rig.change(|w| {
        w.state = "closed";
        let mut eight = w.clone();
        eight.state = "merged";
        eight.merged_as = merged;
        w.eight = Some(Box::new(eight));
    });
    rig.agent(
        "s1",
        json!({"repo_path": repository.display().to_string(), "workspace_kind": "worktree"}),
    );
    for number in [7, 8] {
        let url = format!("https://github.com/acme/tool/pull/{number}");
        rig.ok("pulls.set_url", json!({"id": "s1", "url": url}))
            .await;
        rig.ok("plan.get", json!({})).await;
    }
    let plan = json!({"goals": [{"id": "g", "title": "G", "steps": [
        {"id": "tag", "title": "Tag", "state": "todo", "tag": "v4.14.0"}]}]});
    rig.ok("plan.report", json!({"session_id": "s1", "plan": plan}))
        .await;
    step_when(&mut rig, "tag", |s| s["state"] == "done").await;
}

/// An agent with the pull requests `numbers`, a plan that names them and `tag`, and a release
/// of it, in a repository where v4.13.0 is from before the merge that v4.14.0 holds.
async fn named_beside_a_tag(rig: &mut Rig, numbers: &[u64], tag: &'static str, merged: bool) {
    let repository = rig.dir.join("tool");
    let commit = tagged_repository(&repository);
    rig.change(|w| {
        // Pull request 7 is merged or not; 8 is open beside a merged one.
        let mut eight = w.clone();
        eight.state = "open";
        w.releases = vec![tag];
        if merged {
            w.state = "merged";
            w.merged_as = commit;
        }
        w.eight = Some(Box::new(eight));
    });
    rig.agent(
        "s1",
        json!({"repo_path": repository.display().to_string(), "workspace_kind": "worktree"}),
    );
    let mut steps = vec![
        json!({"id": "tag", "title": "Tag", "state": "done", "tag": tag}),
        json!({"id": "rel", "title": "Publish", "state": "done", "release": tag}),
    ];
    for number in numbers {
        let url = format!("https://github.com/acme/tool/pull/{number}");
        rig.ok("pulls.set_url", json!({"id": "s1", "url": url}))
            .await;
        rig.ok("plan.get", json!({})).await;
        steps.push(
            json!({"id": format!("pr-{number}"), "title": "Pull request",
            "state": "running", "pull": number}),
        );
    }
    let plan = json!({"goals": [{"id": "g", "title": "G", "steps": steps}]});
    rig.ok("plan.report", json!({"session_id": "s1", "plan": plan}))
        .await;
}

#[tokio::test]
async fn a_tag_with_none_of_the_work_of_its_group_stays_to_come_while_that_is_open() {
    let mut rig = rig().await;
    named_beside_a_tag(&mut rig, &[7], "v4.13.0", false).await;
    for id in ["tag", "rel"] {
        let step = step_when(&mut rig, id, |s| s.get("note").is_some()).await;
        assert_eq!(step["state"], "todo", "{step}");
        assert_eq!(step["note"], "v4.13.0 exists but does not hold #7");
        assert_eq!(step["said"]["state"], "done");
    }
}

#[tokio::test]
async fn a_tag_that_holds_a_merge_of_its_group_stays_done_when_another_is_opened() {
    let mut rig = rig().await;
    named_beside_a_tag(&mut rig, &[7, 8], "v4.14.0", true).await;
    for (id, source) in [("tag", "tag"), ("rel", "release")] {
        let step = step_when(&mut rig, id, |s| s["source"] == source).await;
        assert_eq!(step["state"], "done", "{step}");
        assert!(step.get("note").is_none(), "{step}");
    }
}

#[tokio::test]
async fn notes_say_until_when_github_limits_requests() {
    let mut rig = rig().await;
    rig.agent("s1", json!({}));
    rig.change(|w| w.limited = true);
    rig.ok("pulls.set_url", json!({"id": "s1", "url": URL}))
        .await;
    let notes = rig.ok("plan.get", json!({})).await["notes"].to_string();
    assert!(notes.contains("GitHub limits requests until "), "{notes}");
}

#[tokio::test]
async fn a_pull_request_of_another_repository_says_which() {
    let mut rig = rig().await;
    rig.agent("s1", json!({}));
    rig.ok("pulls.set_url", json!({"id": "s1", "url": URL}))
        .await;
    let plan = json!({"goals": [{"id": "g", "title": "G", "steps": [
        {"id": "own", "title": "Own", "state": "todo", "pull": 7},
        {"id": "other", "title": "Theirs", "state": "todo",
         "pull": "https://github.com/acme/other/pull/8"}]}]});
    rig.ok("plan.report", json!({"session_id": "s1", "plan": plan}))
        .await;
    let step = step_when(&mut rig, "other", |s| s.get("link").is_some()).await;
    assert_eq!(step["link"]["text"], "acme/other#8", "{step}");
    let own = step_when(&mut rig, "own", |s| s.get("link").is_some()).await;
    assert_eq!(own["link"]["text"], "#7");
}

/// The lines of the timeline of one kind.
fn timeline(rig: &Rig, kind: &str) -> Vec<Value> {
    std::fs::read_to_string(rig.cfg.data_dir.join("timeline.jsonl"))
        .unwrap_or_default()
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .filter(|l| l["kind"] == kind)
        .collect()
}

#[tokio::test]
async fn a_pull_request_line_names_it_and_tells_opened_from_seen_open() {
    let mut rig = rig().await;
    rig.change(|w| {
        w.opened = Some("2026-12-20T10:00:00Z");
        w.eight = Some(Box::new(World {
            opened: Some("2099-01-01T00:00:00Z"),
            ..World::default()
        }));
    });
    for (id, url) in [("s1", URL.to_string()), ("s2", URL.replace("/7", "/8"))] {
        rig.agent(id, json!({}));
        rig.ok("pulls.set_url", json!({"id": id, "url": url})).await;
        rig.get(id).await;
    }
    let lines = timeline(&rig, "pull_request");
    let of = |id: &str| -> Vec<Value> {
        let own = lines.iter().filter(|l| l["session_id"] == id);
        own.map(|l| {
            let mut l = l.clone();
            let kept = l.as_object_mut().unwrap();
            kept.remove("at");
            kept.remove("session_id");
            kept.remove("kind");
            l
        })
        .collect()
    };
    assert_eq!(
        of("s1"),
        [
            json!({"text": "checks failed", "number": 7, "repo": "acme/tool",
            "first": "seen open", "opened_at": "2026-12-20T10:00:00Z"})
        ],
        "{lines:?}"
    );
    assert_eq!(of("s2")[0]["first"], "opened", "{lines:?}");
    assert_eq!(of("s2")[0]["number"], 8);

    // What is known is not written again, also after a restart.
    rig.restart().await;
    rig.change(|w| w.state = "merged");
    rig.get("s1").await;
    rig.get("s1").await;
    let own: Vec<Value> = timeline(&rig, "pull_request")
        .into_iter()
        .filter(|l| l["session_id"] == "s1")
        .collect();
    assert_eq!(own.len(), 2, "{own:?}");
    assert_eq!(own[1]["text"], "merged");
    assert_eq!(own[1]["number"], 7);
    assert_eq!(own[1]["first"], Value::Null);
}

#[tokio::test]
async fn a_tag_and_a_release_that_hold_the_merge_are_each_one_line() {
    let mut rig = rig().await;
    rig.change(|w| w.releases = vec!["v4.14.0"]);
    merged_and_tagged(&mut rig).await;
    steps_with(&mut rig, "Release v4.14.0").await;
    for _ in 0..3 {
        rig.ok("plan.get", json!({})).await;
    }
    rig.restart().await;
    steps_with(&mut rig, "Release v4.14.0").await;
    for kind in ["tag", "release"] {
        let lines = timeline(&rig, kind);
        assert_eq!(lines.len(), 1, "{kind}: {lines:?}");
        assert_eq!(lines[0]["session_id"], "s1");
        assert_eq!(lines[0]["text"], "v4.14.0");
        assert_eq!(lines[0]["number"], 7);
        assert_eq!(lines[0]["repo"], "acme/tool");
    }
}

#[tokio::test]
async fn an_agent_left_stopped_that_takes_a_pull_request_message_comes_back_after_a_quit() {
    let mut rig = rig().await;
    let conversation = "11111111-2222-3333-4444-555555555555";
    let id = "99999999-2222-3333-4444-555555555555";
    let project = rig.dir.join("home/.claude/projects/p");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join(format!("{conversation}.jsonl")), "{}\n").unwrap();
    rig.agent(
        id,
        json!({"pr_url": URL, "conversation_id": conversation, "agent_started": true,
            "state": "waiting_on_me", "waiting_reason": "interrupted",
            // Used lately: one that was not is left asleep.
            "last_event_at": "2100-01-01T00:00:00Z"}),
    );
    // Where the stand-in for the CLI says that it runs.
    std::fs::create_dir_all(rig.dir.join(".switchyard")).unwrap();
    rig.get(id).await;
    let engine = rig.core.as_ref().unwrap().engine.clone();
    engine.switch_for_test(id).unwrap().leave_stopped();
    let sent = rig.ok("pulls.send", json!({"id": id, "all": true})).await;
    assert_eq!(sent["continued"], true, "{sent}");
    let app = App::open(&rig.cfg, "app-1", None).await;
    app.hosts(id).await;
    app.quit();
    app.with_yard(id, |y| y.launch());
    tokio::time::sleep(Duration::from_millis(1000)).await;
    drop(app);
    let app = App::open(&rig.cfg, "app-2", None).await;
    app.hosts(id).await;
}
