//! `updates.*` against a small release server and a stand-in for the root helper.

mod common;

use base64::Engine as _;
use common::{private_tempdir, Client};
use ring::signature::{Ed25519KeyPair, KeyPair};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use switchyard_core::app::{self, CoreHandle};
use switchyard_core::config::CoreConfig;
use switchyard_core::engine::updates::{Elevate, UpdateConfig};
use switchyard_intake::{FakeHttp, HttpResponse};
use switchyard_secrets::{Broker, SystemRunner};
use switchyard_store::Store;
use switchyard_update::target::Installed;
use switchyard_update::PublicKey;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const PACKAGE: &[u8] = &[7u8; 300_000];

type Files = Arc<Mutex<HashMap<String, Vec<u8>>>>;

/// Serves `files` by path and answers 404 for the rest.
async fn serve(files: Files) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let files = files.clone();
            tokio::spawn(async move {
                let mut request = Vec::new();
                let mut buf = [0u8; 1024];
                while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                    match stream.read(&mut buf).await {
                        Ok(n) if n > 0 => request.extend_from_slice(&buf[..n]),
                        _ => return,
                    }
                }
                let text = String::from_utf8_lossy(&request).into_owned();
                let path = text.split(' ').nth(1).unwrap_or("").to_string();
                let body = files.lock().unwrap().get(&path).cloned();
                let (status, body) = match body {
                    Some(b) => ("200 OK", b),
                    None => ("404 Not Found", Vec::new()),
                };
                let head = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(head.as_bytes()).await;
                let _ = stream.write_all(&body).await;
            });
        }
    });
    url
}

fn signer() -> Ed25519KeyPair {
    Ed25519KeyPair::from_seed_unchecked(&[3; 32]).unwrap()
}

/// Puts a signed release on the server; `package` is what the download really contains.
fn publish(files: &Files, version: &str, package: &[u8]) {
    let sha: String = ring::digest::digest(&ring::digest::SHA256, PACKAGE)
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let list = json!({
        "version": version,
        "notes": "# What is new",
        "url": "https://example.com/release",
        "packages": [{"target": "test", "file": "switchyard.pkg", "size": PACKAGE.len(), "sha256": sha}],
    })
    .to_string()
    .into_bytes();
    let signature = signer().sign(&list).as_ref().to_vec();
    let mut files = files.lock().unwrap();
    files.insert("/latest/download/update.json".into(), list);
    files.insert("/latest/download/update.json.sig".into(), signature);
    files.insert(
        format!("/download/v{version}/switchyard.pkg"),
        package.to_vec(),
    );
}

struct Rig {
    _dir: tempfile::TempDir,
    root: PathBuf,
    files: Files,
    client: Client,
    cfg: CoreConfig,
    _core: CoreHandle,
}

/// `helper`: body of the shell script that stands in for the root helper.
async fn rig(helper: &str, tweak: impl FnOnce(&mut CoreConfig)) -> Rig {
    use std::os::unix::fs::PermissionsExt;
    let dir = private_tempdir();
    let root = dir.path().to_path_buf();
    for d in ["home", "data", "run"] {
        std::fs::create_dir_all(root.join(d)).unwrap();
        std::fs::set_permissions(root.join(d), PermissionsExt::from_mode(0o700)).unwrap();
    }
    let helper_path = root.join("helper");
    std::fs::write(&helper_path, format!("#!/bin/sh\n{helper}\n")).unwrap();
    std::fs::set_permissions(&helper_path, PermissionsExt::from_mode(0o755)).unwrap();
    let files = Files::default();
    let key = base64::engine::general_purpose::STANDARD.encode(signer().public_key().as_ref());
    let mut cfg = CoreConfig {
        adopt_window: Duration::from_secs(5),
        offer_fresh: Duration::from_secs(30),
        clock_ahead: Default::default(),
        sweep: switchyard_core::config::sweep_session,
        home: root.join("home"),
        data_dir: root.join("data"),
        aws_config_file: root.join("home/.aws/config"),
        socket_path: root.join("run/core.sock"),
        yard_binary: "/usr/bin/true".into(),
        ssh_binary: "/usr/bin/ssh".into(),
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
        secret_timeout: Duration::from_secs(1),
        connector_check_timeout: Duration::from_secs(5),
        progress_interval: Duration::from_secs(2),
        tunnel_retry: Duration::from_millis(150),
        tunnel_wait: Duration::from_secs(20),
        monitor_interval: Duration::from_secs(3600),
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
            releases_url: serve(files.clone()).await,
            key: Some(PublicKey::from_base64(&key).unwrap()),
            current_version: "0.1.0".into(),
            installed: Ok(Installed {
                target: "test".into(),
                helper: helper_path,
            }),
            elevate: Elevate::None,
            first_check: Duration::from_secs(3600),
            check_interval: Duration::from_secs(3600),
            restart_wait: Duration::from_millis(50),
        },
    };
    tweak(&mut cfg);
    let core = start(&cfg).await;
    let client = Client::connect(&cfg.socket_path).await;
    Rig {
        _dir: dir,
        root,
        files,
        client,
        cfg,
        _core: core,
    }
}

