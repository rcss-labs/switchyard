//! More than one folder per session (docs/workspaces.md, Part 2) against the engine, real git and
//! a private tmux server, with a fake agent. Nothing here touches the real home or accounts.

mod common;
use common::{private_tempdir, Client};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use switchyard_core::app::{self, CoreHandle};
use switchyard_core::config::CoreConfig;
use switchyard_core::engine::updates::UpdateConfig;
use switchyard_intake::{FakeHttp, HttpResponse};
use switchyard_proto::error_code;
use switchyard_secrets::{
    Broker, CommandOutput, CommandRunner, CommandSpec, KeychainBackend, KeychainError, Platform,
    Secret,
};
use switchyard_store::Store;
use switchyard_workspace::tmux::{Key, Tmux};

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

#[derive(Default)]
struct MemoryKeychain(Mutex<HashMap<(String, String), Secret>>);

impl KeychainBackend for MemoryKeychain {
    fn get(&self, service: &str, account: &str) -> Result<Option<Secret>, KeychainError> {
        let key = (service.to_string(), account.to_string());
        Ok(self.0.lock().unwrap().get(&key).cloned())
    }
    fn set(&self, service: &str, account: &str, value: &Secret) -> Result<(), KeychainError> {
        let key = (service.to_string(), account.to_string());
        self.0.lock().unwrap().insert(key, value.clone());
        Ok(())
    }
}

struct Rig {
    _dir: tempfile::TempDir,
    root: PathBuf,
    cfg: CoreConfig,
    core: Option<CoreHandle>,
    client: Client,
    tmux: Tmux,
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = self.tmux.kill_server();
    }
}

fn tmux_binary() -> PathBuf {
    switchyard_runner::tools::locate("tmux").expect("tmux is required for these tests")
}

fn config(root: &Path, server: &str) -> CoreConfig {
    let sock_dir = root.join("run");
    std::fs::create_dir_all(&sock_dir).unwrap();
    std::fs::set_permissions(
        &sock_dir,
        std::os::unix::fs::PermissionsExt::from_mode(0o700),
    )
    .unwrap();
    let agent = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/agent.sh")
        .display()
        .to_string();
    CoreConfig {
        home: root.join("home"),
        data_dir: root.join("data"),
        socket_path: sock_dir.join("core.sock"),
        tmux_server: server.into(),
        tmux_binary: Some(tmux_binary()),
        yard_binary: PathBuf::from("/usr/bin/true"),
        ssh_binary: PathBuf::from("/usr/bin/ssh"),
        claude_executable: Some(agent.clone()),
        programs: Arc::new(switchyard_runner::programs::ProgramFinder::new(
            root.join("home"),
            None,
            "/usr/bin:/bin:/usr/sbin:/sbin".into(),
        )),
        codex_executable: Some(agent),
        user: "tester".into(),
        agent_socket_dir: root.join("agents"),
        prompt_wait: Duration::from_millis(1500),
        close_idle_limit: Duration::from_secs(6),
        secret_timeout: Duration::from_millis(800),
        tmux_socket: root.join("tmux/server.sock"),
        once_retry_ttl: Duration::from_secs(2),
        monitor_interval: Duration::from_millis(150),
        usage_interval: Duration::from_secs(3600),
        machine_interval: None,
        updates: UpdateConfig {
            first_check: Duration::from_secs(3600),
            releases_url: "http://127.0.0.1:9".into(),
            ..UpdateConfig::for_this_system()
        },
    }
}

async fn start_core(cfg: &CoreConfig, store: Arc<Store>) -> CoreHandle {
    let broker = Arc::new(
        Broker::new(Arc::new(NoCommands))
            .with_platform(Platform::MacOs)
            .with_keychain(Arc::new(MemoryKeychain::default())),
    );
    let http = Arc::new(FakeHttp::new(|_| HttpResponse::json(200, &json!({}))));
    app::start(cfg.clone(), store, broker, http)
        .await
        .unwrap_or_else(|e| panic!("{e}"))
}

async fn rig() -> Rig {
    let dir = private_tempdir();
    let root = dir.path().canonicalize().unwrap();
    std::fs::create_dir_all(root.join("home")).unwrap();
    let server = format!(
        "swy-fold-{}-{}",
        std::process::id(),
        root.file_name().unwrap().to_string_lossy()
    );
    let cfg = config(&root, &server);
    std::fs::create_dir_all(&cfg.data_dir).unwrap();
    let store = Arc::new(Store::open(cfg.data_dir.join("switchyard.db")).unwrap());
    let core = start_core(&cfg, store).await;
    let client = Client::connect(&cfg.socket_path).await;
    let tmux = Tmux::new(server)
        .with_binary(tmux_binary().to_string_lossy())
        .with_socket(cfg.tmux_socket.clone());
    Rig {
        _dir: dir,
        root,
        cfg,
        core: Some(core),
        client,
        tmux,
    }
}

