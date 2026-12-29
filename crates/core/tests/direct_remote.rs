//! Directly run agents on another computer: the real Core and the real Runner, with a fake ssh.

mod common;

use common::direct::{
    created_for, id_of, old_runner, rig_on, rig_with, with_secret, RemoteHost, Rig, DOING,
    MARKER_SECRET,
};
use common::yumdrake::{self, AGENTS, OWNERS, SERVER};
use common::Client;
use serde_json::{json, Value};
use std::os::unix::fs::PermissionsExt;
use std::time::Duration;
use switchyard_core::engine::YumdrakeGap;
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
    here: Client,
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
        .scratch(json!({"host": "box", "first_prompt": "x"}))
        .await;
    started(rig, host, &id_of(&s)).await
}

/// Both sides of `yard run` for an agent that waits for a terminal.
async fn started(rig: &Rig, host: &RemoteHost, id: &str) -> Running {
    let here = Client::connect(&rig.cfg.socket_path).await;
    started_in(host, id, here).await
}

/// As [`started`], in the terminal that holds the connection `here`.
async fn started_in(host: &RemoteHost, id: &str, mut here: Client) -> Running {
    let ssh = ok(&mut here, "runs.claim", json!({"session_id": id})).await;
    assert_eq!(ssh["kind"], "ssh", "{ssh}");
    let argv: Vec<&str> = ssh["argv"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a.as_str().unwrap())
        .collect();
    assert_eq!(argv[argv.len() - 3..], ["run", "--host", id]);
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
        id: id.to_string(),
        run_id: launch["run_id"].as_str().unwrap().into(),
        generation: launch["generation"].as_u64().unwrap(),
        launch,
        here,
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
    assert_eq!(env["HOME"], host.home.display().to_string());
    assert_eq!(env["MARKER_TOKEN"], MARKER_SECRET);
    assert_eq!(env["SWITCHYARD_SESSION_ID"], run.id);
    assert!(env["PATH"].as_str().unwrap().contains("/usr/bin"));
    let socket = host.run_dir.join("agent.sock").display().to_string();
    assert_eq!(env["SWITCHYARD_SOCKET"], socket);
}

#[tokio::test]
async fn an_event_of_an_agent_on_a_host_is_taken() {
    let (mut rig, host) = remote().await;
    let run = running(&mut rig, &host).await;
    // The hook there takes the run from its environment, `yard run` there from its launch.
    let of_hook = run.launch["env"]["SWITCHYARD_RUN_ID"].clone();
    let of_reporter = run.launch["run_id"].clone();
    let mut relay = Client::connect(&host.run_dir.join("agent.sock")).await;
    for (run_id, event, state) in [
        (&of_hook, "Stop", "waiting_on_me"),
        (&of_reporter, "UserPromptSubmit", "running"),
    ] {
        let params = json!({"session_id": run.id, "event": event, "payload": {}, "run_id": run_id});
        ok(&mut relay, "hook.event", params).await;
        assert_eq!(rig.session(&run.id).await["state"], state, "{event}");
    }
}

/// A Core with both Yumdrake logins for `server`, and a host.
async fn remote_with_yumdrake(server: &str) -> (Rig, RemoteHost) {
    let (_, services) = yumdrake::Stand::new();
    let mut host = None;
    let mut rig = rig_on(
        |c| {
            let root = c.home.parent().unwrap().to_path_buf();
            c.ssh_binary = RemoteHost::ssh(&root);
            host = Some(RemoteHost::start(&root, "/usr/bin/false"));
            with_secret(c);
        },
        Some(services),
    )
    .await;
    rig.add_host("box").await;
    rig.connect_yumdrake("yumdrake", server, OWNERS).await;
    rig.connect_yumdrake("yumdrake_agents", server, AGENTS)
        .await;
    (rig, host.unwrap())
}

#[tokio::test]
async fn an_agent_on_a_host_gets_its_own_yumdrake_login() {
    let (mut rig, host) = remote_with_yumdrake(SERVER).await;
    let run = running(&mut rig, &host).await;
    let env = &run.launch["env"];
    assert_eq!(env["YUMDRAKE_SERVER"], SERVER);
    assert_eq!(env["YUMDRAKE_TOKEN"], AGENTS);
    assert!(!run.launch.to_string().contains(OWNERS));
    // What Core tells the Runner about the two is not the agent's to see.
    assert!(env.get("SWITCHYARD_YUMDRAKE_PAIR").is_none());
}

#[tokio::test]
async fn a_localhost_server_is_not_given_to_agents_on_a_host() {
    let (mut rig, host) = remote_with_yumdrake("http://localhost:8080").await;
    let run = running(&mut rig, &host).await;
    let env = &run.launch["env"];
    assert!(env.get("YUMDRAKE_SERVER").is_none());
    assert!(env.get("YUMDRAKE_TOKEN").is_none());

    let here = rig.scratch(json!({"first_prompt": "x"})).await;
    let launch = rig.yard(&id_of(&here)).await.launch();
    assert_eq!(launch.env["YUMDRAKE_TOKEN"], AGENTS);
}

/// Neither variable, nor the marker. Values are never printed.
fn assert_no_yumdrake(launch: &Value) {
    for name in [
        "YUMDRAKE_SERVER",
        "YUMDRAKE_TOKEN",
        "SWITCHYARD_YUMDRAKE_PAIR",
    ] {
        assert!(launch["env"].get(name).is_none(), "{name}");
    }
}

#[tokio::test]
async fn a_resumed_agent_on_a_host_gets_its_own_yumdrake_login_again() {
    let (mut rig, host) = remote_with_yumdrake(SERVER).await;
    let conversations = host.home.join(".claude/projects/fake");
    std::fs::create_dir_all(&conversations).unwrap();
    let mut run = running(&mut rig, &host).await;
    let id = run.id.clone();
    rig.make_it(&id, "idle").await;
    std::fs::write(conversations.join(format!("{id}.jsonl")), "{}\n").unwrap();
    let exit = json!({"session_id": id, "run_id": run.run_id, "cause": "terminal_closed",
                      "exit_code": 0});
    ok(&mut run.here, "runs.exited", exit.clone()).await;
    ok(&mut run.there, "runs.exited", exit).await;
    drop(run);
    rig.wait_terminal(&id, "none").await;

    let again = started(&rig, &host, &id).await;
    let argv = again.launch["argv"].as_array().unwrap();
    assert!(argv.contains(&json!("--resume")));
    let env = &again.launch["env"];
    assert_eq!(env["YUMDRAKE_SERVER"], SERVER);
    assert_eq!(env["YUMDRAKE_TOKEN"], AGENTS);
    assert!(env.get("SWITCHYARD_YUMDRAKE_PAIR").is_none());
    assert!(!again.launch.to_string().contains(OWNERS));
}

#[tokio::test]
async fn agents_of_a_runner_that_does_not_know_the_marker_get_neither_variable() {
    let (mut rig, mut host) = remote_with_yumdrake(SERVER).await;
    host.stop_runner().await;
    rig.wait_host_down("box").await;
    host.version = Some("0.1.1".into());
    host.start_runner();
    rig.wait_host("box", "connected").await;
    let run = running(&mut rig, &host).await;
    assert_no_yumdrake(&run.launch);
}

