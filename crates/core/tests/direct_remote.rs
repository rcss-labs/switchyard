//! Directly run agents on another computer: the real Core and the real Runner, with a fake ssh.

mod common;

use common::direct::{id_of, rig_with, with_secret, RemoteHost, Rig, MARKER_SECRET};
use common::Client;
use serde_json::{json, Value};
use std::time::Duration;
use switchyard_proto::error_code;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

async fn remote() -> (Rig, RemoteHost) {
    let mut host = None;
    let mut rig = rig_with(|c| {
        let root = c.home.parent().unwrap().to_path_buf();
        c.ssh_binary = RemoteHost::ssh(&root);
        host = Some(RemoteHost::start(&root, "/usr/bin/false"));
        with_secret(c);
    })
    .await;
    rig.add_host("box").await;
    (rig, host.unwrap())
}

struct Running {
    id: String,
    run_id: String,
    generation: u64,
    launch: Value,
    /// The connection of the `yard run` here.
    _here: Client,
    /// The connection of the `yard run --host` there.
    there: Client,
    cli: std::process::Child,
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.cli.kill();
        let _ = self.cli.wait();
    }
}

async fn ok(c: &mut Client, method: &str, params: Value) -> Value {
    let r = c.call(1, method, params).await;
    assert!(r.get("error").is_none(), "{method}: {r}");
    r["result"].clone()
}

/// An agent on the other computer, started as both sides of `yard run` would.
async fn running(rig: &mut Rig, host: &RemoteHost) -> Running {
    let s = rig
        .scratch(json!({"host": "box", "first_prompt": "x", "policy": "with-secret"}))
        .await;
    let id = id_of(&s);
    let mut here = Client::connect(&rig.cfg.socket_path).await;
    let ssh = ok(&mut here, "runs.claim", json!({"session_id": id})).await;
    assert_eq!(ssh["kind"], "ssh", "{ssh}");
    let argv: Vec<&str> = ssh["argv"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a.as_str().unwrap())
        .collect();
    assert_eq!(argv[argv.len() - 3..], ["run", "--host", &id]);
    assert!(!ssh.to_string().contains(MARKER_SECRET), "no secret here");

    let mut there = host.run_socket().await;
    let launch = ok(&mut there, "runs.claim", json!({"session_id": id})).await;
    // Its own process stands for ssh here and for the CLI there.
    let cli = std::process::Command::new("sleep")
        .arg("60")
        .spawn()
        .unwrap();
    let started = json!({"run_id": launch["run_id"], "pid": cli.id(), "pgid": cli.id(),
        "process_start_time": common::direct::start_time(cli.id())});
    ok(&mut here, "runs.started", started.clone()).await;
    ok(&mut there, "runs.started", started).await;
    Running {
        id,
        run_id: launch["run_id"].as_str().unwrap().into(),
        generation: launch["generation"].as_u64().unwrap(),
        launch,
        _here: here,
        there,
        cli,
    }
}

async fn told_to_stop(c: &mut Client, within: Duration) -> bool {
    match tokio::time::timeout(within, c.recv_forever()).await {
        Ok(Some(line)) => line["method"] == "stop",
        Ok(None) => panic!("the Runner closed the connection"),
        Err(_) => false,
    }
}

#[tokio::test]
async fn a_remote_agent_gets_the_environment_of_its_own_computer() {
    let (mut rig, host) = remote().await;
    let run = running(&mut rig, &host).await;
    let env = &run.launch["env"];
    assert_eq!(env["HOME"], host.home.display().to_string(), "{env}");
    assert_eq!(env["MARKER_TOKEN"], MARKER_SECRET);
    assert_eq!(env["SWITCHYARD_SESSION_ID"], run.id);
    assert!(env["PATH"].as_str().unwrap().contains("/usr/bin"));
    let here = rig.cfg.data_dir.parent().unwrap().join("agents");
    assert!(!env.to_string().contains(&here.display().to_string()));
}

#[tokio::test]
async fn a_host_can_only_adopt_a_run_core_knows_there() {
    let (mut rig, host) = remote().await;
    let run = running(&mut rig, &host).await;
    // An agent of this computer, which the other one has no business with.
    let local = rig.scratch(json!({"first_prompt": "x"})).await;
    let yard = rig.yard(&id_of(&local)).await;

    let adopt = |session: &str, run_id: &str, generation: u64| {
        json!({"session_id": session, "run_id": run_id, "generation": generation,
               "pid": run.cli.id(), "pgid": run.cli.id(), "process_start_time": 7})
    };
    let mut other = host.run_socket().await;
    let launch = yard.launch();
    for (params, code) in [
        (
            adopt(&id_of(&local), &launch.run_id, launch.generation),
            error_code::NOT_FOUND,
        ),
        (adopt("nobody", "r", 1), error_code::NOT_FOUND),
    ] {
        let r = other.call(1, "runs.adopt", params.clone()).await;
        assert_eq!(r["error"]["code"], code, "{params}: {r}");
    }
    // The Runner lost its connection and its memory: Core decides.
    let mut host = host;
    host.stop_runner().await;
    rig.wait_host("box", "disconnected").await;
    host.start_runner();
    rig.wait_host("box", "connected").await;
    let mut again = host.run_socket().await;
    for wrong in [
        adopt(&run.id, "another-run", run.generation),
        adopt(&run.id, &run.run_id, run.generation + 1),
    ] {
        let r = again.call(1, "runs.adopt", wrong.clone()).await;
        assert_eq!(r["error"]["code"], error_code::CONFLICT, "{wrong}: {r}");
    }
    ok(
        &mut again,
        "runs.adopt",
        adopt(&run.id, &run.run_id, run.generation),
    )
    .await;
    // What the other computer says about its processes is not what runs here.
    let kept = std::fs::read_to_string(rig.cfg.data_dir.join(format!("runs/{}.json", run.id)));
    let kept: Value = serde_json::from_str(&kept.unwrap()).unwrap();
    assert_ne!(kept["run"]["process"]["start"], 7, "{kept}");
}