async fn start(cfg: &CoreConfig) -> CoreHandle {
    let store = Arc::new(Store::open(cfg.db_path()).unwrap());
    let http = Arc::new(FakeHttp::new(|_| HttpResponse::json(200, &json!({}))));
    let broker = Arc::new(Broker::new(Arc::new(SystemRunner)));
    app::start(cfg.clone(), store, broker, http).await.unwrap()
}

impl Rig {
    async fn ok(&mut self, method: &str, params: Value) -> Value {
        let r = self.client.call(1, method, params).await;
        assert!(r.get("error").is_none(), "{method}: {r}");
        r["result"].clone()
    }

    /// Update events until the phase is idle again; the last one is the outcome.
    async fn events_until_idle(&mut self) -> Vec<Value> {
        let mut seen = Vec::new();
        loop {
            let line = self.client.recv().await.expect("connection closed");
            if line["params"]["type"] != "update_changed" {
                continue;
            }
            seen.push(line["params"]["data"].clone());
            if seen.last().unwrap()["phase"] == "idle" {
                return seen;
            }
        }
    }

    async fn update(&mut self, version: &str) -> Vec<Value> {
        self.ok("updates.check", Value::Null).await;
        self.ok("events.subscribe", Value::Null).await;
        let s = self
            .ok("updates.install", json!({"version": version}))
            .await;
        assert_eq!(s["phase"], "downloading");
        self.events_until_idle().await
    }
}

#[tokio::test]
async fn a_newer_release_is_offered_and_an_equal_one_is_not() {
    let mut rig = rig("exit 0", |_| {}).await;
    let s = rig.ok("updates.check", Value::Null).await;
    assert_eq!(s["available"], Value::Null, "no release yet: {s}");
    assert_eq!(s["error"], Value::Null, "{s}");

    publish(&rig.files, "0.1.0", PACKAGE);
    assert_eq!(
        rig.ok("updates.check", Value::Null).await["available"],
        Value::Null
    );

    publish(&rig.files, "0.10.0", PACKAGE);
    let s = rig.ok("updates.check", Value::Null).await;
    assert_eq!(s["current_version"], "0.1.0");
    assert_eq!(s["available"]["version"], "0.10.0");
    assert_eq!(s["available"]["size"], PACKAGE.len());
    assert_eq!(s["available"]["url"], "https://example.com/release");
    assert_eq!(s["blocker"], Value::Null);
}

#[tokio::test]
async fn update_now_downloads_and_hands_the_signed_files_to_the_helper() {
    let mut rig = rig("cp \"$1\" \"$2\" \"$3\" \"$(dirname \"$0\")/run/\"", |_| {}).await;
    publish(&rig.files, "0.2.0", PACKAGE);
    let events = rig.update("0.2.0").await;
    assert!(
        events.iter().any(|e| e["phase"] == "installing"),
        "{events:?}"
    );
    assert!(events.iter().any(|e| e["progress"] == 100), "{events:?}");
    let run = rig.root.join("run");
    assert_eq!(std::fs::read(run.join("switchyard.pkg")).unwrap(), PACKAGE);
    let list = std::fs::read(run.join("update.json")).unwrap();
    assert_eq!(
        list,
        rig.files.lock().unwrap()["/latest/download/update.json"]
    );
    // this Core was not replaced, which the owner must hear about
    let last = events.last().unwrap();
    assert!(
        last["error"].as_str().unwrap().contains("did not restart"),
        "{last}"
    );
    assert!(!rig.cfg.data_dir.join("updates").exists());
}

