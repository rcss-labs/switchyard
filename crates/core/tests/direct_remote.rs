//! Directly run agents on another computer: the real Core and the real Runner, with a fake ssh.

mod common;

use common::direct::{
    created_for, id_of, rig_with, until, with_secret, RemoteHost, Rig, DOING, MARKER_SECRET,
};
use common::Client;
use serde_json::{json, Value};
use std::time::Duration;
use switchyard_policies::SandboxPlatform;
use switchyard_proto::error_code;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

async fn remote() -> (Rig, RemoteHost) {
    remote_on(SandboxPlatform::Linux).await
}

async fn remote_on(platform: SandboxPlatform) -> (Rig, RemoteHost) {
    let mut host = None;
    let mut rig = rig_with(|c| {
        let root = c.home.parent().unwrap().to_path_buf();
        c.ssh_binary = RemoteHost::ssh(&root);
        host = Some(RemoteHost::start_on(&root, "/usr/bin/false", platform));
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
        .scratch(json!({"host": "box", "first_prompt": "x", "policy": "with-secret"}))
        .await;
    started(rig, host, &id_of(&s)).await
}

/// Both sides of `yard run` for an agent that waits for a terminal.
async fn started(rig: &Rig, host: &RemoteHost, id: &str) -> Running {
    let mut here = Client::connect(&rig.cfg.socket_path).await;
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
    host.sockets.take().unwrap().close(&id);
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

// ---- the facts of the agent's own computer ----

/// What Core wrote for the newest launch, as the CLI on the other computer reads it.
fn written(host: &RemoteHost, id: &str, name: &str) -> String {
    let dir = host.home.join(".local/share/switchyard/sessions");
    let path = dir.join(id).join(".switchyard").join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn codex_profile(host: &RemoteHost, id: &str) -> String {
    let dir = host.home.join(".local/share/switchyard/sessions");
    let files = std::fs::read_dir(dir.join(id).join(".switchyard")).unwrap();
    let mut names = files.flatten().map(|e| e.file_name());
    let name = names.find(|n| n.to_string_lossy().ends_with(".config.toml"));
    written(host, id, name.unwrap().to_str().unwrap())
}

#[tokio::test]
async fn a_remote_agents_sandbox_is_made_from_the_facts_of_its_own_computer() {
    let (mut rig, host) = remote().await;
    // a dotfiles repository there: Core's own computer has no such link
    let dotfiles = host.home.join("dotfiles");
    std::fs::create_dir_all(&dotfiles).unwrap();
    std::fs::write(dotfiles.join("rules.md"), "x").unwrap();
    std::fs::create_dir_all(host.home.join(".claude")).unwrap();
    std::os::unix::fs::symlink(
        dotfiles.join("rules.md"),
        host.home.join(".claude/CLAUDE.md"),
    )
    .unwrap();
    let rules = std::fs::canonicalize(dotfiles.join("rules.md")).unwrap();
    let there = host.home.join(".local/share/switchyard");
    let here = rig.cfg.data_dir.display().to_string();

    for agent in ["claude", "codex"] {
        let s = rig
            .scratch(json!({"host": "box", "agent": agent, "first_prompt": "x"}))
            .await;
        let id = id_of(&s);
        let text = match agent {
            "claude" => written(&host, &id, "claude-settings.json"),
            _ => codex_profile(&host, &id),
        };
        for place in [&there, &host.run_dir.join("control.sock"), &rules] {
            // Codex on Linux is given the real path of the same place.
            let real = std::fs::canonicalize(place).unwrap();
            let listed = [place, &real].map(|p| text.contains(&format!("\"{}\"", p.display())));
            assert!(listed.contains(&true), "{agent}: {place:?} in {text}");
        }
        assert!(!text.contains(&here), "{agent}: {here} in {text}");

        // the hook knows the link as well
        let command = format!("echo x >> {}", rules.display());
        let verdict = rig.bash(&id, &command).await;
        assert_eq!(verdict["mode"], "block", "{agent}: {verdict}");
    }
}

/// Core on a Mac with a Linux host, and the other way round: whichever system runs this test, one
/// of the two hosts has the other one.
#[tokio::test]
async fn a_remote_agents_sandbox_is_the_one_of_its_own_system() {
    for platform in [SandboxPlatform::Linux, SandboxPlatform::MacOs] {
        let linux = platform == SandboxPlatform::Linux;
        let (mut rig, host) = remote_on(platform).await;
        let id = id_of(
            &rig.scratch(json!({"host": "box", "first_prompt": "x"}))
                .await,
        );
        let text = written(&host, &id, "claude-settings.json");
        let settings: Value = serde_json::from_str(&text).unwrap();
        let network = &settings["sandbox"]["network"];
        assert_eq!(
            network["allowAllUnixSockets"], linux,
            "{platform:?}: {network}"
        );
        assert_eq!(text.contains("/run/user/*/bus"), linux, "{platform:?}");
        assert_eq!(
            text.contains("\"/Library/Keychains\""),
            !linux,
            "{platform:?}"
        );
        let gaps = rig.session(&id).await["known_gaps"].clone();
        let expected =
            switchyard_policies::known_gaps(switchyard_proto::AgentKind::Claude, platform);
        for gap in expected {
            assert!(
                gaps.to_string().contains(&json!(gap).to_string()),
                "{platform:?}: {gaps}"
            );
        }

        let request = json!({"host": "box", "agent": "codex", "first_prompt": "x"});
        let id = id_of(&rig.scratch(request).await);
        let text = codex_profile(&host, &id);
        assert_eq!(
            text.contains("/run/dbus/system_bus_socket"),
            linux,
            "{platform:?}: {text}"
        );
    }
}

#[tokio::test]
async fn a_call_is_blocked_when_the_agents_computer_cannot_look_at_it() {
    let (mut rig, mut host) = remote().await;
    let run = running(&mut rig, &host).await;
    assert_eq!(rig.bash(&run.id, "ls").await["mode"], "allow");
    host.stop_runner().await;
    rig.wait_host_down("box").await;
    let verdict = rig.bash(&run.id, "ls").await;
    assert_eq!(verdict["mode"], "block", "{verdict}");
    let reason = verdict["reason"].as_str().unwrap();
    assert!(reason.contains("could not be checked"), "{reason}");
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

/// What an agent can do in its folder: from now on it is a complete checkout of `other`, not just a
/// broken pointer.
fn point_at(folder: &std::path::Path, other: &std::path::Path) {
    let made = other.with_extension("checkout");
    git(other, &["worktree", "add", "-q", made.to_str().unwrap()]);
    let entry = std::fs::read_to_string(made.join(".git")).unwrap();
    std::fs::write(folder.join(".git"), &entry).unwrap();
    let entry = std::path::Path::new(entry.trim().strip_prefix("gitdir: ").unwrap());
    let back = format!("{}/.git\n", folder.display());
    std::fs::write(entry.join("gitdir"), back).unwrap();
}

const NO_STEPS: &str = r#"{"open_draft_pr": false, "comment_back": false,
                           "export_to_obsidian": false, "remove_worktree": false}"#;

async fn finish(rig: &mut Rig, id: &str) {
    let steps: Value = serde_json::from_str(NO_STEPS).unwrap();
    rig.ok("sessions.finish", json!({"id": id, "steps": steps}))
        .await;
}

#[tokio::test]
async fn a_remote_worktree_can_commit_and_its_diff_is_read_from_the_recorded_repository() {
    let (mut rig, host) = remote().await;
    let repo = repo_there(&host, "app");
    let workspace = json!({"kind": "worktree", "repo_path": repo, "branch": "feat/x"});
    let s = rig
        .create(workspace, json!({"host": "box", "first_prompt": "x"}))
        .await;
    let id = id_of(&s);
    let path = std::path::PathBuf::from(s["path"].as_str().unwrap());

    let settings: Value =
        serde_json::from_str(&written(&host, &id, "claude-settings.json")).unwrap();
    let writable = settings["sandbox"]["filesystem"]["allowWrite"].to_string();
    let objects = repo.join(".git/objects").display().to_string();
    assert!(writable.contains(&objects), "{objects} in {writable}");
    let hooks = repo.join(".git/hooks").display().to_string();
    assert!(!writable.contains(&hooks), "{writable}");
    let gaps = s["known_gaps"].to_string();
    for said_before in ["protected less", "not fully protected", "does not lead to"] {
        assert!(!gaps.contains(said_before), "{gaps}");
    }

    std::fs::write(path.join("a.txt"), "changed\n").unwrap();
    let diff = rig.ok("sessions.diff", json!({"id": id})).await;
    assert!(diff["patch"].as_str().unwrap().contains("+changed"));

    let other = repo_there(&host, "secret");
    point_at(&path, &other);
    let r = rig.client.call(2, "sessions.diff", json!({"id": id})).await;
    assert!(r.get("error").is_some(), "{r}");
    assert!(!r.to_string().contains("secret\\n"), "{r}");
}

#[tokio::test]
async fn an_agent_that_points_its_folder_at_another_repository_does_not_get_that_one() {
    let (mut rig, host) = remote().await;
    let repo = repo_there(&host, "app");
    let other = repo_there(&host, "other");
    let workspace = json!({"kind": "worktree", "repo_path": repo, "branch": "feat/x"});
    let ask = json!({"host": "box", "first_prompt": "x"});
    let s = rig.create(workspace, ask).await;
    let id = id_of(&s);
    let run = started(&rig, &host, &id).await;
    rig.make_it(&id, "working").await;
    let conversations = host.home.join(".claude/projects/fake");
    std::fs::create_dir_all(&conversations).unwrap();
    std::fs::write(conversations.join(format!("{id}.jsonl")), "{}\n").unwrap();

    let path = std::path::PathBuf::from(s["path"].as_str().unwrap());
    point_at(&path, &other);

    drop(run);
    let over = |s: &Value| s.get("interruption").is_some();
    rig.wait_for(&id, "over", over).await;
    let _run = started(&rig, &host, &id).await;
    let settings: Value =
        serde_json::from_str(&written(&host, &id, "claude-settings.json")).unwrap();
    let writable = settings["sandbox"]["filesystem"]["allowWrite"].to_string();
    let closed = other.join(".git").display().to_string();
    assert!(!writable.contains(&closed), "{closed} in {writable}");
    let gaps = rig.session(&id).await["known_gaps"].to_string();
    assert!(gaps.contains("does not lead to the repository"), "{gaps}");
}

/// Claude asks about some files even where the owner opened the folder. Whether a call writes only
/// there is what the agent's computer says.
#[tokio::test]
async fn claudes_own_prompt_on_a_host_is_answered_at_once_only_for_folders_opened_there() {
    let (mut rig, mut host) = remote().await;
    repo_there(&host, "second");
    repo_there(&host, "third");
    let ask = json!({"host": "box", "first_prompt": "x", "extra_folders": ["~/second"]});
    let id = id_of(&rig.scratch(ask).await);
    let run = started(&rig, &host, &id).await;
    rig.make_it(&id, "working").await;
    let socket = run.launch["env"]["SWITCHYARD_SOCKET"].as_str().unwrap();
    let mut agent = Client::connect(std::path::Path::new(socket)).await;
    let path = rig.session(&id).await["path"].as_str().unwrap().to_string();
    // Whole paths: the Runner of this test runs in the process of the test, whose `~` is not the host's.
    let home = std::fs::canonicalize(&host.home).unwrap();
    let there = |file: &str| format!("touch {}", home.join(file).display());
    for (command, mode, answer) in [
        (there("second/.vscode/tasks.json"), "allow", "allow"),
        ("touch .vscode/tasks.json".into(), "allow", "undecided"),
        (there("third/a.txt"), "ask", "undecided"),
    ] {
        let call = json!({"session_id": id, "tool_name": "Bash", "cwd": path,
            "tool_input": {"command": command}, "wait_seconds": 1});
        let mut check = call.clone();
        check.as_object_mut().unwrap().remove("wait_seconds");
        let checked = ok(&mut agent, "hook.check", check).await;
        assert_eq!(checked["mode"], mode, "{command}: {checked}");
        let told = ok(&mut agent, "hook.permission", call).await;
        assert_eq!(told["answer"], answer, "{command}: {told}");
    }

    let command = there("second/.vscode/late.json");
    let check = json!({"session_id": id, "tool_name": "Bash", "cwd": path,
        "tool_input": {"command": command}});
    let mut call = check.clone();
    call["wait_seconds"] = json!(1);

    // The folder is looked at again when Claude asks: it leads elsewhere by then.
    let allowed = ok(&mut agent, "hook.check", check.clone()).await;
    assert_eq!(allowed["mode"], "allow", "{allowed}");
    std::fs::rename(home.join("second"), home.join("moved")).unwrap();
    std::os::unix::fs::symlink(home.join("third"), home.join("second")).unwrap();
    let told = ok(&mut agent, "hook.permission", call).await;
    assert_eq!(told["answer"], "undecided", "{told}");

    // A computer that cannot be asked gives no yes.
    host.stop_runner().await;
    rig.wait_host_down("box").await;
    let blocked = rig.ok("hook.check", check).await;
    assert_eq!(blocked["mode"], "block", "{blocked}");
}

#[tokio::test]
async fn a_repository_on_a_host_gets_its_layout_back_when_nobody_works_there() {
    let (mut rig, host) = remote().await;
    let repo = repo_there(&host, "app");
    let commondir = repo.join(".git/commondir"); // how the sandbox of a Linux host holds it
    let mut ids = Vec::new();
    for _ in 0..2 {
        let workspace = json!({"kind": "folder", "path": repo});
        let ask = json!({"host": "box", "first_prompt": "x"});
        ids.push(id_of(&rig.create(workspace, ask).await));
    }
    assert!(commondir.exists(), "made for the agents");
    finish(&mut rig, &ids[0]).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(commondir.exists(), "the other one still works there");

    // Core stops before the host heard that the second one is over.
    rig.stop_core().await;
    let store = rig.store();
    let mut s = store.get_session(&ids[1]).unwrap().unwrap();
    s.state = switchyard_proto::SessionState::Failed;
    store.upsert_session(&s).unwrap();
    drop(store);
    rig.start_core().await;
    rig.wait_host("box", "connected").await;
    until("the layout is given back", || !commondir.exists()).await;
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
    let day = private_folder(&host, &id).join(".switchyard/sessions/2026/01/02");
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
    let token = rig.ok("admin.unlock", Value::Null).await["admin_token"].clone();
    let host = rig
        .ok(
            "hosts.add",
            json!({"name": "box", "ssh_target": "u@box", "link_key": new_key, "admin_token": token}),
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
    let token = rig.ok("admin.unlock", Value::Null).await["admin_token"].clone();
    rig.ok(
        "hosts.add",
        json!({"name": "box", "ssh_target": "u@box", "admin_token": token}),
    )
    .await;
    assert_eq!(key_of(&rig), before);
    rig.wait_host("box", "connected").await;
}

#[tokio::test]
async fn a_name_that_belongs_to_another_target_is_refused_and_keeps_its_key() {
    let (mut rig, _host) = remote().await;
    let token = rig.ok("admin.unlock", Value::Null).await["admin_token"].clone();
    let own = "ef".repeat(32);
    rig.ok(
        "hosts.add",
        json!({"name": "box", "ssh_target": "u@box", "link_key": own, "admin_token": token}),
    )
    .await;
    let before = key_of(&rig);
    assert_eq!(before.trim(), own);
    let token = rig.ok("admin.unlock", Value::Null).await["admin_token"].clone();
    let (code, message) = rig
        .err(
            "hosts.add",
            json!({"name": "box", "ssh_target": "me@other", "link_key": "cd".repeat(32), "admin_token": token}),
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
    let token = rig.ok("admin.unlock", Value::Null).await["admin_token"].clone();
    let mut params = json!({"name": "box", "ssh_target": "u@box", "admin_token": token});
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
    let token = rig.ok("admin.unlock", Value::Null).await["admin_token"].clone();
    let remove = |drop: bool| json!({"name": "box", "admin_token": token, "drop_agents": drop});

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