async fn tools_of(rig: &mut Rig, id: &str) -> Value {
    for _ in 0..600 {
        let t = rig.ok("sessions.toolbox", json!({"id": id})).await;
        if t["state"] != "reading" {
            return t;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("the tools are not read");
}

#[tokio::test]
async fn a_host_whose_shell_sets_one_variable_keeps_it_and_gets_neither_of_ours() {
    let (mut rig, mut host) = remote_with_yumdrake(SERVER).await;
    let shell = host.home.join("shell");
    std::fs::write(
        &shell,
        "#!/bin/sh\nexport YUMDRAKE_SERVER=https://theirs.example.com\n\
         for last; do :; done\neval \"$last\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&shell, std::fs::Permissions::from_mode(0o755)).unwrap();
    host.stop_runner().await;
    rig.wait_host_down("box").await;
    host.shell = Some(shell);
    host.start_runner();
    rig.wait_host("box", "connected").await;

    let run = running(&mut rig, &host).await;
    let env = &run.launch["env"];
    assert_eq!(env["YUMDRAKE_SERVER"], "https://theirs.example.com");
    assert!(env.get("YUMDRAKE_TOKEN").is_none());
    assert!(env.get("SWITCHYARD_YUMDRAKE_PAIR").is_none());

    // The environment view says whose the variable is, also after a restart of Core.
    for restarted in [false, true] {
        if restarted {
            rig.stop_core().await;
            rig.start_core().await;
            rig.wait_host("box", "connected").await;
        }
        let view = tools_of(&mut rig, &run.id).await;
        let rows: Vec<(&str, &str)> = view["variables"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| Some((v["name"].as_str()?, v["source"].as_str()?)))
            .filter(|(name, _)| name.starts_with("YUMDRAKE_"))
            .collect();
        assert_eq!(
            rows,
            [("YUMDRAKE_SERVER", "from your shell")],
            "restarted: {restarted}"
        );
    }
}

#[tokio::test]
async fn a_host_that_is_not_connected_is_not_called_old() {
    let (mut rig, mut host) = remote_with_yumdrake(SERVER).await;
    host.stop_runner().await;
    rig.wait_host_down("box").await;
    let engine = &rig.core.as_ref().unwrap().engine;
    // The gap only: the answer beside it holds the token where there is one.
    let gap = engine.yumdrake_env("box").await.gap;
    assert_eq!(gap, Some(YumdrakeGap::NotConnected));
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

#[tokio::test]
async fn an_older_runner_is_shown_as_needing_an_update() {
    let (mut rig, mut host) = remote().await;
    host.stop_runner().await;
    rig.wait_host("box", "disconnected").await;
    old_runner(&host);
    let shown = rig.wait_host("box", "needs_update").await;
    assert_eq!(shown["daemon_version"], "0.1.1");
    // The apps only show this; it is the exact command for the owner to copy.
    assert_eq!(
        shown["update_command"], "yard host add box u@box",
        "{shown}"
    );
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
            .contains("Update Switchyard on box")
            && s["failure_reason"]
                .as_str()
                .unwrap_or_default()
                .contains("yard host add box u@box"),
        "{s}"
    );
}

/// The same table as for local agents (`every_agent_comes_back_after_...` in direct.rs).
async fn all_come_back_after(cause: &str, everything: &[&'static str]) {
    let (mut rig, host) = remote().await;
    let conversations = host.home.join(".claude/projects/fake");
    std::fs::create_dir_all(&conversations).unwrap();
    let mut agents = Vec::new();
    for &doing in everything {
        let mut ask = created_for(doing);
        ask["host"] = json!("box");
        let id = id_of(&rig.scratch(ask).await);
        let run = started(&rig, &host, &id).await;
        rig.make_it(&id, doing).await;
        if doing != "unused" {
            std::fs::write(conversations.join(format!("{id}.jsonl")), "{}\n").unwrap();
        }
        agents.push((doing, run));
    }
    let stopping = ["app_quit", "update"].contains(&cause).then(|| {
        let socket = rig.cfg.socket_path.clone();
        let reason = cause.to_string();
        tokio::spawn(async move {
            let mut app = Client::connect(&socket).await;
            ok(&mut app, "runs.stop_all", json!({"reason": reason})).await
        })
    });
    for (_, run) in &mut agents {
        let reported = match cause {
            "app_quit" | "update" => {
                assert!(told_to_stop(&mut run.here, Duration::from_secs(10)).await);
                "stopped"
            }
            other => other,
        };
        // ssh ends with 255 when its connection is lost.
        let exit = json!({"session_id": run.id, "run_id": run.run_id, "cause": reported,
                          "exit_code": if cause == "connection" { 255 } else { 0 }});
        ok(&mut run.here, "runs.exited", exit).await;
        // The other side sees its terminal close, whatever the reason was, and its CLI may end
        // cleanly. That report comes second and changes nothing.
        let late = json!({"session_id": run.id, "run_id": run.run_id, "exit_code": 0,
                          "cause": "terminal_closed"});
        ok(&mut run.there, "runs.exited", late).await;
    }
    if let Some(stopping) = stopping {
        assert_eq!(stopping.await.unwrap()["remaining"], 0);
    }
    for (doing, run) in &agents {
        rig.check_cut_off(&run.id, doing, cause, false).await;
    }
    let mut to_come: Vec<(&str, String)> =
        agents.iter().map(|(d, run)| (*d, run.id.clone())).collect();
    drop(agents); // their connections too

    let mut app = Client::connect(&rig.cfg.socket_path).await;
    ok(&mut app, "events.subscribe", Value::Null).await;
    ok(
        &mut app,
        "terminals.register",
        json!({"client_id": "after"}),
    )
    .await;
    // Offers made before the subscription are asked for again; so nothing is missed.
    let mut back = Vec::new();
    while !to_come.is_empty() {
        let line = tokio::time::timeout(Duration::from_secs(60), app.recv_forever())
            .await
            .unwrap_or_else(|_| panic!("never came back: {to_come:?}"))
            .unwrap();
        if line["params"]["type"] != "terminal_wanted" {
            continue;
        }
        let id = line["params"]["data"]["session_id"].as_str().unwrap();
        let Some(at) = to_come.iter().position(|(_, of)| of == id) else {
            continue;
        };
        let (doing, id) = to_come.remove(at);
        let run = started(&rig, &host, &id).await;
        rig.event(&id, "SessionStart", json!({})).await;
        rig.check_cut_off(&id, doing, cause, true).await;
        let resumes = run.launch["argv"].to_string().contains("--resume");
        assert_eq!(resumes, doing != "unused", "{doing}");
        back.push(run);
    }
}

#[tokio::test]
async fn every_remote_agent_comes_back_after_the_app_quit() {
    all_come_back_after("app_quit", &DOING).await;
}

#[tokio::test]
async fn every_remote_agent_comes_back_after_its_terminal_closed() {
    all_come_back_after("terminal_closed", &DOING).await;
}

#[tokio::test]
async fn every_remote_agent_comes_back_after_the_connection_was_lost() {
    all_come_back_after("connection", &DOING).await;
}

#[tokio::test]
async fn an_idle_remote_agent_comes_back_after_an_update() {
    all_come_back_after("update", &["idle"]).await;
}

/// This computer restarts: Core, the app and ssh are gone, the other computer runs on.
#[tokio::test]
async fn an_idle_remote_agent_comes_back_after_a_reboot() {
    let (mut rig, host) = remote().await;
    let run = idle_agent(&mut rig, &host).await;
    let id = run.id.clone();
    rig.stop_core().await;
    drop(run);
    rig.start_core().await;
    rig.wait_host("box", "connected").await;
    let s = rig
        .wait_for(&id, "over", |s| s.get("interruption").is_some())
        .await;
    // Either Core gives the run up, or the host reports first that its terminal closed.
    let cause = s["interruption"]["cause"].as_str().unwrap().to_string();
    assert!(
        ["unknown", "terminal_closed"].contains(&cause.as_str()),
        "{s}"
    );
    rig.check_cut_off(&id, "idle", &cause, false).await;

    let mut app = Client::connect(&rig.cfg.socket_path).await;
    ok(&mut app, "events.subscribe", Value::Null).await;
    ok(
        &mut app,
        "terminals.register",
        json!({"client_id": "after"}),
    )
    .await;
    loop {
        let line = tokio::time::timeout(Duration::from_secs(60), app.recv_forever()).await;
        let line = line.expect("it is offered again").unwrap();
        if line["params"]["type"] == "terminal_wanted" {
            break;
        }
    }
    let run = started(&rig, &host, &id).await;
    rig.event(&id, "SessionStart", json!({})).await;
    rig.check_cut_off(&id, "idle", &cause, true).await;
    assert!(run.launch["argv"].to_string().contains("--resume"));
}

#[tokio::test]
async fn a_core_crash_changes_nothing_for_an_idle_remote_agent() {
    let (mut rig, host) = remote().await;
    let mut run = idle_agent(&mut rig, &host).await;
    let was = rig.session(&run.id).await;
    rig.stop_core().await;
    rig.start_core().await;
    let mut here = Client::connect(&rig.cfg.socket_path).await;
    let adopt = json!({"session_id": run.id, "run_id": run.run_id, "generation": run.generation,
        "pid": run.cli.id(), "pgid": run.cli.id(),
        "process_start_time": common::direct::start_time(run.cli.id())});
    ok(&mut here, "runs.adopt", adopt).await;
    rig.wait_host("box", "connected").await;
    // Longer than the time in which a run can be adopted.
    assert!(!told_to_stop(&mut run.there, Duration::from_millis(1500)).await);
    let now = rig.session(&run.id).await;
    for field in ["state", "waiting_reason", "terminal", "interruption"] {
        assert_eq!(now[field], was[field], "{field}: {now}");
    }
}

async fn idle_agent(rig: &mut Rig, host: &RemoteHost) -> Running {
    let run = running(rig, host).await;
    rig.make_it(&run.id, "idle").await;
    let conversations = host.home.join(".claude/projects/fake");
    std::fs::create_dir_all(&conversations).unwrap();
    std::fs::write(conversations.join(format!("{}.jsonl", run.id)), "{}\n").unwrap();
    run
}

/// An agent that an earlier version ran in tmux on the other computer: no run was recorded.
/// `remains` is what the Runner there says about it after its update.
async fn after_an_update_from_tmux(remains: Option<&str>) -> (Rig, RemoteHost, String) {
    let (mut rig, mut host) = remote().await;
    let run = idle_agent(&mut rig, &host).await;
    let id = run.id.clone();
    rig.stop_core().await;
    drop(run);
    host.stop_runner().await;
    std::fs::remove_file(rig.cfg.data_dir.join(format!("runs/{id}.json"))).unwrap();
    let store = rig.store();
    let mut old = store.get_session(&id).unwrap().unwrap();
    old.tmux_target = format!("sy-{id}");
    old.terminal = switchyard_proto::TerminalStatus::None;
    old.interruption = None;
    store.upsert_session(&old).unwrap();
    host.old_agents = remains.map(str::to_string);
    host.start_runner();
    rig.start_core().await;
    rig.wait_host("box", "connected").await;
    (rig, host, id)
}

#[tokio::test]
async fn an_old_agent_that_may_still_run_on_a_host_is_continued_only_by_the_owner() {
    let why = "its tmux server did not answer";
    let (mut rig, host, id) = after_an_update_from_tmux(Some(why)).await;
    // Also after another start of Core.
    for _ in 0..2 {
        for _ in 0..2 {
            let (code, message) = rig.claim_error(&id, json!({})).await;
            assert_eq!(code, error_code::CONFLICT);
            assert!(message.contains(why), "{message}");
        }
        let now = rig.session(&id).await;
        assert_eq!(now["state"], "waiting_on_me", "{now}");
        assert_eq!(now["waiting_reason"], "interrupted");
        assert!(
            now["failure_reason"].as_str().unwrap().contains(why),
            "{now}"
        );
        rig.stop_core().await;
        rig.start_core().await;
        rig.wait_host("box", "connected").await;
    }
    rig.claim_error(&id, json!({})).await;
    rig.ok("sessions.continue", json!({"id": id})).await;
    let run = started(&rig, &host, &id).await;
    assert!(run.launch["argv"].to_string().contains("--resume"));
    let now = rig.session(&id).await;
    assert!(now["failure_reason"].is_null(), "{now}");
    assert_eq!(now["tmux_target"], "");
}

#[tokio::test]
async fn an_agent_of_a_host_whose_old_one_was_ended_comes_back_by_itself() {
    let (rig, host, id) = after_an_update_from_tmux(None).await;
    let run = started(&rig, &host, &id).await;
    assert!(run.launch["argv"].to_string().contains("--resume"));
}

// ---- what is recorded and kept on the agent's computer ----

fn private_folder(host: &RemoteHost, id: &str) -> std::path::PathBuf {
    host.home.join(".local/share/switchyard/sessions").join(id)
}

fn git(repo: &std::path::Path, args: &[&str]) {
    let mut command = std::process::Command::new("git");
    command.arg("-C").arg(repo);
    command.args(["-c", "user.name=t", "-c", "user.email=t@example.com"]);
    command.args(args);
    switchyard_proto::process::close_inherited_fds(&mut command);
    let done = command.output().unwrap();
    assert!(done.status.success(), "{args:?}: {done:?}");
}

/// A repository of the owner's on that computer, with one commit on `main`.
fn repo_there(host: &RemoteHost, name: &str) -> std::path::PathBuf {
    let repo = host.home.join(name);
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    std::fs::write(repo.join("a.txt"), format!("{name}\n")).unwrap();
    git(&repo, &["add", "a.txt"]);
    git(&repo, &["commit", "-q", "-m", "one"]);
    std::fs::canonicalize(repo).unwrap()
}

const NO_STEPS: &str = r#"{"open_draft_pr": false, "comment_back": false,
                           "export_to_obsidian": false, "remove_worktree": false}"#;

async fn finish(rig: &mut Rig, id: &str) {
    let steps: Value = serde_json::from_str(NO_STEPS).unwrap();
    rig.ok("sessions.finish", json!({"id": id, "steps": steps}))
        .await;
}

#[tokio::test]
async fn a_remote_worktree_can_commit_and_its_diff_is_shown() {
    let (mut rig, host) = remote().await;
    let repo = repo_there(&host, "app");
    let workspace = json!({"kind": "worktree", "repo_path": repo, "branch": "feat/x"});
    let s = rig
        .create(workspace, json!({"host": "box", "first_prompt": "x"}))
        .await;
    let id = id_of(&s);
    let path = std::path::PathBuf::from(s["path"].as_str().unwrap());

    std::fs::write(path.join("a.txt"), "changed\n").unwrap();
    let diff = rig.ok("sessions.diff", json!({"id": id})).await;
    assert!(diff["patch"].as_str().unwrap().contains("+changed"));
    git(&path, &["commit", "-q", "-a", "-m", "two"]);
    let diff = rig.ok("sessions.diff", json!({"id": id})).await;
    assert!(diff["patch"].as_str().unwrap().contains("+changed"));
}

#[tokio::test]
async fn removing_a_remote_agent_takes_its_whole_private_folder_and_nothing_else() {
    let (mut rig, host) = remote().await;
    let s = rig
        .scratch(json!({"host": "box", "agent": "codex", "first_prompt": "x"}))
        .await;
    let (id, path) = (id_of(&s), s["path"].as_str().unwrap().to_string());
    let folder = private_folder(&host, &id);
    let deep = folder.join(".switchyard/sessions/2026/01/02");
    std::fs::create_dir_all(&deep).unwrap();
    std::fs::write(deep.join("rollout-x.jsonl"), "{}").unwrap();
    finish(&mut rig, &id).await;
    let removed = rig.ok("sessions.remove", json!({"ids": [id]})).await;
    assert_eq!(removed["removed"][0], *id, "{removed}");
    assert!(!folder.exists());
    assert!(!rig.cfg.data_dir.join("sessions").join(&id).exists());
    assert!(std::path::Path::new(&path).is_dir(), "the work stays");
}

#[tokio::test]
async fn a_codex_conversation_missing_on_the_host_is_not_resumed_blindly() {
    let (mut rig, host) = remote().await;
    let s = rig
        .scratch(json!({"host": "box", "agent": "codex", "first_prompt": "the task"}))
        .await;
    let id = id_of(&s);
    let run = started(&rig, &host, &id).await;
    for event in ["UserPromptSubmit", "Stop"] {
        rig.event(&id, event, json!({"session_id": "conv-9"})).await;
    }
    let day = host.home.join(".codex/sessions/2026/01/02");
    std::fs::create_dir_all(&day).unwrap();
    let file = day.join("rollout-2026-01-02T03-04-05-conv-9.jsonl");
    std::fs::write(&file, "{}\n").unwrap();
    drop(run);
    let over = |s: &Value| s.get("interruption").is_some();
    rig.wait_for(&id, "over", over).await;
    let run = started(&rig, &host, &id).await;
    let argv = run.launch["argv"].to_string();
    assert!(argv.contains("conv-9"), "{argv}");
    rig.event(&id, "SessionStart", json!({"session_id": "conv-9"}))
        .await;
    drop(run);
    rig.wait_for(&id, "over", over).await;

    std::fs::remove_file(&file).unwrap();
    let (code, why) = rig.claim_error(&id, json!({})).await;
    assert_eq!(code, error_code::CONFLICT);
    assert!(why.contains("conversation is gone"), "{why}");
}

#[tokio::test]
async fn only_a_host_that_needs_an_update_has_an_update_command() {
    let (mut rig, _host) = remote().await;
    let shown = rig.wait_host("box", "connected").await;
    assert!(shown.get("update_command").is_none(), "{shown}");
}

fn key_of(rig: &Rig) -> String {
    std::fs::read_to_string(rig.cfg.data_dir.join("hosts/box.key")).unwrap_or_default()
}

#[tokio::test]
async fn adding_the_same_host_again_updates_it_with_the_new_key() {
    let (mut rig, _host) = remote().await;
    let new_key = "ab".repeat(32);
    let host = rig
        .ok(
            "hosts.add",
            json!({"name": "box", "ssh_target": "u@box", "link_key": new_key}),
        )
        .await;
    assert_eq!(host["name"], "box", "{host}");
    assert_eq!(
        key_of(&rig).trim(),
        new_key,
        "Core presents the new key from now on"
    );
    let all = rig.ok("hosts.list", Value::Null).await;
    assert_eq!(all.as_array().unwrap().len(), 1, "one record: {all}");
    rig.wait_host("box", "connected").await;
}

#[tokio::test]
async fn adding_the_same_host_again_without_a_key_changes_nothing() {
    let (mut rig, _host) = remote().await;
    let before = key_of(&rig);
    rig.ok("hosts.add", json!({"name": "box", "ssh_target": "u@box"}))
        .await;
    assert_eq!(key_of(&rig), before);
    rig.wait_host("box", "connected").await;
}

#[tokio::test]
async fn a_name_that_belongs_to_another_target_is_refused_and_keeps_its_key() {
    let (mut rig, _host) = remote().await;
    let own = "ef".repeat(32);
    rig.ok(
        "hosts.add",
        json!({"name": "box", "ssh_target": "u@box", "link_key": own}),
    )
    .await;
    let before = key_of(&rig);
    assert_eq!(before.trim(), own);
    let (code, message) = rig
        .err(
            "hosts.add",
            json!({"name": "box", "ssh_target": "me@other", "link_key": "cd".repeat(32)}),
        )
        .await;
    assert_eq!(code, error_code::CONFLICT);
    assert!(
        message.contains("box") && message.contains("u@box") && message.contains("me@other"),
        "{message}"
    );
    assert_eq!(key_of(&rig), before, "the old host still works");
}

async fn set_program(rig: &mut Rig, fields: Value) -> Value {
    let mut params = json!({"name": "box", "ssh_target": "u@box"});
    for (key, value) in fields.as_object().unwrap() {
        params[key] = value.clone();
    }
    rig.client.call(2, "hosts.add", params).await
}

/// `program` in the folder `mine` of that computer, where nobody looks by itself.
fn own_program(host: &RemoteHost, name: &str, script: &str) -> std::path::PathBuf {
    host.install(name, script);
    let (found, mine) = (
        host.home.join(".local/bin").join(name),
        host.home.join("mine"),
    );
    std::fs::create_dir_all(&mine).unwrap();
    std::fs::rename(found, mine.join(name)).unwrap();
    mine.join(name)
}

#[tokio::test]
async fn the_program_chosen_for_a_host_is_the_one_started_and_checked_there() {
    let (mut rig, host) = remote().await;
    let mine = own_program(
        &host,
        "claude",
        r#"case "$1" in --version) echo "3.0.0 (Claude Code)";; auth) echo '{"loggedIn": true}';; --help) echo "  --remote-control [name]";; esac"#,
    );
    // The one that is found without a choice does not know Remote Control.
    host.install(
        "claude",
        r#"case "$1" in --version) echo "2.0.0 (Claude Code)";; --help) echo "  --model";; esac"#,
    );
    let listed = rig.ok("hosts.list", Value::Null).await;
    assert_eq!(listed[0]["claude_path"], "", "{listed}");

    let saved = set_program(&mut rig, json!({"claude_path": "~/mine/claude"})).await;
    assert_eq!(saved["result"]["claude_path"], "~/mine/claude", "{saved}");
    assert_eq!(saved["result"]["codex_path"], "", "{saved}");
    // An app from before this field saves the host again, and Core restarts.
    set_program(&mut rig, json!({})).await;
    rig.stop_core().await;
    rig.start_core().await;
    let listed = rig.wait_host("box", "connected").await;
    assert_eq!(listed["claude_path"], "~/mine/claude", "{listed}");

    let check = rig.ok("hosts.check", json!({"name": "box"})).await;
    assert_eq!(check["clis"][0]["version"], "3.0.0", "{check}");
    assert_eq!(check["clis"][1]["agent"], "codex", "{check}");
    let s = rig
        .scratch(json!({"host": "box", "first_prompt": "x", "remote_control": true}))
        .await;
    let run = started(&rig, &host, &id_of(&s)).await;
    let argv = run.launch["argv"].as_array().unwrap();
    assert_eq!(argv[0], mine.to_str().unwrap());
    let has_flag = |a: &Value| a.as_str().unwrap().starts_with("--remote-control=");
    assert!(argv.iter().any(has_flag), "{argv:?}");
    drop(run);

    // It is gone: no other copy is started in its place, and the reason names it.
    std::fs::remove_file(&mine).unwrap();
    let check = rig.ok("hosts.check", json!({"name": "box"})).await;
    assert_eq!(check["clis"][0]["found"], false, "{check}");
    let token = json!({"workspace": {"kind": "scratch"}, "agent": "claude", "host": "box"});
    let s = rig.ok("sessions.create", token).await;
    let failed = |s: &Value| s["state"] == "failed";
    let s = rig.wait_for(&id_of(&s), "failed", failed).await;
    let reason = s["failure_reason"].as_str().unwrap();
    assert!(
        reason.contains("claude on box") && reason.contains("does not exist"),
        "{reason}"
    );

    let cleared = set_program(&mut rig, json!({"claude_path": ""})).await;
    assert_eq!(cleared["result"]["claude_path"], "", "{cleared}");
    let check = rig.ok("hosts.check", json!({"name": "box"})).await;
    assert_eq!(check["clis"][0]["version"], "2.0.0", "{check}");
}

#[tokio::test]
async fn a_program_for_a_host_is_saved_only_when_that_host_says_it_can_run() {
    let (mut rig, mut host) = remote().await;
    let mine = own_program(&host, "codex", "true");
    std::fs::write(host.home.join("notes.txt"), "x").unwrap();
    // It exists here, but not there.
    std::fs::create_dir_all(rig.cfg.home.join("only-here")).unwrap();
    std::fs::copy(&mine, rig.cfg.home.join("only-here/codex")).unwrap();
    for wrong in ["codex", "~/only-here/codex", "~/mine", "~/notes.txt"] {
        let r = set_program(&mut rig, json!({"codex_path": wrong})).await;
        assert_eq!(
            r["error"]["code"],
            error_code::INVALID_PARAMS,
            "{wrong}: {r}"
        );
    }
    let listed = rig.ok("hosts.list", Value::Null).await;
    assert_eq!(listed[0]["codex_path"], "", "{listed}");

    set_program(&mut rig, json!({"codex_path": "~/mine/codex"})).await;
    host.stop_runner().await;
    rig.wait_host_down("box").await;
    let r = set_program(&mut rig, json!({"codex_path": mine})).await;
    assert_eq!(r["error"]["code"], error_code::CONFLICT, "{r}");
    // What stays the same needs no look at that computer.
    let r = set_program(&mut rig, json!({"codex_path": "~/mine/codex"})).await;
    assert_eq!(r["result"]["codex_path"], "~/mine/codex", "{r}");
}

/// A host that never comes back must not keep its agents on the list for good.
#[tokio::test]
async fn a_lost_host_is_removed_with_its_agents_only_while_it_is_not_connected() {
    let (mut rig, mut host) = remote().await;
    let id = id_of(
        &rig.scratch(json!({"host": "box", "first_prompt": "x"}))
            .await,
    );
    rig.make_it(&id, "working").await;
    let remove = |drop: bool| json!({"name": "box", "drop_agents": drop});

    // Connected: the agents are not dropped from under a computer that still has them.
    let r = rig.client.call(2, "hosts.remove", remove(true)).await;
    assert_eq!(r["error"]["code"], error_code::CONFLICT, "{r}");
    assert!(rig.session(&id).await["id"] == id.as_str());

    host.stop_runner().await;
    rig.wait_host_down("box").await;
    // Without the flag nothing changes: its agent still counts as running.
    let r = rig.client.call(2, "hosts.remove", remove(false)).await;
    assert_eq!(r["error"]["code"], error_code::CONFLICT, "{r}");
    rig.ok("hosts.remove", remove(true)).await;
    assert_eq!(rig.ok("sessions.list", Value::Null).await, json!([]));
    assert_eq!(rig.ok("hosts.list", Value::Null).await, json!([]));
}

/// The folder moves on the agent's computer, never over one that is there, and the agent goes on in it.
#[tokio::test]
async fn a_scratch_agent_on_a_host_becomes_a_project_there() {
    let (mut rig, host) = remote().await;
    let s = rig
        .scratch(json!({"host": "box", "name": "Idea One", "first_prompt": "x"}))
        .await;
    let id = id_of(&s);
    let old = std::path::PathBuf::from(s["path"].as_str().unwrap());
    rig.make_it(&id, "idle").await;
    assert!(
        host.home
            .join(old.strip_prefix("/").unwrap_or(&old))
            .exists()
            || old.exists()
    );
    std::fs::write(old.join("code.txt"), "x").unwrap();
    // Another folder of that name is already there.
    std::fs::create_dir_all(host.home.join("projects/My Idea")).unwrap();
    let ask = json!({"id": id, "destination": "~/projects/My Idea"});
    let r = rig.client.call(2, "sessions.graduate", ask.clone()).await;
    assert!(r.get("error").is_some(), "{r}");
    assert!(old.join("code.txt").exists());
    std::fs::remove_dir_all(host.home.join("projects/My Idea")).unwrap();

    let moved = rig.ok("sessions.graduate", ask).await;
    let shown = moved["graduated_to"].as_str().unwrap();
    assert!(shown.ends_with("projects/My Idea"), "{moved}");
    assert!(
        !shown.starts_with(rig.cfg.home.to_str().unwrap()),
        "{moved}"
    );
    assert!(host.home.join("projects/My Idea/code.txt").exists());
    assert!(!old.exists());
    assert_eq!(moved["workspace_kind"], "folder", "{moved}");
    let again = rig
        .client
        .call(3, "sessions.graduate", json!({"id": id}))
        .await;
    assert_eq!(again["error"]["code"], error_code::CONFLICT, "{again}");
}

/// A file of the owner, on this computer.
fn picked(rig: &Rig, name: &str, bytes: usize) -> String {
    let path = rig.root.join(name);
    let content: Vec<u8> = (0..bytes).map(|n| (n % 251) as u8).collect();
    std::fs::write(&path, content).unwrap();
    path.to_string_lossy().into_owned()
}

#[tokio::test]
async fn a_file_reaches_a_host_in_parts() {
    let (mut rig, host) = remote().await;
    // More than a line of the link holds.
    let file = picked(&rig, "big.bin", 3 * 1024 * 1024 + 17);
    let s = rig
        .scratch(json!({"host": "box", "first_prompt": "x", "attachments": [file]}))
        .await;
    assert_ne!(s["state"], "failed", "{s}");
    let folder = std::path::Path::new(s["path"].as_str().unwrap());
    assert!(folder.starts_with(host.home.canonicalize().unwrap()), "{s}");
    let copy = folder.join(".switchyard/attachments/big.bin");
    assert_eq!(std::fs::read(copy).unwrap(), std::fs::read(&file).unwrap());
    let small = picked(&rig, "empty.txt", 0);
    let done = rig
        .ok(
            "sessions.attach",
            json!({"id": id_of(&s), "paths": [small]}),
        )
        .await;
    assert_eq!(done["files"][0]["bytes"], 0);
    assert!(std::path::Path::new(done["files"][0]["path"].as_str().unwrap()).exists());
}

#[tokio::test]
async fn an_older_runner_is_said() {
    let (mut rig, mut host) = remote().await;
    let s = rig
        .scratch(json!({"host": "box", "first_prompt": "x"}))
        .await;
    let file = picked(&rig, "a.txt", 1);
    host.stop_runner().await;
    rig.wait_host("box", "disconnected").await;
    let (code, _) = rig
        .err("sessions.attach", json!({"id": id_of(&s), "paths": [file]}))
        .await;
    assert_eq!(code, error_code::CONNECTOR_UNREACHABLE);
    old_runner(&host);
    rig.wait_host("box", "needs_update").await;
    for (method, params) in [
        ("sessions.attach", json!({"id": id_of(&s), "paths": [file]})),
        (
            "sessions.create",
            json!({"host": "box", "workspace": {"kind": "scratch"}, "attachments": [file]}),
        ),
    ] {
        let (code, message) = rig.err(method, params).await;
        assert_eq!(code, error_code::CONFLICT, "{method}: {message}");
        assert!(message.contains("Update Switchyard on box"), "{message}");
    }
}

/// Puts a Runner that does not know these operations in front of the real one, as one of an
/// earlier version: it speaks the same protocol, so it stays connected.
fn without_ops(host: &RemoteHost, ops: &'static [&'static str]) {
    stand_before(host, ops, None);
}

/// As [`without_ops`], or, with `late`, one that answers these that much later.
fn stand_before(host: &RemoteHost, ops: &'static [&'static str], late: Option<Duration>) {
    let socket = host.run_dir.join("control.sock");
    let real = host.run_dir.join("real.sock");
    std::fs::rename(&socket, &real).unwrap();
    let listener = tokio::net::UnixListener::bind(&socket).unwrap();
    tokio::spawn(async move {
        while let Ok((core, _)) = listener.accept().await {
            let runner = tokio::net::UnixStream::connect(&real).await.unwrap();
            let (from_core, to_core) = core.into_split();
            let (mut from_runner, to_runner) = runner.into_split();
            let to_core = std::sync::Arc::new(tokio::sync::Mutex::new(to_core));
            let answers = to_core.clone();
            tokio::spawn(async move {
                let mut lines = BufReader::new(&mut from_runner).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    let line = format!("{line}\n");
                    let _ = answers.lock().await.write_all(line.as_bytes()).await;
                }
            });
            let to_runner = std::sync::Arc::new(tokio::sync::Mutex::new(to_runner));
            tokio::spawn(async move {
                let mut lines = BufReader::new(from_core).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    let req: Value = serde_json::from_str(&line).unwrap();
                    let op = req["params"]["op"].as_str().unwrap_or_default();
                    let slow = req["method"] == "runner.exec" && ops.contains(&op);
                    if let (true, Some(late)) = (slow, late) {
                        let (to_runner, line) = (to_runner.clone(), format!("{line}\n"));
                        tokio::spawn(async move {
                            tokio::time::sleep(late).await;
                            let _ = to_runner.lock().await.write_all(line.as_bytes()).await;
                        });
                    } else if slow {
                        let message = format!("bad op {op}: unknown variant `{op}`");
                        let answer = json!({"jsonrpc": "2.0", "id": req["id"],
                            "error": {"code": -32602, "message": message}});
                        let answer = format!("{answer}\n");
                        let _ = to_core.lock().await.write_all(answer.as_bytes()).await;
                    } else {
                        let line = format!("{line}\n");
                        let _ = to_runner.lock().await.write_all(line.as_bytes()).await;
                    }
                }
            });
        }
    });
}

