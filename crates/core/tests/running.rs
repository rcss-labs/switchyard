//! Ports and servers that agents left running. The servers are this test program itself, started
//! again (`stand_in_server`): the system hides the variables of Apple's own programs.

mod common;

use common::direct::{rig_with, Rig};
use common::docker_fake::{Answer, FakeDocker};
use common::Client;
use serde_json::{json, Value};
use std::io::Write;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant};

/// Not a test: the server that the tests start, when `STAND_IN` names the file to report to.
#[test]
fn stand_in_server() {
    let Some(report) = std::env::var_os("STAND_IN").map(PathBuf::from) else {
        return;
    };
    if std::env::var_os("STAND_IN_STUBBORN").is_some() {
        // SAFETY: ignoring a signal has no preconditions.
        unsafe { libc::signal(libc::SIGTERM, libc::SIG_IGN) };
    }
    let listener = std::env::var_os("STAND_IN_QUIET")
        .is_none()
        .then(|| TcpListener::bind("127.0.0.1:0").unwrap());
    let port = listener
        .as_ref()
        .map_or(0, |l| l.local_addr().unwrap().port());
    let _child = std::env::var_os("STAND_IN_CHILD").map(|child| {
        helper()
            .env("STAND_IN", child)
            .env_remove("STAND_IN_CHILD")
            .spawn()
            .unwrap()
    });
    // Not `with_extension`: a server and its child would write the same file.
    let mut part = report.clone().into_os_string();
    part.push(".part");
    write!(
        std::fs::File::create(&part).unwrap(),
        "{port} {}",
        std::process::id()
    )
    .unwrap();
    std::fs::rename(part, report).unwrap();
    std::thread::sleep(Duration::from_secs(120));
}

fn helper() -> Command {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["stand_in_server", "--exact", "--nocapture"])
        .stdout(std::process::Stdio::null());
    command
}

struct Server {
    child: Child,
    port: u16,
    pid: u32,
    below: Vec<u32>,
}

impl Server {
    fn alive(&mut self) -> bool {
        self.child.try_wait().unwrap().is_none()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        // Only processes that this test started.
        for &pid in &self.below {
            // SAFETY: a plain signal to a child of the child above.
            unsafe { libc::kill(pid as i32, libc::SIGKILL) };
        }
    }
}

