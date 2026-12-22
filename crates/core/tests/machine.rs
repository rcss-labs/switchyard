//! `machine.status` through a running Core: a real session in a private tmux server shows up
//! with its processes, and the answer has the shape of the contract.

mod common;
use common::{private_tempdir, Client};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use switchyard_core::app;
use switchyard_core::config::CoreConfig;
use switchyard_core::engine::updates::UpdateConfig;
use switchyard_intake::{FakeHttp, HttpResponse};
use switchyard_secrets::{Broker, CommandOutput, CommandRunner, CommandSpec, Platform, Secret};
use switchyard_store::Store;
use switchyard_workspace::tmux::Tmux;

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

fn config(root: &std::path::Path, server: &str, machine_interval: Option<Duration>) -> CoreConfig {
    let run = root.join("run");
    std::fs::create_dir_all(&run).unwrap();
    std::fs::set_permissions(&run, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    std::fs::create_dir_all(root.join("home")).unwrap();
    CoreConfig {
        direct_terminal: false,
        adopt_window: Duration::from_secs(1),
        offer_fresh: Duration::from_secs(30),
        home: root.join("home"),
        data_dir: root.join("data"),
        socket_path: run.join("core.sock"),
        tmux_server: server.into(),
        tmux_binary: switchyard_runner::tools::locate("tmux"),
        yard_binary: PathBuf::from("/usr/bin/true"),
        ssh_binary: PathBuf::from("/usr/bin/ssh"),
        claude_executable: Some(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/agent.sh")
                .display()
                .to_string(),
        ),
        programs: Arc::new(switchyard_runner::programs::ProgramFinder::new(
            root.join("home"),
            None,
            "/usr/bin:/bin:/usr/sbin:/sbin".into(),
        )),
        codex_executable: None,
        user: "tester".into(),
        agent_socket_dir: root.join("agents"),
        prompt_wait: Duration::from_millis(1500),
        close_idle_limit: Duration::from_secs(6),
        secret_timeout: Duration::from_millis(800),
        tmux_socket: root.join("tmux/server.sock"),
        once_retry_ttl: Duration::from_secs(2),
        monitor_interval: Duration::from_millis(150),
        usage_interval: Duration::from_secs(3600),
        machine_interval,
        updates: UpdateConfig {
            first_check: Duration::from_secs(3600),
            releases_url: "http://127.0.0.1:9".into(),
            ..UpdateConfig::for_this_system()
        },
    }
}

async fn start(cfg: &CoreConfig) -> app::CoreHandle {
    std::fs::create_dir_all(&cfg.data_dir).unwrap();
    let store = Arc::new(Store::open(cfg.data_dir.join("switchyard.db")).unwrap());
    let broker = Arc::new(Broker::new(Arc::new(NoCommands)).with_platform(Platform::MacOs));
    let http = Arc::new(FakeHttp::new(|_| HttpResponse::json(200, &json!({}))));
    app::start(cfg.clone(), store, broker, http)
        .await
        .unwrap_or_else(|e| panic!("{e}"))
}

#[tokio::test]
async fn a_running_session_appears_with_its_processes_and_folder_size() {
    let dir = private_tempdir();
    let server = format!(
        "swy-machine-{}-{}",
        std::process::id(),
        std::process::id() % 97
    );
    let cfg = config(dir.path(), &server, Some(Duration::from_millis(300)));
    let tmux = Tmux::new(server)
        .with_binary(
            cfg.tmux_binary
                .clone()
                .expect("tmux is required")
                .to_string_lossy(),
        )
        .with_socket(cfg.tmux_socket.clone());
    let _core = start(&cfg).await;
    let mut client = Client::connect(&cfg.socket_path).await;

    let r = client
        .call(1, "machine.status", json!({"period": "hour"}))
        .await;
    let first = &r["result"];
    assert_eq!(
        first["history"],
        json!([]),
        "empty until the first sample: {r}"
    );
    assert!(first["cores"].as_u64().unwrap() > 0);
    assert!(first["memory_total_bytes"].as_u64().unwrap() > 0);

    let created = client
        .call(
            2,
            "sessions.create",
            json!({"workspace": {"kind": "scratch"}, "name": "load"}),
        )
        .await;
    let id = created["result"]["id"]
        .as_str()
        .expect("created")
        .to_string();

    let mut last = Value::Null;
    for n in 0..100u64 {
        tokio::time::sleep(Duration::from_millis(200)).await;
        let r = client
            .call(10 + n, "machine.status", json!({"period": "hour"}))
            .await;
        last = r["result"].clone();
        let with_session = last["history"]
            .as_array()
            .is_some_and(|h| h.iter().any(|p| p["sessions"].get(&id).is_some()));
        let folder = last["sessions"]
            .as_array()
            .and_then(|s| s.iter().find(|s| s["session_id"] == id.as_str()))
            .map(|s| s["folder_bytes"].clone());
        // empty until a window in which the processor time could be read
        let today = last["today"].is_object();
        if with_session && today && folder.as_ref().is_some_and(|f| f.is_u64()) {
            break;
        }
    }
    let session = last["sessions"]
        .as_array()
        .and_then(|s| s.iter().find(|s| s["session_id"] == id.as_str()))
        .unwrap_or_else(|| panic!("the session never showed up: {last}"));
    assert!(session["process_count"].as_u64().unwrap() >= 1);
    assert!(session["folder_bytes"].is_u64(), "{session}");
    assert!(!session["processes"].as_array().unwrap().is_empty());
    assert!(last["today"]["peak_memory_bytes"].as_u64().unwrap() > 0);
    assert_eq!(last["interval_seconds"], 1);

    // the day view is the same data as minute averages
    let day = client
        .call(500, "machine.status", json!({"period": "day"}))
        .await;
    assert!(!day["result"]["history"].as_array().unwrap().is_empty());
    let bad = client
        .call(501, "machine.status", json!({"period": "week"}))
        .await;
    assert!(bad["error"].is_object());
    let _ = tmux.kill_server();
}
