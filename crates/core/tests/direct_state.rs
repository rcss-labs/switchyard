//! State of a directly run agent comes from hook events alone (docs/direct-terminal.md,
//! section 3): no screen. Sessions are written straight into the store; Core runs for
//! real behind its socket.

mod common;
use common::{private_tempdir, Client, PATIENCE};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use switchyard_core::app::{self, CoreHandle};
use switchyard_core::config::CoreConfig;
use switchyard_core::engine::updates::UpdateConfig;
use switchyard_intake::{FakeHttp, HttpResponse};
use switchyard_proto::Session;
use switchyard_secrets::{Broker, CommandOutput, CommandRunner, CommandSpec, Platform, Secret};
use switchyard_store::Store;

struct NoCommands;
impl CommandRunner for NoCommands {
    fn run(&self, _: &CommandSpec) -> std::io::Result<CommandOutput> {
        Ok(CommandOutput {
            code: Some(1),
            stdout: Secret::new(String::new()),
            stderr: String::new(),
        })
    }
}

struct Rig {
    _dir: tempfile::TempDir,
    root: PathBuf,
    store: Arc<Store>,
    core: CoreHandle,
    socket: PathBuf,
    next: u64,
}

async fn rig() -> Rig {
    let dir = private_tempdir();
    let root = dir.path().to_path_buf();
    std::fs::create_dir_all(root.join("home")).unwrap();
    let run = root.join("run");
    std::fs::create_dir_all(&run).unwrap();
    std::fs::set_permissions(&run, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    let cfg = CoreConfig {
        adopt_window: Duration::from_secs(5),
        offer_fresh: Duration::from_secs(30),
        clock_ahead: Default::default(),
        sweep: switchyard_core::config::sweep_session,
        home: root.join("home"),
        data_dir: root.join("data"),
        aws_config_file: root.join("home/.aws/config"),
        socket_path: run.join("core.sock"),
        yard_binary: PathBuf::from("/usr/bin/true"),
        ssh_binary: PathBuf::from("/usr/bin/ssh"),
        claude_executable: None,
        programs: Arc::new(switchyard_runner::programs::ProgramFinder::new(
            root.join("home"),
            None,
            "/usr/bin:/bin".into(),
        )),
        codex_executable: None,
        opencode_executable: None,
        user: "tester".into(),
        agent_socket_dir: root.join("agents"),
        secret_timeout: Duration::from_millis(800),
        connector_check_timeout: Duration::from_secs(5),
        progress_interval: Duration::from_secs(2),
        tunnel_retry: Duration::from_millis(150),
        tunnel_wait: Duration::from_secs(20),
        monitor_interval: Duration::from_millis(150),
        copy_measure_limit: Duration::from_secs(60),
        copy_remove_limit: Duration::from_secs(1800),
        yumdrake_check_every: Duration::from_secs(3600),
        aws_round_every: None,
        calendar_round_every: None,
        routine_look_every: Duration::from_secs(3600),
        google: Default::default(),
        usage_interval: Duration::from_secs(3600),
        machine_interval: None,
        running_interval: None,
        docker: switchyard_core::config::DockerConfig::off(),
        updates: UpdateConfig {
            first_check: Duration::from_secs(3600),
            releases_url: "http://127.0.0.1:9".into(),
            ..UpdateConfig::for_this_system()
        },
    };
    std::fs::create_dir_all(&cfg.data_dir).unwrap();
    let store = Arc::new(Store::open(cfg.data_dir.join("switchyard.db")).unwrap());
    let broker = Arc::new(Broker::new(Arc::new(NoCommands)).with_platform(Platform::MacOs));
    let http = Arc::new(FakeHttp::new(|_| HttpResponse::json(200, &json!({}))));
    let socket = cfg.socket_path.clone();
    let core = app::start(cfg, store.clone(), broker, http).await.unwrap();
    Rig {
        _dir: dir,
        root,
        store,
        core,
        socket,
        next: 0,
    }
}

impl Rig {
    /// A session that runs directly (a terminal hosts it) and is working.
    fn add(&mut self, agent: &str, terminal: &str) -> String {
        self.next += 1;
        let id = format!("s{}", self.next);
        let path = self.root.join(&id);
        std::fs::create_dir_all(&path).unwrap();
        let mut json = json!({
            "id": id, "name": format!("n{}", self.next), "agent": agent, "host": "local",
            "workspace_kind": "scratch", "path": path, "tmux_target": "",
            "state": "running", "created_at": "2026-03-04T10:00:00Z", "agent_started": true
        });
        if terminal != "none" {
            json["terminal"] = json!(terminal);
        }
        let session: Session = serde_json::from_value(json).unwrap();
        self.store.upsert_session(&session).unwrap();
        id
    }

    async fn client(&self) -> Client {
        Client::connect(&self.socket).await
    }

    async fn ok(&self, method: &str, params: Value) -> Value {
        let r = self.client().await.call(1, method, params).await;
        assert!(r.get("error").is_none(), "{method} failed: {r}");
        r["result"].clone()
    }

    async fn event(&self, id: &str, event: &str, payload: Value) {
        self.ok(
            "hook.event",
            json!({"session_id": id, "event": event, "payload": payload}),
        )
        .await;
    }

    fn session(&self, id: &str) -> Session {
        self.store.get_session(id).unwrap().unwrap()
    }

    async fn wait_for(&self, id: &str, what: &str, test: impl Fn(&Session) -> bool) -> Session {
        let until = Instant::now() + PATIENCE;
        loop {
            let s = self.session(id);
            if test(&s) {
                return s;
            }
            assert!(Instant::now() < until, "never: {what}; now {s:?}");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
}

fn state(s: &Session) -> (String, Option<String>) {
    let v = serde_json::to_value(s).unwrap();
    (
        v["state"].as_str().unwrap().to_string(),
        v["waiting_reason"].as_str().map(str::to_string),
    )
}

fn idle(s: &Session) -> bool {
    state(s) == ("waiting_on_me".into(), Some("question".into()))
}

fn working(s: &Session) -> bool {
    state(s) == ("running".into(), None)
}

#[tokio::test]
async fn stop_makes_idle_and_keeps_the_last_message() {
    let mut rig = rig().await;
    let id = rig.add("claude", "live");
    rig.event(&id, "UserPromptSubmit", json!({"prompt": "go"}))
        .await;
    rig.event(&id, "Stop", json!({"last_assistant_message": "All done."}))
        .await;
    let s = rig.wait_for(&id, "idle", idle).await;
    assert_eq!(s.last_message.as_deref(), Some("All done."));
    assert!(s.last_event_at.is_some());
    // the owner sends the next prompt: working again
    rig.event(&id, "UserPromptSubmit", json!({"prompt": "more"}))
        .await;
    rig.wait_for(&id, "working", working).await;
    rig.core.stop().await;
}

#[tokio::test]
async fn interrupt_makes_idle_for_both_agents() {
    let mut rig = rig().await;
    for agent in ["claude", "codex"] {
        let id = rig.add(agent, "live");
        rig.event(
            &id,
            "PostToolUse",
            json!({"tool_name": "Bash", "tool_input": {}}),
        )
        .await;
        rig.event(&id, "Interrupt", json!({})).await;
        rig.wait_for(&id, "idle", idle).await;
    }
    rig.core.stop().await;
}

#[tokio::test]
async fn stop_failure_shows_error() {
    let mut rig = rig().await;
    let id = rig.add("claude", "live");
    rig.event(
        &id,
        "StopFailure",
        json!({"error": "rate_limit", "error_details": "429 Too Many Requests"}),
    )
    .await;
    let s = rig.wait_for(&id, "idle", idle).await;
    let text = s.last_message.unwrap();
    assert!(
        text.contains("rate_limit") && text.contains("429"),
        "{text}"
    );
    rig.core.stop().await;
}

#[tokio::test]
async fn a_question_in_the_terminal_is_shown_until_it_is_answered() {
    let mut rig = rig().await;
    let id = rig.add("claude", "live");
    rig.event(
        &id,
        "Notification",
        json!({"notification_type": "agent_needs_input", "message": "Which one?"}),
    )
    .await;
    rig.wait_for(&id, "terminal reason", |s| {
        state(s) == ("waiting_on_me".into(), Some("terminal".into()))
    })
    .await;
    // answered: the tool ran
    rig.event(
        &id,
        "PostToolUse",
        json!({"tool_name": "AskUserQuestion", "tool_input": {}}),
    )
    .await;
    rig.wait_for(&id, "working", working).await;
    rig.core.stop().await;
}

#[tokio::test]
async fn a_permission_prompt_of_the_agents_own_is_terminal_reason() {
    let mut rig = rig().await;
    let id = rig.add("claude", "live");
    rig.event(
        &id,
        "Notification",
        json!({"notification_type": "permission_prompt"}),
    )
    .await;
    rig.wait_for(&id, "terminal reason", |s| {
        state(s) == ("waiting_on_me".into(), Some("terminal".into()))
    })
    .await;
    // the owner answered there: the tool ran
    rig.event(
        &id,
        "PostToolUse",
        json!({"tool_name": "Bash", "tool_input": {"command": "ls"}}),
    )
    .await;
    rig.wait_for(&id, "working", working).await;
    // Codex has no notifications: its request for a permission says the same
    let id = rig.add("codex", "live");
    rig.event(
        &id,
        "PermissionRequest",
        json!({"tool_name": "Bash", "tool_input": {"command": "ls"}}),
    )
    .await;
    rig.wait_for(&id, "terminal reason", |s| {
        state(s) == ("waiting_on_me".into(), Some("terminal".into()))
    })
    .await;
    rig.core.stop().await;
}

#[tokio::test]
async fn no_session_start_in_time_is_terminal_reason_and_first_event_clears_it() {
    let mut rig = rig().await;
    let id = rig.add("claude", "live");
    rig.core.engine.note_run_started(&id);
    rig.wait_for(&id, "terminal reason", |s| {
        state(s) == ("waiting_on_me".into(), Some("terminal".into()))
    })
    .await;
    rig.event(
        &id,
        "SessionStart",
        json!({"source": "startup", "session_id": "conv-1"}),
    )
    .await;
    let s = rig.wait_for(&id, "working", working).await;
    assert_eq!(s.conversation_id.as_deref(), Some("conv-1"));
    // and once it has started, silence is not a dialog
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert!(working(&rig.session(&id)));
    rig.core.stop().await;
}