fn reported(file: &Path) -> (u16, u32) {
    let until = Instant::now() + Duration::from_secs(60);
    loop {
        if let Ok(text) = std::fs::read_to_string(file) {
            let mut words = text.split(' ').map(|w| w.parse::<u32>().unwrap());
            return (words.next().unwrap() as u16, words.next().unwrap());
        }
        assert!(Instant::now() < until, "no stand-in server");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A server in `folder`, with the mark of `session` when there is one.
fn server(rig: &Rig, folder: &Path, session: Option<&str>, extra: &[&str]) -> Server {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let report = rig.root.join(format!("server-{n}"));
    let mut command = helper();
    command
        .env("STAND_IN", &report)
        .env_remove("SWITCHYARD_SESSION_ID")
        .env("SERVER_PASSWORD", "hunter2-not-to-be-shown")
        .current_dir(folder);
    if let Some(session) = session {
        command.env("SWITCHYARD_SESSION_ID", session);
    }
    let child_report = report.with_extension("child");
    for name in extra {
        match *name {
            "STAND_IN_CHILD" => command.env(name, &child_report),
            _ => command.env(name, "1"),
        };
    }
    let child = command.spawn().unwrap();
    let (port, pid) = reported(&report);
    let mut below = Vec::new();
    if extra.contains(&"STAND_IN_CHILD") {
        below.push(reported(&child_report).1);
    }
    Server {
        child,
        port,
        pid,
        below,
    }
}

async fn agent(rig: &mut Rig) -> (String, PathBuf) {
    let repo = rig.root.join("home/shop");
    std::fs::create_dir_all(&repo).unwrap();
    let session = rig
        .create(
            json!({"kind": "folder", "path": repo}),
            json!({"agent": "claude"}),
        )
        .await;
    (
        session["id"].as_str().unwrap().to_string(),
        PathBuf::from(session["path"].as_str().unwrap()),
    )
}

fn row_of(running: &Value, port: u16) -> Option<Value> {
    running["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| {
            r["ports"]
                .as_array()
                .is_some_and(|p| p.iter().any(|p| p["port"] == port))
        })
        .cloned()
}

async fn row(rig: &mut Rig, port: u16) -> Value {
    let running = rig.ok("running.list", json!({})).await;
    row_of(&running, port).unwrap_or_else(|| panic!("no row for port {port}: {running}"))
}

async fn plain_rig() -> Rig {
    rig_with(|_| {}).await
}

#[tokio::test]
async fn a_listening_process_with_the_mark_is_a_row_with_its_port() {
    let mut rig = plain_rig().await;
    let (id, folder) = agent(&mut rig).await;
    let server = server(&rig, &folder, Some(&id), &[]);
    let row = row(&mut rig, server.port).await;
    assert_eq!(row["kind"], "process", "{row}");
    assert_eq!(row["by"], "mark");
    assert_eq!(row["session_id"], id.as_str());
    assert_eq!(row["session_name"], "t");
    assert_eq!(row["session_state"], "running");
    assert_eq!(
        row["ports"],
        json!([{"port": server.port, "address": "127.0.0.1"}])
    );
    assert!(row["id"]
        .as_str()
        .unwrap()
        .starts_with(&format!("local:{}:", server.pid)));
    assert!(
        row["name"].as_str().unwrap().starts_with("running"),
        "{row}"
    );
    assert!(
        row["since"].is_string() && row["memory_bytes"].as_u64() > Some(0),
        "{row}"
    );
}

#[tokio::test]
async fn it_stays_listed_after_its_agent_ended() {
    let mut rig = plain_rig().await;
    let (id, folder) = agent(&mut rig).await;
    let server = server(&rig, &folder, Some(&id), &[]);
    rig.ok("sessions.finish", json!({"id": id})).await;
    rig.wait_for(&id, "ended", |s| s["state"] != "running")
        .await;
    let row = row(&mut rig, server.port).await;
    assert_eq!(row["session_id"], id.as_str(), "{row}");
    assert!(row["ended_at"].is_string(), "{row}");
}

#[tokio::test]
async fn a_process_in_the_folder_without_the_mark_is_by_folder() {
    let mut rig = plain_rig().await;
    let (id, folder) = agent(&mut rig).await;
    let server = server(&rig, &folder, None, &[]);
    let row = row(&mut rig, server.port).await;
    assert_eq!(row["by"], "folder", "{row}");
    assert_eq!(row["session_id"], id.as_str());
}

#[tokio::test]
async fn stop_ends_that_process_and_not_its_child() {
    let mut rig = plain_rig().await;
    let (id, folder) = agent(&mut rig).await;
    let mut server = server(&rig, &folder, Some(&id), &["STAND_IN_CHILD"]);
    let child = server.below[0];
    let row = row(&mut rig, server.port).await;
    assert_eq!(row["below"], 1, "{row}");
    let after = rig.ok("running.stop", json!({"id": row["id"]})).await;
    let until = Instant::now() + Duration::from_secs(10);
    while server.alive() {
        assert!(Instant::now() < until, "still there: {after}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    // SAFETY: signal 0 only asks.
    assert_eq!(
        unsafe { libc::kill(child as i32, 0) },
        0,
        "the child goes on"
    );
    let again = rig.err("running.stop", json!({"id": row["id"]})).await;
    assert_eq!(again, (-32001, "It already ended.".to_string()));
}

#[tokio::test]
async fn stop_refuses_a_pid_that_was_given_to_another_process() {
    let mut rig = plain_rig().await;
    let (id, folder) = agent(&mut rig).await;
    let mut server = server(&rig, &folder, Some(&id), &[]);
    let row = row(&mut rig, server.port).await;
    let mut parts: Vec<String> = row["id"]
        .as_str()
        .unwrap()
        .split(':')
        .map(str::to_string)
        .collect();
    parts[2] = (parts[2].parse::<u64>().unwrap() - 7).to_string();
    let error = rig
        .err("running.stop", json!({"id": parts.join(":")}))
        .await;
    assert_eq!(error.0, -32001, "{error:?}");
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(server.alive());
}

#[tokio::test]
async fn force_is_offered_only_after_the_first_stop() {
    let mut rig = plain_rig().await;
    let (id, folder) = agent(&mut rig).await;
    let mut server = server(&rig, &folder, Some(&id), &["STAND_IN_STUBBORN"]);
    let before = row(&mut rig, server.port).await;
    assert_eq!(before["can_force"], Value::Null, "{before}");
    let after = rig.ok("running.stop", json!({"id": before["id"]})).await;
    let at_once = row_of(&after, server.port).unwrap();
    assert_eq!(at_once["can_force"], Value::Null, "{at_once}");
    rig.cfg
        .clock_ahead
        .fetch_add(6, std::sync::atomic::Ordering::SeqCst);
    let later = row(&mut rig, server.port).await;
    assert_eq!(later["can_force"], true, "{later}");
    rig.ok("running.stop", json!({"id": before["id"], "force": true}))
        .await;
    let until = Instant::now() + Duration::from_secs(10);
    while server.alive() {
        assert!(Instant::now() < until, "still there after force");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn no_command_line_is_in_any_answer() {
    let mut rig = plain_rig().await;
    let (id, folder) = agent(&mut rig).await;
    let server = server(&rig, &folder, Some(&id), &[]);
    let running = rig.ok("running.list", json!({})).await;
    let mine = row_of(&running, server.port).unwrap().to_string();
    for part in [
        "stand_in_server",
        "--exact",
        "--nocapture",
        "hunter2",
        "SERVER_PASSWORD",
    ] {
        assert!(!mine.contains(part), "{mine}");
    }
    assert!(!running.to_string().contains("hunter2"));
}

#[tokio::test]
async fn the_count_of_servers_is_on_the_agent() {
    let mut rig = rig_with(|c| c.running_interval = Some(Duration::from_millis(200))).await;
    let (id, folder) = agent(&mut rig).await;
    let server = server(&rig, &folder, Some(&id), &[]);
    let counted = rig.wait_for(&id, "counted", |s| s["running"] == 1).await;
    assert_eq!(counted["running"], 1);
    drop(server);
    rig.wait_for(&id, "gone", |s| s["running"].is_null()).await;
}

#[tokio::test]
async fn a_container_row_is_stopped_through_docker() {
    let docker = FakeDocker::start();
    let config = common::docker_config(&docker, Duration::from_secs(60), Duration::from_secs(60));
    let mut rig = rig_with(|c| c.docker = config).await;
    let (id, folder) = agent(&mut rig).await;
    let full = "cd".repeat(32);
    let list = json!([{
        "Id": full, "Names": ["/shop-db"], "Image": "postgres:16.4", "State": "running",
        "Labels": {"com.docker.compose.project.working_dir": folder},
        "Ports": [{"IP": "0.0.0.0", "PrivatePort": 5432, "PublicPort": 15432, "Type": "tcp"}],
    }]);
    docker.route("/version", Answer::json(r#"{"Version":"27.0.0"}"#));
    docker.route("/info", Answer::json(r#"{"NCPU":4}"#));
    docker.route("/containers/json", Answer::json(&list.to_string()));
    docker.route("/containers/", Answer::json("{}"));
    docker.route(
        &format!("/containers/{}/stop", &full[..12]),
        Answer::json(""),
    );
    let until = Instant::now() + Duration::from_secs(20);
    let found = loop {
        let running = rig.ok("running.list", json!({})).await;
        if let Some(row) = row_of(&running, 15432) {
            break row;
        }
        assert!(Instant::now() < until, "no container row: {running}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    assert_eq!(found["id"], format!("container:{}", &full[..12]), "{found}");
    assert_eq!(found["by"], "container");
    assert_eq!(found["session_id"], id.as_str());
    assert_eq!(
        found["container"],
        json!({"name": "shop-db", "image": "postgres:16.4"})
    );
    assert_eq!(
        found["ports"],
        json!([{"port": 15432, "address": "0.0.0.0", "open_to_network": true}])
    );
    // Listing only reads.
    assert!(docker.asked().iter().all(|r| r.starts_with("GET ")));
    let error = rig
        .err("running.stop", json!({"id": "container:ffffffffffff"}))
        .await;
    assert_eq!(error.0, -32001, "{error:?}");
    rig.ok("running.stop", json!({"id": found["id"]})).await;
    let posts: Vec<String> = docker
        .asked()
        .into_iter()
        .filter(|r| !r.starts_with("GET "))
        .collect();
    assert_eq!(
        posts,
        [format!("POST /containers/{}/stop HTTP/1.1", &full[..12])]
    );
}

#[tokio::test]
async fn a_process_that_is_no_row_is_not_stopped() {
    let mut rig = plain_rig().await;
    let (id, folder) = agent(&mut rig).await;
    let mut quiet = server(&rig, &folder, Some(&id), &["STAND_IN_QUIET"]);
    let start = switchyard_proto::sweep::own_processes()
        .into_iter()
        .find(|p| p.0 == quiet.pid)
        .unwrap()
        .2;
    let row = format!("local:{}:{start}", quiet.pid);
    let error = rig
        .err("running.stop", json!({"id": row, "force": true}))
        .await;
    assert_eq!(error.0, -32001, "{error:?}");
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(quiet.alive());
}

#[tokio::test]
async fn a_process_of_another_user_is_refused_in_the_systems_words() {
    // SAFETY: getuid has no preconditions.
    if unsafe { libc::getuid() } == 0 {
        return;
    }
    let mut rig = plain_rig().await;
    let error = rig.err("running.stop", json!({"id": "local:1:0"})).await;
    assert_eq!(error.0, -32005, "{error:?}");
    assert!(error.1.contains("not permitted"), "{error:?}");
}

#[tokio::test]
async fn a_mark_of_an_agent_this_core_never_had_is_not_listed() {
    let mut rig = plain_rig().await;
    let (id, folder) = agent(&mut rig).await;
    rig.ok("sessions.finish", json!({"id": id})).await;
    rig.ok("sessions.remove", json!({"ids": [id]})).await;
    // Both are started after the removal, which ends what the agent left.
    let elsewhere = rig.root.clone();
    let removed = server(&rig, &elsewhere, Some(&id), &[]);
    let strange = "0b9e6c1a-5f0e-4a43-9d55-2f1f0d0a7b11";
    let never = server(&rig, &folder, Some(strange), &[]);
    let list = rig.ok("running.list", json!({})).await;
    let of_removed = row_of(&list, removed.port).unwrap_or_else(|| panic!("no row: {list}"));
    assert_eq!(of_removed["session_id"], id.as_str());
    assert!(row_of(&list, never.port).is_none(), "{list}");
}

/// Reading what runs takes as long as the slowest computer or Docker: an agent can change its
/// state meanwhile, and what is told afterwards must not be the state from before.
#[tokio::test]
async fn a_slow_look_tells_no_state_from_before_it() {
    let docker = FakeDocker::start();
    let config = common::docker_config(&docker, Duration::from_secs(60), Duration::from_secs(60));
    let mut rig = rig_with(|c| c.docker = config).await;
    let (id, folder) = agent(&mut rig).await;
    rig.event(&id, "UserPromptSubmit", json!({"prompt": "x"}))
        .await;
    let container = |ports: Value| {
        let list = json!([{
            "Id": "cd".repeat(32), "Names": ["/shop-db"], "Image": "postgres:16.4",
            "State": "running", "Ports": ports,
            "Labels": {"com.docker.compose.project.working_dir": folder},
        }]);
        Answer::json(&list.to_string())
    };
    let port = json!([{"IP": "127.0.0.1", "PrivatePort": 5432, "PublicPort": 15432,
        "Type": "tcp"}]);
    docker.route("/version", Answer::json(r#"{"Version":"27.0.0"}"#));
    docker.route("/info", Answer::json(r#"{"NCPU":4}"#));
    docker.route("/containers/json", container(port));
    docker.route("/containers/", Answer::json("{}"));
    let until = Instant::now() + Duration::from_secs(20);
    loop {
        let running = rig.ok("running.list", json!({})).await;
        if row_of(&running, 15432).is_some() {
            break;
        }
        assert!(Instant::now() < until, "no container row: {running}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    let mut apps = Client::connect(&rig.cfg.socket_path).await;
    apps.call(1, "events.subscribe", Value::Null).await;
    // The port is gone, so the agent's count changes; Docker takes a while to say so.
    let slow = Duration::from_millis(1500);
    docker.route("/containers/json", container(json!([])).after(slow));
    let asked = docker.asked().len();
    let mut looker = Client::connect(&rig.cfg.socket_path).await;
    looker.send(2, "running.list", json!({})).await;
    while !docker.asked()[asked..]
        .iter()
        .any(|r| r.contains("/containers/json"))
    {
        assert!(Instant::now() < until, "Docker was not asked");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    rig.event(
        &id,
        "Notification",
        json!({"notification_type": "permission_prompt"}),
    )
    .await;
    assert_eq!(rig.session(&id).await["state"], "waiting_on_me");
    looker.recv().await.unwrap();

    let mut states = Vec::new();
    let quiet = Duration::from_secs(2);
    while let Ok(Some(line)) = tokio::time::timeout(quiet, apps.recv_forever()).await {
        let told = &line["params"];
        if told["type"] == "session_changed" && told["data"]["id"] == id.as_str() {
            states.push(told["data"]["state"].as_str().unwrap().to_string());
        }
    }
    let waited = states.iter().position(|s| s == "waiting_on_me");
    let waited = waited.unwrap_or_else(|| panic!("never told that it waits: {states:?}"));
    assert!(
        states[waited..].iter().all(|s| s == "waiting_on_me"),
        "an older state was told afterwards: {states:?}"
    );
    assert!(
        states.len() > waited + 1,
        "the count was not told: {states:?}"
    );
}
