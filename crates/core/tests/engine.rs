//! The engine against real git, with a fake agent in a stand-in for a terminal and a fake
//! secrets command runner. Nothing here touches the real home directory or accounts.

mod common;
use common::direct::{config, App};
use common::{private_tempdir, Client};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use switchyard_core::app::{self, CoreHandle};
use switchyard_core::config::CoreConfig;
use switchyard_intake::usage::{DayZone, OffsetZone};
use switchyard_intake::{FakeHttp, HttpResponse};
use switchyard_proto::error_code;
use switchyard_secrets::{
    Broker, CommandOutput, CommandRunner, CommandSpec, KeychainBackend, KeychainError, Platform,
    Secret,
};
use switchyard_store::Store;

/// Records the commands the broker would run and answers like `aws` and `security` would.
#[derive(Default)]
struct FakeRunner {
    calls: Mutex<Vec<(String, Vec<String>)>>,
    stored: Mutex<bool>,
}

impl CommandRunner for FakeRunner {
    fn run(&self, spec: &CommandSpec) -> std::io::Result<CommandOutput> {
        self.calls
            .lock()
            .unwrap()
            .push((spec.program.clone(), spec.args.clone()));
        let ok = |out: &str| {
            Ok(CommandOutput {
                code: Some(0),
                stdout: Secret::new(out.into()),
                stderr: String::new(),
            })
        };
        match spec.program.as_str() {
            "aws" if spec.args.iter().any(|a| a == "assume-role") => ok(
                r#"{"Credentials":{"AccessKeyId":"AKIATEST","SecretAccessKey":"sekrit","SessionToken":"tok","Expiration":"2099-01-01T00:00:00Z"}}"#,
            ),
            "security" if spec.args.first().map(String::as_str) == Some("-i") => {
                *self.stored.lock().unwrap() = true;
                ok("")
            }
            "security" if *self.stored.lock().unwrap() => ok("stored-token\n"),
            _ => Ok(CommandOutput {
                code: Some(44),
                stdout: Secret::new(String::new()),
                stderr: String::new(),
            }),
        }
    }
}

struct Rig {
    _dir: tempfile::TempDir,
    root: PathBuf,
    cfg: CoreConfig,
    core: Option<CoreHandle>,
    client: Client,
    /// Opens a terminal for every agent that wants one. Dropping it closes them all.
    app: Option<App>,
    runner: Arc<FakeRunner>,
}

fn cli_script() -> String {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/cli.sh")
        .display()
        .to_string()
}

/// Looks for programs only in the test's own folders, and in what `shell` says.
fn programs(
    root: &Path,
    shell: Option<PathBuf>,
) -> Arc<switchyard_runner::programs::ProgramFinder> {
    Arc::new(switchyard_runner::programs::ProgramFinder::new(
        root.join("home"),
        shell,
        "/usr/bin:/bin:/usr/sbin:/sbin".into(),
    ))
}

/// Stands in for the macOS Keychain; these tests must never reach the real one.
#[derive(Default)]
struct MemoryKeychain(std::sync::Mutex<HashMap<(String, String), Secret>>);

impl KeychainBackend for MemoryKeychain {
    fn get(&self, service: &str, account: &str) -> Result<Option<Secret>, KeychainError> {
        let key = (service.to_string(), account.to_string());
        Ok(self.0.lock().unwrap().get(&key).cloned())
    }
    fn exists(&self, service: &str, account: &str) -> Result<bool, KeychainError> {
        self.get(service, account).map(|v| v.is_some())
    }
    fn set(&self, service: &str, account: &str, value: &Secret) -> Result<(), KeychainError> {
        let key = (service.to_string(), account.to_string());
        self.0.lock().unwrap().insert(key, value.clone());
        Ok(())
    }
    fn delete(&self, service: &str, account: &str) -> Result<(), KeychainError> {
        let key = (service.to_string(), account.to_string());
        self.0.lock().unwrap().remove(&key);
        Ok(())
    }
}

async fn start_core(cfg: &CoreConfig, store: Arc<Store>, runner: Arc<FakeRunner>) -> CoreHandle {
    let broker = Arc::new(
        Broker::new(runner)
            .with_platform(Platform::MacOs)
            .with_keychain(Arc::new(MemoryKeychain::default())),
    );
    let http = Arc::new(FakeHttp::new(|_| HttpResponse::json(200, &json!({}))));
    app::start(cfg.clone(), store.clone(), broker.clone(), http.clone())
        .await
        .unwrap_or_else(|e| panic!("{e}"))
}

async fn rig() -> Rig {
    let dir = private_tempdir();
    let root = dir.path().to_path_buf();
    std::fs::create_dir_all(root.join("home")).unwrap();
    let cfg = config(&root);
    std::fs::create_dir_all(&cfg.data_dir).unwrap();
    let store = Arc::new(Store::open(cfg.data_dir.join("switchyard.db")).unwrap());
    let runner = Arc::new(FakeRunner::default());
    let core = start_core(&cfg, store, runner.clone()).await;
    let client = Client::connect(&cfg.socket_path).await;
    let app = App::open(&cfg, "the-app", None).await;
    Rig {
        _dir: dir,
        root,
        cfg,
        core: Some(core),
        client,
        app: Some(app),
        runner,
    }
}

/// Tries of a loop that looks every 100 ms for something that has to happen (see `common::PATIENCE`).
const POLLS: u32 = 400;

impl Rig {
    async fn ok(&mut self, id: u64, method: &str, params: Value) -> Value {
        let r = self.client.call(id, method, params).await;
        assert!(r.get("error").is_none(), "{method} failed: {r}");
        r["result"].clone()
    }

    async fn err(&mut self, id: u64, method: &str, params: Value) -> i64 {
        let r = self.client.call(id, method, params).await;
        r["error"]["code"]
            .as_i64()
            .unwrap_or_else(|| panic!("{method} should fail: {r}"))
    }

    async fn session(&mut self, id: &str) -> Value {
        self.ok(900, "sessions.get", json!({"id": id})).await
    }