const POLLS: u32 = 400;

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

impl Rig {
    async fn ok(&mut self, method: &str, params: Value) -> Value {
        let r = self.client.call(1, method, params).await;
        assert!(r.get("error").is_none(), "{method} failed: {r}");
        r["result"].clone()
    }

    async fn err(&mut self, method: &str, params: Value) -> i64 {
        let r = self.client.call(1, method, params).await;
        r["error"]["code"]
            .as_i64()
            .unwrap_or_else(|| panic!("{method} should fail: {r}"))
    }

    async fn session(&mut self, id: &str) -> Value {
        self.ok("sessions.get", json!({"id": id})).await
    }

    async fn scratch(&mut self, extra: Value) -> Value {
        let mut params = json!({"workspace": {"kind": "scratch"}, "name": "t"});
        for (k, v) in extra.as_object().unwrap() {
            params[k] = v.clone();
        }
        let s = self.ok("sessions.create", params).await;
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

    async fn screen_has(&self, s: &Value, needle: &str) -> bool {
        let name = s["tmux_target"].as_str().unwrap();
        for _ in 0..POLLS {
            if self
                .tmux
                .capture_pane(name, 0)
                .map(|t| t.contains(needle))
                .unwrap_or(false)
            {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        false
    }

    async fn hook(&mut self, id: &str, tool: &str, input: Value) -> Value {
        self.ok(
            "hook.check",
            json!({"session_id": id, "tool_name": tool, "tool_input": input}),
        )
        .await
    }

    async fn bash(&mut self, id: &str, command: &str) -> Value {
        self.hook(id, "Bash", json!({ "command": command })).await
    }

    /// The pending approval a command asked for.
    async fn pending(&mut self, id: &str, verdict: &Value) -> Value {
        assert_eq!(verdict["mode"], "ask", "{verdict}");
        let list = self.ok("approvals.list", json!({"session_id": id})).await;
        list.as_array()
            .unwrap()
            .iter()
            .find(|a| a["id"] == verdict["approval_id"])
            .cloned()
            .unwrap()
    }

    /// Like a person: the agent shows its permission dialog for `command`.
    async fn show_prompt(&self, s: &Value, command: &str) {
        let name = s["tmux_target"].as_str().unwrap();
        assert!(self.screen_has(s, "agent ready").await);
        self.tmux
            .send_text(name, &format!("prompt {command}"))
            .unwrap();
        tokio::time::sleep(Duration::from_millis(600)).await;
        self.tmux.send_key(name, Key::Enter).unwrap();
        assert!(self.screen_has(s, "Do you want to proceed?").await);
    }

    fn settings(&self, s: &Value) -> Value {
        let path = self
            .cfg
            .data_dir
            .join("sessions")
            .join(s["id"].as_str().unwrap())
            .join(".switchyard/claude-settings.json");
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    fn sandbox_list(&self, s: &Value, key: &str) -> Vec<String> {
        self.settings(s)["sandbox"]["filesystem"][key]
            .as_array()
            .map(|a| a.iter().map(|d| d.as_str().unwrap().to_string()).collect())
            .unwrap_or_default()
    }

    async fn wait_settings(&self, s: &Value, key: &str, entry: &str, present: bool) {
        for _ in 0..POLLS {
            if self.sandbox_list(s, key).iter().any(|e| e == entry) == present {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!(
            "{key} never {} {entry}: {:?}",
            if present { "got" } else { "lost" },
            self.sandbox_list(s, key)
        );
    }
}

fn agent_file(s: &Value, name: &str) -> String {
    std::fs::read_to_string(
        Path::new(s["path"].as_str().unwrap())
            .join(".switchyard")
            .join(name),
    )
    .unwrap_or_default()
}

async fn agent_file_has(s: &Value, name: &str, needle: &str) -> bool {
    for _ in 0..POLLS {
        if agent_file(s, name).contains(needle) {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    false
}

fn codex_profile_text(s: &Value) -> String {
    let mut env = agent_file(s, "env.log");
    for _ in 0..POLLS {
        if env.contains("CODEX_HOME=") {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
        env = agent_file(s, "env.log");
    }
    let home = env
        .lines()
        .find_map(|l| l.strip_prefix("CODEX_HOME="))
        .expect("CODEX_HOME")
        .to_string();
    std::fs::read_dir(home)
        .unwrap()
        .flatten()
        .find(|e| e.file_name().to_string_lossy().ends_with(".config.toml"))
        .map(|e| std::fs::read_to_string(e.path()).unwrap())
        .unwrap_or_default()
}

async fn wait_profile(s: &Value, needle: &str, present: bool) {
    for _ in 0..POLLS {
        if codex_profile_text(s).contains(needle) == present {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!(
        "profile never {} {needle}:\n{}",
        if present { "got" } else { "lost" },
        codex_profile_text(s)
    );
}

/// Asks to write one file in `repo` and decides it the way an owner opening the folder would.
async fn open_through_an_approval(rig: &mut Rig, s: &Value, repo: &Path) -> Value {
    let id = s["id"].as_str().unwrap();
    let verdict = rig
        .bash(id, &format!("touch {}/new.txt", repo.display()))
        .await;
    let approval = rig.pending(id, &verdict).await;
    rig.ok(
        "approvals.decide",
        json!({"id": approval["id"], "decision": "session", "answered_from": "app",
               "open_folder": true}),
    )
    .await;
    approval
}

// ---------- the approval and its decision ----------

#[tokio::test]
async fn an_outside_write_offers_its_repository_and_opening_it_allows_the_whole_folder() {
    let mut rig = rig().await;
    let repo = make_repo(&rig.root.join("other-repo"));
    std::fs::write(repo.join("wip.txt"), "uncommitted").unwrap();
    let sibling = make_repo(&rig.root.join("sibling-repo"));
    let s = rig.scratch(json!({})).await;
    let id = s["id"].as_str().unwrap().to_string();
    assert!(rig.screen_has(&s, "agent ready").await);

    // a file that does not exist yet, in a folder that does not exist yet
    let verdict = rig
        .bash(&id, &format!("touch {}/deep/er/new.txt", repo.display()))
        .await;
    let approval = rig.pending(&id, &verdict).await;
    assert_eq!(
        approval["folder"],
        json!({"path": repo.display().to_string(), "name": "other-repo", "is_repo": true, "dirty": true}),
        "{approval}"
    );
    rig.ok(
        "approvals.decide",
        json!({"id": approval["id"], "decision": "session", "answered_from": "app",
               "open_folder": true}),
    )
    .await;

    // the agent is restarted with its conversation and told to retry; its sandbox has the folder
    assert!(
        rig.screen_has(&s, "(resumed").await,
        "restarted with resume"
    );
    assert!(agent_file_has(&s, "stdin.log", "Retry the same call").await);
    assert!(agent_file_has(&s, "stdin.log", &repo.display().to_string()).await);
    let folder = repo.display().to_string();
    rig.wait_settings(&s, "allowWrite", &folder, true).await;
    for guarded in [
        ".claude",
        ".codex",
        ".mcp.json",
        ".git/hooks",
        ".git/config",
    ] {
        let entry = format!("{folder}/{guarded}");
        assert!(
            rig.sandbox_list(&s, "denyWrite").contains(&entry),
            "{entry}"
        );
    }
    assert!(
        !rig.sandbox_list(&s, "allowWrite")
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
    // what protects the workspace protects this repository
    for (command, mode) in [
        (format!("touch {folder}/.claude/settings.json"), "block"),
        (format!("echo '{{}}' > {folder}/.mcp.json"), "block"),
        (format!("echo x > {folder}/.git/hooks/pre-commit"), "ask"),
        (format!("echo x >> {folder}/.git/config"), "ask"),
    ] {
        assert_eq!(rig.bash(&id, &command).await["mode"], mode, "{command}");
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
    let s = rig.scratch(json!({})).await;
    let id = s["id"].as_str().unwrap().to_string();
    assert!(rig.screen_has(&s, "agent ready").await);
    let command = format!("touch {}/one.txt", repo.display());
    let verdict = rig.bash(&id, &command).await;
    let approval = rig.pending(&id, &verdict).await;
    assert!(approval["folder"].is_object(), "offered all the same");
    rig.show_prompt(&s, &command).await;
    rig.ok(
        "approvals.decide",
        json!({"id": approval["id"], "decision": "session", "answered_from": "app"}),
    )
    .await;
    // the dialog was answered on screen, nothing was restarted and no folder was opened
    assert!(agent_file_has(&s, "keys.log", "1").await);
    assert_eq!(rig.session(&id).await["extra_folders"], Value::Null);
    assert!(!rig
        .sandbox_list(&s, "allowWrite")
        .iter()
        .any(|e| e.contains("other-repo")));
    assert_eq!(
        rig.bash(&id, &command).await["mode"],
        "allow",
        "that exact file"
    );
    let other = rig
        .bash(&id, &format!("touch {}/two.txt", repo.display()))
        .await;
    assert_eq!(other["mode"], "ask", "another file is another question");
}

#[tokio::test]
async fn open_folder_needs_session_and_an_approval_that_has_a_folder() {
    let mut rig = rig().await;
    let repo = make_repo(&rig.root.join("other-repo"));
    let s = rig.scratch(json!({})).await;
    let id = s["id"].as_str().unwrap().to_string();
    assert!(rig.screen_has(&s, "agent ready").await);
    let with_folder = rig
        .bash(&id, &format!("touch {}/one.txt", repo.display()))
        .await;
    let with_folder = rig.pending(&id, &with_folder).await;
    let without = rig.bash(&id, "curl https://nofolder.example/x").await;
    let without = rig.pending(&id, &without).await;
    assert!(without["folder"].is_null());
    for (approval, decision) in [
        (&with_folder, "once"),
        (&with_folder, "deny"),
        (&without, "session"),
    ] {
        let code = rig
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
    let s = rig.scratch(json!({})).await;
    let id = s["id"].as_str().unwrap().to_string();
    assert!(rig.screen_has(&s, "agent ready").await);
    for command in [
        format!(
            "touch {}/a.txt && curl https://other.example/x",
            repo.display()
        ),
        format!("touch {}/a.txt {}/b.txt", repo.display(), repo.display()),
    ] {
        let v = rig.bash(&id, &command).await;
        let approval = rig.pending(&id, &v).await;
        assert!(approval["folder"].is_null(), "{command}: {approval}");
    }
}

#[tokio::test]
async fn places_that_may_never_be_opened_get_no_folder_and_are_refused_in_extra_folders() {
    let mut rig = rig().await;
    let home = rig.cfg.home.clone();
    for dir in [
        ".ssh",
        ".aws",
        ".claude",
        ".codex",
        ".config/gh",
        "projects",
    ] {
        std::fs::create_dir_all(home.join(dir)).unwrap();
    }
    let s = rig.scratch(json!({})).await;
    let id = s["id"].as_str().unwrap().to_string();
    assert!(rig.screen_has(&s, "agent ready").await);
    let alias = rig.root.join("alias-to-config");
    std::os::unix::fs::symlink(home.join(".config"), &alias).unwrap();
    let to_data = rig.root.join("alias-to-data");
    std::os::unix::fs::symlink(&rig.cfg.data_dir, &to_data).unwrap();
    let never: Vec<PathBuf> = vec![
        PathBuf::from("/"),
        PathBuf::from("/etc"),
        PathBuf::from("/tmp"),
        rig.root.clone(),
        home.clone(),
        home.join(".ssh"),
        home.join("projects/../.ssh"),
        PathBuf::from(home.to_string_lossy().to_uppercase()).join(".SSH"),
        home.join(".claude/skills"),
        home.join(".config"),
        alias.clone(),
        to_data,
        rig.cfg.data_dir.clone(),
        PathBuf::from(s["path"].as_str().unwrap()).join(".."),
        PathBuf::from("relative/folder"),
        home.join("does-not-exist"),
    ];
    for folder in &never {
        let code = rig
            .err(
                "sessions.create",
                json!({"workspace": {"kind": "scratch"}, "extra_folders": [folder]}),
            )
            .await;
        assert_eq!(code, error_code::INVALID_PARAMS, "{}", folder.display());
    }
    // and an approval for writing in such a place carries no folder (or is no question at all)
    for target in [
        home.join("loose.txt"),
        PathBuf::from("/tmp/loose.txt"),
        alias.join("loose.txt"),
        rig.cfg.data_dir.join("loose.txt"),
    ] {
        let v = rig.bash(&id, &format!("touch {}", target.display())).await;
        if v["mode"] == "ask" {
            let approval = rig.pending(&id, &v).await;
            assert!(
                approval["folder"].is_null(),
                "{}: {approval}",
                target.display()
            );
        }
    }
}

#[tokio::test]
async fn a_folder_that_is_refused_when_decided_is_not_opened() {
    let mut rig = rig().await;
    let repo = make_repo(&rig.root.join("other-repo"));
    let s = rig.scratch(json!({})).await;
    let id = s["id"].as_str().unwrap().to_string();
    assert!(rig.screen_has(&s, "agent ready").await);
    let verdict = rig
        .bash(&id, &format!("touch {}/new.txt", repo.display()))
        .await;
    let approval = rig.pending(&id, &verdict).await;
    // between the question and the answer the folder becomes a link to the owner's secrets
    let moved = rig.root.join("moved");
    std::fs::rename(&repo, &moved).unwrap();
    std::fs::create_dir_all(rig.cfg.home.join(".ssh")).unwrap();
    std::os::unix::fs::symlink(rig.cfg.home.join(".ssh"), &repo).unwrap();
    let code = rig
        .err(
            "approvals.decide",
            json!({"id": approval["id"], "decision": "session", "answered_from": "app",
                   "open_folder": true}),
        )
        .await;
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
    assert!(rig.screen_has(&s, "agent ready").await);
    let argv = agent_file(&s, "argv.log");
    assert!(argv.contains(&folder), "{argv}");
    assert!(
        argv.contains("branch before you change another repository"),
        "{argv}"
    );
    assert!(argv.contains("asks the owner once"), "{argv}");
    assert!(rig.sandbox_list(&s, "allowWrite").contains(&folder));
}

#[tokio::test]
async fn an_opened_folder_survives_a_core_restart_and_a_lost_terminal() {
    let mut rig = rig().await;
    let repo = make_repo(&rig.root.join("other-repo"));
    let s = rig.scratch(json!({})).await;
    let id = s["id"].as_str().unwrap().to_string();
    assert!(rig.screen_has(&s, "agent ready").await);
    open_through_an_approval(&mut rig, &s, &repo).await;
    let folder = repo.display().to_string();
    rig.wait_settings(&s, "allowWrite", &folder, true).await;

    rig.core.take().unwrap().stop().await;
    let store = Arc::new(Store::open(rig.cfg.data_dir.join("switchyard.db")).unwrap());
    rig.core = Some(start_core(&rig.cfg, store).await);
    rig.client = Client::connect(&rig.cfg.socket_path).await;
    assert_eq!(rig.session(&id).await["extra_folders"], json!([folder]));
    assert_eq!(
        rig.bash(&id, &format!("touch {folder}/after-restart.txt"))
            .await["mode"],
        "allow"
    );
    // the terminal is lost: the agent resumes with the folder still open
    rig.tmux.kill_server().unwrap();
    assert!(rig.screen_has(&s, "(resumed").await);
    rig.wait_settings(&s, "allowWrite", &folder, true).await;
}

#[tokio::test]
async fn a_folder_replaced_by_a_link_before_a_resume_is_not_opened_and_is_a_known_gap() {
    let mut rig = rig().await;
    let repo = make_repo(&rig.root.join("other-repo"));
    let s = rig.scratch(json!({})).await;
    let id = s["id"].as_str().unwrap().to_string();
    assert!(rig.screen_has(&s, "agent ready").await);
    open_through_an_approval(&mut rig, &s, &repo).await;
    let folder = repo.display().to_string();
    rig.wait_settings(&s, "allowWrite", &folder, true).await;
    assert!(rig.screen_has(&s, "(resumed").await);

    // the folder is replaced by a link to somewhere else, then the terminal is lost
    let elsewhere = rig.root.join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::fs::remove_dir_all(&repo).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &repo).unwrap();
    // the hook does not trust it from this moment
    let v = rig.bash(&id, &format!("touch {folder}/x.txt")).await;
    assert_eq!(v["mode"], "ask", "{v}");
    rig.tmux.kill_server().unwrap();
    rig.wait_settings(&s, "allowWrite", &folder, false).await;
    let after = rig.session(&id).await;
    let gaps = after["known_gaps"].to_string();
    assert!(
        gaps.contains(&folder) && gaps.contains("closed now"),
        "{gaps}"
    );
    assert!(
        !rig.sandbox_list(&s, "allowWrite")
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
    assert!(rig.screen_has(&s, "agent ready").await);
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
    let c = rig
        .scratch(json!({"agent": "codex", "extra_folders": [repo], "first_prompt": "go", "plan_first": true}))
        .await;
    assert!(rig.screen_has(&c, "agent ready").await);
    rig.ok(
        "hook.event",
        json!({"session_id": c["id"], "event": "UserPromptSubmit", "payload": {"session_id": "codex-conv-2"}}),
    )
    .await;
    let line = format!("\"{folder}\" = \"write\"");
    assert!(
        !codex_profile_text(&c).contains(&line),
        "{}",
        codex_profile_text(&c)
    );
    rig.ok(
        "hook.event",
        json!({"session_id": c["id"], "event": "Stop", "payload": {"last_assistant_message": "# Plan"}}),
    )
    .await;
    for _ in 0..POLLS {
        if rig.session(c["id"].as_str().unwrap()).await["state"] == "waiting_on_me" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    rig.ok("sessions.approve_plan", json!({"id": c["id"]}))
        .await;
    wait_profile(&c, &line, true).await;
}

#[tokio::test]
async fn codex_asks_in_words_and_gets_the_folder_through_its_profile() {
    let mut rig = rig().await;
    let repo = make_repo(&rig.root.join("other-repo"));
    let folder = repo.display().to_string();
    let s = rig.scratch(json!({"agent": "codex"})).await;
    let id = s["id"].as_str().unwrap().to_string();
    assert!(rig.screen_has(&s, "agent ready").await);
    // Codex tells Core its conversation id with its first hook event.
    rig.ok(
        "hook.event",
        json!({"session_id": id, "event": "UserPromptSubmit", "payload": {"session_id": "codex-conv-1"}}),
    )
    .await;
    open_through_an_approval(&mut rig, &s, &repo).await;
    let line = format!("\"{folder}\" = \"write\"");
    wait_profile(&s, &line, true).await;
    let profile = codex_profile_text(&s);
    for guarded in [".claude", ".mcp.json", ".git/hooks", ".git/config"] {
        assert!(
            profile.contains(&format!("\"{folder}/{guarded}\" = \"read\"")),
            "{guarded}"
        );
    }
    assert!(profile.contains(&format!("\"{folder}/.codex\" = \"deny\"")));
    assert!(rig.screen_has(&s, "(resumed").await);
    assert!(agent_file_has(&s, "stdin.log", "Retry the same call").await);
    assert_eq!(
        rig.bash(&id, &format!("touch {folder}/new.txt")).await["mode"],
        "allow"
    );
}

#[tokio::test]
async fn the_agents_own_socket_can_neither_decide_an_approval_nor_open_a_folder() {
    let mut rig = rig().await;
    let repo = make_repo(&rig.root.join("other-repo"));
    let s = rig.scratch(json!({})).await;
    let id = s["id"].as_str().unwrap().to_string();
    assert!(rig.screen_has(&s, "agent ready").await);
    let verdict = rig
        .bash(&id, &format!("touch {}/new.txt", repo.display()))
        .await;
    let approval = rig.pending(&id, &verdict).await;
    let socket = agent_file(&s, "env.log")
        .lines()
        .find_map(|l| l.strip_prefix("SWITCHYARD_SOCKET=").map(str::to_string))
        .unwrap();
    let mut agent = Client::connect(Path::new(&socket)).await;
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
async fn nothing_about_folders_is_offered_on_a_remote_host() {
    let mut rig = rig().await;
    let token = rig.ok("admin.unlock", Value::Null).await["admin_token"]
        .as_str()
        .unwrap()
        .to_string();
    rig.ok(
        "hosts.add",
        json!({"name": "far", "ssh_target": "tester@127.0.0.1", "admin_token": token}),
    )
    .await;
    let r = rig
        .client
        .call(
            2,
            "sessions.create",
            json!({"workspace": {"kind": "scratch"}, "host": "far", "extra_folders": ["/srv/x"]}),
        )
        .await;
    assert_eq!(r["error"]["code"], error_code::INVALID_PARAMS, "{r}");
    assert!(
        r["error"]["message"]
            .as_str()
            .unwrap()
            .contains("only available on this computer"),
        "{r}"
    );
}

#[tokio::test]
async fn a_second_open_folder_for_the_same_folder_during_the_restart_neither_fails_oddly_nor_repeats_it(
) {
    let mut rig = rig().await;
    let repo = make_repo(&rig.root.join("other-repo"));
    let s = rig.scratch(json!({})).await;
    let id = s["id"].as_str().unwrap().to_string();
    assert!(rig.screen_has(&s, "agent ready").await);
    let mut approvals = Vec::new();
    for name in ["a.txt", "b.txt"] {
        let v = rig
            .bash(&id, &format!("touch {}/{name}", repo.display()))
            .await;
        approvals.push(rig.pending(&id, &v).await);
    }
    let decide = |a: &Value| json!({"id": a["id"], "decision": "session", "answered_from": "app", "open_folder": true});
    rig.ok("approvals.decide", decide(&approvals[0])).await;
    // right away, before the restart has finished
    let r = rig
        .client
        .call(3, "approvals.decide", decide(&approvals[1]))
        .await;
    if let Some(error) = r.get("error") {
        let code = error["code"].as_i64().unwrap();
        assert!(
            code == error_code::CONFLICT,
            "only a plain conflict is acceptable: {r}"
        );
    }
    assert!(rig.screen_has(&s, "(resumed").await);
    let folder = repo.display().to_string();
    rig.wait_settings(&s, "allowWrite", &folder, true).await;
    assert_eq!(rig.session(&id).await["extra_folders"], json!([folder]));
    let count = rig
        .sandbox_list(&s, "allowWrite")
        .iter()
        .filter(|e| **e == folder)
        .count();
    assert_eq!(count, 1);
}

#[tokio::test]
async fn a_plain_folder_holding_repositories_is_neither_offered_nor_accepted() {
    let mut rig = rig().await;
    let projects = rig.root.join("projects");
    make_repo(&projects.join("a"));
    let code = rig
        .err(
            "sessions.create",
            json!({"workspace": {"kind": "scratch"}, "extra_folders": [projects]}),
        )
        .await;
    assert_eq!(code, error_code::INVALID_PARAMS);
    let s = rig.scratch(json!({})).await;
    let id = s["id"].as_str().unwrap().to_string();
    let v = rig
        .bash(
            &id,
            &format!("touch {}/brand-new/f.txt", projects.display()),
        )
        .await;
    assert_eq!(v["mode"], "ask", "{v}");
    let approval = rig.pending(&id, &v).await;
    assert!(approval["folder"].is_null(), "{approval}");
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
    for _ in 0..POLLS {
        if rig.session(&first_id).await["state"] != "preparing" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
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
    for _ in 0..POLLS {
        if rig.session(&id).await["state"] != "preparing" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let v = rig
        .bash(&id, &format!("touch {}/x.txt", other_repo.display()))
        .await;
    let approval = rig.pending(&id, &v).await;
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
    let s = rig.scratch(json!({})).await;
    let id = s["id"].as_str().unwrap().to_string();
    assert!(rig.screen_has(&s, "agent ready").await);
    open_through_an_approval(&mut rig, &s, &repo).await;
    let folder = repo.display().to_string();
    rig.wait_settings(&s, "allowWrite", &folder, true).await;
    assert!(told_to_go_on(&s, 1).await);
    rig.core.take().unwrap().stop().await;
    // as if Core had stopped right after adding the folder: the agent's sandbox lacks it
    let store = Arc::new(Store::open(rig.cfg.data_dir.join("switchyard.db")).unwrap());
    let mut session = store.get_session(&id).unwrap().unwrap();
    session.folders_in_agent.clear();
    store.upsert_session(&session).unwrap();
    rig.core = Some(start_core(&rig.cfg, store).await);
    rig.client = Client::connect(&rig.cfg.socket_path).await;
    assert!(told_to_go_on(&s, 2).await, "restarted and told at start");
    for _ in 0..POLLS {
        if rig.session(&id).await["folders_in_agent"] == json!([folder]) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("the agent was not started with the folder");
}

#[tokio::test]
async fn the_commondir_an_opened_repository_needs_on_linux_goes_with_the_last_agent_that_has_it() {
    let mut rig = rig().await;
    let repo = make_repo(&rig.root.join("other-repo"));
    let marker = repo.join(".git/commondir");
    // macOS needs none; Linux gets one at the launch and gives it back at the end
    let expected = cfg!(target_os = "linux");
    let first = rig.scratch(json!({"extra_folders": [repo]})).await;
    let second = rig.scratch(json!({"extra_folders": [repo]})).await;
    assert!(rig.screen_has(&first, "agent ready").await);
    assert_eq!(marker.exists(), expected, "while two agents have it");
    rig.ok("sessions.discard", json!({"id": first["id"]})).await;
    assert_eq!(marker.exists(), expected, "one agent still has it");
    rig.ok("sessions.discard", json!({"id": second["id"]}))
        .await;
    assert!(!marker.exists(), "the last agent is gone");
}

async fn told_to_go_on(s: &Value, times: usize) -> bool {
    for _ in 0..POLLS {
        if agent_file(s, "stdin.log")
            .matches("Retry the same call")
            .count()
            >= times
        {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    false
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
    for _ in 0..POLLS {
        if rig.session(&first_id).await["state"] != "preparing" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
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
    let approval = rig.pending(&id, &v).await;
    assert_eq!(approval["folder"]["path"], repo.display().to_string());
}

// ---------- Claude's file tools ----------

/// Runs a file tool that writes `path`, in the way Claude's hook reports it.
async fn write_tool(rig: &mut Rig, id: &str, tool: &str, path: &Path) -> Value {
    rig.hook(id, tool, json!({"file_path": path, "content": "x"}))
        .await
}

/// What the session's Claude is told about writes outside the workspace.
fn refuses_outside_writes(rig: &Rig, s: &Value) -> bool {
    rig.settings(s)["permissions"]["blockWritesOutsideWorkingDirectories"] == json!(true)
}

#[tokio::test]
async fn a_file_tool_outside_the_workspace_asks_for_the_folder_and_works_there_once_it_is_open() {
    let mut rig = rig().await;
    let repo = make_repo(&rig.root.join("other-repo"));
    let second = make_repo(&rig.root.join("second-repo"));
    let s = rig.scratch(json!({})).await;
    let id = s["id"].as_str().unwrap().to_string();
    assert!(rig.screen_has(&s, "agent ready").await);
    assert!(refuses_outside_writes(&rig, &s));

    let verdict = write_tool(&mut rig, &id, "Write", &repo.join("new/a.txt")).await;
    let approval = rig.pending(&id, &verdict).await;
    assert_eq!(verdict["no_dialog"], true, "Claude shows none: {verdict}");
    assert_eq!(approval["folder"]["path"], json!(repo));
    assert_eq!(approval["folder"]["only_whole_folder"], true, "{approval}");
    // another file there is the same question
    let again = write_tool(&mut rig, &id, "Edit", &repo.join("a.txt")).await;
    assert_eq!(again["approval_id"], approval["id"]);

    // the agent ends its turn as it was told: the question stays
    rig.ok(
        "hook.event",
        json!({"session_id": id, "event": "Stop", "payload": {}}),
    )
    .await;
    assert_eq!(rig.pending(&id, &verdict).await["decision"], Value::Null);
    // one file is no possible answer, only the folder
    for decision in ["once", "session"] {
        let answer = json!({"id": approval["id"], "decision": decision, "answered_from": "app"});
        let code = rig.err("approvals.decide", answer).await;
        assert_eq!(code, error_code::INVALID_PARAMS, "{decision}");
    }
    rig.ok(
        "approvals.decide",
        json!({"id": approval["id"], "decision": "session", "answered_from": "app",
               "open_folder": true}),
    )
    .await;
    assert!(rig.screen_has(&s, "(resumed").await);
    assert!(agent_file_has(&s, "stdin.log", "Retry the same call").await);
    assert!(
        !refuses_outside_writes(&rig, &s),
        "Claude would refuse the opened folder too"
    );

    for path in [repo.join("new/a.txt"), repo.join("b.txt")] {
        let verdict = write_tool(&mut rig, &id, "Write", &path).await;
        assert_eq!(verdict["mode"], "allow", "{verdict}");
    }
    let shell = rig
        .bash(&id, &format!("touch {}/c.txt", repo.display()))
        .await;
    assert_eq!(shell["mode"], "allow", "{shell}");
    // a second folder is still asked for; now Claude shows its dialog, and one file is possible
    let verdict = write_tool(&mut rig, &id, "Write", &second.join("a.txt")).await;
    let approval = rig.pending(&id, &verdict).await;
    assert_eq!(verdict["no_dialog"], Value::Null);
    assert_eq!(approval["folder"]["path"], json!(second));
    assert_eq!(approval["folder"]["only_whole_folder"], Value::Null);
}

#[tokio::test]
async fn a_denied_folder_is_told_to_claude_in_words() {
    let mut rig = rig().await;
    let repo = make_repo(&rig.root.join("other-repo"));
    let s = rig.scratch(json!({})).await;
    let id = s["id"].as_str().unwrap().to_string();
    assert!(rig.screen_has(&s, "agent ready").await);
    let verdict = write_tool(&mut rig, &id, "Write", &repo.join("a.txt")).await;
    let approval = rig.pending(&id, &verdict).await;
    rig.ok(
        "approvals.decide",
        json!({"id": approval["id"], "decision": "deny", "answered_from": "app",
               "note": "use the workspace"}),
    )
    .await;
    assert!(agent_file_has(&s, "stdin.log", "denied. Reason: use the workspace").await);
    assert!(refuses_outside_writes(&rig, &s));
}

#[tokio::test]
async fn a_file_tool_is_refused_with_a_reason_where_no_folder_can_be_opened() {
    let mut rig = rig().await;
    let s = rig.scratch(json!({})).await;
    let id = s["id"].as_str().unwrap().to_string();
    assert!(rig.screen_has(&s, "agent ready").await);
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
    let s = rig.scratch(json!({"extra_folders": [repo]})).await;
    assert!(rig.screen_has(&s, "agent ready").await);
    assert!(!refuses_outside_writes(&rig, &s));
    std::fs::rename(&repo, rig.root.join("moved")).unwrap();
    rig.tmux.kill_server().unwrap();
    assert!(rig.screen_has(&s, "(resumed").await);
    assert!(refuses_outside_writes(&rig, &s));
}

#[tokio::test]
async fn claudes_own_prompt_is_answered_only_for_an_opened_folder() {
    let mut rig = rig().await;
    let repo = make_repo(&rig.root.join("other-repo"));
    let sibling = make_repo(&rig.root.join("sibling-repo"));
    let s = rig.scratch(json!({"extra_folders": [repo]})).await;
    let id = s["id"].as_str().unwrap().to_string();
    assert!(rig.screen_has(&s, "agent ready").await);
    let workspace = PathBuf::from(s["path"].as_str().unwrap());
    for (path, yes) in [
        (repo.join(".vscode/tasks.json"), true),
        (workspace.join(".vscode/tasks.json"), false),
        (sibling.join("a.txt"), false),
        (rig.cfg.data_dir.join("x"), false),
    ] {
        let verdict = rig
            .ok(
                "hook.check",
                json!({"session_id": id, "tool_name": "Write", "permission_request": true,
                       "tool_input": {"file_path": path, "content": "x"}}),
            )
            .await;
        let said = verdict["mode"] == "allow" && verdict["in_opened_folder"] == true;
        assert_eq!(said, yes, "{}: {verdict}", path.display());
    }
    // asking about Claude's prompt asks the owner nothing
    let list = rig.ok("approvals.list", json!({"session_id": id})).await;
    assert_eq!(list, json!([]));
}