#[tokio::test]
async fn a_download_that_is_not_the_released_package_never_reaches_the_helper() {
    let mut rig = rig("touch \"$(dirname \"$0\")/run/ran\"", |_| {}).await;
    for bad in [
        vec![8u8; PACKAGE.len()],
        PACKAGE[1..].to_vec(),
        [PACKAGE, b"x"].concat(),
    ] {
        publish(&rig.files, "0.2.0", &bad);
        let events = rig.update("0.2.0").await;
        let last = events.last().unwrap();
        assert!(
            last["error"].as_str().unwrap().contains("damaged"),
            "{last}"
        );
        assert_eq!(last["available"]["version"], "0.2.0", "can be tried again");
    }
    assert!(!rig.root.join("run/ran").exists());
}

#[tokio::test]
async fn a_release_with_a_wrong_signature_is_not_offered() {
    let mut rig = rig("exit 0", |_| {}).await;
    publish(&rig.files, "0.2.0", PACKAGE);
    let sig = "/latest/download/update.json.sig".to_string();
    rig.files.lock().unwrap().insert(sig.clone(), vec![0; 64]);
    let s = rig.ok("updates.check", Value::Null).await;
    assert_eq!(s["available"], Value::Null);
    assert!(s["error"].as_str().unwrap().contains("verified"), "{s}");
    rig.files.lock().unwrap().remove(&sig);
    let s = rig.ok("updates.check", Value::Null).await;
    assert!(s["error"].as_str().unwrap().contains("not signed"), "{s}");
}

#[tokio::test]
async fn a_failed_install_says_why_and_can_be_tried_again() {
    let mut rig = rig(
        "echo 'switchyard-update-helper: disk full' >&2; exit 1",
        |_| {},
    )
    .await;
    publish(&rig.files, "0.2.0", PACKAGE);
    for _ in 0..2 {
        let events = rig.update("0.2.0").await;
        let last = events.last().unwrap();
        assert!(
            last["error"].as_str().unwrap().ends_with("disk full"),
            "{last}"
        );
        assert_eq!(last["available"]["version"], "0.2.0");
    }
}

#[tokio::test]
async fn only_the_version_on_screen_is_installed_and_only_once() {
    let mut rig = rig("sleep 1", |_| {}).await;
    publish(&rig.files, "0.2.0", PACKAGE);
    rig.ok("updates.check", Value::Null).await;
    let r = rig
        .client
        .call(2, "updates.install", json!({"version": "0.3.0"}))
        .await;
    assert_eq!(r["error"]["code"], -32005, "{r}");
    rig.ok("updates.install", json!({"version": "0.2.0"})).await;
    let r = rig
        .client
        .call(3, "updates.install", json!({"version": "0.2.0"}))
        .await;
    assert_eq!(r["error"]["code"], -32005, "{r}");
}

#[tokio::test]
async fn a_developer_build_shows_the_release_but_does_not_install_it() {
    let mut rig = rig("exit 0", |cfg| {
        cfg.updates.installed = Err("developer build".into());
    })
    .await;
    publish(&rig.files, "0.2.0", PACKAGE);
    let s = rig.ok("updates.check", Value::Null).await;
    assert_eq!(s["available"]["version"], "0.2.0");
    assert_eq!(s["blocker"], "developer build");
    let r = rig
        .client
        .call(2, "updates.install", json!({"version": "0.2.0"}))
        .await;
    assert_eq!(r["error"]["code"], -32005, "{r}");
}

#[tokio::test]
async fn background_checks_announce_a_version_once_and_can_be_turned_off() {
    let mut rig = rig("exit 0", |cfg| {
        cfg.updates.check_interval = Duration::from_millis(80);
        cfg.updates.first_check = Duration::from_millis(300);
    })
    .await;
    rig.ok("events.subscribe", Value::Null).await;
    publish(&rig.files, "0.2.0", PACKAGE);
    let mut notices = 0;
    let until = tokio::time::Instant::now() + Duration::from_millis(1500);
    while let Ok(Some(line)) = tokio::time::timeout_at(until, rig.client.recv()).await {
        if line["params"]["type"] == "notice" {
            assert_eq!(line["params"]["data"]["kind"], "update_available");
            notices += 1;
        }
    }
    assert_eq!(notices, 1);

    let mut settings = rig.ok("settings.get", Value::Null).await;
    assert_eq!(settings["check_for_updates"], true);
    settings["check_for_updates"] = json!(false);
    rig.ok("settings.save", json!({"settings": settings})).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    publish(&rig.files, "0.3.0", PACKAGE);
    tokio::time::sleep(Duration::from_millis(400)).await;
    let s = rig.ok("updates.status", Value::Null).await;
    assert_eq!(s["available"]["version"], "0.2.0", "it stopped looking");
    let s = rig.ok("updates.check", Value::Null).await;
    assert_eq!(s["available"]["version"], "0.3.0", "asking still works");

    // remembered on disk, so a restart does not announce it again
    let seen = std::fs::read_to_string(rig.cfg.data_dir.join("update-announced"));
    assert_eq!(seen.unwrap(), "0.3.0");
}