#[tokio::test]
async fn a_bundle_whose_upload_fails_leaves_nothing_on_the_host() {
    let mut host = None;
    let mut rig = rig_with(|c| {
        let root = c.home.parent().unwrap().to_path_buf();
        c.ssh_binary = RemoteHost::ssh(&root);
        let started = RemoteHost::start(&root, "/usr/bin/false");
        // A Runner that takes the parts and cannot unpack them.
        without_ops(&started, &["unpack_bundle"]);
        host = Some(started);
    })
    .await;
    rig.add_host("box").await;
    let _host = host.unwrap();
    let file = picked(&rig, "a.log", 700 * 1024);
    let s = rig
        .scratch(json!({"host": "box", "first_prompt": "x", "bundles": [file]}))
        .await;
    assert_eq!(s["state"], "running", "{s}");
    let incoming = std::path::Path::new(s["path"].as_str().unwrap()).join(".switchyard/incoming");
    common::direct::until("the parts are gone", || !incoming.exists()).await;
    let listed = rig
        .ok("bundles.list", json!({"session_id": id_of(&s)}))
        .await;
    assert_eq!(listed[0]["state"], "failed", "{listed}");
}

fn later(rig: &Rig, minutes: i64) {
    rig.cfg
        .clock_ahead
        .fetch_add(minutes * 60, std::sync::atomic::Ordering::SeqCst);
}