    async fn wait_state(&mut self, id: &str, state: &str) -> Value {
        for _ in 0..POLLS {
            let s = self.session(id).await;
            if s["state"] == state {
                return s;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("session never reached {state}: {}", self.session(id).await);
    }

    /// Creates a session and waits for it to leave `preparing`.
    async fn create(&mut self, workspace: Value, extra: Value) -> Value {
        let mut params = json!({"workspace": workspace, "name": "t"});
        for (k, v) in extra.as_object().unwrap() {
            params[k] = v.clone();
        }
        let s = self.ok(1, "sessions.create", params).await;
        let id = s["id"].as_str().unwrap().to_string();
        for _ in 0..POLLS {
            let s = self.session(&id).await;
            if s["state"] != "preparing" {
                return s;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("still preparing");
    }

    async fn scratch(&mut self, extra: Value) -> Value {
        self.create(json!({"kind": "scratch"}), extra).await
    }

    async fn wait_session(&mut self, id: &str, what: &str, check: impl Fn(&Value) -> bool) {
        for _ in 0..POLLS {
            if check(&self.session(id).await) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("never {what}: {}", self.session(id).await);
    }

    /// Its agent works in a terminal.
    async fn agent_ready(&mut self, s: &Value) {
        let id = s["id"].as_str().unwrap();
        self.wait_session(id, "running", |s| s["terminal"] == "live")
            .await;
        for _ in 0..POLLS {
            if self.agent_runs(s) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("the app has no terminal for {id}");
    }

    async fn agent_resumed(&mut self, s: &Value) {
        let resumed = |argv: String| argv.lines().any(|a| a == "--resume" || a == "resume");
        for _ in 0..POLLS {
            if resumed(Rig::file(s, "argv.log")) {
                return self.agent_ready(s).await;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!(
            "not resumed: {}",
            self.session(s["id"].as_str().unwrap()).await
        );
    }

    /// The process of the agent is there.
    fn agent_runs(&self, s: &Value) -> bool {
        let id = s["id"].as_str().unwrap();
        let yards = self.app.as_ref().unwrap().yards.lock().unwrap();
        yards.iter().any(|(of, y)| of == id && y.is_live())
    }

    fn no_agent_runs(&self) -> bool {
        let yards = self.app.as_ref().unwrap().yards.lock().unwrap();
        yards.iter().all(|(_, y)| !y.is_live())
    }

    /// The agent and its terminal die, and nothing says why.
    async fn lose_agent(&mut self, s: &Value) {
        let id = s["id"].as_str().unwrap().to_string();
        self.agent_ready(s).await;
        let yard = {
            let mut yards = self.app.as_ref().unwrap().yards.lock().unwrap();
            let at = yards
                .iter()
                .rposition(|(of, y)| *of == id && y.is_live())
                .unwrap();
            yards.remove(at).1
        };
        let wanted = || {
            self.app
                .as_ref()
                .unwrap()
                .wanted()
                .iter()
                .filter(|w| **w == id)
                .count()
        };
        let before = wanted();
        drop(yard.vanish().await);
        // It may be brought back between two looks at the session.
        for _ in 0..POLLS {
            if wanted() > before {
                return;
            }
            let r = self
                .client
                .call(900, "sessions.get", json!({"id": id}))
                .await;
            if r["result"]["terminal"] != "live" {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("Core never noticed that {id} is lost");
    }

    /// The agent's program ends by itself.
    async fn end_agent(&mut self, s: &Value, code: u32, state: &str) {
        self.agent_ready(s).await;
        let file = Path::new(s["path"].as_str().unwrap()).join(".switchyard/exit");
        std::fs::write(&file, code.to_string()).unwrap();
        self.wait_state(s["id"].as_str().unwrap(), state).await;
        std::fs::remove_file(&file).unwrap();
    }

    async fn start_core(&mut self) {
        let store = Arc::new(Store::open(self.cfg.data_dir.join("switchyard.db")).unwrap());
        self.core = Some(start_core(&self.cfg, store, self.runner.clone()).await);
        self.client = Client::connect(&self.cfg.socket_path).await;
    }

    async fn open_app(&mut self) {
        self.app = Some(App::open(&self.cfg, "the-app", None).await);
    }

    fn file(s: &Value, name: &str) -> String {
        std::fs::read_to_string(
            Path::new(s["path"].as_str().unwrap())
                .join(".switchyard")
                .join(name),
        )
        .unwrap_or_default()
    }

    async fn file_has(s: &Value, name: &str, needle: &str) -> bool {
        for _ in 0..POLLS {
            if Rig::file(s, name).contains(needle) {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        false
    }
}

fn git(dir: &Path, args: &[&str]) {
    // Like Core's own children, it must not hold on to the test's lock and socket descriptors.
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

fn make_repo(root: &Path) -> PathBuf {
    let repo = root.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "--initial-branch=main"]);
    git(&repo, &["config", "user.email", "t@example.com"]);
    git(&repo, &["config", "user.name", "t"]);
    std::fs::write(repo.join("a.txt"), "a\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "init"]);
    repo
}

#[tokio::test]
async fn create_returns_at_once_and_preparation_finishes_in_the_background() {
    let mut rig = rig().await;
    let started = std::time::Instant::now();
    let s = rig
        .ok(
            1,
            "sessions.create",
            json!({"workspace": {"kind": "scratch"}, "name": "first"}),
        )
        .await;
    assert_eq!(s["state"], "preparing");
    assert!(started.elapsed() < Duration::from_secs(1));
    let id = s["id"].as_str().unwrap().to_string();
    let running = rig.wait_state(&id, "running").await;
    assert!(Path::new(running["path"].as_str().unwrap())
        .join(".git")
        .is_dir());
    rig.agent_ready(&running).await;
    assert!(rig.ok(4, "settings.get", Value::Null).await["poll_interval_seconds"].is_number());
}

#[tokio::test]
async fn claude_settings_live_outside_the_worktree_and_are_passed_with_settings() {
    let mut rig = rig().await;
    let s = rig.scratch(json!({})).await;
    rig.agent_ready(&s).await;
    let argv = Rig::file(&s, "argv.log");
    let path = argv
        .lines()
        .skip_while(|l| *l != "--settings")
        .nth(1)
        .expect("--settings was passed")
        .to_string();
    assert!(
        path.starts_with(&rig.cfg.data_dir.display().to_string()),
        "{path}"
    );
    assert!(
        !path.starts_with(s["path"].as_str().unwrap()),
        "settings must not be inside the worktree"
    );
    let settings: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let hook = &settings["hooks"]["PostToolUse"][0]["hooks"][0];
    assert_eq!(hook["args"][1], "event", "{settings}");
    assert!(!Path::new(s["path"].as_str().unwrap())
        .join(".switchyard/claude-settings.json")
        .exists());
}

#[tokio::test]
async fn a_failed_preparation_ends_in_failed_with_a_reason_and_leaves_nothing() {
    let mut rig = rig().await;
    // A worktree of something that is not a repository.
    let not_repo = rig.root.join("plain");
    std::fs::create_dir_all(&not_repo).unwrap();
    let failed = rig
        .create(
            json!({"kind": "worktree", "repo_path": not_repo}),
            json!({}),
        )
        .await;
    assert_eq!(failed["state"], "failed");
    assert!(
        !failed["failure_reason"].as_str().unwrap_or("").is_empty(),
        "{failed}"
    );
    assert!(rig.no_agent_runs());

    // A folder that does not exist is refused and not created.
    let ghost = rig.root.join("ghost");
    let failed = rig
        .create(json!({"kind": "folder", "path": ghost}), json!({}))
        .await;
    assert_eq!(failed["state"], "failed");
    assert!(failed["failure_reason"]
        .as_str()
        .unwrap()
        .contains("does not exist"));
    assert!(!ghost.exists());

    // A failure after the worktree exists removes it and its branch again.
    let repo = make_repo(&rig.root);
    let mut broken = rig.cfg.clone();
    broken.claude_executable = Some("/nonexistent/agent".into());
    rig.app = None;
    rig.core.take().unwrap().stop().await;
    let store = Arc::new(Store::open(broken.data_dir.join("switchyard.db")).unwrap());
    rig.core = Some(start_core(&broken, store, rig.runner.clone()).await);
    rig.client = Client::connect(&broken.socket_path).await;
    let failed = rig
        .create(
            json!({"kind": "worktree", "repo_path": repo, "branch": "feat/leftover"}),
            json!({}),
        )
        .await;
    let id = failed["id"].as_str().unwrap().to_string();
    let failed = rig.wait_state(&id, "failed").await;
    assert!(failed["failure_reason"].as_str().is_some());
}

#[tokio::test]
async fn worktree_sessions_get_a_branch_and_a_diff() {
    let mut rig = rig().await;
    let repo = make_repo(&rig.root);
    let s = rig
        .create(
            json!({"kind": "worktree", "repo_path": repo, "branch": "feat/x"}),
            json!({}),
        )
        .await;
    assert_eq!(s["state"], "running", "{s}");
    assert_eq!(s["branch"], "feat/x");
    rig.agent_ready(&s).await;
    std::fs::write(
        Path::new(s["path"].as_str().unwrap()).join("new.txt"),
        "hello\n",
    )
    .unwrap();
    let diff = rig.ok(5, "sessions.diff", json!({"id": s["id"]})).await;
    assert!(diff["patch"].as_str().unwrap().contains("new.txt"));
    assert!(!diff["patch"].as_str().unwrap().contains(".switchyard"));
}

#[tokio::test]
async fn a_configured_base_that_is_not_there_gives_way_to_the_default_branch() {
    let mut rig = rig().await;
    let repo = make_repo(&rig.root);
    git(&repo, &["branch", "-m", "main", "dev"]);
    let config = json!({"path": repo, "default_base_branch": "main", "default_agent": "claude",
                        "worktree_root": rig.root.join("wt")});
    rig.ok(5, "repos.save", json!({"repo": config})).await;

    // The apps send the configured branch along; others leave it out.
    let mut workspace = json!({"kind": "worktree", "repo_path": repo, "branch": "feat/sent",
                               "base_branch": "main"});
    let sent = rig.create(workspace.clone(), json!({})).await;
    assert_eq!(sent["state"], "running", "{sent}");
    assert_eq!(sent["base_branch"], "dev");
    workspace["branch"] = json!("feat/left-out");
    workspace.as_object_mut().unwrap().remove("base_branch");
    let left_out = rig.create(workspace.clone(), json!({})).await;
    assert_eq!(left_out["base_branch"], "dev", "{left_out}");

    // One that was chosen for this agent is not replaced.
    workspace["branch"] = json!("feat/chosen");
    workspace["base_branch"] = json!("release-9");
    let chosen = rig.create(workspace, json!({})).await;
    assert_eq!(chosen["state"], "failed", "{chosen}");
    let reason = chosen["failure_reason"].as_str().unwrap();
    assert!(reason.contains("release-9"), "{reason}");
}

#[tokio::test]
async fn connector_tokens_are_stored_but_never_returned() {
    let mut rig = rig().await;
    let listed = rig.ok(70, "connectors.list", Value::Null).await;
    assert!(listed
        .as_array()
        .unwrap()
        .iter()
        .all(|c| c["is_set"] == false));
    let r = rig
        .client
        .call(
            72,
            "connectors.set_token",
            json!({"name": "github", "token": "ghp_secretvalue"}),
        )
        .await;
    assert!(r.get("error").is_none(), "{r}");
    assert!(!r.to_string().contains("ghp_secretvalue"));
    let listed = rig.ok(73, "connectors.list", Value::Null).await;
    let github = listed
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == "github")
        .unwrap()
        .clone();
    assert_eq!(github["is_set"], true);
    assert!(!listed.to_string().contains("ghp_secretvalue"));
    let calls = rig.runner.calls.lock().unwrap();
    assert!(
        calls
            .iter()
            .all(|(_, args)| !args.iter().any(|a| a.contains("ghp_secretvalue"))),
        "never in argv"
    );
}

#[tokio::test]
async fn the_owners_tool_files_are_listed_read_and_saved() {
    let mut rig = rig().await;
    let home = rig.root.join("home");
    std::fs::create_dir_all(home.join(".claude")).unwrap();
    std::fs::write(home.join(".claude/CLAUDE.md"), "be kind\n").unwrap();

    let listed = rig.ok(80, "tool_files.list", Value::Null).await;
    let ids: Vec<_> = listed
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        ids,
        [
            "claude/CLAUDE.md",
            "claude/settings.json",
            "codex/AGENTS.md",
            "codex/config.toml"
        ]
    );
    let read = rig
        .ok(81, "tool_files.read", json!({"id": "claude/CLAUDE.md"}))
        .await;
    assert_eq!(read["content"], "be kind\n");
    let revision = read["revision"].clone();
    assert_eq!(
        rig.err(
            82,
            "tool_files.read",
            json!({"id": "claude/../../etc/passwd"})
        )
        .await,
        error_code::NOT_FOUND
    );

    let save = |content: &str, revision: &Value| json!({"id": "claude/CLAUDE.md", "content": content, "revision": revision});
    let saved = rig
        .ok(84, "tool_files.save", save("be kinder\n", &revision))
        .await;
    assert_eq!(saved["content"], "be kinder\n");
    assert_eq!(
        std::fs::read_to_string(home.join(".claude/CLAUDE.md")).unwrap(),
        "be kinder\n"
    );
    // the old revision is now stale
    assert_eq!(
        rig.err(85, "tool_files.save", save("again", &revision))
            .await,
        error_code::CONFLICT
    );
    // the previous text is in Core's data directory, not in the home
    let backups: Vec<_> = std::fs::read_dir(rig.cfg.data_dir.join("tool-files-backup"))
        .unwrap()
        .collect();
    assert_eq!(backups.len(), 1);
    // bad JSON is refused with the code of invalid params and changes nothing
    let bad = rig
        .err(
            86,
            "tool_files.save",
            json!({"id": "claude/settings.json", "content": "{ nope", "revision": null}),
        )
        .await;
    assert_eq!(bad, error_code::INVALID_PARAMS);
    assert!(!home.join(".claude/settings.json").exists());
}

#[tokio::test]
async fn scratch_sessions_can_be_discarded_and_graduated() {
    let mut rig = rig().await;
    let a = rig.scratch(json!({})).await;
    let path = PathBuf::from(a["path"].as_str().unwrap());
    rig.agent_ready(&a).await;
    rig.ok(80, "sessions.discard", json!({"id": a["id"]})).await;
    assert!(!path.exists());
    assert_eq!(
        rig.session(a["id"].as_str().unwrap()).await["state"],
        "done"
    );

    let b = rig.scratch(json!({"name": "Idea One"})).await;
    std::fs::write(Path::new(b["path"].as_str().unwrap()).join("code.txt"), "x").unwrap();
    let dest = rig.root.join("projects");
    let graduated = rig
        .ok(
            81,
            "sessions.graduate",
            // The folder the owner sees in the dialog is the folder it becomes, spelled as typed.
            json!({"id": b["id"], "destination": dest.join("My Idea")}),
        )
        .await;
    assert!(
        graduated["graduated_to"]
            .as_str()
            .unwrap()
            .ends_with("projects/My Idea"),
        "{graduated}"
    );
    assert!(dest.join("My Idea/code.txt").exists());
    assert!(!Path::new(b["path"].as_str().unwrap()).exists());
    assert_eq!(graduated["conversation_id"], b["id"], "{graduated}");
    let kept = rig.session(b["id"].as_str().unwrap()).await;
    assert_eq!(kept["conversation_id"], b["id"], "{kept}");
    assert_eq!(
        rig.err(82, "sessions.discard", json!({"id": b["id"]}))
            .await,
        error_code::CONFLICT
    );
}

#[tokio::test]
async fn attach_command_runs_the_agent_with_an_absolute_path() {
    let mut rig = rig().await;
    let s = rig.scratch(json!({})).await;
    let argv = rig
        .ok(90, "sessions.attach_command", json!({"id": s["id"]}))
        .await["argv"]
        .clone();
    let argv: Vec<String> = serde_json::from_value(argv).unwrap();
    assert!(Path::new(&argv[0]).is_absolute(), "{argv:?}");
    assert_eq!(argv[1..], ["run", s["id"].as_str().unwrap()]);
}

#[tokio::test]
async fn usage_summary_reports_unpriced_models_per_session() {
    let mut rig = rig().await;
    let s = rig.scratch(json!({})).await;
    let id = s["id"].as_str().unwrap();
    let projects = rig.cfg.home.join(".claude/projects/proj");
    std::fs::create_dir_all(&projects).unwrap();
    let now = chrono::Utc::now().to_rfc3339();
    let line = json!({"type": "assistant", "timestamp": now, "requestId": "r1",
        "message": {"id": "m1", "model": "mystery-model-9", "usage": {"input_tokens": 12, "output_tokens": 3}}});
    std::fs::write(projects.join(format!("{id}.jsonl")), format!("{line}\n")).unwrap();
    rig.core.as_ref().unwrap().engine.ingest_usage();
    let summary = rig.ok(100, "usage.summary", Value::Null).await;
    assert_eq!(summary["total"]["input_tokens"], 12);
    assert_eq!(summary["unpriced_models"], json!(["mystery-model-9"]));
    assert_eq!(
        summary["by_session"][id]["unpriced_models"],
        json!(["mystery-model-9"])
    );
    assert_eq!(summary["by_session"][id]["estimated_cost_usd"], 0.0);
    // The session itself carries its usage, in get and in list.
    assert_eq!(rig.session(id).await["usage"]["input_tokens"], 12);
    let listed = rig.ok(101, "sessions.list", Value::Null).await;
    let mine = listed
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["id"] == id)
        .unwrap();
    assert_eq!(mine["usage"]["output_tokens"], 3);
}

fn claude_line(model: &str, when: chrono::DateTime<chrono::Utc>, id: &str, input: u64) -> Value {
    json!({"type": "assistant", "timestamp": when.to_rfc3339(), "requestId": format!("r-{id}"),
        "message": {"id": id, "model": model, "usage": {"input_tokens": input, "output_tokens": 1}}})
}

fn write_transcript(rig: &Rig, session: &str, lines: &[Value]) {
    let dir = rig.cfg.home.join(".claude/projects/proj");
    std::fs::create_dir_all(&dir).unwrap();
    let text: Vec<String> = lines.iter().map(Value::to_string).collect();
    std::fs::write(dir.join(format!("{session}.jsonl")), text.join("\n") + "\n").unwrap();
}

#[tokio::test]
async fn usage_history_reports_models_that_add_up_to_the_summary_and_the_session_times() {
    let mut rig = rig().await;
    let s = rig.scratch(json!({})).await;
    let id = s["id"].as_str().unwrap();
    let now = chrono::Utc::now();
    write_transcript(
        &rig,
        id,
        &[
            claude_line("claude-opus-5-5", now, "m1", 100),
            claude_line("claude-sonnet-5-5", now, "m2", 40),
            claude_line("mystery-model-9", now, "m3", 2),
        ],
    );
    let engine = rig.core.as_ref().unwrap().engine.clone();
    engine.set_usage_zone(Arc::new(OffsetZone::fixed(0)));
    engine.ingest_usage();
    engine.ingest_usage();
    let history = rig.ok(10, "usage.history", json!({"days": 7})).await;
    let today = now.date_naive().to_string();
    assert_eq!(history["to"], today.as_str());
    let entries = history["entries"].as_array().unwrap();
    let models: Vec<&str> = entries
        .iter()
        .map(|e| e["model"].as_str().unwrap())
        .collect();
    assert_eq!(
        models,
        ["claude-opus-5-5", "claude-sonnet-5-5", "mystery-model-9"]
    );
    assert!(entries
        .iter()
        .all(|e| e["day"] == today.as_str() && e["session_id"] == id));
    let summed: u64 = entries
        .iter()
        .map(|e| e["usage"]["input_tokens"].as_u64().unwrap())
        .sum();
    let summary = rig.ok(11, "usage.summary", Value::Null).await;
    assert_eq!(summed, summary["total"]["input_tokens"].as_u64().unwrap());
    assert_eq!(
        entries[2]["usage"]["unpriced_models"],
        json!(["mystery-model-9"])
    );
    // The session is listed with what Core knows of it.
    let mine = &history["sessions"][0];
    assert_eq!(
        (mine["id"].as_str(), mine["agent"].as_str()),
        (Some(id), Some("claude"))
    );
    assert_eq!(mine["repo"], Value::Null);
    assert!(
        mine["worked_seconds"].is_u64() && mine["waited_seconds"].is_u64(),
        "{mine}"
    );
    assert!(history["times_since"].is_string());
}

#[tokio::test]
async fn usage_history_accepts_one_to_366_days_only() {
    let mut rig = rig().await;
    for days in [0, 367] {
        assert_eq!(
            rig.err(20, "usage.history", json!({"days": days})).await,
            -32602
        );
    }
    for days in [1, 366] {
        let h = rig.ok(21, "usage.history", json!({"days": days})).await;
        let from =
            chrono::NaiveDate::parse_from_str(h["from"].as_str().unwrap(), "%Y-%m-%d").unwrap();
        let to = chrono::NaiveDate::parse_from_str(h["to"].as_str().unwrap(), "%Y-%m-%d").unwrap();
        assert_eq!((to - from).num_days(), days - 1);
    }
}

/// A zone 14 hours ahead of UTC: its midnight is 10:00 UTC, so a UTC day holds two of its days.
fn far_ahead() -> Arc<dyn DayZone> {
    Arc::new(OffsetZone::fixed(14 * 3600))
}

fn rows(store: &Store, id: &str) -> Vec<(String, u64)> {
    let h = store
        .usage_history(
            chrono::NaiveDate::from_ymd_opt(2000, 1, 1).unwrap(),
            chrono::NaiveDate::from_ymd_opt(2100, 1, 1).unwrap(),
            (chrono::DateTime::UNIX_EPOCH, chrono::Utc::now()),
            chrono::Utc::now(),
        )
        .unwrap();
    h.entries
        .iter()
        .filter(|e| e.session_id == id)
        .map(|e| (e.day.to_string(), e.usage.input_tokens))
        .collect()
}

#[tokio::test]
async fn usage_days_are_cut_in_the_local_zone_for_ingest_summary_and_history() {
    let mut rig = rig().await;
    let s = rig.scratch(json!({})).await;
    let id = s["id"].as_str().unwrap();
    let engine = rig.core.as_ref().unwrap().engine.clone();
    engine.set_usage_zone(far_ahead());
    let zone = far_ahead();
    let today = zone.day_of(chrono::Utc::now());
    let begins = zone.midnight(today);
    write_transcript(
        &rig,
        id,
        &[
            // 30 minutes either side of local midnight: the same UTC day, two local days
            claude_line(
                "claude-opus-5-5",
                begins - chrono::Duration::minutes(30),
                "m1",
                3,
            ),
            claude_line(
                "claude-opus-5-5",
                begins + chrono::Duration::minutes(30),
                "m2",
                5,
            ),
        ],
    );
    engine.ingest_usage();
    let history = rig.ok(40, "usage.history", json!({"days": 2})).await;
    assert_eq!(history["to"], today.to_string().as_str());
    assert_eq!(
        history["from"],
        today.pred_opt().unwrap().to_string().as_str()
    );
    let by_day: Vec<(String, u64)> = history["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            (
                e["day"].as_str().unwrap().to_string(),
                e["usage"]["input_tokens"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        by_day,
        [
            (today.pred_opt().unwrap().to_string(), 3),
            (today.to_string(), 5)
        ]
    );
    // usage.summary without a day means the local today
    let summary = rig.ok(41, "usage.summary", Value::Null).await;
    assert_eq!(summary["total"]["input_tokens"], 5);
}

#[tokio::test]
async fn ingest_replaces_all_of_a_sessions_rows_from_the_whole_transcript() {
    let mut rig = rig().await;
    let s = rig.scratch(json!({})).await;
    let id = s["id"].as_str().unwrap().to_string();
    let engine = rig.core.as_ref().unwrap().engine.clone();
    engine.set_usage_zone(Arc::new(OffsetZone::fixed(0)));
    let store = Arc::new(Store::open(rig.cfg.data_dir.join("switchyard.db")).unwrap());
    let now = chrono::Utc::now();
    let old = now - chrono::Duration::days(40);
    // An earlier recording cut some other way, smaller than the log holds.
    store
        .set_usage_total(
            &id,
            switchyard_proto::AgentKind::Claude,
            (now - chrono::Duration::days(41)).date_naive(),
            &switchyard_proto::TokenUsage {
                input_tokens: 4,
                ..Default::default()
            },
        )
        .unwrap();
    write_transcript(
        &rig,
        &id,
        &[
            claude_line("claude-opus-5-5", old, "m1", 70),
            claude_line("claude-sonnet-5-5", now, "m2", 5),
        ],
    );
    engine.ingest_usage();
    // Forty days back is read without any backfill step, the stale day is gone.
    assert_eq!(
        rows(&store, &id),
        [
            (old.date_naive().to_string(), 70),
            (now.date_naive().to_string(), 5)
        ]
    );
    assert_eq!(rig.session(&id).await["usage"]["input_tokens"], 75);
}

#[tokio::test]
async fn a_missing_or_shortened_log_leaves_the_recorded_rows_alone() {
    let mut rig = rig().await;
    let s = rig.scratch(json!({})).await;
    let id = s["id"].as_str().unwrap().to_string();
    let engine = rig.core.as_ref().unwrap().engine.clone();
    engine.set_usage_zone(Arc::new(OffsetZone::fixed(0)));
    let store = Arc::new(Store::open(rig.cfg.data_dir.join("switchyard.db")).unwrap());
    let day = chrono::Utc::now().date_naive();
    let recorded = switchyard_proto::TokenUsage {
        input_tokens: 500,
        ..Default::default()
    };
    store
        .set_usage_total(&id, switchyard_proto::AgentKind::Claude, day, &recorded)
        .unwrap();
    // No transcript at all.
    engine.ingest_usage();
    assert_eq!(rows(&store, &id), [(day.to_string(), 500)]);
    // A transcript that now holds less than was recorded.
    write_transcript(
        &rig,
        &id,
        &[claude_line("claude-opus-5-5", chrono::Utc::now(), "m1", 70)],
    );
    engine.ingest_usage();
    assert_eq!(rows(&store, &id), [(day.to_string(), 500)]);
    // One that holds as much or more replaces it.
    write_transcript(
        &rig,
        &id,
        &[claude_line(
            "claude-opus-5-5",
            chrono::Utc::now(),
            "m1",
            900,
        )],
    );
    engine.ingest_usage();
    assert_eq!(rows(&store, &id), [(day.to_string(), 900)]);
}

#[tokio::test]
async fn a_log_that_did_not_change_is_not_read_again_until_the_zone_changes() {
    let mut rig = rig().await;
    let s = rig.scratch(json!({})).await;
    let id = s["id"].as_str().unwrap().to_string();
    let engine = rig.core.as_ref().unwrap().engine.clone();
    engine.set_usage_zone(Arc::new(OffsetZone::fixed(0)));
    let store = Arc::new(Store::open(rig.cfg.data_dir.join("switchyard.db")).unwrap());
    let now = chrono::Utc::now();
    write_transcript(&rig, &id, &[claude_line("claude-opus-5-5", now, "m1", 70)]);
    engine.ingest_usage();
    // Make the record visibly different from what a read would give.
    let marker = switchyard_proto::TokenUsage {
        input_tokens: 1,
        ..Default::default()
    };
    let days = std::collections::BTreeMap::from([(now.date_naive(), (marker, Default::default()))]);
    store
        .replace_session_usage(&id, switchyard_proto::AgentKind::Claude, &days)
        .unwrap();
    engine.ingest_usage();
    assert_eq!(
        rows(&store, &id),
        [(now.date_naive().to_string(), 1)],
        "read again although nothing changed"
    );
    // The log grows: read again.
    write_transcript(
        &rig,
        &id,
        &[
            claude_line("claude-opus-5-5", now, "m1", 70),
            claude_line("claude-opus-5-5", now, "m2", 8),
        ],
    );
    engine.ingest_usage();
    assert_eq!(rows(&store, &id), [(now.date_naive().to_string(), 78)]);
    // A new zone cuts the days again even though the file is the same.
    store
        .replace_session_usage(
            &id,
            switchyard_proto::AgentKind::Claude,
            &std::collections::BTreeMap::from([(
                now.date_naive(),
                (
                    switchyard_proto::TokenUsage {
                        input_tokens: 1,
                        ..Default::default()
                    },
                    Default::default(),
                ),
            )]),
        )
        .unwrap();
    engine.set_usage_zone(Arc::new(OffsetZone::fixed(3600)));
    engine.ingest_usage();
    assert_eq!(rows(&store, &id).iter().map(|r| r.1).sum::<u64>(), 78);
}

#[tokio::test]
async fn codex_rollouts_are_cut_in_the_local_zone_too() {
    let mut rig = rig().await;
    let s = rig.scratch(json!({"agent": "codex"})).await;
    let id = s["id"].as_str().unwrap().to_string();
    let engine = rig.core.as_ref().unwrap().engine.clone();
    let zone = far_ahead();
    engine.set_usage_zone(zone.clone());
    let begins = zone.midnight(zone.day_of(chrono::Utc::now()));
    let dir = rig
        .cfg
        .data_dir
        .join("sessions")
        .join(&id)
        .join(".switchyard/sessions/2026/12/22");
    std::fs::create_dir_all(&dir).unwrap();
    let count = |when: chrono::DateTime<chrono::Utc>, input: u64| {
        json!({"type": "event_msg", "timestamp": when.to_rfc3339(), "payload": {"type": "token_count", "info": {
            "total_token_usage": {"input_tokens": input, "cached_input_tokens": 0, "output_tokens": 1},
            "last_token_usage": {"input_tokens": input}}}})
    };
    let context = json!({"type": "turn_context", "payload": {"model": "gpt-5"}});
    std::fs::write(
        dir.join("rollout-a.jsonl"),
        format!(
            "{context}\n{}\n{}\n",
            count(begins - chrono::Duration::minutes(10), 100),
            count(begins + chrono::Duration::minutes(10), 130)
        ),
    )
    .unwrap();
    engine.ingest_usage();
    let store = Arc::new(Store::open(rig.cfg.data_dir.join("switchyard.db")).unwrap());
    assert_eq!(
        rows(&store, &id).iter().map(|r| r.1).collect::<Vec<_>>(),
        [100, 30]
    );
}

#[tokio::test]
async fn core_reads_every_engine_of_a_switched_agent() {
    use switchyard_proto::{AgentKind, EngineTab};
    let mut rig = rig().await;
    let s = rig.scratch(json!({})).await;
    let id = s["id"].as_str().unwrap().to_string();
    let engine = rig.core.as_ref().unwrap().engine.clone();
    engine.set_usage_zone(Arc::new(OffsetZone::fixed(0)));
    let store = Arc::new(Store::open(rig.cfg.data_dir.join("switchyard.db")).unwrap());
    // It works with Codex now; Claude Code is paused.
    let mut switched = store.get_session(&id).unwrap().unwrap();
    switched.agent = AgentKind::Codex;
    switched.conversation_id = Some("c1".into());
    switched.earlier_conversations = Vec::new();
    switched.engines = vec![EngineTab {
        agent: AgentKind::Claude,
        conversation_id: None,
        earlier_conversations: Vec::new(),
        agent_started: true,
        paused_at: None,
        limit_resets_at: None,
        by_itself: false,
        told_until: None,
    }];
    store.upsert_session(&switched).unwrap();

    let now = chrono::Utc::now();
    let claude_log = |input| [claude_line("claude-opus-5-5", now, "m1", input)];
    write_transcript(&rig, &id, &claude_log(900));
    let dir = rig.cfg.home.join(".codex/sessions/2026/12/22");
    std::fs::create_dir_all(&dir).unwrap();
    let codex_log = |input: u64| {
        let count = json!({"type": "event_msg", "timestamp": now.to_rfc3339(), "payload": {"type": "token_count", "info": {
            "total_token_usage": {"input_tokens": input, "cached_input_tokens": 0, "output_tokens": 1},
            "last_token_usage": {"input_tokens": input}}}});
        let context = json!({"type": "turn_context", "payload": {"model": "gpt-5"}});
        std::fs::write(
            dir.join("rollout-a-c1.jsonl"),
            format!("{context}\n{count}\n"),
        )
        .unwrap();
    };
    codex_log(100);
    let parts = |store: &Store| {
        [AgentKind::Codex, AgentKind::Claude].map(|agent| {
            store
                .usage_for_session_engine(&id, agent)
                .unwrap()
                .input_tokens
        })
    };
    engine.ingest_usage();
    assert_eq!(parts(&store), [100, 900]);
    assert_eq!(rig.session(&id).await["usage"]["input_tokens"], 1000);
    // Only one engine's log grows: the other keeps its numbers, and nothing is counted twice.
    codex_log(150);
    engine.ingest_usage();
    engine.ingest_usage();
    assert_eq!(parts(&store), [150, 900]);
    assert_eq!(rig.session(&id).await["usage"]["input_tokens"], 1050);
    // A shortened log is measured against its own engine, not against the sum.
    write_transcript(&rig, &id, &claude_log(5));
    engine.ingest_usage();
    assert_eq!(parts(&store), [150, 900]);
}

#[tokio::test]
async fn restart_resumes_lost_agents_and_fails_interrupted_preparations() {
    let mut rig = rig().await;
    let lose = rig.scratch(json!({"name": "lose"})).await;
    // An agent killed before it wrote its conversation is started afresh instead of resumed.
    rig.agent_ready(&lose).await;
    let lose_id = lose["id"].as_str().unwrap().to_string();

    // A session whose preparation was interrupted by the restart, with a half-made workspace.
    let half = rig.cfg.home.join("switchyard/scratch/half");
    std::fs::create_dir_all(half.join(".git")).unwrap();
    rig.app = None;
    rig.core.take().unwrap().stop().await;
    {
        let store = Store::open(rig.cfg.data_dir.join("switchyard.db")).unwrap();
        let mut interrupted = store.get_session(&lose_id).unwrap().unwrap();
        interrupted.id = "interrupted".into();
        interrupted.state = switchyard_proto::SessionState::Preparing;
        interrupted.path = half.display().to_string();
        store.upsert_session(&interrupted).unwrap();
    }
    rig.start_core().await;
    rig.open_app().await;

    let lost = rig.wait_state(&lose_id, "waiting_on_me").await;
    assert_eq!(
        lost["state"], "waiting_on_me",
        "an agent that was lost is resumed, and waits for input"
    );
    rig.agent_ready(&lose).await;
    let int = rig.session("interrupted").await;
    assert_eq!(int["state"], "failed");
    assert!(int["failure_reason"]
        .as_str()
        .unwrap()
        .contains("restarted"));
    assert!(
        !half.exists(),
        "leftovers of the interrupted preparation are removed"
    );
}

#[tokio::test]
async fn an_agent_that_exits_cleanly_is_done_and_one_that_crashes_is_failed() {
    let mut rig = rig().await;
    let s = rig.scratch(json!({})).await;
    rig.agent_ready(&s).await;
    rig.end_agent(&s, 0, "done").await;

    let s = rig.scratch(json!({})).await;
    let id = s["id"].as_str().unwrap().to_string();
    rig.agent_ready(&s).await;
    rig.end_agent(&s, 3, "failed").await;
    let failed = rig.wait_state(&id, "failed").await;
    let reason = failed["failure_reason"].as_str().unwrap();
    assert!(reason.contains("exited with code 3"), "{reason}");
}

fn started_with_remote_control(s: &Value) -> bool {
    Rig::file(s, "argv.log")
        .lines()
        .any(|a| a.starts_with("--remote-control="))
}

#[tokio::test]
async fn claude_starts_with_remote_control_by_default_and_keeps_it_when_resumed() {
    let mut rig = rig().await;
    let s = rig.scratch(json!({})).await;
    assert_eq!(s["remote_control"], true, "{s}");
    rig.agent_ready(&s).await;
    assert!(
        started_with_remote_control(&s),
        "{}",
        Rig::file(&s, "argv.log")
    );

    let off = rig.scratch(json!({"remote_control": false})).await;
    assert_ne!(off["remote_control"], true, "{off}");
    rig.agent_ready(&off).await;
    assert!(!started_with_remote_control(&off));

    let codex = rig
        .scratch(json!({"agent": "codex", "remote_control": true}))
        .await;
    assert_ne!(codex["remote_control"], true, "{codex}");
    rig.agent_ready(&codex).await;
    assert!(!Rig::file(&codex, "argv.log").contains("remote-control"));

    // The terminal is lost and the agent comes back: still on.
    rig.lose_agent(&s).await;
    rig.agent_resumed(&s).await;
    assert!(
        started_with_remote_control(&s),
        "{}",
        Rig::file(&s, "argv.log")
    );
    assert!(Rig::file(&s, "argv.log").contains("--resume"));
}

#[tokio::test]
async fn the_setting_decides_when_the_request_says_nothing() {
    let mut rig = rig().await;
    let mut settings = rig.ok(3, "settings.get", Value::Null).await;
    assert_eq!(settings["remote_control"], true);
    settings["remote_control"] = json!(false);
    rig.ok(4, "settings.save", json!({"settings": settings}))
        .await;
    let s = rig.scratch(json!({})).await;
    assert_ne!(s["remote_control"], true, "{s}");
    rig.agent_ready(&s).await;
    assert!(!started_with_remote_control(&s));
    let on = rig.scratch(json!({"remote_control": true})).await;
    assert_eq!(on["remote_control"], true, "{on}");
    rig.agent_ready(&on).await;
    assert!(started_with_remote_control(&on));
}

#[tokio::test]
async fn a_claude_that_does_not_know_the_flag_still_starts_and_the_owner_is_told() {
    let mut rig = rig().await;
    let mut listener = Client::connect(&rig.cfg.socket_path).await;
    listener.call(1, "events.subscribe", json!({})).await;
    std::fs::write(
        rig.root.join("home/.fake-claude-without-remote-control"),
        "",
    )
    .unwrap();
    let s = rig.scratch(json!({})).await;
    rig.agent_ready(&s).await;
    assert!(
        !started_with_remote_control(&s),
        "{}",
        Rig::file(&s, "argv.log")
    );
    loop {
        let line = listener.recv().await.expect("a notice");
        let data = &line["params"]["data"];
        if data["body"]
            .as_str()
            .is_some_and(|b| b.contains("Remote Control"))
        {
            assert_eq!(data["session_id"], s["id"], "{line}");
            break;
        }
    }
}

#[tokio::test]
async fn an_agent_whose_terminal_dies_is_resumed_with_the_same_conversation() {
    let mut rig = rig().await;
    let s = rig.scratch(json!({})).await;
    let id = s["id"].as_str().unwrap().to_string();
    rig.agent_ready(&s).await;
    assert_eq!(
        s["conversation_id"],
        id.as_str(),
        "Claude's conversation is the session id"
    );
    rig.lose_agent(&s).await;
    // It is resumed in the same workspace.
    rig.agent_resumed(&s).await;
    let argv = Rig::file(&s, "argv.log");
    assert!(
        argv.contains("--resume") && argv.contains(&id) && !argv.contains("--session-id"),
        "{argv}"
    );
    let after = rig.session(&id).await;
    assert_eq!(
        after["state"], "waiting_on_me",
        "a resumed agent waits for input"
    );
    assert_eq!(after["waiting_reason"], "question");
    assert_eq!(after["conversation_id"], id.as_str());
    assert_eq!(after["path"], s["path"]);
}

#[tokio::test]
async fn resuming_without_a_conversation_starts_fresh_and_a_missing_workspace_fails_clearly() {
    let mut rig = rig().await;
    // No transcript was ever written: start fresh with the first prompt instead of --resume.
    let s = rig.scratch(json!({"first_prompt": "hello there"})).await;
    let id = s["id"].as_str().unwrap().to_string();
    rig.agent_ready(&s).await;
    let transcripts = rig.cfg.home.join(".claude/projects/fake");
    let _ = std::fs::remove_dir_all(&transcripts);
    rig.lose_agent(&s).await;
    for _ in 0..POLLS {
        if Rig::file(&s, "argv.log").contains("--session-id")
            && Rig::file(&s, "argv.log").contains("hello there")
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
    let argv = Rig::file(&s, "argv.log");
    assert!(
        argv.contains("--session-id") && argv.contains("hello there") && !argv.contains("--resume"),
        "{argv}"
    );

    // A workspace that vanished is a clear failure, not an agent in $HOME.
    let b = rig.scratch(json!({})).await;
    let bid = b["id"].as_str().unwrap().to_string();
    rig.agent_ready(&b).await;
    std::fs::remove_dir_all(b["path"].as_str().unwrap()).unwrap();
    rig.lose_agent(&b).await;
    let failed = rig.wait_state(&bid, "failed").await;
    assert!(
        failed["failure_reason"]
            .as_str()
            .unwrap()
            .contains("no longer exists"),
        "{failed}"
    );
    let _ = id;
}

fn repo_with(root: &Path, files: &[(&str, &str)]) -> PathBuf {
    let repo = make_repo(root);
    for (name, text) in files {
        let path = repo.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "config"]);
    repo
}

#[tokio::test]
async fn a_lost_conversation_is_never_silently_replaced_by_a_fresh_agent() {
    let mut rig = rig().await;
    let s = rig
        .scratch(json!({"first_prompt": "do the long task"}))
        .await;
    let id = s["id"].as_str().unwrap().to_string();
    rig.agent_ready(&s).await;
    // The agent has been working: it produced a hook event.
    rig.ok(
        1,
        "hook.event",
        json!({"session_id": id, "event": "UserPromptSubmit"}),
    )
    .await;
    let launches = Rig::file(&s, "argv.log");
    // Its conversation file disappears, then the agent dies.
    let _ = std::fs::remove_dir_all(rig.cfg.home.join(".claude/projects"));
    rig.lose_agent(&s).await;
    let failed = rig.wait_state(&id, "failed").await;
    let why = failed["failure_reason"].as_str().unwrap();
    assert!(
        why.contains("conversation is gone") && why.contains("start_over"),
        "{why}"
    );
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(
        Rig::file(&s, "argv.log"),
        launches,
        "nothing was launched on its own"
    );
    assert!(rig.no_agent_runs());

    // The owner decides: a plain retry still refuses, start_over runs the prompt again.
    assert_eq!(
        rig.err(2, "sessions.retry", json!({"id": id})).await,
        error_code::CONFLICT
    );
    let again = rig
        .ok(3, "sessions.retry", json!({"id": id, "start_over": true}))
        .await;
    assert_eq!(again["state"], "running", "{again}");
    assert!(Rig::file_has(&s, "argv.log", "do the long task").await);
    assert!(!Rig::file(&s, "argv.log").contains("--resume"));
}

#[tokio::test]
async fn a_session_whose_agent_never_started_can_be_discarded_in_any_workspace_kind() {
    let mut rig = rig().await;
    let repo = make_repo(&rig.root);
    let unused = rig
        .create(
            json!({"kind": "worktree", "repo_path": repo, "branch": "feat/unused"}),
            json!({}),
        )
        .await;
    let id = unused["id"].as_str().unwrap().to_string();
    let worktree = PathBuf::from(unused["path"].as_str().unwrap());
    // It ends before it says anything.
    rig.end_agent(&unused, 3, "failed").await;
    assert!(worktree.exists());

    // Changes in the worktree are never thrown away.
    std::fs::write(worktree.join("mine.txt"), "work").unwrap();
    assert_eq!(
        rig.err(1, "sessions.discard", json!({"id": id})).await,
        error_code::CONFLICT
    );
    assert!(worktree.exists());
    std::fs::remove_file(worktree.join("mine.txt")).unwrap();

    rig.ok(2, "sessions.discard", json!({"id": id})).await;
    assert!(!worktree.exists());
    let branches = std::process::Command::new("git")
        .args([
            "-C",
            &repo.display().to_string(),
            "branch",
            "--list",
            "feat/unused",
        ])
        .output()
        .unwrap();
    assert!(
        String::from_utf8_lossy(&branches.stdout).trim().is_empty(),
        "{}",
        String::from_utf8_lossy(&branches.stdout)
    );
    assert!(repo.join(".git").exists(), "the repository stays");
    assert_eq!(rig.session(&id).await["state"], "done");
}

#[tokio::test]
async fn a_worktree_agent_that_ran_must_be_finished_not_discarded() {
    let mut rig = rig().await;
    let repo = repo_with(&rig.root, &[("notes.txt", "x")]);
    let s = rig
        .create(
            json!({"kind": "worktree", "repo_path": repo, "branch": "feat/ran"}),
            json!({}),
        )
        .await;
    let id = s["id"].as_str().unwrap().to_string();
    rig.wait_state(&id, "running").await;
    let reply = rig
        .client
        .call(3, "sessions.discard", json!({"id": id}))
        .await;
    assert_eq!(reply["error"]["code"], error_code::CONFLICT);
    assert!(
        reply["error"]["message"]
            .as_str()
            .unwrap()
            .contains("finish"),
        "{reply}"
    );
}

#[tokio::test]
async fn a_codex_session_carries_its_usage_from_the_rollout_files_without_counting_twice() {
    let mut rig = rig().await;
    let s = rig.scratch(json!({"agent": "codex"})).await;
    let id = s["id"].as_str().unwrap();
    let day = rig
        .cfg
        .data_dir
        .join("sessions")
        .join(id)
        .join(".switchyard/sessions/2026/12/22");
    std::fs::create_dir_all(&day).unwrap();
    let now = chrono::Utc::now().to_rfc3339();
    let count = |input: u64, cached: u64, output: u64| {
        json!({"type": "event_msg", "timestamp": now, "payload": {"type": "token_count", "info": {
            "total_token_usage": {"input_tokens": input, "cached_input_tokens": cached, "output_tokens": output},
            "last_token_usage": {"input_tokens": input}}}})
    };
    let context = json!({"type": "turn_context", "payload": {"model": "gpt-5"}});
    // The resumed conversation's file carries on from the earlier totals.
    std::fs::write(
        day.join("rollout-2026-12-22T10-00-00-a.jsonl"),
        format!("{context}\n{}\n", count(100, 20, 10)),
    )
    .unwrap();
    std::fs::write(
        day.join("rollout-2026-12-22T11-00-00-b.jsonl"),
        format!("{context}\n{}\n", count(250, 50, 40)),
    )
    .unwrap();
    let engine = rig.core.as_ref().unwrap().engine.clone();
    engine.ingest_usage();
    engine.ingest_usage();
    let usage = &rig.session(id).await["usage"];
    assert_eq!(usage["input_tokens"], 200, "{usage}");
    assert_eq!(usage["output_tokens"], 40, "{usage}");
    assert_eq!(usage["cache_read_tokens"], 50, "{usage}");
}

#[tokio::test]
async fn a_one_mebibyte_file_with_many_escapes_saves() {
    let mut rig = rig().await;
    // every character is escaped in JSON: the request line is about 3 MiB
    let text = "\"\\\n".repeat(1024 * 1024 / 3) + "a";
    assert_eq!(text.len(), 1024 * 1024);
    let saved = rig
        .client
        .call(
            90,
            "tool_files.save",
            json!({"id": "claude/CLAUDE.md", "content": text, "revision": null}),
        )
        .await;
    assert!(
        saved.get("error").is_none(),
        "{}",
        &saved.to_string()[..200]
    );
    assert_eq!(
        saved["result"]["content"].as_str().unwrap().len(),
        text.len()
    );
    let read = rig
        .ok(91, "tool_files.read", json!({"id": "claude/CLAUDE.md"}))
        .await;
    assert_eq!(read["content"].as_str().unwrap(), text);
}

/// Stops Core and starts it again with another configuration.
async fn restart_with(rig: &mut Rig, change: impl FnOnce(&mut CoreConfig)) {
    rig.app = None;
    rig.core.take().unwrap().stop().await;
    change(&mut rig.cfg);
    rig.start_core().await;
    rig.open_app().await;
}

fn write_program(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
    std::fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
}

/// Core started by launchd has a short PATH. The first release could not start Claude at all when
/// it was installed in its usual place, `~/.local/bin`.
#[tokio::test]
async fn an_agent_is_found_through_the_owners_shell() {
    let mut rig = rig().await;
    let tools = rig.root.join("tools");
    write_program(
        &tools.join("claude"),
        &format!("#!/bin/sh\nexec '{}' \"$@\"\n", cli_script()),
    );
    let shell = rig.root.join("shell");
    write_program(
        &shell,
        &format!(
            "#!/bin/sh\nPATH='{}':$PATH; export PATH\nfor last; do :; done\neval \"$last\"\n",
            tools.display()
        ),
    );
    let root = rig.root.clone();
    restart_with(&mut rig, |cfg| {
        cfg.claude_executable = None;
        cfg.programs = programs(&root, Some(shell));
    })
    .await;

    let s = rig.scratch(json!({})).await;
    rig.agent_ready(&s).await;
    let env = Rig::file(&s, "env.log");
    // Never the whole of it: names only.
    let names: Vec<&str> = env
        .lines()
        .filter_map(|line| line.split_once('='))
        .map(|(name, _)| name)
        .collect();
    assert!(
        env.contains(&format!("\nPATH={}:/usr/bin:", tools.display())),
        "the owner's PATH is not first; there are {names:?}"
    );
}

#[tokio::test]
async fn a_missing_agent_program_is_named_in_the_failure() {
    let mut rig = rig().await;
    restart_with(&mut rig, |cfg| cfg.claude_executable = None).await;
    let s = rig.scratch(json!({})).await;
    let failed = rig.wait_state(s["id"].as_str().unwrap(), "failed").await;
    let reason = failed["failure_reason"].as_str().unwrap();
    assert!(reason.contains("claude was not found"), "{reason}");

    let list = rig.ok(5, "agents.programs", Value::Null).await;
    assert_eq!(list[0]["agent"], "claude");
    assert_eq!(list[0]["source"], "missing");
    assert_eq!(list[0]["path"], Value::Null);
}

#[tokio::test]
async fn extension_warnings_say_what_the_last_listing_could_not_read() {
    let mut rig = rig().await;
    restart_with(&mut rig, |cfg| {
        cfg.claude_executable = Some("/nonexistent/claude".into());
        cfg.codex_executable = Some("/nonexistent/codex".into());
    })
    .await;
    let before = rig.ok(7, "extensions.warnings", Value::Null).await;
    assert_eq!(before, json!([]));

    rig.ok(8, "extensions.list", json!({})).await;
    let warnings = rig.ok(9, "extensions.warnings", Value::Null).await;
    let warnings = warnings.as_array().unwrap();
    assert!(
        warnings.iter().any(|w| w
            .as_str()
            .unwrap()
            .contains("Claude Code could not be asked")),
        "{warnings:?}"
    );
}

#[tokio::test]
async fn the_owners_path_for_an_agent_wins_and_a_wrong_one_is_refused() {
    let mut rig = rig().await;
    restart_with(&mut rig, |cfg| cfg.claude_executable = None).await;
    let mine = rig.root.join("home/apps/my claude");
    write_program(
        &mine,
        &format!("#!/bin/sh\nexec '{}' \"$@\"\n", cli_script()),
    );
    // One that would be found automatically.
    write_program(
        &rig.root.join("home/.local/bin/claude"),
        "#!/bin/sh\nexit 9\n",
    );

    let mut settings = rig.ok(3, "settings.get", Value::Null).await;
    assert_eq!(settings["claude_path"], "");
    std::fs::write(rig.root.join("home/notes.txt"), "x").unwrap();
    for wrong in ["claude", "~/nothing/here", "~/apps", "~/notes.txt"] {
        settings["claude_path"] = json!(wrong);
        let code = rig
            .err(4, "settings.save", json!({"settings": settings}))
            .await;
        assert_eq!(code, error_code::INVALID_PARAMS, "{wrong}");
    }
    settings["claude_path"] = json!("~/apps/my claude");
    rig.ok(5, "settings.save", json!({"settings": settings}))
        .await;
    let list = rig.ok(6, "agents.programs", Value::Null).await;
    assert_eq!(list[0]["source"], "setting");
    assert_eq!(list[0]["path"], json!(mine));
    let s = rig.scratch(json!({})).await;
    rig.agent_ready(&s).await;

    // Gone later: say so, start no other copy, and still allow other settings to be saved.
    std::fs::remove_file(&mine).unwrap();
    let s = rig.scratch(json!({})).await;
    let failed = rig.wait_state(s["id"].as_str().unwrap(), "failed").await;
    let reason = failed["failure_reason"].as_str().unwrap();
    assert!(reason.contains("in Settings"), "{reason}");
    settings["poll_interval_seconds"] = json!(300);
    rig.ok(7, "settings.save", json!({"settings": settings}))
        .await;
}

// ---- sessions.remove ----

impl Rig {
    async fn remove(&mut self, ids: &[&str]) -> Value {
        self.ok(700, "sessions.remove", json!({"ids": ids})).await
    }

    async fn listed(&mut self, id: &str) -> bool {
        self.ok(701, "sessions.list", Value::Null)
            .await
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["id"] == id)
    }

    /// The same database Core uses, to set up states that are hard to reach by calls.
    fn store(&self) -> Store {
        Store::open(self.cfg.data_dir.join("switchyard.db")).unwrap()
    }

    fn set_state(&self, id: &str, state: switchyard_proto::SessionState) {
        let store = self.store();
        let mut s = store.get_session(id).unwrap().unwrap();
        s.state = state;
        store.upsert_session(&s).unwrap();
    }
}

fn kept_reason(result: &Value, id: &str) -> String {
    result["kept"]
        .as_array()
        .unwrap()
        .iter()
        .find(|k| k["id"] == id)
        .unwrap_or_else(|| panic!("{id} not kept: {result}"))["reason"]
        .as_str()
        .unwrap()
        .to_string()
}

#[tokio::test]
async fn removing_finished_sessions_takes_them_off_the_list_for_good() {
    let mut rig = rig().await;
    let done = rig.scratch(json!({})).await;
    let failed = rig.scratch(json!({})).await;
    let done_id = done["id"].as_str().unwrap();
    let failed_id = failed["id"].as_str().unwrap();
    rig.ok(1, "sessions.discard", json!({"id": done_id})).await;
    rig.ok(2, "sessions.discard", json!({"id": failed_id}))
        .await;
    rig.set_state(failed_id, switchyard_proto::SessionState::Failed);

    let result = rig.remove(&[done_id, failed_id]).await;
    let mut removed: Vec<&str> = result["removed"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    removed.sort();
    let mut expected = vec![done_id, failed_id];
    expected.sort();
    assert_eq!(removed, expected, "{result}");
    assert_eq!(result["kept"], json!([]));
    assert!(!rig.listed(done_id).await && !rig.listed(failed_id).await);
    assert_eq!(
        rig.err(3, "sessions.get", json!({"id": done_id})).await,
        error_code::NOT_FOUND
    );

    // not back after a restart
    restart_with(&mut rig, |_| {}).await;
    assert!(!rig.listed(done_id).await && !rig.listed(failed_id).await);
}

#[tokio::test]
async fn removing_keeps_what_is_not_finished_or_unknown_and_says_why() {
    let mut rig = rig().await;
    let running = rig.scratch(json!({})).await;
    let done = rig.scratch(json!({})).await;
    let running_id = running["id"].as_str().unwrap();
    let done_id = done["id"].as_str().unwrap();
    rig.ok(1, "sessions.discard", json!({"id": done_id})).await;
    rig.agent_ready(&running).await;

    let result = rig.remove(&[running_id, "no-such-agent", done_id]).await;
    assert_eq!(result["removed"], json!([done_id]), "{result}");
    assert_eq!(result["kept"].as_array().unwrap().len(), 2, "{result}");
    assert!(kept_reason(&result, running_id).contains("not finished"));
    assert!(kept_reason(&result, "no-such-agent").contains("no such agent"));
    assert!(rig.listed(running_id).await);
    assert!(rig.agent_runs(&running));
    assert_eq!(
        rig.err(2, "sessions.remove", json!({"ids": [""]})).await,
        error_code::INVALID_PARAMS
    );
}

#[tokio::test]
async fn a_failed_session_whose_agent_is_still_alive_is_kept_and_not_stopped() {
    let mut rig = rig().await;
    let s = rig.scratch(json!({})).await;
    let id = s["id"].as_str().unwrap();
    rig.agent_ready(&s).await;
    rig.set_state(id, switchyard_proto::SessionState::Failed);

    let result = rig.remove(&[id]).await;
    assert_eq!(result["removed"], json!([]), "{result}");
    assert!(
        kept_reason(&result, id).contains("still running"),
        "{result}"
    );
    assert!(rig.listed(id).await);
    assert!(rig.agent_runs(&s), "not stopped");
}

#[tokio::test]
async fn removing_waits_for_a_session_that_is_busy_for_a_moment() {
    let mut rig = rig().await;
    let s = rig.scratch(json!({})).await;
    let id = s["id"].as_str().unwrap().to_string();
    rig.ok(1, "sessions.discard", json!({"id": id})).await;
    // The first request holds the session, the second one meets it.
    let mut other = Client::connect(&rig.cfg.socket_path).await;
    let params = json!({"ids": [id]});
    let (first, second) = tokio::join!(
        rig.client.call(2, "sessions.remove", params.clone()),
        other.call(3, "sessions.remove", params)
    );

    let removed = [&first, &second]
        .iter()
        .filter(|r| r["result"]["removed"] == json!([id]))
        .count();
    assert_eq!(removed, 1, "{first} {second}");
    let text = format!("{first}{second}");
    assert!(!text.contains("busy"), "{text}");
    assert!(text.contains("may already be removed"), "{text}");
}

#[tokio::test]
async fn removing_never_touches_the_worktree_the_branch_or_the_repository() {
    let mut rig = rig().await;
    let repo = repo_with(&rig.root, &[("notes.txt", "x")]);
    let s = rig
        .create(
            json!({"kind": "worktree", "repo_path": repo, "branch": "feat/keep-me"}),
            json!({}),
        )
        .await;
    let id = s["id"].as_str().unwrap().to_string();
    rig.wait_state(&id, "running").await;
    let worktree = PathBuf::from(s["path"].as_str().unwrap());
    std::fs::write(worktree.join("mine.txt"), "work").unwrap();
    rig.ok(
        1,
        "sessions.finish",
        json!({"id": id, "steps": {"open_draft_pr": false, "comment_back": false,
            "remove_worktree": false, "export_to_obsidian": false}}),
    )
    .await;
    assert_eq!(rig.session(&id).await["state"], "done");

    let result = rig.remove(&[&id]).await;
    assert_eq!(result["removed"], json!([id]), "{result}");
    assert_eq!(
        std::fs::read_to_string(worktree.join("mine.txt")).unwrap(),
        "work"
    );
    let branches = std::process::Command::new("git")
        .args([
            "-C",
            &repo.display().to_string(),
            "branch",
            "--list",
            "feat/keep-me",
        ])
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&branches.stdout).contains("feat/keep-me"));

    // a scratch folder that is still there stays too
    let scratch = rig.scratch(json!({})).await;
    let scratch_id = scratch["id"].as_str().unwrap();
    let folder = PathBuf::from(scratch["path"].as_str().unwrap());
    rig.set_state(scratch_id, switchyard_proto::SessionState::Done);
    // its agent is still alive: stop it the way finish does, without deleting anything
    rig.lose_agent(&scratch).await;
    let result = rig.remove(&[scratch_id]).await;
    assert_eq!(result["removed"], json!([scratch_id]), "{result}");
    assert!(folder.is_dir());
}

#[tokio::test]
async fn removing_deletes_cores_private_files_of_the_session() {
    let mut rig = rig().await;
    let s = rig.scratch(json!({})).await;
    let id = s["id"].as_str().unwrap().to_string();
    rig.agent_ready(&s).await;
    let private = rig.cfg.data_dir.join("sessions").join(&id);
    assert!(private.join(".switchyard/claude-settings.json").exists());
    rig.ok(1, "sessions.discard", json!({"id": id})).await;

    let result = rig.remove(&[&id]).await;
    assert_eq!(result["removed"], json!([id]), "{result}");
    assert!(!private.exists(), "its settings");
    assert!(!rig
        .cfg
        .data_dir
        .join("requests")
        .join(format!("{id}.json"))
        .exists());
}

#[tokio::test]
async fn usage_history_is_the_same_after_removing() {
    let mut rig = rig().await;
    let s = rig.scratch(json!({})).await;
    let id = s["id"].as_str().unwrap().to_string();
    let now = chrono::Utc::now();
    write_transcript(
        &rig,
        &id,
        &[
            claude_line("claude-opus-5-5", now, "m1", 100),
            claude_line("claude-sonnet-5-5", now, "m2", 40),
        ],
    );
    let engine = rig.core.as_ref().unwrap().engine.clone();
    engine.set_usage_zone(Arc::new(OffsetZone::fixed(0)));
    engine.ingest_usage();
    rig.ok(1, "sessions.discard", json!({"id": id})).await;
    // more output that the usual pass has not read yet: removing must not lose it
    write_transcript(
        &rig,
        &id,
        &[
            claude_line("claude-opus-5-5", now, "m1", 100),
            claude_line("claude-sonnet-5-5", now, "m2", 40),
            claude_line("claude-opus-5-5", now, "m3", 7),
        ],
    );
    engine.ingest_usage();
    let figures = |h: &Value| {
        let mine = &h["sessions"][0];
        json!({"entries": h["entries"], "worked": mine["worked_seconds"],
            "waited": mine["waited_seconds"],
            "pull_request": mine["pull_request"], "name": mine["name"], "ended_at": mine["ended_at"]})
    };
    let before = rig.ok(2, "usage.history", json!({"days": 7})).await;
    let summary_before = rig.ok(3, "usage.summary", Value::Null).await;
    assert_eq!(before["entries"].as_array().unwrap().len(), 2);
    assert_eq!(before["entries"][0]["usage"]["input_tokens"], 107);

    rig.remove(&[&id]).await;
    let after = rig.ok(4, "usage.history", json!({"days": 7})).await;
    assert_eq!(figures(&after), figures(&before));
    assert_eq!(after["sessions"][0]["id"], id.as_str());
    assert_eq!(
        rig.ok(5, "usage.summary", Value::Null).await["total"],
        summary_before["total"]
    );
    // and a later pass does not bring the session or its usage back, or count twice
    engine.ingest_usage();
    let again = rig.ok(6, "usage.history", json!({"days": 7})).await;
    assert_eq!(figures(&again), figures(&before));
    assert!(!rig.listed(&id).await);
}

#[tokio::test]
async fn an_inbox_item_of_a_removed_session_can_be_sent_again() {
    let mut rig = rig().await;
    let item = switchyard_proto::SourceItem {
        id: "item-1".into(),
        source: switchyard_proto::SourceKind::Github,
        external_id: "org/repo#1".into(),
        url: "https://example.test/1".into(),
        title: "Fix it".into(),
        body: String::new(),
        status: "open".into(),
        seen: true,
        dismissed: false,
        changes: vec![],
        session_id: None,
        detail: None,
        updated_at: chrono::Utc::now(),
    };
    rig.store().upsert_source_item(&item).unwrap();
    let s = rig.scratch(json!({"source_item_id": "item-1"})).await;
    let id = s["id"].as_str().unwrap().to_string();
    let linked = rig.ok(1, "inbox.list", json!({})).await;
    assert_eq!(linked[0]["session_id"], id.as_str());
    rig.ok(2, "sessions.discard", json!({"id": id})).await;

    rig.remove(&[&id]).await;
    let freed = rig.ok(3, "inbox.list", json!({})).await;
    assert_eq!(freed[0]["session_id"], Value::Null, "{freed}");
    let again = rig.scratch(json!({"source_item_id": "item-1"})).await;
    assert_ne!(again["id"], s["id"]);
}

#[tokio::test]
async fn subscribers_hear_a_session_removed_event() {
    let mut rig = rig().await;
    let s = rig.scratch(json!({})).await;
    let id = s["id"].as_str().unwrap().to_string();
    rig.ok(1, "sessions.discard", json!({"id": id})).await;
    let mut watcher = Client::connect(&rig.cfg.socket_path).await;
    watcher.call(1, "events.subscribe", Value::Null).await;
    rig.remove(&[&id]).await;
    loop {
        let line = watcher.recv().await.expect("connection closed");
        if line["params"]["type"] == "session_removed" {
            assert_eq!(line["params"]["data"]["id"], id.as_str());
            break;
        }
    }
}

// ---------- the repository of a session's workspace ----------

#[tokio::test]
async fn a_repository_is_suggested_by_link_or_by_a_headless_agent_and_never_with_the_setting_off() {
    let mut rig = rig().await;
    let work = rig.root.join("home/IdeaProjects");
    let web = work.join("web");
    std::fs::create_dir_all(&web).unwrap();
    for args in [
        vec!["init", "-q"],
        vec!["remote", "add", "origin", "git@github.com:acme/web.git"],
    ] {
        let out = std::process::Command::new("git")
            .current_dir(&web)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .args(&args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
    }
    std::fs::create_dir_all(work.join("notes/.git")).unwrap();
    let marker = rig.root.join("ran");
    let claude = rig.root.join("tools/claude");
    write_program(
        &claude,
        &format!(
            "#!/bin/sh\ncat >/dev/null\necho run >> '{}'\ncat <<'JSON'\n{}\nJSON\n",
            marker.display(),
            json!({"type": "result", "is_error": false, "structured_output":
                {"primary": "r2", "also": ["r1"], "confidence": "medium", "reason": "the form lives in web"}})
        ),
    );
    let program = claude.display().to_string();
    restart_with(&mut rig, |cfg| cfg.claude_executable = Some(program)).await;

    // A link decides without a program.
    let by_link = rig
        .ok(
            1,
            "workspace.suggest",
            json!({"text": "see https://github.com/acme/web/pull/7"}),
        )
        .await;
    assert_eq!(by_link["method"], "link", "{by_link}");
    assert_eq!(by_link["primary"]["path"], json!(web.display().to_string()));
    assert!(!marker.exists());

    // Otherwise the headless agent chooses; its ids become paths.
    let asked = rig
        .ok(
            2,
            "workspace.suggest",
            json!({"text": "the form is broken"}),
        )
        .await;
    assert_eq!(asked["method"], "agent", "{asked}");
    assert_eq!(asked["confidence"], "medium");
    assert_eq!(asked["also"].as_array().unwrap().len(), 1);
    assert_eq!(std::fs::read_to_string(&marker).unwrap().lines().count(), 1);
    rig.ok(
        3,
        "workspace.suggest",
        json!({"text": "the form is broken"}),
    )
    .await;
    assert_eq!(
        std::fs::read_to_string(&marker).unwrap().lines().count(),
        1,
        "from memory"
    );

    // Off: links still work, nothing else runs.
    let mut settings = rig.ok(4, "settings.get", Value::Null).await;
    assert_eq!(settings["suggest_workspace"], true);
    settings["suggest_workspace"] = json!(false);
    rig.ok(5, "settings.save", json!({"settings": settings}))
        .await;
    let off = rig
        .ok(
            6,
            "workspace.suggest",
            json!({"text": "another broken thing"}),
        )
        .await;
    assert_eq!(
        (off["method"].as_str(), off["primary"].is_null()),
        (Some("none"), true)
    );
    assert_eq!(off["problem"], Value::Null);
    assert_eq!(std::fs::read_to_string(&marker).unwrap().lines().count(), 1);
    let linked = rig
        .ok(
            7,
            "workspace.suggest",
            json!({"text": "https://github.com/acme/web/issues/2"}),
        )
        .await;
    assert_eq!(linked["method"], "link");

    assert_eq!(
        rig.err(8, "workspace.suggest", json!({})).await,
        error_code::INVALID_PARAMS
    );
    assert_eq!(
        rig.err(9, "workspace.suggest", json!({"source_item_id": "nope"}))
            .await,
        error_code::NOT_FOUND
    );
}

#[tokio::test]
async fn a_setting_the_client_does_not_send_keeps_its_stored_value() {
    let mut rig = rig().await;
    let mut settings = rig.ok(3, "settings.get", Value::Null).await;
    settings["remote_control"] = json!(false);
    rig.ok(4, "settings.save", json!({"settings": settings}))
        .await;
    // an app of an older version sends back the fields it knows, and not this one
    let mut old = rig.ok(5, "settings.get", Value::Null).await;
    old.as_object_mut().unwrap().remove("remote_control");
    old["poll_interval_seconds"] = json!(60);
    rig.ok(6, "settings.save", json!({"settings": old})).await;
    let now = rig.ok(7, "settings.get", Value::Null).await;
    assert_eq!(now["poll_interval_seconds"], 60);
    assert_eq!(now["remote_control"], false, "{now}");
    let s = rig.scratch(json!({})).await;
    assert_ne!(s["remote_control"], true, "{s}");
}

// ---------- the inbox ----------

fn inbox_item(
    id: &str,
    source: switchyard_proto::SourceKind,
    status: &str,
    age_days: i64,
) -> switchyard_proto::SourceItem {
    switchyard_proto::SourceItem {
        id: id.into(),
        source,
        external_id: id.into(),
        url: String::new(),
        title: id.into(),
        body: String::new(),
        status: status.into(),
        seen: false,
        dismissed: false,
        changes: vec![],
        session_id: None,
        detail: None,
        updated_at: chrono::Utc::now() - chrono::Duration::days(age_days),
    }
}

/// The unseen count of the next `inbox_changed` event.
async fn next_unseen(watcher: &mut Client) -> u64 {
    loop {
        let line = tokio::time::timeout(common::PATIENCE, watcher.recv())
            .await
            .expect("no inbox_changed event")
            .expect("connection closed");
        if line["params"]["type"] == "inbox_changed" {
            return line["params"]["data"]["unseen"].as_u64().unwrap();
        }
    }
}

impl Rig {
    async fn shown(&mut self) -> Vec<String> {
        let list = self.ok(800, "inbox.list", json!({})).await;
        let items = list.as_array().unwrap();
        let mut ids: Vec<String> = items
            .iter()
            .map(|i| i["id"].as_str().unwrap().to_string())
            .collect();
        ids.sort();
        ids
    }

    async fn watcher(&self) -> Client {
        let mut watcher = Client::connect(&self.cfg.socket_path).await;
        watcher.call(1, "events.subscribe", Value::Null).await;
        watcher
    }
}

/// An app from before this version still sends the Slack types that are gone.
#[tokio::test]
async fn settings_that_are_gone_are_accepted_and_ignored() {
    let mut rig = rig().await;
    let change = json!({"settings": {"slack_mentions": false, "slack_mention_days": 900,
                                     "poll_interval_seconds": 60}});
    let saved = rig.ok(1, "settings.save", change).await;
    assert_eq!(saved["poll_interval_seconds"], 60, "{saved}");
    assert!(saved.get("slack_mentions").is_none(), "{saved}");
}

#[tokio::test]
async fn dismiss_many_dismisses_the_named_items_with_one_event() {
    use switchyard_proto::SourceKind::Github;
    let mut rig = rig().await;
    for id in ["a", "b", "c", "d"] {
        rig.store()
            .upsert_source_item(&inbox_item(id, Github, "open", 1))
            .unwrap();
    }
    let mut watcher = rig.watcher().await;
    let done = rig
        .ok(
            1,
            "inbox.dismiss_many",
            json!({"ids": ["a", "b", "nope", "a"]}),
        )
        .await;
    assert_eq!(done, json!({"dismissed": 2}));
    assert_eq!(next_unseen(&mut watcher).await, 2);
    rig.ok(2, "inbox.mark_seen", json!({"id": "c"})).await;
    assert_eq!(
        next_unseen(&mut watcher).await,
        1,
        "a second event was sent"
    );
    assert_eq!(rig.shown().await, ["c", "d"]);
    let again = rig
        .ok(3, "inbox.dismiss_many", json!({"ids": ["a", "d"]}))
        .await;
    assert_eq!(again, json!({"dismissed": 1}));
    let none = rig.ok(4, "inbox.dismiss_many", json!({"ids": []})).await;
    assert_eq!(none, json!({"dismissed": 0}));
}

#[tokio::test]
async fn many_agents_start_at_once_in_one_repository_and_each_fails_for_itself() {
    let mut rig = rig().await;
    let repo = make_repo(&rig.root);
    git(&repo, &["branch", "taken"]);
    // One repository, written in several ways.
    let link = rig.root.join("link");
    std::os::unix::fs::symlink(&repo, &link).unwrap();
    let shown = repo.display().to_string();
    let spellings = [
        shown.clone(),
        format!("{shown}/"),
        format!("{shown}/."),
        link.display().to_string(),
    ];
    let mut ids = Vec::new();
    for n in 0..10 {
        // Nine want a branch of their own naming by Core, one wants a branch that is there.
        let mut workspace = json!({"kind": "worktree", "repo_path": spellings[n as usize % 4]});
        if n == 4 {
            workspace["branch"] = "taken".into();
        }
        let session = rig
            .ok(
                n,
                "sessions.create",
                json!({"workspace": workspace, "name": format!("agent {n}")}),
            )
            .await;
        ids.push(session["id"].as_str().unwrap().to_string());
    }
    let mut branches = std::collections::HashSet::new();
    for (n, id) in ids.iter().enumerate() {
        if n == 4 {
            let failed = rig.wait_state(id, "failed").await;
            let reason = failed["failure_reason"].as_str().unwrap();
            assert!(reason.contains("taken"), "{reason}");
            continue;
        }
        let running = rig.wait_state(id, "running").await;
        branches.insert(running["branch"].as_str().unwrap().to_string());
    }
    assert_eq!(branches.len(), 9, "{branches:?}");
}

#[tokio::test]
async fn an_agent_here_may_name_any_host_and_defaults_to_its_own() {
    let mut there = None;
    let mut rig = common::direct::rig_with(|c| {
        let root = c.home.parent().unwrap().to_path_buf();
        c.ssh_binary = common::direct::RemoteHost::ssh(&root);
        there = Some(common::direct::RemoteHost::start(&root, "/usr/bin/false"));
    })
    .await;
    rig.add_host("box").await;
    let pong = rig.ok("system.ping", Value::Null).await;
    let capabilities = pong["capabilities"].as_array().unwrap();
    assert!(capabilities.contains(&json!("yumdrake")), "{pong}");
    let here = common::direct::id_of(&rig.scratch(json!({})).await);
    let ask = |opener: &str, host: Option<&str>| {
        let mut params = json!({"opener": opener, "workspace": {"kind": "scratch"}});
        if let Some(host) = host {
            params["host"] = json!(host);
        }
        params
    };

    let own = rig.ok("agents.open", ask(&here, None)).await;
    assert_eq!(own["host"], "local");
    let away = rig.ok("agents.open", ask(&here, Some("box"))).await;
    assert_eq!(away["host"], "box");
    let away = common::direct::id_of(&away);
    let beside = rig.ok("agents.open", ask(&away, None)).await;
    assert_eq!(beside["host"], "box");
    let back = rig.ok("agents.open", ask(&away, Some("local"))).await;
    assert_eq!(back["host"], "local");

    let all = rig.ok("agents.list", json!({"opener": here})).await;
    assert_eq!(all.as_array().unwrap().len(), 5, "{all}");
    let (code, _) = rig.err("agents.open", ask("no-such", None)).await;
    assert_eq!(code, error_code::NOT_FOUND);
    let (code, _) = rig.err("agents.list", json!({"opener": "no-such"})).await;
    assert_eq!(code, error_code::NOT_FOUND);
}

#[tokio::test]
async fn the_owner_is_told_who_opened_an_agent() {
    let mut rig = common::direct::rig().await;
    let mut listener = Client::connect(&rig.cfg.socket_path).await;
    listener.call(1, "events.subscribe", Value::Null).await;
    let opener = common::direct::id_of(&rig.scratch(json!({"name": "first"})).await);
    let asked = json!({"opener": opener, "name": "second", "workspace": {"kind": "scratch"}});
    let second = rig.ok("agents.open", asked).await;
    let by_first = json!({"agent": "first", "host": "local"});
    assert_eq!(second["opened_by"], by_first, "{second}");
    let said = common::direct::notices(&mut listener, "agent_opened", 1).await;
    assert_eq!(said, ["first opened the Claude Code agent second"]);

    let asked = json!({"opener": opener, "name": "third", "agent": "codex",
        "workspace": {"kind": "scratch"}});
    let opened = rig.ok("agents.open", asked).await;
    assert_eq!(opened["agent"], "codex", "{opened}");
    assert_eq!(opened["opened_by"], by_first, "{opened}");
    let said = common::direct::notices(&mut listener, "agent_opened", 1).await;
    assert_eq!(said, ["first opened the Codex agent third"]);
}

#[tokio::test]
async fn an_agent_opened_in_an_app_has_no_mark() {
    let mut rig = common::direct::rig().await;
    rig.ok("terminals.register", json!({"client_id": "the-app"}))
        .await;
    let opened = rig.scratch(json!({})).await;
    assert!(opened.get("opened_by").is_none(), "{opened}");
}

/// A `perl` of its own that connects, runs `between` and then sends `sessions.create` for a
/// scratch agent. It is another program than the test, which may be taken for an app.
fn another_program(socket: &Path, between: &str) -> std::process::Child {
    let request = json!({"jsonrpc": "2.0", "id": 1, "method": "sessions.create",
        "params": {"name": "t", "workspace": {"kind": "scratch"}}});
    let script = format!(
        r#"$s=IO::Socket::UNIX->new(Peer=>$ARGV[0]) or die; {between}
           print $s "$ARGV[1]\n"; alarm 20; print scalar <$s>"#
    );
    std::process::Command::new("perl")
        .args(["-MIO::Socket::UNIX", "-e", &script])
        .arg(socket)
        .arg(request.to_string())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap()
}

/// What Core answered to the program, also to a process that it left behind.
async fn answer_of(mut program: std::process::Child) -> Value {
    let said = tokio::task::spawn_blocking(move || {
        // First, so that a process that ended is not still there to be seen.
        program.wait().unwrap();
        std::io::read_to_string(program.stdout.take().unwrap()).unwrap()
    });
    serde_json::from_str(&said.await.unwrap()).unwrap()
}

#[tokio::test]
async fn an_agent_opened_by_another_program_is_marked_and_not_told() {
    let rig = common::direct::rig().await;
    let mut listener = Client::connect(&rig.cfg.socket_path).await;
    listener.call(1, "events.subscribe", Value::Null).await;
    let answer = answer_of(another_program(&rig.cfg.socket_path, "")).await;
    let by_another = json!({"host": "local"});
    assert_eq!(answer["result"]["opened_by"], by_another, "{answer}");
    let said = common::direct::notices(&mut listener, "agent_opened", 0).await;
    assert!(said.is_empty(), "{said:?}");
}

/// An app of an older version does not register, but every app subscribes, and may ask on
/// another connection.
#[tokio::test]
async fn a_process_that_subscribed_to_events_is_an_app() {
    let mut rig = common::direct::rig().await;
    let mut listener = Client::connect(&rig.cfg.socket_path).await;
    listener.call(1, "events.subscribe", Value::Null).await;
    let opened = rig.scratch(json!({})).await;
    assert!(opened.get("opened_by").is_none(), "{opened}");
}

#[tokio::test]
async fn nothing_is_opened_for_a_program_that_has_ended() {
    let mut rig = common::direct::rig().await;
    // The one that connected ends; what it left behind asks on its connection.
    let program = another_program(&rig.cfg.socket_path, "exit 0 if fork; sleep 1;");
    let answer = answer_of(program).await;
    assert_eq!(answer["error"]["code"], error_code::CONFLICT, "{answer}");
    assert_eq!(
        answer["error"]["message"],
        "The program that asked for this agent has ended."
    );
    let all = rig.ok("sessions.list", Value::Null).await;
    assert_eq!(all, json!([]));
}

#[tokio::test]
async fn the_mark_outlives_a_retry() {
    let mut rig = common::direct::rig().await;
    let id = common::direct::id_of(&rig.scratch(json!({})).await);
    let store = rig.store();
    let mut session = store.get_session(&id).unwrap().unwrap();
    session.state = switchyard_proto::SessionState::Failed;
    store.upsert_session(&session).unwrap();
    rig.ok("sessions.retry", json!({"id": id})).await;
    let session = rig.session(&id).await;
    assert_ne!(session["state"], "failed", "{session}");
    assert_eq!(session["opened_by"], json!({"host": "local"}), "{session}");
}

#[tokio::test]
async fn the_mark_outlives_a_restart_of_core() {
    let mut rig = common::direct::rig().await;
    let id = common::direct::id_of(&rig.scratch(json!({})).await);
    rig.stop_core().await;
    rig.start_core().await;
    let session = rig.session(&id).await;
    assert_eq!(session["opened_by"], json!({"host": "local"}), "{session}");
}

const NO_OPENCODE: &str = "An agent cannot open an OpenCode agent. Name another one with \
     --agent, or ask the owner to open it in Switchyard.";

#[tokio::test]
async fn an_agent_cannot_open_an_opencode_agent_however_it_would_be_chosen() {
    let mut rig = common::direct::rig().await;
    let mut listener = Client::connect(&rig.cfg.socket_path).await;
    listener.call(1, "events.subscribe", Value::Null).await;
    let opener = common::direct::id_of(&rig.scratch(json!({})).await);
    let repo = make_repo(&rig.root);
    let worktrees = rig.root.join("wt");
    let worktree = json!({"kind": "worktree", "repo_path": repo});

    let refused = |asked: Value| (asked, error_code::CONFLICT, NO_OPENCODE.to_string());
    let mut asks = vec![refused(
        json!({"agent": "opencode", "workspace": worktree.clone()}),
    )];
    // The repository's default, then the owner's.
    let config = json!({"path": repo, "default_base_branch": "main",
        "default_agent": "opencode", "worktree_root": worktrees});
    rig.ok("repos.save", json!({ "repo": config })).await;
    asks.push(refused(json!({"workspace": worktree.clone()})));
    let mut settings = rig.ok("settings.get", Value::Null).await;
    settings["default_agent"] = json!("opencode");
    rig.ok("settings.save", json!({ "settings": settings }))
        .await;
    asks.push(refused(json!({"workspace": {"kind": "scratch"}})));

    // The last opener is an OpenCode agent itself.
    for opened_by_opencode in [false, true] {
        if opened_by_opencode {
            let store = rig.store();
            let mut session = store.get_session(&opener).unwrap().unwrap();
            session.agent = switchyard_proto::AgentKind::Opencode;
            store.upsert_session(&session).unwrap();
        }
        for (asked, code, message) in &asks {
            let mut asked = asked.clone();
            asked["opener"] = json!(opener);
            let said = rig.err("agents.open", asked.clone()).await;
            assert_eq!(said, (*code, message.clone()), "{asked}");
        }
    }
    let all = rig.ok("sessions.list", Value::Null).await;
    assert_eq!(all.as_array().unwrap().len(), 1, "{all}");
    assert!(!worktrees.exists(), "a worktree was made");
    let said = common::direct::notices(&mut listener, "agent_opened", 0).await;
    assert!(said.is_empty(), "{said:?}");

    // The owner's own call is not held to it.
    let owners = rig.scratch(json!({"agent": "opencode"})).await;
    assert_eq!(owners["agent"], "opencode", "{owners}");
}

#[tokio::test]
async fn agents_kinds_answers_three() {
    let mut rig = rig().await;
    let answer = rig.ok(1, "agents.kinds", json!({})).await;
    let wires: Vec<&str> = answer["kinds"]
        .as_array()
        .unwrap()
        .iter()
        .map(|k| k["wire"].as_str().unwrap())
        .collect();
    assert_eq!(wires, ["claude", "codex", "opencode"]);
    let ping = rig.ok(2, "system.ping", Value::Null).await;
    assert!(ping["capabilities"]
        .as_array()
        .unwrap()
        .contains(&json!("agent_opencode")));
}

#[tokio::test]
async fn an_emptied_opencode_path_is_cleared() {
    let mut rig = rig().await;
    let mut settings = rig.ok(1, "settings.get", Value::Null).await;
    settings["opencode_path"] = json!(cli_script());
    rig.ok(2, "settings.save", json!({"settings": settings}))
        .await;
    let saved = rig.ok(3, "settings.get", Value::Null).await;
    assert_eq!(saved["opencode_path"], cli_script());
    settings["opencode_path"] = json!("");
    rig.ok(4, "settings.save", json!({"settings": settings}))
        .await;
    let cleared = rig.ok(5, "settings.get", Value::Null).await;
    assert!(cleared.get("opencode_path").is_none(), "{cleared}");
}