// ---- agents that run directly (docs/api.md, "Updates") ----

#[tokio::test]
async fn an_update_asks_before_it_stops_agents_and_gives_them_back_when_it_fails() {
    use common::direct::{until, App};
    // Notes whether the agent still ran when the installer started, then is cancelled.
    let helper = r#"d="$(dirname "$0")/run"; touch "$d/ran"
kill -0 "$(cat "$d/pid")" 2>/dev/null && touch "$d/agent-was-there"
echo 'switchyard-update-helper: disk full' >&2; exit 1"#;
    let mut rig = rig(helper, |cfg| {
        cfg.claude_executable = common::direct::config(&cfg.home).claude_executable;
    })
    .await;
    publish(&rig.files, "0.2.0", PACKAGE);
    rig.ok("updates.check", Value::Null).await;
    let app = App::open(&rig.cfg, "app", None).await;
    let mut ids = Vec::new();
    for name in ["Busy one", "Idle one"] {
        let s = rig
            .ok(
                "sessions.create",
                json!({"workspace": {"kind": "scratch"}, "name": name, "first_prompt": "x"}),
            )
            .await;
        let id = s["id"].as_str().unwrap().to_string();
        app.hosts(&id).await;
        rig.ok(
            "hook.event",
            json!({"session_id": id, "event": "UserPromptSubmit", "payload": {"prompt": "x"}}),
        )
        .await;
        ids.push(id);
    }
    rig.ok(
        "hook.event",
        json!({"session_id": ids[1], "event": "Stop", "payload": {}}),
    )
    .await;
    let pid = app.with_yard(&ids[0], |y| *y.pid.lock().unwrap());
    std::fs::write(rig.root.join("run/pid"), pid.to_string()).unwrap();

    for params in [
        json!({"version": "0.2.0"}),
        json!({"version": "0.2.0", "stop_agents": false}),
    ] {
        let r = rig.client.call(2, "updates.install", params).await;
        assert_eq!(r["error"]["code"], -32005, "{r}");
        let why = r["error"]["message"].as_str().unwrap();
        assert!(
            why.contains("Busy one") && !why.contains("Idle one"),
            "{why}"
        );
    }
    assert_eq!(rig.ok("updates.status", Value::Null).await["phase"], "idle");

    rig.ok("events.subscribe", Value::Null).await;
    rig.ok(
        "updates.install",
        json!({"version": "0.2.0", "stop_agents": true}),
    )
    .await;
    let mut causes = Vec::new();
    let mut error = String::new();
    while error.is_empty() {
        let line = rig.client.recv().await.unwrap();
        let data = &line["params"]["data"];
        match line["params"]["type"].as_str() {
            Some("session_changed") => causes.push(data["interruption"]["cause"].clone()),
            Some("update_changed") if data["phase"] == "idle" => {
                error = data["error"].as_str().unwrap().to_string()
            }
            _ => {}
        }
    }
    assert!(error.ends_with("disk full"), "{error}");
    assert!(causes.contains(&json!("update")), "{causes:?}");
    assert!(rig.root.join("run/ran").exists());
    assert!(!rig.root.join("run/agent-was-there").exists());
    for id in &ids {
        assert_eq!(app.with_yard(id, |y| y.starts()), 1);
        until("the agent is given back", || {
            app.wanted().iter().filter(|w| *w == id).count() == 2
        })
        .await;
    }

    // An app may also stop the agents itself and install then. They are given back as well, when
    // the install fails and when it is refused at once.
    for (version, times) in [("0.2.0", 3), ("9.9.9", 4)] {
        for id in &ids {
            until("it runs again", || {
                let yards = app.yards.lock().unwrap();
                yards.iter().any(|(of, y)| of == id && y.is_live())
            })
            .await;
        }
        app.stop_for_update();
        for id in &ids {
            until("it is stopped", || {
                let yards = app.yards.lock().unwrap();
                !yards.iter().any(|(of, y)| of == id && y.is_live())
            })
            .await;
        }
        let r = rig
            .client
            .call(3, "updates.install", json!({"version": version}))
            .await;
        assert_eq!(r.get("error").is_some(), version == "9.9.9", "{r}");
        for id in &ids {
            until("the agent is given back", || {
                app.wanted().iter().filter(|w| *w == id).count() == times
            })
            .await;
        }
    }
}