#[tokio::test]
async fn a_core_restart_does_not_stop_the_agents_of_a_host() {
    let (mut rig, host) = remote().await;
    let mut run = running(&mut rig, &host).await;
    rig.stop_core().await;
    rig.start_core().await;
    rig.wait_host("box", "connected").await;
    // The same Core for the Runner, and the run is one it knows (this side is gone in this test,
    // so Core gives the run up when nobody adopts it here; the host is not told to stop).
    assert!(!told_to_stop(&mut run.there, Duration::from_millis(800)).await);
}

#[tokio::test]
async fn a_host_can_be_checked_and_what_was_found_is_remembered() {
    let (mut rig, mut host) = remote().await;
    host.install(
        "claude",
        r#"case "$1" in --version) echo "2.1.0 (Claude Code)";; auth) echo '{"loggedIn": true}';; esac"#,
    );
    let v = rig.ok("hosts.check", json!({"name": "box"})).await;
    assert_eq!((&v["host"], &v["connected"]), (&json!("box"), &json!(true)));
    assert_eq!(v["clis"][0]["agent"], "claude", "{v}");
    assert_eq!(v["clis"][0]["version"], "2.1.0");
    assert_eq!(v["clis"][0]["logged_in"], true);
    assert_eq!(
        (&v["clis"][1]["agent"], &v["clis"][1]["found"]),
        (&json!("codex"), &json!(false))
    );

    host.stop_runner().await;
    rig.wait_host("box", "disconnected").await;
    let later = rig.ok("hosts.check", json!({"name": "box"})).await;
    assert_eq!(later["connected"], false);
    assert_eq!(later["clis"], v["clis"], "found earlier");

    let local = rig.ok("hosts.check", json!({"name": "local"})).await;
    assert_eq!(local["connected"], true);
    // This computer's own choice of the program counts.
    assert_eq!(
        local["clis"][0]["path"],
        rig.cfg.claude_executable.clone().unwrap()
    );
    assert_eq!(
        rig.err("hosts.check", json!({"name": "nobody"})).await.0,
        error_code::NOT_FOUND
    );
}

/// A Runner from before direct runs. Returns the protocols Core asked for.
fn old_runner(host: &RemoteHost) -> std::sync::Arc<std::sync::Mutex<Vec<u64>>> {
    let listener = tokio::net::UnixListener::bind(host.run_dir.join("control.sock")).unwrap();
    let asked = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = asked.clone();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let seen = seen.clone();
            tokio::spawn(async move {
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

#[tokio::test]
async fn an_older_runner_is_shown_as_needing_an_update() {
    let (mut rig, mut host) = remote().await;
    host.stop_runner().await;
    rig.wait_host("box", "disconnected").await;
    old_runner(&host);
    let shown = rig.wait_host("box", "needs_update").await;
    assert_eq!(shown["daemon_version"], "0.1.1");
    let check = rig.ok("hosts.check", json!({"name": "box"})).await;
    assert_eq!(check["connected"], false, "{check}");
    // An agent for it is not started, and the owner reads why.
    let s = rig
        .scratch(json!({"host": "box", "first_prompt": "x"}))
        .await;
    assert_eq!(s["state"], "failed", "{s}");
    assert!(
        s["failure_reason"]
            .as_str()
            .unwrap_or_default()
            .contains("Update Switchyard on box"),
        "{s}"
    );
}

#[tokio::test]
async fn with_the_switch_off_core_talks_to_hosts_as_before() {
    let mut host = None;
    let mut rig = rig_with(|c| {
        let root = c.home.parent().unwrap().to_path_buf();
        c.direct_terminal = false;
        c.tmux_binary = Some("/usr/bin/false".into());
        c.ssh_binary = RemoteHost::ssh(&root);
        host = Some(RemoteHost::start(&root, "/usr/bin/false"));
    })
    .await;
    let mut host = host.unwrap();
    host.stop_runner().await;
    let asked = old_runner(&host);
    // An older Runner still does everything this Core asks of it.
    rig.add_host("box").await;
    assert_eq!(asked.lock().unwrap().first(), Some(&1));
}