/// What needs a new operation is left out or said; the rest of 0.1.13 goes on.
#[tokio::test]
async fn an_older_runner_leaves_out_what_it_cannot_tell() {
    let mut host = None;
    let mut rig = rig_with(|c| {
        let root = c.home.parent().unwrap().to_path_buf();
        c.ssh_binary = RemoteHost::ssh(&root);
        host = Some(RemoteHost::start(&root, "/usr/bin/false"));
    })
    .await;
    let host = host.unwrap();
    without_ops(&host, &["folder_mark", "changed_lines", "limits"]);
    rig.add_host("box").await;
    let repo = repo_there(&host, "app");
    let mut ids = Vec::new();
    // Only a host with Codex agents has its Codex logs read.
    for (name, agent) in [("one", "claude"), ("two", "codex")] {
        let workspace = json!({"kind": "worktree", "repo_path": repo,
            "branch": format!("feat/{name}"), "base_branch": "main"});
        let s = rig
            .create(
                workspace,
                json!({"host": "box", "name": name, "agent": agent}),
            )
            .await;
        assert_ne!(s["state"], "failed", "{s}");
        ids.push(id_of(&s));
    }
    for id in &ids {
        rig.event(id, "UserPromptSubmit", json!({})).await;
        let payload = json!({"tool_name": "Edit", "tool_input": {}});
        rig.event(id, "PostToolUse", payload).await;
    }
    for _ in 0..4 {
        later(&rig, 4);
        let payload = json!({"tool_name": "Bash", "tool_input": {"command": "make"},
            "error": "Exit code 2\nboom"});
        rig.event(&ids[0], "PostToolUseFailure", payload).await;
    }

    // Circles: the repeated error is said, without what only the folder could tell.
    let s = rig
        .wait_for(&ids[0], "going in circles", |s| s.get("circles").is_some())
        .await;
    assert_eq!(s["circles"]["kind"], "same_error", "{s}");
    assert!(s["circles"]["changed_after_try"].is_null(), "{s}");

    // Collisions and limits: the panel says why something is missing.
    let old = "older than this version";
    let mut notes = Value::Null;
    let mut problem = Value::Null;
    for _ in 0..200 {
        notes = rig.ok("collisions.notes", Value::Null).await;
        let limits = rig.ok("limits.get", Value::Null).await;
        let mut tools = limits["tools"].as_array().unwrap().iter();
        problem = tools
            .find(|t| t["agent"] == "codex" && t["host"] == "box")
            .map_or(Value::Null, |t| t["problem"].clone());
        if notes.as_array().unwrap().len() == 2 && problem.is_string() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    for (note, name) in [(&notes[0], "one"), (&notes[1], "two")] {
        let note = note.as_str().unwrap_or_default();
        assert!(note.starts_with(name) && note.contains(old), "{notes}");
    }
    assert!(
        problem.as_str().unwrap_or_default().contains(old),
        "{problem}"
    );
}

/// Claude Code on a host runs the status line there; what it reads comes over the link.
#[tokio::test]
async fn the_status_line_on_a_host_tells_the_limits_of_that_host() {
    let (mut rig, host) = remote().await;
    let run = running(&mut rig, &host).await;
    let argv = run.launch["argv"].as_array().unwrap();
    let at = argv.iter().position(|a| a == "--settings").unwrap();
    let settings = std::fs::read_to_string(argv[at + 1].as_str().unwrap()).unwrap();
    let settings: Value = serde_json::from_str(&settings).unwrap();
    let line = settings["statusLine"]["command"].as_str().unwrap();
    assert!(line.contains("statusline --session"), "{line}");

    let mut yard = Client::connect(&host.run_dir.join("agent.sock")).await;
    let report = json!({"session_id": run.id, "auto_continue": true,
        "rate_limits": {"five_hour": {"used_percentage": 40.0}}});
    ok(&mut yard, "hook.status_line", report).await;
    let limits = rig.ok("limits.get", Value::Null).await;
    let mut tools = limits["tools"].as_array().unwrap().iter();
    let there = tools.find(|t| t["host"] == "box").expect("the host's row");
    assert_eq!(there["windows"][0]["used_percent"], 40.0, "{limits}");
}

#[tokio::test]
async fn copies_of_a_host_are_checked_there() {
    let (mut rig, _host) = remote().await;
    let s = rig
        .scratch(json!({"host": "box", "first_prompt": "x"}))
        .await;
    let list = rig.ok("copies.list", json!({})).await;
    let c = &list["copies"][0];
    assert_eq!(
        (&c["host"], &c["kind"], &c["merged"]),
        (&json!("box"), &json!("scratch"), &json!("empty")),
        "{list}"
    );
    // Its agent waits for a terminal and has not finished.
    assert_eq!(c["removable"], false);
    let path = std::path::PathBuf::from(s["path"].as_str().unwrap());
    std::fs::write(path.join("notes.txt"), "mine").unwrap();
    let list = rig.ok("copies.list", json!({})).await;
    let kept = list["copies"][0]["only_here"].to_string();
    assert!(kept.contains(r#"{"kind":"scratch"}"#), "{list}");
}

#[tokio::test]
async fn an_older_runner_is_named_and_left_alone() {
    let (mut rig, mut host) = remote().await;
    rig.scratch(json!({"host": "box", "first_prompt": "x"}))
        .await;
    host.stop_runner().await;
    rig.wait_host("box", "disconnected").await;
    old_runner(&host);
    rig.wait_host("box", "needs_update").await;
    let list = rig.ok("copies.list", json!({})).await;
    assert_eq!(
        list["not_listed"],
        json!(["box: update Switchyard there"]),
        "{list}"
    );
    assert_eq!(list["count"], 0);
}

#[tokio::test]
async fn a_removal_that_outlasts_the_wait_is_not_told_as_kept() {
    let mut host = None;
    let mut rig = rig_with(|c| {
        let root = c.home.parent().unwrap().to_path_buf();
        c.ssh_binary = RemoteHost::ssh(&root);
        c.copy_remove_limit = Duration::from_millis(500);
        host = Some(RemoteHost::start(&root, "/usr/bin/false"));
        with_secret(c);
    })
    .await;
    rig.add_host("box").await;
    let host = host.unwrap();
    let repo = host.home.join("shop");
    std::fs::create_dir_all(&repo).unwrap();
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(args)
            .current_dir(&repo)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
    };
    git(&["init", "-q", "-b", "main"]);
    git(&["commit", "-q", "--allow-empty", "-m", "init"]);
    let workspace = json!({"kind": "worktree", "repo_path": repo, "branch": "old",
                           "base_branch": "main"});
    let s = rig
        .create(workspace, json!({"host": "box", "first_prompt": "x"}))
        .await;
    let steps = json!({"open_draft_pr": false, "comment_back": false,
                       "export_to_obsidian": false, "remove_worktree": false});
    rig.ok("sessions.finish", json!({"id": id_of(&s), "steps": steps}))
        .await;
    let list = rig.ok("copies.list", json!({})).await;
    let copy = list["copies"][0].clone();
    assert_eq!(copy["removable"], true, "{list}");
    // Every look at it takes a while from now on.
    let hook = repo.join("slow.sh");
    std::fs::write(&hook, "#!/bin/sh\nsleep 0.4\nexit 1\n").unwrap();
    std::fs::set_permissions(&hook, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    git(&["config", "core.fsmonitor", hook.to_str().unwrap()]);

    rig.ok("copies.free", json!({"ids": [copy["id"]]})).await;
    let mut after = Value::Null;
    for _ in 0..600 {
        after = rig.ok("copies.list", json!({})).await;
        if after["job"].get("current").is_none() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let said = after["job"]["results"][0]["reason"]
        .as_str()
        .unwrap_or_default();
    assert!(said.contains("not known yet"), "{after}");
    assert_eq!(after["job"]["results"][0]["state"], "not_known", "{after}");
    assert_eq!(after["removed"][0]["not_known"], true, "{after}");
    assert_eq!(after["removed"][0]["id"], copy["id"], "{after}");
    let s = rig
        .wait_for(&id_of(&s), "known", |s| s["copy_removed_at"].is_string())
        .await;
    assert!(!std::path::Path::new(s["path"].as_str().unwrap()).exists());
    // What was not known is said once it is.
    let mut list = Value::Null;
    for _ in 0..200 {
        list = rig.ok("copies.list", json!({})).await;
        if list["job"]["results"][0]["state"] == "removed" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(list["job"]["results"][0]["removed"], true, "{list}");
    assert!(list["removed"][0].get("not_known").is_none(), "{list}");
}

#[tokio::test]
async fn agents_of_an_older_runner_are_not_told_the_plan_command() {
    let (mut rig, mut host) = remote().await;
    host.stop_runner().await;
    rig.wait_host_down("box").await;
    // It speaks the same protocol, and is from before the plan screen.
    host.version = Some("0.1.1".into());
    host.start_runner();
    let shown = rig.wait_host("box", "connected").await;
    assert_eq!(shown["daemon_version"], "0.1.1");
    let run = running(&mut rig, &host).await;
    let argv = run.launch["argv"].to_string();
    assert!(!argv.contains("plan set"), "{argv}");
    let (code, message) = rig.err("plan.ask", json!({"session_id": run.id})).await;
    assert_eq!(code, -32005, "{message}");
    assert!(message.contains("update Switchyard on box"), "{message}");
}

#[tokio::test]
async fn agents_of_a_present_runner_are_told_the_plan_command() {
    let (mut rig, host) = remote().await;
    let run = running(&mut rig, &host).await;
    let argv = run.launch["argv"].to_string();
    assert!(argv.contains("plan set"), "{argv}");
    rig.ok("plan.ask", json!({"session_id": run.id})).await;
}

#[tokio::test]
async fn an_older_runner_is_not_listed() {
    let mut host = None;
    let mut rig = rig_with(|c| {
        let root = c.home.parent().unwrap().to_path_buf();
        c.ssh_binary = RemoteHost::ssh(&root);
        host = Some(RemoteHost::start(&root, "/usr/bin/false"));
    })
    .await;
    let host = host.unwrap();
    without_ops(&host, &["branch_facts"]);
    rig.add_host("box").await;
    rig.scratch(json!({"host": "box", "first_prompt": "x"}))
        .await;
    for _ in 0..200 {
        let list = rig.ok("branches.list", json!({})).await;
        if list["not_listed"] == json!(["box"]) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the host is never said to be left out");
}

#[tokio::test]
async fn an_account_of_a_host_that_is_not_connected_is_the_last_one_read() {
    let (mut rig, mut host) = remote().await;
    let s = rig
        .scratch(json!({"host": "box", "first_prompt": "x"}))
        .await;
    let id = id_of(&s);
    let before = rig.ok("sessions.account", json!({"id": id})).await;
    host.stop_runner().await;
    rig.wait_host("box", "disconnected").await;
    let after = rig
        .ok("sessions.account", json!({"id": id, "refresh": true}))
        .await;
    assert_eq!(after["read_at"], before["read_at"], "{after}");
    assert!(
        after["notes"].to_string().contains("not connected"),
        "{after}"
    );
    let files = rig
        .ok("sessions.files", json!({"id": id, "against": "all"}))
        .await;
    assert_eq!(files["never_known"], false, "{files}");
    let mut tools = Value::Null;
    for _ in 0..200 {
        tools = rig.ok("sessions.toolbox", json!({"id": id})).await;
        if tools["state"] != "reading" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(tools["state"], "not_known", "{tools}");
    assert!(
        tools["notes"].to_string().contains("not connected"),
        "{tools}"
    );
    let preview = rig.ok("accounts.preview", json!({"host": "box"})).await;
    assert!(
        preview["notes"].to_string().contains("not connected"),
        "{preview}"
    );
}

/// A host whose Runner takes `late` for these operations.
async fn slow_remote(ops: &'static [&'static str], late: Duration) -> (Rig, RemoteHost) {
    let mut host = None;
    let mut rig = rig_with(|c| {
        let root = c.home.parent().unwrap().to_path_buf();
        c.ssh_binary = RemoteHost::ssh(&root);
        host = Some(RemoteHost::start(&root, "/usr/bin/false"));
    })
    .await;
    let host = host.unwrap();
    stand_before(&host, ops, Some(late));
    rig.add_host("box").await;
    (rig, host)
}

#[tokio::test]
async fn a_silent_host_holds_up_neither_the_list_nor_a_stop_here() {
    let (mut rig, _host) = slow_remote(&["running"], Duration::from_secs(6)).await;
    rig.scratch(json!({"host": "box", "first_prompt": "x"}))
        .await;
    let mut listener = Client::connect(&rig.cfg.socket_path).await;
    listener.send(1, "events.subscribe", json!({})).await;
    listener.recv().await;

    let started = std::time::Instant::now();
    // Another user's process, so that the answer is known without starting one.
    let (code, message) = rig.err("running.stop", json!({"id": "local:1:0"})).await;
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(code, error_code::CONFLICT, "{message}");
    assert!(
        message.starts_with("It belongs to another user. "),
        "{message}"
    );
    assert!(message.contains("not permitted"), "{message}");

    let started = std::time::Instant::now();
    let list = rig.ok("running.list", json!({})).await;
    assert!(
        started.elapsed() < Duration::from_millis(4500),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(list["notes"], json!(["box has not answered."]), "{list}");
    loop {
        let line = listener.recv().await.unwrap();
        if line["params"]["type"] == "running_changed" {
            break;
        }
    }
}

#[tokio::test]
async fn files_and_tools_of_a_silent_host_end_with_a_note() {
    let ops = &["ask", "changed_lines", "tracked_files", "attachments"];
    let (mut rig, _host) = slow_remote(ops, Duration::from_secs(600)).await;
    let s = rig
        .scratch(json!({"host": "box", "first_prompt": "x"}))
        .await;
    let id = id_of(&s);

    let started = std::time::Instant::now();
    let files = rig
        .ok("sessions.files", json!({"id": id, "against": "all"}))
        .await;
    assert!(
        started.elapsed() < Duration::from_secs(12),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(files["never_known"], false, "{files}");
    assert!(
        files["notes"].to_string().contains("did not answer"),
        "{files}"
    );

    let started = std::time::Instant::now();
    let mut tools = rig.ok("sessions.toolbox", json!({"id": id})).await;
    while tools["state"] == "reading" && started.elapsed() < Duration::from_secs(13) {
        tokio::time::sleep(Duration::from_millis(100)).await;
        tools = rig.ok("sessions.toolbox", json!({"id": id})).await;
    }
    assert_eq!(tools["state"], "not_known", "{tools}");
    assert!(
        tools["notes"].to_string().contains("did not answer"),
        "{tools}"
    );
}

#[tokio::test]
async fn a_fetch_on_a_host_that_is_not_connected_is_unreachable() {
    let (mut rig, mut host) = remote().await;
    rig.scratch(json!({"host": "box", "first_prompt": "x"}))
        .await;
    let repo = repo_there(&host, "app");
    rig.create(
        json!({"kind": "folder", "path": repo}),
        json!({"host": "box", "first_prompt": "x"}),
    )
    .await;
    host.stop_runner().await;
    rig.wait_host("box", "disconnected").await;
    let (code, message) = rig
        .err("branches.fetch", json!({"host": "box", "repo": repo}))
        .await;
    assert_eq!(code, error_code::CONNECTOR_UNREACHABLE, "{message}");
}

// ---- a switch of the engine ----

#[tokio::test]
async fn a_remote_agent_waits_in_its_terminal_for_the_later_launch() {
    let (mut rig, host) = remote().await;
    let mut run = running(&mut rig, &host).await;
    let engine = rig.core.as_ref().unwrap().engine.clone();
    let switch = engine.switch_for_test(&run.id).unwrap();
    let mut stop = Box::pin(switch.stop());
    let told = tokio::select! {
        _ = &mut stop => panic!("returned before the terminal was told"),
        line = run.here.recv_forever() => line.unwrap(),
    };
    assert_eq!(told["method"], "restart", "{told}");
    assert_eq!(told["params"]["generation"], run.generation, "{told}");
    let over = |cause: &str| json!({"session_id": run.id, "run_id": run.run_id, "cause": cause});
    // ssh here ends at once; the CLI on the host may run a moment longer.
    run.here.send(3, "runs.exited", over("restart")).await;
    let early = tokio::time::timeout(Duration::from_millis(800), &mut stop).await;
    assert!(early.is_err(), "the host has not said that its CLI is gone");
    ok(&mut run.there, "runs.exited", over("terminal_closed")).await;
    stop.await.unwrap();
    let reported = run.here.recv_forever().await.unwrap();
    assert_eq!(reported["id"], 3, "{reported}");
    run.here
        .send(2, "runs.claim", json!({"session_id": run.id}))
        .await;
    let early = tokio::time::timeout(Duration::from_millis(800), run.here.recv_forever()).await;
    assert!(
        early.is_err(),
        "answered before there is a launch: {early:?}"
    );
    let now = rig.session(&run.id).await;
    assert!(now.get("interruption").is_none(), "{now}");
    assert_eq!(now["terminal"], "elsewhere", "{now}");
    switch.offer().await;
    drop(switch);
    let answer = run.here.recv_forever().await.unwrap();
    assert_eq!(answer["result"]["kind"], "ssh", "{answer}");
    let mut there = host.run_socket().await;
    let launch = ok(&mut there, "runs.claim", json!({"session_id": run.id})).await;
    assert!(
        launch["generation"].as_u64() > Some(run.generation),
        "{launch}"
    );
}

/// The end of the run as one side reports it.
fn over(run: &Running, cause: &str) -> Value {
    json!({"session_id": run.id, "run_id": run.run_id, "cause": cause})
}

#[tokio::test]
async fn a_stop_that_the_host_does_not_confirm_says_so() {
    let (mut rig, host) = remote().await;
    let mut run = running(&mut rig, &host).await;
    let engine = rig.core.as_ref().unwrap().engine.clone();
    let switch = engine.switch_for_test(&run.id).unwrap();
    let ends = async {
        let told = run.here.recv_forever().await.unwrap();
        assert_eq!(told["method"], "restart", "{told}");
        let report = over(&run, "restart");
        let sent = std::time::Instant::now();
        run.here.call(3, "runs.exited", report).await;
        sent.elapsed()
    };
    let (stopped, answered) = tokio::join!(switch.stop(), ends);
    let error = stopped.unwrap_err();
    assert_eq!(
        error.data,
        Some(json!({"reason": "stop_not_confirmed"})),
        "{error:?}"
    );
    // `yard run` gives a call 10 s.
    assert!(answered >= Duration::from_secs(7), "{answered:?}");
    assert!(answered < Duration::from_secs(10), "{answered:?}");
    // A second try finds no run any more, and knows no more than the first.
    let error = switch.stop().await.unwrap_err();
    assert_eq!(
        error.data,
        Some(json!({"reason": "stop_not_confirmed"})),
        "{error:?}"
    );
    let report = over(&run, "terminal_closed");
    ok(&mut run.there, "runs.exited", report).await;
    // The Runner passes it on after it has answered.
    for _ in 0..100 {
        if switch.stop().await.is_ok() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the word of the host was not taken");
}

#[tokio::test]
async fn a_remote_run_without_a_connection_waits_for_the_hosts_word_too() {
    let (mut rig, host) = remote().await;
    for said in [true, false] {
        let mut run = running(&mut rig, &host).await;
        run.here = Client::connect(&rig.cfg.socket_path).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        let engine = rig.core.as_ref().unwrap().engine.clone();
        let switch = engine.switch_for_test(&run.id).unwrap();
        let report = over(&run, "terminal_closed");
        let ends = async {
            if said {
                tokio::time::sleep(Duration::from_millis(500)).await;
                ok(&mut run.there, "runs.exited", report).await;
            }
        };
        let (stopped, ()) = tokio::join!(switch.stop(), ends);
        assert_eq!(stopped.is_ok(), said, "{stopped:?}");
    }
}

/// The terminals Core asks this app for, until none comes for a while.
async fn wanted(app: &mut Client) -> Vec<String> {
    let mut asked = Vec::new();
    let quiet = Duration::from_millis(1500);
    while let Ok(Some(line)) = tokio::time::timeout(quiet, app.recv_forever()).await {
        if line["params"]["type"] == "terminal_wanted" {
            asked.push(
                line["params"]["data"]["session_id"]
                    .as_str()
                    .unwrap()
                    .into(),
            );
        }
    }
    asked
}

/// The loop brings agents back one after another: what it listed may be out of date when it
/// comes to one.
async fn switched_while_the_loop_is_busy(offers: bool) {
    let (mut rig, host) = remote().await;
    let mut run = running(&mut rig, &host).await;
    let report = over(&run, "terminal_closed");
    ok(&mut run.here, "runs.exited", report).await;
    let s = rig.scratch(json!({"first_prompt": "work"})).await;
    let local = id_of(&s);
    let yard = rig.yard(&local).await;
    yard.close_terminal();
    yard.ended().await;
    // The first one the loop takes, the one on screen, does not get on.
    host.silent(true);
    let mut app = Client::connect(&rig.cfg.socket_path).await;
    app.call(1, "events.subscribe", Value::Null).await;
    let register = json!({"client_id": "app-1", "on_screen": run.id});
    ok(&mut app, "terminals.register", register).await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let engine = rig.core.as_ref().unwrap().engine.clone();
    let switch = engine.switch_for_test(&local).unwrap();
    switch.stop().await.unwrap();
    let yard = if offers {
        switch.offer().await;
        drop(switch);
        Some(rig.yard(&local).await)
    } else {
        drop(switch);
        None
    };
    host.silent(false);
    assert_eq!(wanted(&mut app).await, std::slice::from_ref(&run.id));
    if let Some(yard) = yard {
        assert_eq!(yard.starts(), 1, "started again");
    }
}

#[tokio::test]
async fn a_switch_that_fits_between_two_resumes_is_not_resumed_again() {
    switched_while_the_loop_is_busy(true).await;
}

#[tokio::test]
async fn an_agent_left_stopped_between_two_resumes_stays_stopped() {
    switched_while_the_loop_is_busy(false).await;
}

#[tokio::test]
async fn a_switch_that_begins_while_an_exit_report_is_held_waits_for_the_host_too() {
    let (mut rig, host) = remote().await;
    host.install("opencode", "exit 0");
    let asked = json!({"host": "box", "agent": "opencode", "first_prompt": "x"});
    let id = id_of(&rig.scratch(asked).await);
    let mut first = started(&rig, &host, &id).await;
    rig.event(&id, "UserPromptSubmit", json!({"prompt": "x"}))
        .await;
    let report = over(&first, "terminal_closed");
    ok(&mut first.there, "runs.exited", report.clone()).await;
    ok(&mut first.here, "runs.exited", report).await;
    // This one is started with a message, so the report of this side is held for the host's.
    rig.ok("sessions.continue", json!({"id": id})).await;
    let mut run = started(&rig, &host, &id).await;
    let report = over(&run, "exited");
    run.here.send(3, "runs.exited", report).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let engine = rig.core.as_ref().unwrap().engine.clone();
    let switch = engine.switch_for_test(&id).unwrap();
    let report = over(&run, "terminal_closed");
    let ends = async {
        // Longer than a report is held without a switch.
        tokio::time::sleep(Duration::from_secs(4)).await;
        ok(&mut run.there, "runs.exited", report).await;
    };
    let (stopped, ()) = tokio::join!(switch.stop(), ends);
    stopped.unwrap();
}

#[tokio::test]
async fn a_remote_run_adopted_during_a_switch_is_left_to_its_terminal() {
    let (mut rig, host) = remote().await;
    let mut run = running(&mut rig, &host).await;
    run.here = Client::connect(&rig.cfg.socket_path).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let engine = rig.core.as_ref().unwrap().engine.clone();
    let switch = engine.switch_for_test(&run.id).unwrap();
    let adopt = json!({"session_id": run.id, "run_id": run.run_id, "generation": run.generation,
        "pid": run.cli.id(), "pgid": run.cli.id(),
        "process_start_time": common::direct::start_time(run.cli.id())});
    let report = over(&run, "restart");
    let word = over(&run, "terminal_closed");
    let ends = async {
        tokio::time::sleep(Duration::from_millis(500)).await;
        run.here.send(3, "runs.adopt", adopt).await;
        // Slower than the word of the host is waited for.
        tokio::time::sleep(Duration::from_secs(9)).await;
        assert!(run.cli.try_wait().unwrap().is_none(), "Core ended it");
        run.here.send(4, "runs.exited", report).await;
        ok(&mut run.there, "runs.exited", word).await;
    };
    let (stopped, ()) = tokio::join!(switch.stop(), ends);
    stopped.unwrap();
}

#[tokio::test]
async fn a_switch_whose_stop_the_host_does_not_confirm_leaves_the_agent_stopped() {
    let (mut rig, host) = remote().await;
    let mut run = running(&mut rig, &host).await;
    let cli = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cli.sh");
    let program = host.home.join("codex-for-the-switch");
    let script = format!(
        "#!/bin/sh\n[ \"$1\" = --version ] && {{ echo 'codex-cli 0.163.0'; exit 0; }}\n\
         [ \"$1\" = login ] && exit 0\nexec '{}' \"$@\"\n",
        cli.display()
    );
    std::fs::write(&program, script).unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let r = set_program(&mut rig, json!({"codex_path": program})).await;
    assert!(r.get("error").is_none(), "{r}");

    let params = json!({"id": run.id, "agent": "codex", "when": "now"});
    rig.ok("sessions.switch_engine", params).await;
    let told = run.here.recv_forever().await.unwrap();
    assert_eq!(told["method"], "restart", "{told}");
    let report = over(&run, "restart");
    run.here.call(3, "runs.exited", report).await;

    let session = rig
        .wait_for(&run.id, "given up", |s| s.get("switching").is_none())
        .await;
    assert_eq!(session["agent"], "claude", "{session}");
    assert_eq!(session["state"], "waiting_on_me", "{session}");
    assert_eq!(session["waiting_reason"], "interrupted", "{session}");
}

// ---- switching the engine of an agent on a host ----

const FAKE_CODEX: &str = r#"[ "$1" = --version ] && echo 'codex-cli 0.163.0'; exit 0"#;

/// Stands between Core and the Runner, and makes the host go away at a chosen moment.
#[derive(Clone)]
struct Way {
    run_dir: std::path::PathBuf,
    cut: tokio::sync::watch::Sender<bool>,
    at: std::sync::Arc<std::sync::Mutex<Option<&'static str>>>,
}

impl Way {
    /// Before the host is added: a link that is open already goes past it.
    fn to(host: &RemoteHost) -> Way {
        let run_dir = host.run_dir.clone();
        std::fs::rename(run_dir.join("control.sock"), run_dir.join("real.sock")).unwrap();
        let way = Way {
            run_dir,
            cut: tokio::sync::watch::channel(false).0,
            at: Default::default(),
        };
        way.open();
        way
    }

    fn open(&self) {
        let socket = self.run_dir.join("control.sock");
        let _ = std::fs::remove_file(&socket);
        let listener = tokio::net::UnixListener::bind(&socket).unwrap();
        self.cut.send_replace(false);
        let way = self.clone();
        tokio::spawn(async move {
            let mut cut = way.cut.subscribe();
            loop {
                let accepted = tokio::select! {
                    accepted = listener.accept() => accepted,
                    _ = cut.wait_for(|cut| *cut) => return,
                };
                let Ok((core, _)) = accepted else { return };
                tokio::spawn(way.clone().pass(core));
            }
        });
    }

    async fn pass(self, core: tokio::net::UnixStream) {
        let real = self.run_dir.join("real.sock");
        let runner = tokio::net::UnixStream::connect(&real).await.unwrap();
        let (from_core, mut to_core) = core.into_split();
        let (mut from_runner, mut to_runner) = runner.into_split();
        let requests = async {
            let mut lines = BufReader::new(from_core).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let request: Value = serde_json::from_str(&line).unwrap();
                let op = request["params"]["op"].as_str();
                if op.is_some() && op == *self.at.lock().unwrap() {
                    self.cut();
                    return;
                }
                let line = format!("{line}\n");
                if to_runner.write_all(line.as_bytes()).await.is_err() {
                    return;
                }
            }
        };
        let mut cut = self.cut.subscribe();
        tokio::select! {
            _ = requests => {}
            _ = tokio::io::copy(&mut from_runner, &mut to_core) => {}
            _ = cut.wait_for(|cut| *cut) => {}
        }
    }

    fn cut(&self) {
        self.cut.send_replace(true);
    }

    /// The host goes away when Core asks it for `op`, which it never gets.
    fn cut_at(&self, op: &'static str) {
        *self.at.lock().unwrap() = Some(op);
    }

    async fn back(&self, rig: &mut Rig) {
        *self.at.lock().unwrap() = None;
        self.open();
        rig.wait_host("box", "connected").await;
    }
}

/// A host with Claude Code and Codex on it, and the way to it.
async fn two_engines_there() -> (Rig, RemoteHost, Way) {
    let mut there = None;
    let mut rig = rig_with(|c| {
        let root = c.home.parent().unwrap().to_path_buf();
        c.ssh_binary = RemoteHost::ssh(&root);
        let host = RemoteHost::start(&root, "/usr/bin/false");
        host.install("claude", r#"echo "2.1.0 (Claude Code)""#);
        host.install("codex", FAKE_CODEX);
        let way = Way::to(&host);
        there = Some((host, way));
        with_secret(c);
    })
    .await;
    rig.add_host("box").await;
    let (host, way) = there.unwrap();
    (rig, host, way)
}

/// What the owner said in the conversation of a Claude agent on the host.
async fn said(rig: &mut Rig, host: &RemoteHost, id: &str, text: &str) {
    let session = rig.session(id).await;
    let conversation = session["conversation_id"].as_str().unwrap_or(id);
    let projects = host.home.join(".claude/projects/fake");
    std::fs::create_dir_all(&projects).unwrap();
    let line = json!({"type": "user", "timestamp": chrono::Utc::now().to_rfc3339(),
                      "message": {"role": "user", "content": text}});
    let mut log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(projects.join(format!("{conversation}.jsonl")))
        .unwrap();
    std::io::Write::write_all(&mut log, format!("{line}\n").as_bytes()).unwrap();
}

/// An agent on the host that has ended a turn.
async fn idle_there(rig: &mut Rig, host: &RemoteHost) -> Running {
    let run = running(rig, host).await;
    rig.make_it(&run.id, "idle").await;
    said(rig, host, &run.id, "mind the tests").await;
    run
}

async fn switch_to_codex(rig: &mut Rig, run: &mut Running) {
    let params = json!({"id": run.id, "agent": "codex", "when": "now"});
    rig.ok("sessions.switch_engine", params).await;
    let told = run.here.recv_forever().await.unwrap();
    assert_eq!(told["method"], "restart", "{told}");
}

/// Both sides of `yard run` say that the old engine ended.
async fn old_one_ended(run: &mut Running) {
    let report = over(run, "restart");
    run.here.send(3, "runs.exited", report).await;
    let word = over(run, "terminal_closed");
    ok(&mut run.there, "runs.exited", word).await;
}

/// The new engine's run, in the terminal that the old one had.
async fn next_run(rig: &Rig, host: &RemoteHost, old: &mut Running) -> Running {
    let spare = Client::connect(&rig.cfg.socket_path).await;
    let here = std::mem::replace(&mut old.here, spare);
    started_in(host, &old.id, here).await
}

async fn settled(rig: &mut Rig, id: &str) -> Value {
    rig.wait_for(id, "settled", |s| s.get("switching").is_none())
        .await
}

fn history_of(session: &Value) -> std::path::PathBuf {
    let path = std::path::Path::new(session["path"].as_str().unwrap());
    let id = session["id"].as_str().unwrap();
    path.join(format!(".switchyard/handover-{id}.md"))
}

fn files_under(folder: &std::path::Path) -> Vec<String> {
    let mut names = Vec::new();
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        match entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            true => names.extend(files_under(&entry.path())),
            false => names.push(entry.file_name().to_string_lossy().into_owned()),
        }
    }
    names
}

fn assert_stopped_with_claude(session: &Value) {
    assert_eq!(session["agent"], "claude", "{session}");
    assert!(session.get("engines").is_none(), "{session}");
    assert_eq!(session["state"], "waiting_on_me", "{session}");
    assert_eq!(session["waiting_reason"], "interrupted", "{session}");
}

/// The next start of an agent whose switch was given up resumes the old engine.
async fn continues_with_claude(rig: &mut Rig, host: &RemoteHost, old: Running) {
    let id = &old.id.clone();
    // Its terminal is kept for the next launch for as long as it is there.
    drop(old);
    tokio::time::sleep(Duration::from_millis(500)).await;
    rig.ok("sessions.continue", json!({"id": id})).await;
    let run = started(rig, host, id).await;
    let argv = run.launch["argv"].as_array().unwrap();
    assert!(argv.contains(&json!("--resume")), "{argv:?}");
}

#[tokio::test]
async fn an_agent_on_a_host_switches_and_its_history_stays_there() {
    let (mut rig, host, _way) = two_engines_there().await;
    let repo = repo_there(&host, "app");
    let workspace = json!({"kind": "worktree", "repo_path": repo, "branch": "feat/x"});
    let s = rig
        .create(workspace, json!({"host": "box", "first_prompt": "x"}))
        .await;
    let mut run = started(&rig, &host, &id_of(&s)).await;
    rig.make_it(&run.id, "idle").await;
    said(&mut rig, &host, &run.id, "mind the tests").await;

    switch_to_codex(&mut rig, &mut run).await;
    old_one_ended(&mut run).await;
    let session = settled(&mut rig, &run.id).await;
    assert_eq!(session["agent"], "codex", "{session}");

    let history = history_of(&session);
    assert!(history.starts_with(std::fs::canonicalize(&host.home).unwrap()));
    let text = std::fs::read_to_string(&history).unwrap();
    assert!(text.contains("mind the tests"), "{text}");
    let mode = std::fs::metadata(&history).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    let status = std::process::Command::new("git")
        .arg("-C")
        .arg(history.parent().unwrap().parent().unwrap())
        .args(["status", "--porcelain", "--untracked-files=all"])
        .output()
        .unwrap();
    assert!(status.status.success(), "{status:?}");
    assert_eq!(String::from_utf8_lossy(&status.stdout), "");
    let here = files_under(&rig.cfg.data_dir);
    assert!(
        !here.iter().any(|name| name.starts_with("handover-")),
        "{here:?}"
    );

    let new = next_run(&rig, &host, &mut run).await;
    let given = new.launch["argv"].to_string();
    assert!(
        given.contains("You continue the work of Claude Code"),
        "{given}"
    );
    assert!(given.contains(history.to_str().unwrap()), "{given}");
}

/// Core was restarted after a stop that the host did not confirm, so only the Runner knows that
/// the old engine still runs.
#[tokio::test]
async fn the_hosts_cli_is_gone_before_its_conversation_is_read() {
    let (mut rig, host, _way) = two_engines_there().await;
    let mut run = idle_there(&mut rig, &host).await;
    switch_to_codex(&mut rig, &mut run).await;
    let report = over(&run, "restart");
    run.here.call(3, "runs.exited", report).await;
    assert_stopped_with_claude(&settled(&mut rig, &run.id).await);
    rig.stop_core().await;
    rig.start_core().await;
    rig.wait_host("box", "connected").await;

    let params = json!({"id": run.id, "agent": "codex", "when": "now"});
    rig.ok("sessions.switch_engine", params).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    let session = rig.session(&run.id).await;
    assert_eq!(session["agent"], "claude", "read while it runs: {session}");
    said(&mut rig, &host, &run.id, "written as it ended").await;
    let word = over(&run, "terminal_closed");
    ok(&mut run.there, "runs.exited", word).await;

    let session = settled(&mut rig, &run.id).await;
    assert_eq!(session["agent"], "codex", "{session}");
    let text = std::fs::read_to_string(history_of(&session)).unwrap();
    assert!(text.contains("written as it ended"), "{text}");
}

#[tokio::test]
async fn a_host_that_goes_away_while_the_old_engine_is_stopped_leaves_it() {
    let (mut rig, host, way) = two_engines_there().await;
    let mut run = idle_there(&mut rig, &host).await;
    switch_to_codex(&mut rig, &mut run).await;
    way.cut();
    rig.wait_host_down("box").await;
    let report = over(&run, "restart");
    run.here.call(3, "runs.exited", report).await;

    assert_stopped_with_claude(&settled(&mut rig, &run.id).await);
    way.back(&mut rig).await;
    let word = over(&run, "terminal_closed");
    ok(&mut run.there, "runs.exited", word).await;
    continues_with_claude(&mut rig, &host, run).await;
}

#[tokio::test]
async fn a_host_that_goes_away_during_the_reading_leaves_the_old_engine() {
    let (mut rig, host, way) = two_engines_there().await;
    let mut run = idle_there(&mut rig, &host).await;
    way.cut_at("write_handover");
    switch_to_codex(&mut rig, &mut run).await;
    old_one_ended(&mut run).await;

    assert_stopped_with_claude(&settled(&mut rig, &run.id).await);
    way.back(&mut rig).await;
    continues_with_claude(&mut rig, &host, run).await;
}

#[tokio::test]
async fn a_host_that_goes_away_at_the_start_keeps_the_handover_for_the_next_one() {
    let (mut rig, host, way) = two_engines_there().await;
    let mut run = idle_there(&mut rig, &host).await;
    // The first thing asked of the host once the record names the new engine.
    way.cut_at("is_dir");
    switch_to_codex(&mut rig, &mut run).await;
    old_one_ended(&mut run).await;

    let session = settled(&mut rig, &run.id).await;
    assert_eq!(session["agent"], "codex", "{session}");
    assert_eq!(session["state"], "failed", "{session}");
    way.back(&mut rig).await;
    rig.ok("sessions.retry", json!({"id": run.id})).await;
    let new = next_run(&rig, &host, &mut run).await;
    let given = new.launch["argv"].to_string();
    assert!(given.contains("--agent codex"), "{given}");
    assert!(
        given.contains("You continue the work of Claude Code"),
        "{given}"
    );
}

#[tokio::test]
async fn an_opencode_that_the_runner_is_too_old_for_is_not_offered() {
    let (mut rig, mut host) = remote().await;
    let mut run = running(&mut rig, &host).await;
    host.stop_runner().await;
    rig.wait_host_down("box").await;
    // From before OpenCode: it speaks the same protocol, so it stays connected.
    host.version = Some("0.1.27".into());
    host.start_runner();
    rig.wait_host("box", "connected").await;
    let update = "Update Switchyard on this computer to switch the engine.";

    let options = rig
        .ok("sessions.switch_options", json!({"id": run.id}))
        .await;
    for option in options.as_array().unwrap() {
        assert_eq!(option["available"], false, "{options}");
        assert_eq!(option["reason"], update, "{options}");
    }
    let params = json!({"id": run.id, "agent": "opencode", "when": "now"});
    let (code, message) = rig.err("sessions.switch_engine", params).await;
    assert_eq!((code, message.as_str()), (error_code::CONFLICT, update));
    let stopped = tokio::time::timeout(Duration::from_millis(500), run.here.recv_forever()).await;
    assert!(stopped.is_err(), "nothing is stopped: {stopped:?}");
}
