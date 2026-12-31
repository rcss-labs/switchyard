//! A Core whose agents run directly in terminals, a stand-in for `yard run` that starts a real
//! process from the launch it claimed, and a stand-in for an app that hosts terminals.
#![allow(dead_code)]

use super::{private_tempdir, Client};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use switchyard_core::app::{self, CoreHandle};
use switchyard_core::config::CoreConfig;
use switchyard_core::engine::updates::UpdateConfig;
use switchyard_intake::{FakeHttp, HttpClient, HttpResponse};
use switchyard_proto::Launch;
use switchyard_secrets::{Broker, CommandOutput, CommandRunner, CommandSpec, Platform, Secret};
use switchyard_store::Store;
use tokio::sync::mpsc;

/// Of 50 ms each. Only a failure takes that long; a busy computer needs some of it.
const POLLS: u32 = 1200;

/// The value of the secret that `with_secret` stores.
pub const MARKER_SECRET: &str = "marker-secret-5a1f";

/// Stores a credential, so that agents get `MARKER_SECRET` as `$MARKER_TOKEN`.
pub fn with_secret(cfg: &CoreConfig) {
    std::env::set_var("SWY_DIRECT_MARKER", MARKER_SECRET);
    std::fs::create_dir_all(&cfg.data_dir).unwrap();
    let store = Store::open(cfg.data_dir.join("switchyard.db")).unwrap();
    let binding = json!({"name": "marker", "kind": "env", "reference": "SWY_DIRECT_MARKER",
        "ttl_seconds": 900, "env_var": "MARKER_TOKEN"});
    store
        .upsert_credential(&serde_json::from_value(binding).unwrap())
        .unwrap();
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

pub fn start_time(pid: u32) -> u64 {
    // The start time as any other program would learn it.
    if cfg!(target_os = "linux") {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
        let ticks: u64 = stat[stat.rfind(')').unwrap() + 1..]
            .split_whitespace()
            .nth(19)
            .unwrap()
            .parse()
            .unwrap();
        let boot: u64 = std::fs::read_to_string("/proc/stat")
            .unwrap()
            .lines()
            .find_map(|l| l.strip_prefix("btime "))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        boot * 1_000_000 + ticks * 10_000
    } else {
        let out = Command::new("/bin/ps")
            .args(["-o", "etime=", "-p", &pid.to_string()])
            .output()
            .unwrap();
        let text = String::from_utf8(out.stdout).unwrap();
        let seconds = text
            .trim()
            .split([':', '-'])
            .fold(0u64, |acc, part| acc * 60 + part.parse::<u64>().unwrap());
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap();
        now.as_micros() as u64 - seconds * 1_000_000
    }
}

pub struct Rig {
    _dir: tempfile::TempDir,
    pub root: PathBuf,
    pub cfg: CoreConfig,
    pub core: Option<CoreHandle>,
    pub client: Client,
    /// What a restarted Core is given in place of the usual stand-ins.
    services: Option<Services>,
}

pub type Services = (Arc<Broker>, Arc<dyn HttpClient>);

pub fn config(root: &Path) -> CoreConfig {
    let cli = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../core/tests/fixtures/cli.sh")
        .display()
        .to_string();
    CoreConfig {
        adopt_window: Duration::from_secs(1),
        offer_fresh: Duration::from_secs(30),
        clock_ahead: Default::default(),
        sweep: switchyard_core::config::sweep_session,
        home: root.join("home"),
        data_dir: root.join("data"),
        aws_config_file: root.join("home/.aws/config"),
        socket_path: root.join("run/core.sock"),
        yard_binary: PathBuf::from("/usr/bin/true"),
        ssh_binary: PathBuf::from("/usr/bin/ssh"),
        claude_executable: Some(cli.clone()),
        codex_executable: Some(cli.clone()),
        opencode_executable: Some(cli),
        programs: Arc::new(switchyard_runner::programs::ProgramFinder::new(
            root.join("home"),
            None,
            "/usr/bin:/bin:/usr/sbin:/sbin".into(),
        )),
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
        routine_look_every: Duration::from_millis(150),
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
    }
}

pub async fn rig() -> Rig {
    rig_with(|_| {}).await
}

pub async fn rig_with(tweak: impl FnOnce(&mut CoreConfig)) -> Rig {
    rig_on(tweak, None).await
}

pub async fn rig_on(tweak: impl FnOnce(&mut CoreConfig), services: Option<Services>) -> Rig {
    let dir = private_tempdir();
    let root = dir.path().to_path_buf();
    std::fs::create_dir_all(root.join("home")).unwrap();
    let mut cfg = config(&root);
    tweak(&mut cfg);
    std::fs::create_dir_all(&cfg.data_dir).unwrap();
    let core = start_core_on(&cfg, services.clone()).await;
    let client = Client::connect(&cfg.socket_path).await;
    Rig {
        services,
        _dir: dir,
        root,
        cfg,
        core: Some(core),
        client,
    }
}

pub async fn start_core(cfg: &CoreConfig) -> CoreHandle {
    start_core_on(cfg, None).await
}

async fn start_core_on(cfg: &CoreConfig, services: Option<Services>) -> CoreHandle {
    let store = Arc::new(Store::open(cfg.data_dir.join("switchyard.db")).unwrap());
    let (broker, http) = services.unwrap_or_else(|| {
        let broker = Broker::new(Arc::new(NoCommands)).with_platform(Platform::MacOs);
        let http = FakeHttp::new(|_| HttpResponse::json(200, &json!({})));
        (Arc::new(broker), Arc::new(http))
    });
    app::start(cfg.clone(), store, broker, http)
        .await
        .unwrap_or_else(|e| panic!("{e}"))
}

pub fn id_of(s: &Value) -> String {
    s["id"].as_str().unwrap().to_string()
}

pub fn file(s: &Value, name: &str) -> String {
    std::fs::read_to_string(
        Path::new(s["path"].as_str().unwrap())
            .join(".switchyard")
            .join(name),
    )
    .unwrap_or_default()
}

/// The bodies of the notices of one kind. It waits long for the `expected` ones, so that a busy
/// computer does not fail a test, and then a moment for one too many.
pub async fn notices(listener: &mut Client, kind: &str, expected: usize) -> Vec<String> {
    let mut said = Vec::new();
    loop {
        let wait = Duration::from_millis(if said.len() < expected { 20_000 } else { 500 });
        let Ok(Some(line)) = tokio::time::timeout(wait, listener.recv_forever()).await else {
            return said;
        };
        let data = &line["params"]["data"];
        if data["kind"] == kind {
            said.push(data["body"].as_str().unwrap().to_string());
        }
    }
}

pub async fn until(what: &str, mut check: impl FnMut() -> bool) {
    for _ in 0..POLLS {
        if check() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("never happened: {what}");
}

impl Rig {
    pub async fn stop_core(&mut self) {
        let core = self.core.take().unwrap();
        tokio::time::timeout(Duration::from_secs(60), core.stop())
            .await
            .expect("Core did not stop");
    }

    pub async fn start_core(&mut self) {
        self.core = Some(start_core_on(&self.cfg, self.services.clone()).await);
        self.client = Client::connect(&self.cfg.socket_path).await;
    }

    pub fn store(&self) -> Store {
        Store::open(self.cfg.data_dir.join("switchyard.db")).unwrap()
    }

    pub async fn ok(&mut self, method: &str, params: Value) -> Value {
        let r = self.client.call(1, method, params).await;
        assert!(r.get("error").is_none(), "{method} failed: {r}");
        r["result"].clone()
    }

    pub async fn err(&mut self, method: &str, params: Value) -> (i64, String) {
        let r = self.client.call(1, method, params).await;
        error(&r)
    }

    pub async fn session(&mut self, id: &str) -> Value {
        self.ok("sessions.get", json!({"id": id})).await
    }

    pub async fn wait_for(
        &mut self,
        id: &str,
        what: &str,
        check: impl Fn(&Value) -> bool,
    ) -> Value {
        for _ in 0..POLLS {
            let s = self.session(id).await;
            if check(&s) {
                return s;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("never {what}: {}", self.session(id).await);
    }

    pub async fn wait_terminal(&mut self, id: &str, terminal: &str) -> Value {
        self.wait_for(id, terminal, |s| {
            s.get("terminal").and_then(Value::as_str).unwrap_or("none") == terminal
        })
        .await
    }

    pub async fn create(&mut self, workspace: Value, extra: Value) -> Value {
        let mut params = json!({"workspace": workspace, "name": "t"});
        for (k, v) in extra.as_object().unwrap() {
            params[k] = v.clone();
        }
        let id = id_of(&self.ok("sessions.create", params).await);
        self.wait_for(&id, "prepared", |s| s["state"] != "preparing")
            .await
    }

    pub async fn scratch(&mut self, extra: Value) -> Value {
        self.create(json!({"kind": "scratch"}), extra).await
    }

    pub async fn event(&mut self, id: &str, event: &str, payload: Value) -> Value {
        self.ok(
            "hook.event",
            json!({"session_id": id, "event": event, "payload": payload}),
        )
        .await
    }

    pub async fn yard(&self, id: &str) -> Yard {
        Yard::claim(&self.cfg, id, json!({})).await.unwrap()
    }

    pub async fn claim_error(&self, id: &str, extra: Value) -> (i64, String) {
        match Yard::claim(&self.cfg, id, extra).await {
            Err(e) => e,
            Ok(_) => panic!("the claim should have been refused"),
        }
    }

    pub async fn app(&self, name: &str, on_screen: Option<&str>) -> App {
        App::open(&self.cfg, name, on_screen).await
    }

    pub fn conversation_files(&self) -> PathBuf {
        self.cfg.home.join(".claude/projects")
    }
}

pub fn error(r: &Value) -> (i64, String) {
    (
        r["error"]["code"]
            .as_i64()
            .unwrap_or_else(|| panic!("should fail: {r}")),
        r["error"]["message"].as_str().unwrap().to_string(),
    )
}

/// The CLI process of a run, started like `yard run` starts it: exactly the launch's environment,
/// in its own process group.
pub struct Cli(pub Child);

impl Cli {
    pub fn start(launch: &Launch) -> Cli {
        let mut c = Command::new(&launch.argv[0]);
        c.args(&launch.argv[1..])
            .env_clear()
            .envs(&launch.env)
            .current_dir(&launch.cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0);
        switchyard_proto::process::close_inherited_fds(&mut c);
        Cli(c.spawn().unwrap())
    }

    pub fn pid(&self) -> u32 {
        self.0.id()
    }

    pub fn is_running(&mut self) -> bool {
        self.0.try_wait().unwrap().is_none()
    }

    /// Ends it as `yard run` does: asked first, so that it can write what it still has to.
    pub fn stop(&mut self) {
        // SAFETY: signals the process group this test made and still holds.
        unsafe { libc::kill(-(self.0.id() as i32), libc::SIGTERM) };
        for _ in 0..300 {
            if !self.is_running() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        self.end();
    }

    pub fn end(&mut self) {
        // SAFETY: signals the process group this test made and still holds.
        unsafe { libc::kill(-(self.0.id() as i32), libc::SIGKILL) };
        let _ = self.0.wait();
    }
}

impl Drop for Cli {
    fn drop(&mut self) {
        self.end();
    }
}

/// What a test tells a `Yard` to do.
enum Do {
    CloseTerminal,
    /// The process of `yard run` dies: the connection closes, the CLI stays.
    Vanish(tokio::sync::oneshot::Sender<Cli>),
    /// Stay deaf to `stop` (a hung `yard run`).
    Ignore,
}

type Refused = Arc<Mutex<Option<(i64, String)>>>;
type Fate = Arc<Mutex<Option<&'static str>>>;

/// `yard run` without a terminal.
pub struct Yard {
    pub launches: Arc<Mutex<Vec<Launch>>>,
    /// How the runs ended, as reported.
    pub causes: Arc<Mutex<Vec<String>>>,
    pub pid: Arc<Mutex<u32>>,
    /// What the report of an end says became of the launch's message; nothing when `None`.
    pub message: Arc<Mutex<Option<&'static str>>>,
    /// Why the claim after a restart was turned down.
    pub refused: Refused,
    tell: mpsc::UnboundedSender<Do>,
    task: tokio::task::JoinHandle<()>,
    /// How many of the starts were reported with `runs.started`.
    started: Arc<AtomicUsize>,
}

impl Drop for Yard {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn claim_params(id: &str, extra: &Value) -> Value {
    let mut p = json!({"session_id": id});
    for (k, v) in extra.as_object().unwrap() {
        p[k] = v.clone();
    }
    p
}

impl Yard {
    pub async fn claim(cfg: &CoreConfig, id: &str, extra: Value) -> Result<Yard, (i64, String)> {
        let mut client = Client::connect(&cfg.socket_path).await;
        // Core may push `stop` before the answer.
        let mut held = VecDeque::new();
        let params = claim_params(id, &extra);
        let r = call_keeping(&mut client, &mut held, "runs.claim", params).await;
        if r.get("error").is_some() {
            return Err(error(&r));
        }
        let first: Launch = serde_json::from_value(r["result"].clone()).unwrap();
        // The launch to run again after a restart is claimed with the same client.
        let mut again = extra;
        again["take_over"] = json!(false);
        let launches = Arc::new(Mutex::new(vec![first.clone()]));
        let causes = Arc::new(Mutex::new(Vec::new()));
        let pid = Arc::new(Mutex::new(0));
        let started = Arc::new(AtomicUsize::new(0));
        let message = Arc::new(Mutex::new(None));
        let refused = Arc::new(Mutex::new(None));
        let (tell, told) = mpsc::unbounded_channel();
        let task = tokio::spawn(serve(
            (client, held),
            first,
            again,
            launches.clone(),
            causes.clone(),
            (
                pid.clone(),
                message.clone(),
                refused.clone(),
                started.clone(),
            ),
            told,
        ));
        let yard = Yard {
            launches,
            causes,
            pid,
            started,
            message,
            refused,
            tell,
            task,
        };
        until("the CLI is reported", || *yard.pid.lock().unwrap() != 0).await;
        Ok(yard)
    }

    pub fn launch(&self) -> Launch {
        self.launches.lock().unwrap().last().unwrap().clone()
    }

    pub fn starts(&self) -> usize {
        self.launches.lock().unwrap().len()
    }

    /// Waits until the start number `n` (1 is the first) is reported to Core, and returns its
    /// launch. What the program then says comes after its run began, as with `yard run`.
    pub async fn start_number(&self, n: usize) -> Launch {
        until("another start in the same terminal", || {
            self.started.load(Ordering::SeqCst) >= n
        })
        .await;
        self.launches.lock().unwrap()[n - 1].clone()
    }

    pub fn close_terminal(&self) {
        let _ = self.tell.send(Do::CloseTerminal);
    }

    pub fn ignore_core(&self) {
        let _ = self.tell.send(Do::Ignore);
    }

    pub async fn vanish(&self) -> Cli {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let _ = self.tell.send(Do::Vanish(tx));
        rx.await.unwrap()
    }

    pub fn is_live(&self) -> bool {
        !self.task.is_finished()
    }

    pub async fn ended(&self) -> String {
        until("the run is over", || self.task.is_finished()).await;
        self.causes
            .lock()
            .unwrap()
            .last()
            .cloned()
            .unwrap_or_default()
    }
}

/// A call that keeps what Core pushes meanwhile (`stop`, `restart`, events).
async fn call_keeping(
    client: &mut Client,
    held: &mut VecDeque<Value>,
    method: &str,
    params: Value,
) -> Value {
    client.send(7, method, params).await;
    loop {
        let line = client.recv_forever().await.unwrap_or(json!({"id": 7}));
        if line.get("id") == Some(&json!(7)) {
            return line;
        }
        held.push_back(line);
    }
}

async fn next_line(client: &mut Client, held: &mut VecDeque<Value>) -> Option<Value> {
    match held.pop_front() {
        Some(line) => Some(line),
        None => client.recv_forever().await,
    }
}

async fn serve(
    // With what Core pushed before the answer to the claim.
    (mut client, mut held): (Client, VecDeque<Value>),
    mut launch: Launch,
    claim: Value,
    launches: Arc<Mutex<Vec<Launch>>>,
    causes: Arc<Mutex<Vec<String>>>,
    // What the test reads and sets: the CLI's pid, the word on the message, and how many
    // starts were reported.
    (pid, message, refused, reported): (Arc<Mutex<u32>>, Fate, Refused, Arc<AtomicUsize>),
    mut told: mpsc::UnboundedReceiver<Do>,
) {
    let session = launch.env["SWITCHYARD_SESSION_ID"].clone();
    let mut deaf = false;
    loop {
        let ready = Path::new(&launch.cwd).join(".switchyard/ready");
        let _ = std::fs::remove_file(&ready);
        let mut cli = Cli::start(&launch);
        let cli_pid = cli.pid();
        // Its conversation is on disk then, as it is long before anyone can close a real one.
        while !ready.exists() && cli.is_running() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let started = json!({"run_id": launch.run_id, "pid": cli_pid, "pgid": cli_pid,
                             "process_start_time": start_time(cli_pid)});
        let r = call_keeping(&mut client, &mut held, "runs.started", started).await;
        assert!(r.get("error").is_none(), "{r}");
        *pid.lock().unwrap() = cli_pid;
        reported.fetch_add(1, Ordering::SeqCst);
        let mut look = tokio::time::interval(Duration::from_millis(30));
        let mut code = None;
        let cause = loop {
            tokio::select! {
                line = next_line(&mut client, &mut held) => match line {
                    Some(l) if l["method"] == "stop" && !deaf => break "stopped",
                    // As `yard run` does: one meant for another launch is passed over.
                    Some(l) if l["method"] == "restart" && !deaf
                        && l["params"]["generation"] == launch.generation => break "restart",
                    Some(_) => {}
                    // Core is gone: the CLI goes on. (Adoption is tested by hand.)
                    None => std::future::pending().await,
                },
                order = told.recv() => match order {
                    Some(Do::CloseTerminal) => break "terminal_closed",
                    Some(Do::Vanish(back)) => { let _ = back.send(cli); return; }
                    Some(Do::Ignore) => deaf = true,
                    None => return,
                },
                _ = look.tick() => {
                    if let Some(status) = cli.0.try_wait().unwrap() {
                        code = status.code();
                        break "exited";
                    }
                }
            }
        };
        cli.stop();
        causes.lock().unwrap().push(cause.into());
        let mut report = json!({"session_id": session, "run_id": launch.run_id, "cause": cause});
        if let Some(code) = code {
            report["exit_code"] = json!(code);
        }
        let fate = *message.lock().unwrap();
        if let Some(fate) = fate {
            report["next_message"] = json!(fate);
        }
        call_keeping(&mut client, &mut held, "runs.exited", report).await;
        if cause != "restart" {
            return;
        }
        let params = claim_params(&session, &claim);
        let r = call_keeping(&mut client, &mut held, "runs.claim", params).await;
        if r.get("error").is_some() {
            *refused.lock().unwrap() = Some(error(&r));
            return;
        }
        // Core went away while the claim waited.
        if r.get("result").is_none() {
            return;
        }
        launch = serde_json::from_value(r["result"].clone()).unwrap();
        launches.lock().unwrap().push(launch.clone());
    }
}

/// An app that hosts terminals: it opens one whenever Core asks for it.
pub struct App {
    cfg: CoreConfig,
    name: String,
    pub wanted: Arc<Mutex<Vec<String>>>,
    pub yards: Arc<Mutex<Vec<(String, Yard)>>>,
    tell: mpsc::UnboundedSender<(String, Value)>,
    task: tokio::task::JoinHandle<()>,
}

impl App {
    pub async fn open(cfg: &CoreConfig, name: &str, on_screen: Option<&str>) -> App {
        let mut client = Client::connect(&cfg.socket_path).await;
        client.call(1, "events.subscribe", Value::Null).await;
        let mut p = json!({"client_id": name});
        if let Some(s) = on_screen {
            p["on_screen"] = json!(s);
        }
        let mut held = VecDeque::new();
        let r = call_keeping(&mut client, &mut held, "terminals.register", p).await;
        assert!(r.get("error").is_none(), "{r}");
        let wanted = Arc::new(Mutex::new(Vec::new()));
        let yards = Arc::new(Mutex::new(Vec::new()));
        let (tell, mut told) = mpsc::unbounded_channel::<(String, Value)>();
        let task = tokio::spawn({
            let (cfg, name, wanted, yards) =
                (cfg.clone(), name.to_string(), wanted.clone(), yards.clone());
            async move {
                loop {
                    tokio::select! {
                        line = next_line(&mut client, &mut held) => {
                            let Some(line) = line else { return };
                            if line["params"]["type"] != "terminal_wanted" { continue }
                            let id = line["params"]["data"]["session_id"].as_str().unwrap().to_string();
                            wanted.lock().unwrap().push(id.clone());
                            let (cfg, name, yards) = (cfg.clone(), name.clone(), yards.clone());
                            tokio::spawn(async move {
                                if let Ok(y) = Yard::claim(&cfg, &id, json!({"client_id": name})).await {
                                    yards.lock().unwrap().push((id, y));
                                }
                            });
                        }
                        order = told.recv() => {
                            let Some((method, params)) = order else { return };
                            client.send(9, &method, params).await;
                        }
                    }
                }
            }
        });
        App {
            cfg: cfg.clone(),
            name: name.to_string(),
            wanted,
            yards,
            tell,
            task,
        }
    }

    pub fn show(&self, id: &str) {
        let _ = self.tell.send((
            "terminals.register".into(),
            json!({"client_id": self.name, "on_screen": id}),
        ));
    }

    /// Like quitting the app: asks Core to stop every agent, on the app's own connection.
    pub fn quit(&self) {
        let _ = self
            .tell
            .send(("runs.stop_all".into(), json!({"reason": "app_quit"})));
    }

    /// Like the Mac app before it installs an update.
    pub fn stop_for_update(&self) {
        let _ = self
            .tell
            .send(("runs.stop_all".into(), json!({"reason": "update"})));
    }

    pub fn wanted(&self) -> Vec<String> {
        self.wanted.lock().unwrap().clone()
    }

    pub async fn hosts(&self, id: &str) {
        until("the app hosts the agent", || {
            self.yards.lock().unwrap().iter().any(|(s, _)| s == id)
        })
        .await;
    }

    /// The newest terminal of a session.
    pub fn with_yard<T>(&self, id: &str, f: impl FnOnce(&Yard) -> T) -> T {
        let yards = self.yards.lock().unwrap();
        f(&yards.iter().rev().find(|(s, _)| s == id).unwrap().1)
    }
}

impl Drop for App {
    fn drop(&mut self) {
        self.task.abort();
        if let Ok(mut yards) = self.yards.lock() {
            yards.clear();
        }
    }
}

/// Another computer: the real Runner with a home of its own, reached through a fake ssh that
/// connects to its socket (the link) or runs `yard run --host` there.
pub struct RemoteHost {
    pub home: PathBuf,
    pub run_dir: PathBuf,
    stop: Option<tokio::sync::watch::Sender<bool>>,
    /// Why agents of an earlier version may still work there, for the next `start_runner`.
    pub old_agents: Option<String>,
    /// What the Runner says its version is, for the next `start_runner`; else this one.
    pub version: Option<String>,
    /// The owner's shell there, for the next `start_runner`; else none.
    pub shell: Option<PathBuf>,
    /// The `yard` that the Runner runs itself, for the next `start_runner`; else one that
    /// does nothing.
    pub yard: Option<PathBuf>,
}

/// Ends what one session left behind. Never everything that has a mark: on this computer that
/// could be the agents of another Core.
struct SessionSweeper(switchyard_runner::runs::MarkerSweeper);
impl switchyard_runner::runs::Sweeper for SessionSweeper {
    fn sweep_session(&self, id: &str, live: &std::collections::HashSet<String>) -> usize {
        self.0.sweep_session(id, live)
    }
    fn sweep_all(&self, _: &std::collections::HashSet<String>) -> usize {
        0
    }
    fn remains(&self, id: &str) -> bool {
        self.0.remains(id)
    }
}

const FAKE_SSH: &str = r#"#!/bin/sh
all="$*"
while [ "$1" != "--" ]; do shift; done
shift 2
case "$all" in
  *" run --host "*)
    shift
    exec env -i PATH=/usr/bin:/bin TERM="$TERM" HOME='@HOME@' SWITCHYARD_RUNNER_DIR='@DIR@' \
      '@YARD@' "$@" ;;
esac
exec python3 -c '
import os, socket, sys, threading, time
while os.read(0, 1) not in (b"\n", b""): pass
s = socket.socket(socket.AF_UNIX)
s.connect(sys.argv[1])
def up():
    while True:
        d = os.read(0, 65536)
        if not d: os._exit(0)
        s.sendall(d)
threading.Thread(target=up, daemon=True).start()
while True:
    d = s.recv(65536)
    if not d: os._exit(0)
    while os.path.exists(sys.argv[2]): time.sleep(0.05)
    while d: d = d[os.write(1, d):]
' '@DIR@/control.sock' '@DIR@/silent'
"#;

impl RemoteHost {
    /// Set `cfg.ssh_binary` to `RemoteHost::ssh(root)` before Core starts.
    pub fn ssh(root: &Path) -> PathBuf {
        root.join("ssh")
    }

    pub fn start(root: &Path, yard: &str) -> RemoteHost {
        use std::os::unix::fs::PermissionsExt;
        let mut host = RemoteHost {
            home: root.join("box"),
            run_dir: root.join("boxrun"),
            stop: None,
            old_agents: None,
            version: None,
            shell: None,
            yard: None,
        };
        for dir in [&host.home, &host.run_dir] {
            std::fs::create_dir_all(dir).unwrap();
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let script = FAKE_SSH
            .replace("@HOME@", &host.home.display().to_string())
            .replace("@DIR@", &host.run_dir.display().to_string())
            .replace("@YARD@", yard);
        let ssh = Self::ssh(root);
        std::fs::write(&ssh, script).unwrap();
        std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o755)).unwrap();
        host.start_runner();
        host
    }

    pub fn start_runner(&mut self) {
        use switchyard_runner::ops::{LocalBackend, OpExecutor};
        use switchyard_runner::server::{Runner, RunnerConfig};
        let mut config = RunnerConfig::in_dir(&self.run_dir);
        config.old_agents = self.old_agents.clone();
        if let Some(version) = &self.version {
            config.version = version.clone();
        }
        config.sweeper = Arc::new(SessionSweeper(switchyard_runner::runs::MarkerSweeper::new(
            self.run_dir.clone(),
        )));
        let programs = Arc::new(switchyard_runner::programs::ProgramFinder::new(
            &self.home,
            self.shell.clone(),
            "/usr/bin:/bin".into(),
        ));
        config.programs = Some(programs.clone());
        let backend = LocalBackend::new(self.home.clone())
            .with_data_dir(self.home.join(".local/share/switchyard"))
            .with_programs(programs)
            .with_agent_socket(config.agent_socket.clone())
            .with_yard(self.yard.clone().unwrap_or("/usr/bin/true".into()));
        let executor = Arc::new(OpExecutor(Arc::new(backend)));
        let runner = Runner::bind(config, executor).unwrap();
        let (stop, stopped) = tokio::sync::watch::channel(false);
        tokio::spawn(runner.run(stopped));
        self.stop = Some(stop);
    }

    pub async fn stop_runner(&mut self) {
        let _ = self.stop.take().unwrap().send(true);
        let socket = self.run_dir.join("run.sock");
        until("the Runner is down", || !socket.exists()).await;
    }

    /// The computer stays connected and answers nothing, until it is told to speak again.
    pub fn silent(&self, silent: bool) {
        let mark = self.run_dir.join("silent");
        match silent {
            true => std::fs::write(mark, "").unwrap(),
            false => std::fs::remove_file(mark).unwrap(),
        }
    }

    /// A program the owner installed on that computer.
    pub fn install(&self, name: &str, script: &str) {
        use std::os::unix::fs::PermissionsExt;
        let bin = self.home.join(".local/bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join(name), format!("#!/bin/sh\n{script}\n")).unwrap();
        std::fs::set_permissions(bin.join(name), std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// `yard run --host` there, as far as the Runner sees it.
    pub async fn run_socket(&self) -> Client {
        Client::connect(&self.run_dir.join("run.sock")).await
    }
}

impl Rig {
    pub async fn add_host(&mut self, name: &str) {
        self.ok("hosts.add", json!({"name": name, "ssh_target": "u@box"}))
            .await;
        self.wait_host(name, "connected").await;
    }

    /// The host is not connected: it is shown as connecting or as disconnected, whichever the
    /// reconnect timing gives at that moment.
    pub async fn wait_host_down(&mut self, name: &str) {
        for _ in 0..POLLS {
            let hosts = self.ok("hosts.list", Value::Null).await;
            let host = hosts.as_array().unwrap().iter().find(|h| h["name"] == name);
            if host.is_some_and(|h| h["status"] == "connecting" || h["status"] == "disconnected") {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("never down: {}", self.ok("hosts.list", Value::Null).await);
    }

    pub async fn wait_host(&mut self, name: &str, status: &str) -> Value {
        for _ in 0..POLLS {
            let hosts = self.ok("hosts.list", Value::Null).await;
            let host = hosts.as_array().unwrap().iter().find(|h| h["name"] == name);
            if let Some(h) = host.filter(|h| h["status"] == status) {
                return h.clone();
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!(
            "never {status}: {}",
            self.ok("hosts.list", Value::Null).await
        );
    }
}

// ---- what becomes of an agent whose run was cut off ----

/// What an agent can be doing when something ends its run.
pub const DOING: [&str; 4] = ["idle", "working", "question", "unused"];

impl Rig {
    /// Brings a started agent (`created_for`) to one of `DOING`.
    pub async fn make_it(&mut self, id: &str, doing: &str) {
        self.event(id, "SessionStart", json!({})).await;
        if doing == "unused" {
            return;
        }
        self.event(id, "UserPromptSubmit", json!({"prompt": "x"}))
            .await;
        match doing {
            "idle" => {
                self.event(id, "Stop", json!({})).await;
            }
            "question" => {
                self.event(
                    id,
                    "Notification",
                    json!({"notification_type": "permission_prompt", "message": "Which one?"}),
                )
                .await;
            }
            _ => {}
        }
        let s = self.session(id).await;
        let expected = match doing {
            "idle" => ("waiting_on_me", json!("question")),
            "question" => ("waiting_on_me", json!("terminal")),
            _ => ("running", Value::Null),
        };
        assert_eq!(
            (s["state"].as_str().unwrap(), &s["waiting_reason"]),
            (expected.0, &expected.1),
            "{doing}: {s}"
        );
    }

    /// The table in docs/direct-terminal.md, section 6: right after the end, or when it is back.
    pub async fn check_cut_off(&mut self, id: &str, doing: &str, cause: &str, back: bool) {
        let s = self.session(id).await;
        let note = format!("{cause}, {doing}, back: {back}: {s}");
        let (state, reason) = match doing {
            "working" | "question" => ("waiting_on_me", json!("interrupted")),
            _ => ("waiting_on_me", json!("question")),
        };
        assert_eq!(s["state"], state, "{note}");
        assert_eq!(s["waiting_reason"], reason, "{note}");
        assert!(
            s["failure_reason"].is_null() && s["ended_at"].is_null(),
            "{note}"
        );
        if back {
            assert!(s.get("interruption").is_none(), "{note}");
        } else {
            assert_eq!(s["interruption"]["cause"], cause, "{note}");
            let cut = matches!(doing, "working" | "question");
            assert_eq!(s["interruption"]["was_working"], cut, "{note}");
        }
    }
}

/// How `sessions.create` is asked for an agent that will do that.
pub fn created_for(doing: &str) -> Value {
    match doing {
        "unused" => json!({"name": doing}),
        _ => json!({"name": doing, "first_prompt": "x"}),
    }
}

/// A Runner from before direct runs. Returns the protocols Core asked for.
pub fn old_runner(host: &RemoteHost) -> std::sync::Arc<std::sync::Mutex<Vec<u64>>> {
    let listener = tokio::net::UnixListener::bind(host.run_dir.join("control.sock")).unwrap();
    let asked = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = asked.clone();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let seen = seen.clone();
            tokio::spawn(async move {
                use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
                let (r, mut w) = stream.into_split();
                let mut lines = BufReader::new(r).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    let req: Value = serde_json::from_str(&line).unwrap();
                    let mut result = json!({});
                    if req["method"] == "runner.hello" {
                        let protocol = req["params"]["protocol"].as_u64().unwrap();
                        seen.lock().unwrap().push(protocol);
                        result = json!({"runner_version": "0.1.1", "protocol": 1});
                    }
                    let answer = json!({"jsonrpc": "2.0", "id": req["id"], "result": result});
                    let _ = w.write_all(format!("{answer}\n").as_bytes()).await;
                }
            });
        }
    });
    asked
}
