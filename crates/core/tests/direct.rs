//! Agents that run directly in a terminal: who may claim a launch, what a Core restart, a closed
//! terminal or a quit does to them, and restarts with a prompt. Real processes, a temporary home,
//! no layer between them.

mod common;
use common::direct::*;
use common::Client;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use switchyard_proto::{error_code, SessionState};

const CONFLICT: i64 = error_code::CONFLICT;

fn has_pair(argv: &[String], a: &str, b: &str) -> bool {
    argv.windows(2).any(|w| w[0] == a && w[1] == b)
}

fn prompt_of(argv: &[String]) -> Option<&str> {
    let at = argv.iter().position(|a| a == "--")?;
    argv.get(at + 1).map(String::as_str)
}

// ---- claiming ----

#[tokio::test]
async fn claim_returns_what_launch_agent_built_and_only_once() {
    let mut rig = rig().await;
    let ping = rig.ok("system.ping", Value::Null).await;
    assert_eq!(
        ping["capabilities"],
        json!([
            "direct_terminal",
            "engine_switch",
            "pulls",
            "search",
            "circles",
            "collisions",
            "limits",
            "progress",
            "ticket_check",
            "teach",
            "attachments",
            "copies",
            "account",
            "toolbox",
            "branches",
            "files_seen",
            "running",
            "plan",
            "timeline",
            "bundles",
            "tunnels",
            "logs",
            "yumdrake",
            "aws_inbox",
            "servers",
            "saved_servers",
            "agent_opencode",
            "calendar",
            "hold",
            "databases",
            "telemetry",
            "launcher",
            "routines",
            "jira_boards",
            "board_moves"
        ])
    );
    let s = rig.scratch(json!({"first_prompt": "do it"})).await;
    let id = id_of(&s);
    assert_eq!(s["state"], "running");
    assert_eq!(s["terminal"], "wanted", "{s}");
    assert_eq!(file(&s, "ready"), "", "nothing runs before a claim");
    let argv = rig.ok("sessions.attach_command", json!({"id": id})).await;
    assert_eq!(argv["argv"], json!(["/usr/bin/true", "run", id]));

    let yard = rig.yard(&id).await;
    let launch = yard.launch();
    assert_eq!(launch.cwd, s["path"].as_str().unwrap());
    assert!(
        has_pair(&launch.argv, "--session-id", &id),
        "{:?}",
        launch.argv
    );
    assert!(launch.argv.contains(&"--settings".to_string()));
    assert_eq!(prompt_of(&launch.argv), Some("do it"));
    assert_eq!(launch.env["SWITCHYARD_SESSION_ID"], id);
    assert_eq!(launch.env["HOME"], rig.cfg.home.display().to_string());
    assert!(launch.env.contains_key("PATH"));

    // The offer is used up, and the run is in a terminal that is no app's.
    let live = rig.wait_terminal(&id, "elsewhere").await;
    assert_eq!(live["state"], "running");
    let (code, why) = rig.claim_error(&id, json!({})).await;
    assert_eq!(code, CONFLICT);
    assert!(why.contains("another terminal"), "{why}");
    let (code, _) = rig.claim_error("no-such-session", json!({})).await;
    assert_eq!(code, error_code::NOT_FOUND);
}

#[tokio::test]
async fn second_claim_conflicts_and_take_over_stops_the_first() {
    let mut rig = rig().await;
    let app = rig.app("app-1", None).await;
    let s = rig.scratch(json!({"first_prompt": "do it"})).await;
    let id = id_of(&s);
    app.hosts(&id).await;
    let live = rig.wait_terminal(&id, "live").await;
    assert!(live.get("interruption").is_none());
    rig.event(&id, "UserPromptSubmit", json!({"prompt": "do it"}))
        .await;
    let first = app.with_yard(&id, |y| y.launch());

    let (code, why) = rig.claim_error(&id, json!({})).await;
    assert_eq!(code, CONFLICT);
    assert!(why.contains("Switchyard window"), "{why}");

    let second = Yard::claim(&rig.cfg, &id, json!({"take_over": true}))
        .await
        .unwrap();
    assert_eq!(
        app.with_yard(&id, |y| y.causes.lock().unwrap().clone()),
        ["stopped"]
    );
    let launch = second.launch();
    assert!(has_pair(&launch.argv, "--resume", &id), "{:?}", launch.argv);
    assert_eq!(prompt_of(&launch.argv), None);
    assert!(launch.generation > first.generation);
    assert_ne!(launch.run_id, first.run_id);
    let s = rig.wait_terminal(&id, "elsewhere").await;
    assert_eq!(s["waiting_reason"], "interrupted", "it was working: {s}");
    assert_eq!(app.wanted().len(), 1, "the app was not asked again");
}

#[tokio::test]
async fn the_launch_names_its_run_in_its_environment() {
    let mut rig = rig().await;
    let id = id_of(&rig.scratch(json!({"first_prompt": "x"})).await);
    let yard = rig.yard(&id).await;
    let launch = yard.launch();
    assert_eq!(launch.env.get("SWITCHYARD_RUN_ID"), Some(&launch.run_id));
}

/// A hook event as the CLI of the run `run_id` reports it.
async fn event_of_run(rig: &mut Rig, id: &str, run_id: &str, event: &str) {
    rig.ok(
        "hook.event",
        json!({"session_id": id, "event": event, "payload": {}, "run_id": run_id}),
    )
    .await;
}

#[tokio::test]
async fn an_event_of_a_run_that_is_over_changes_nothing() {
    let mut rig = rig().await;
    let id = id_of(&rig.scratch(json!({"first_prompt": "x"})).await);
    let first = rig.yard(&id).await;
    let run_one = first.launch().run_id;
    let second = Yard::claim(&rig.cfg, &id, json!({"take_over": true}))
        .await
        .unwrap();
    let run_two = second.launch().run_id;
    first.ended().await;

    event_of_run(&mut rig, &id, &run_two, "UserPromptSubmit").await;
    assert_eq!(rig.session(&id).await["state"], "running");
    event_of_run(&mut rig, &id, &run_one, "Stop").await;
    assert_eq!(rig.session(&id).await["state"], "running");
    event_of_run(&mut rig, &id, &run_two, "Stop").await;
    assert_ne!(rig.session(&id).await["state"], "running");
}

#[tokio::test]
async fn an_event_without_a_run_is_taken_as_before() {
    let mut rig = rig().await;
    let id = id_of(&rig.scratch(json!({"first_prompt": "x"})).await);
    let _run = rig.yard(&id).await;
    rig.event(&id, "UserPromptSubmit", json!({})).await;
    assert_eq!(rig.session(&id).await["state"], "running");
    rig.event(&id, "Stop", json!({})).await;
    assert_ne!(rig.session(&id).await["state"], "running");
}

#[tokio::test]
async fn after_a_switch_an_event_without_a_run_is_dropped_once_the_run_named_itself() {
    let mut rig = rig().await;
    let id = id_of(&rig.scratch(json!({"first_prompt": "x"})).await);
    let run = rig.yard(&id).await;
    event_of_run(&mut rig, &id, &run.launch().run_id, "UserPromptSubmit").await;
    // Stands in for a switch of the engine, which makes the session's engines known.
    let store = rig.store();
    let mut session = store.get_session(&id).unwrap().unwrap();
    session.engines = vec![switchyard_proto::EngineTab {
        agent: switchyard_proto::AgentKind::Claude,
        conversation_id: None,
        earlier_conversations: Vec::new(),
        agent_started: true,
        paused_at: None,
        limit_resets_at: None,
        by_itself: false,
        told_until: None,
    }];
    store.upsert_session(&session).unwrap();
    rig.event(&id, "Stop", json!({})).await;
    assert_eq!(rig.session(&id).await["state"], "running");
}

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);
impl std::io::Write for Log {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn claim_result_never_reaches_the_log() {
    let log = Log::default();
    let sink = log.clone();
    // Everything of this test runs on this one thread.
    let _guard = tracing::subscriber::set_default(
        tracing_subscriber::fmt()
            .with_max_level(tracing::Level::TRACE)
            .with_writer(move || sink.clone())
            .finish(),
    );
    let mut rig = rig_with(|c| with_secret(c)).await;
    let s = rig
        .scratch(json!({"first_prompt": "a-prompt-nobody-logs"}))
        .await;
    let id = id_of(&s);
    let yard = rig.yard(&id).await;
    let launch = yard.launch();
    assert_eq!(launch.env["MARKER_TOKEN"], MARKER_SECRET);
    yard.close_terminal();
    yard.ended().await;
    // A claim that fails must not say more either.
    std::fs::remove_dir_all(s["path"].as_str().unwrap()).unwrap();
    let (_, why) = rig.claim_error(&id, json!({})).await;
    tracing::info!("the log works");
    let text = String::from_utf8_lossy(&log.0.lock().unwrap()).into_owned();
    assert!(text.contains("the log works"));
    // No value of the environment that only the launch knows, and no prompt.
    for shown in [&text, &why] {
        assert!(!shown.contains("a-prompt-nobody-logs"), "{shown}");
        assert!(!shown.contains(MARKER_SECRET), "the secret was shown");
    }
    // What Core keeps on disk about the run has no environment either.
    let kept = std::fs::read_to_string(rig.cfg.data_dir.join(format!("runs/{id}.json"))).unwrap();
    assert!(!kept.contains("MARKER_TOKEN"), "{kept}");
    assert!(!kept.contains(MARKER_SECRET));
    assert!(!format!("{launch:?}").contains(MARKER_SECRET));
}

#[tokio::test]
async fn a_launch_that_waited_long_is_built_again_with_its_first_prompt() {
    let mut rig = rig_with(|c| c.offer_fresh = Duration::ZERO).await;
    let s = rig.scratch(json!({"first_prompt": "hello there"})).await;
    // Every offer is too old here, so the claim gives up rather than loop, and says so.
    let (code, _) = rig.claim_error(&id_of(&s), json!({})).await;
    assert_eq!(code, CONFLICT);
    drop(rig);
    let mut rig = rig_with(|c| c.offer_fresh = Duration::from_millis(700)).await;
    let s = rig.scratch(json!({"first_prompt": "hello there"})).await;
    tokio::time::sleep(Duration::from_millis(900)).await;
    let launch = rig.yard(&id_of(&s)).await.launch();
    assert_eq!(prompt_of(&launch.argv), Some("hello there"));
    assert!(launch.generation > 1, "built again: {launch:?}");
}

// ---- Core restarts ----

#[tokio::test]
async fn core_restart_adopts_a_live_run_and_keeps_state() {
    let mut rig = rig().await;
    let s = rig.scratch(json!({"first_prompt": "work"})).await;
    let id = id_of(&s);
    let yard = rig.yard(&id).await;
    let launch = yard.launch();
    rig.event(&id, "UserPromptSubmit", json!({"prompt": "work"}))
        .await;
    let mut cli = yard.vanish().await;
    let start = start_time(cli.pid());
    rig.stop_core().await;
    rig.start_core().await;

    let mut conn = Client::connect(&rig.cfg.socket_path).await;
    let adopt = |generation: u64, pid: u32, start: u64| {
        json!({"session_id": id, "run_id": launch.run_id, "generation": generation,
               "pid": pid, "pgid": pid, "process_start_time": start})
    };
    // Another process, or a pid that was given to another one, is not this run.
    for wrong in [
        adopt(launch.generation + 1, cli.pid(), start),
        adopt(
            launch.generation,
            std::process::id(),
            start_time(std::process::id()),
        ),
        adopt(launch.generation, cli.pid(), start - 60_000_000),
    ] {
        let r = conn.call(1, "runs.adopt", wrong).await;
        assert_eq!(error(&r).0, CONFLICT, "{r}");
    }
    let r = conn
        .call(2, "runs.adopt", adopt(launch.generation, cli.pid(), start))
        .await;
    assert!(r.get("error").is_none(), "{r}");
    // Long after the window the agent still runs as before.
    tokio::time::sleep(Duration::from_millis(2500)).await;
    assert!(cli.is_running());
    let now = rig.session(&id).await;
    assert_eq!(now["state"], "running", "{now}");
    assert_eq!(now["terminal"], "elsewhere");
    assert!(now.get("interruption").is_none(), "{now}");
    // Its hooks reach Core again, and the run can be told to stop.
    let mut agent = Client::connect(Path::new(&launch.env["SWITCHYARD_SOCKET"])).await;
    let r = agent
        .call(
            3,
            "hook.event",
            json!({"session_id": id, "event": "PostToolUse", "payload": {}}),
        )
        .await;
    assert!(r.get("error").is_none(), "{r}");
    let (code, _) = rig.claim_error(&id, json!({})).await;
    assert_eq!(code, CONFLICT, "it is still that terminal's");
    conn.send(4, "runs.stop_all", json!({"reason": "update"}))
        .await;
    let told = conn.recv().await.unwrap();
    assert_eq!(told["method"], "stop", "{told}");
}

#[tokio::test]
async fn no_adoption_marks_interrupted_with_was_working() {
    let mut rig = rig().await;
    let working = rig.scratch(json!({"name": "w", "first_prompt": "x"})).await;
    let idle = rig.scratch(json!({"name": "i", "first_prompt": "x"})).await;
    let (w, i) = (id_of(&working), id_of(&idle));
    let (yw, yi) = (rig.yard(&w).await, rig.yard(&i).await);
    for id in [&w, &i] {
        rig.event(id, "UserPromptSubmit", json!({"prompt": "x"}))
            .await;
    }
    rig.event(&i, "Stop", json!({"last_assistant_message": "done"}))
        .await;
    // What a dying Claude still reports is not the end of its turn.
    rig.event(&w, "SessionEnd", json!({})).await;
    let (mut cw, mut ci) = (yw.vanish().await, yi.vanish().await);
    rig.stop_core().await;
    cw.end();
    ci.end();
    rig.start_core().await;
    let s = rig
        .wait_for(&w, "interrupted", |s| s.get("interruption").is_some())
        .await;
    assert_eq!(s["interruption"]["cause"], "unknown");
    assert_eq!(s["interruption"]["was_working"], true);
    assert_eq!(s["state"], "waiting_on_me");
    assert_eq!(s["waiting_reason"], "interrupted");
    assert!(s.get("terminal").is_none(), "{s}");
    let s = rig
        .wait_for(&i, "interrupted", |s| s.get("interruption").is_some())
        .await;
    assert_eq!(s["interruption"]["was_working"], false);
    assert_ne!(
        s["waiting_reason"], "interrupted",
        "nothing to continue: {s}"
    );
}

#[tokio::test]
async fn a_left_behind_cli_is_ended_before_the_agent_counts_as_stopped() {
    // A `yard run` of its own process, killed hard: its CLI goes on without it.
    let mut rig = rig().await;
    let s = rig.scratch(json!({"first_prompt": "x"})).await;
    let id = id_of(&s);
    let script = format!(
        r#"
import json, os, socket, subprocess, sys, time
s = socket.socket(socket.AF_UNIX); s.connect({socket:?}); f = s.makefile()
def call(m, p):
    s.sendall((json.dumps({{"jsonrpc": "2.0", "id": 1, "method": m, "params": p}}) + "\n").encode())
    return json.loads(f.readline())
l = call("runs.claim", {{"session_id": {id:?}}})["result"]
c = subprocess.Popen(l["argv"], env=l["env"], cwd=l["cwd"], start_new_session=True,
                     stdout=subprocess.DEVNULL)
print(c.pid, flush=True)
start = int(sys.stdin.readline())
r = call("runs.started", {{"run_id": l["run_id"], "pid": c.pid, "pgid": c.pid, "process_start_time": start}})
print("started" if "result" in r else r, flush=True)
time.sleep(60)
"#,
        socket = rig.cfg.socket_path.display().to_string(),
    );
    use std::io::{BufRead, BufReader, Write};
    let mut yard = Command::new("python3")
        .args(["-c", &script])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut out = BufReader::new(yard.stdout.take().unwrap()).lines();
    let mut input = yard.stdin.take().unwrap();
    let (pid, _out) = tokio::task::spawn_blocking(move || {
        let pid: u32 = out.next().unwrap().unwrap().parse().unwrap();
        writeln!(input, "{}", start_time(pid)).unwrap();
        assert_eq!(out.next().unwrap().unwrap(), "started");
        (pid, (out, input))
    })
    .await
    .unwrap();
    let alive = || {
        // SAFETY: signal 0 only asks whether the process exists.
        unsafe { libc::kill(pid as i32, 0) == 0 }
    };
    assert!(alive());
    yard.kill().unwrap();
    yard.wait().unwrap();
    rig.wait_for(&id, "interrupted", |s| s.get("interruption").is_some())
        .await;
    assert!(!alive(), "two agents would share one conversation");
}

#[tokio::test]
async fn a_report_about_an_unknown_run_never_touches_a_live_one() {
    let mut rig = rig().await;
    let s = rig.scratch(json!({"first_prompt": "x"})).await;
    let id = id_of(&s);
    let yard = rig.yard(&id).await;
    let report = json!({"session_id": id, "run_id": "of-an-older-core", "cause": "exited",
                        "exit_code": 1});
    rig.ok("runs.exited", report.clone()).await;
    let now = rig.session(&id).await;
    assert_eq!(now["state"], "running", "{now}");
    assert_eq!(now["terminal"], "elsewhere");
    // Without a live run it is recorded: Core may have forgotten the run.
    rig.event(&id, "Stop", json!({})).await;
    yard.close_terminal();
    yard.ended().await;
    rig.ok("runs.exited", report).await;
    assert_eq!(rig.session(&id).await["state"], "failed");
}

/// Not a test: a program with a readable environment that detaches from the agent and stays.
/// (macOS hides the environment of its own programs, such as `sleep`.)
#[test]
#[ignore = "started by the test of leftovers"]
fn leftover() {
    let Ok(pid_file) = std::env::var("LEFTOVER_PID_FILE") else {
        return;
    };
    // SAFETY: a plain system call.
    unsafe { libc::setsid() };
    if std::env::var_os("LEFTOVER_STAYS").is_some() {
        // SAFETY: a plain system call.
        unsafe { libc::signal(libc::SIGTERM, libc::SIG_IGN) };
    }
    std::fs::write(format!("{pid_file}.tmp"), std::process::id().to_string()).unwrap();
    std::fs::rename(format!("{pid_file}.tmp"), &pid_file).unwrap();
    std::thread::sleep(Duration::from_secs(120));
}

fn is_there(pid: i32) -> bool {
    // SAFETY: signal 0 only asks whether the process exists.
    unsafe { libc::kill(pid, 0) == 0 }
}

/// Lets the agent start a program that detaches itself. Returns its pid.
async fn start_leftover(s: &Value) -> i32 {
    start_leftover_with(s, "").await
}

async fn start_leftover_with(s: &Value, env: &str) -> i32 {
    let dir = Path::new(s["path"].as_str().unwrap()).join(".switchyard");
    let exe = std::env::current_exe().unwrap();
    std::fs::write(
        dir.join("do"),
        format!(
            "{env} LEFTOVER_PID_FILE='{}' '{}' --ignored --exact leftover >/dev/null 2>&1 &",
            dir.join("left").display(),
            exe.display()
        ),
    )
    .unwrap();
    until("it is there", || !file(s, "left").is_empty()).await;
    file(s, "left").parse().unwrap()
}

#[tokio::test]
async fn what_an_agent_left_behind_is_ended_with_its_run_but_not_with_another_one() {
    let mut rig = rig().await;
    let mut left = Vec::new();
    for name in ["ends", "goes-on"] {
        let s = rig
            .scratch(json!({"name": name, "first_prompt": "x"}))
            .await;
        let id = id_of(&s);
        let yard = rig.yard(&id).await;
        rig.event(&id, "Stop", json!({})).await;
        let pid = start_leftover(&s).await;
        left.push((id, yard, pid));
    }
    let alive = is_there;
    let (id, yard, pid) = &left[0];
    assert!(alive(*pid));
    yard.close_terminal();
    yard.ended().await;
    until("the leftover is ended", || !alive(*pid)).await;
    assert!(alive(left[1].2), "that one belongs to a live run");
    let _again = rig.yard(id).await;
    rig.ok("sessions.discard", json!({"id": left[1].0})).await;
    assert!(!alive(left[1].2), "gone before its folder is");
}

/// The end of a run does not sweep when the next launch waits already; its claim does.
#[tokio::test]
async fn what_an_agent_left_behind_is_gone_before_its_successor_starts() {
    let mut rig = rig().await;
    for take_over in [false, true] {
        // Cut off in the middle of its work, and back in a terminal: it can be told to continue.
        let (id, yard) = working(&mut rig, "claude").await;
        yard.close_terminal();
        yard.ended().await;
        let yard = rig.yard(&id).await;
        let s = rig.session(&id).await;
        until("the CLI starts again", || {
            file(&s, "starts.log").matches("\n--\n").count() == 2
        })
        .await;
        // It takes no notice of SIGTERM, so ending it takes longer than a claim that does not wait.
        let pid = start_leftover_with(&s, "LEFTOVER_STAYS=1").await;
        assert!(is_there(pid));
        let _second = if take_over {
            let extra = json!({"take_over": true});
            Some(Yard::claim(&rig.cfg, &id, extra).await.unwrap())
        } else {
            rig.ok("sessions.continue", json!({"id": id})).await;
            yard.start_number(2).await;
            None
        };
        until("the CLI starts once more", || {
            file(&s, "starts.log").matches("\n--\n").count() == 3
        })
        .await;
        let dir = Path::new(s["path"].as_str().unwrap()).join(".switchyard");
        assert!(
            !dir.join("not-alone").exists(),
            "both worked at once (take over: {take_over})"
        );
        assert!(!is_there(pid));
    }
}

/// Stuck in the system, say on a network disk: SIGKILL ends it only later.
#[tokio::test]
async fn an_agent_waits_until_the_last_process_of_its_earlier_run_has_ended() {
    use switchyard_proto::sweep::{Killed, Outcome};
    let mut rig = rig_with(|c| {
        c.sweep = |session, socket| {
            let stuck = socket.with_file_name("stuck").exists();
            Ok(Vec::from_iter(stuck.then(|| Killed {
                pid: 1,
                session_id: session.into(),
                outcome: Outcome::Survived,
            })))
        }
    })
    .await;
    let s = rig.scratch(json!({"first_prompt": "add it"})).await;
    let id = id_of(&s);
    let stuck = rig.cfg.socket_path.with_file_name("stuck");
    std::fs::write(&stuck, "").unwrap();
    let (code, why) = rig.claim_error(&id, json!({})).await;
    assert_eq!(code, CONFLICT);
    assert!(why.contains("does not end"), "{why}");
    let app = rig.app("window", None).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(file(&s, "starts.log"), "", "nothing was started");
    // Nobody has to do anything: it comes by itself once that process is gone.
    std::fs::remove_file(&stuck).unwrap();
    app.hosts(&id).await;
    until("the CLI starts", || !file(&s, "starts.log").is_empty()).await;
    assert!(file(&s, "argv.log").contains("add it"));
}

/// The owner copied the data folder, or restored a backup, and starts a second Core on it.
#[tokio::test]
async fn a_core_on_a_copied_data_folder_never_ends_the_agents_of_the_other() {
    let mut rig = rig().await;
    let s = rig.scratch(json!({"first_prompt": "x"})).await;
    let id = id_of(&s);
    let yard = rig.yard(&id).await;
    rig.event(&id, "UserPromptSubmit", json!({"prompt": "x"}))
        .await;
    let left = start_leftover(&s).await;
    let mut cfg = rig.cfg.clone();
    cfg.data_dir = rig.root.join("copy");
    cfg.socket_path = rig.root.join("run2/core.sock");
    let copied = Command::new("cp")
        .args(["-R"])
        .args([&rig.cfg.data_dir, &cfg.data_dir])
        .status()
        .unwrap();
    assert!(copied.success());
    // In the copy its terminal is long gone, so nothing holds the second Core back.
    let record = cfg.data_dir.join(format!("runs/{id}.json"));
    let mut run: Value = serde_json::from_slice(&std::fs::read(&record).unwrap()).unwrap();
    run["run"]["yard"] = Value::Null;
    std::fs::write(&record, run.to_string()).unwrap();

    let second = common::direct::start_core(&cfg).await;
    let mut client = Client::connect(&cfg.socket_path).await;
    let mut now = Value::Null;
    for _ in 0..200 {
        now = client.call(1, "sessions.get", json!({"id": id})).await["result"].clone();
        if now.get("interruption").is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    // It can be continued there (which sweeps first), and the agent of the first Core goes on.
    assert_eq!(now["waiting_reason"], "interrupted", "{now}");
    let r = client.call(1, "sessions.continue", json!({"id": id})).await;
    assert!(r.get("error").is_none(), "{r}");
    let there = Yard::claim(&cfg, &id, json!({})).await.unwrap();
    assert!(there.launch().argv.contains(&"--resume".to_string()));
    assert_ne!(
        there.launch().env["SWITCHYARD_SOCKET"],
        yard.launch().env["SWITCHYARD_SOCKET"]
    );
    assert!(yard.causes.lock().unwrap().is_empty());
    assert!(is_there(*yard.pid.lock().unwrap() as i32) && is_there(left));
    drop(there);
    second.stop().await;
}

/// The same folder under a new name: its agents can be continued as before.
#[tokio::test]
async fn a_renamed_data_folder_keeps_its_agents() {
    let mut rig = rig().await;
    let s = rig.scratch(json!({"first_prompt": "x"})).await;
    let id = id_of(&s);
    let yard = rig.yard(&id).await;
    rig.event(&id, "UserPromptSubmit", json!({"prompt": "x"}))
        .await;
    let _cli = yard.vanish().await;
    rig.stop_core().await;
    let renamed = rig.root.join("renamed");
    std::fs::rename(&rig.cfg.data_dir, &renamed).unwrap();
    rig.cfg.data_dir = renamed;
    rig.start_core().await;
    let now = rig
        .wait_for(&id, "interrupted", |s| s.get("interruption").is_some())
        .await;
    assert_eq!(now["waiting_reason"], "interrupted", "{now}");
    rig.ok("sessions.continue", json!({"id": id})).await;
    let again = rig.yard(&id).await.launch();
    assert!(
        again.argv.contains(&"--resume".to_string()),
        "{:?}",
        again.argv
    );
}

// ---- restarts with a prompt ----

fn private(rig: &Rig, id: &str) -> std::path::PathBuf {
    rig.cfg
        .data_dir
        .join("sessions")
        .join(id)
        .join(".switchyard")
}

fn codex_conversations(rig: &Rig) -> PathBuf {
    rig.cfg.home.join(".codex/sessions")
}

fn codex_conversation(rig: &Rig, conversation: &str) {
    let dir = codex_conversations(rig).join("2026/01/02");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join(format!("rollout-2026-01-02T03-04-05-{conversation}.jsonl")),
        "{}\n",
    )
    .unwrap();
}

#[tokio::test]
async fn a_message_on_its_way_to_the_agent_survives_a_quit() {
    let mut rig = rig().await;
    let (id, yard) = working(&mut rig, "claude").await;
    yard.close_terminal();
    yard.ended().await;
    rig.ok("sessions.continue", json!({"id": id})).await;
    let yard = rig.yard(&id).await;
    let told = yard.launch();
    let told = prompt_of(&told.argv).unwrap();
    assert!(told.contains("You were interrupted"), "{told}");
    // Closed before the CLI has taken the message; then even Core is started again.
    yard.close_terminal();
    yard.ended().await;
    rig.stop_core().await;
    rig.start_core().await;
    let launch = rig.yard(&id).await.launch();
    assert!(has_pair(&launch.argv, "--resume", &id));
    assert_eq!(prompt_of(&launch.argv), Some(told));
}

// ---- resumes that do not work ----

#[tokio::test]
async fn quick_exit_after_resume_fails_with_start_over_offer() {
    let mut rig = rig().await;
    let s = rig.scratch(json!({"first_prompt": "the task"})).await;
    let id = id_of(&s);
    let yard = rig.yard(&id).await;
    rig.event(&id, "Stop", json!({})).await;
    yard.close_terminal();
    yard.ended().await;
    let dir = Path::new(s["path"].as_str().unwrap()).join(".switchyard");
    std::fs::write(dir.join("exit"), "1").unwrap();
    let _again = rig.yard(&id).await;
    let failed = rig
        .wait_for(&id, "failed", |s| s["state"] == "failed")
        .await;
    let why = failed["failure_reason"].as_str().unwrap();
    assert!(
        why.contains("could not be resumed") && why.contains("start_over"),
        "{why}"
    );
    assert!(failed.get("terminal").is_none(), "{failed}");

    std::fs::remove_file(dir.join("exit")).unwrap();
    rig.ok("sessions.retry", json!({"id": id, "start_over": true}))
        .await;
    let launch = rig.yard(&id).await.launch();
    assert_eq!(prompt_of(&launch.argv), Some("the task"));
    assert!(!launch.argv.contains(&"--resume".to_string()));
}

/// An app that crashed: its terminals close, right after a resume or long after it.
#[tokio::test]
async fn a_closed_terminal_is_an_interruption_however_fresh_the_resume_is() {
    let mut rig = rig().await;
    let s = rig.scratch(json!({"first_prompt": "x"})).await;
    let id = id_of(&s);
    let first = rig.yard(&id).await;
    rig.event(&id, "Stop", json!({})).await;
    first.close_terminal();
    first.ended().await;
    // The second one is older than the time in which a resume counts as fresh.
    for age in [0, 11] {
        let yard = rig.yard(&id).await;
        tokio::time::sleep(Duration::from_secs(age)).await;
        yard.close_terminal();
        yard.ended().await;
        let now = rig.session(&id).await;
        assert_eq!(now["state"], "waiting_on_me", "{age} s: {now}");
        assert_eq!(now["interruption"]["cause"], "terminal_closed");
        assert!(now["failure_reason"].is_null(), "{now}");
    }
    let app = rig.app("app", None).await;
    app.hosts(&id).await;
    let launch = app.with_yard(&id, |y| y.launch());
    assert!(has_pair(&launch.argv, "--resume", &id));
}

#[tokio::test]
async fn an_agent_that_ends_by_itself_is_done_or_failed() {
    let mut rig = rig().await;
    for (code, state) in [("0", "done"), ("3", "failed")] {
        let s = rig.scratch(json!({"first_prompt": "x"})).await;
        let id = id_of(&s);
        let _yard = rig.yard(&id).await;
        rig.event(&id, "Stop", json!({})).await;
        let dir = Path::new(s["path"].as_str().unwrap()).join(".switchyard");
        std::fs::write(dir.join("exit"), code).unwrap();
        let end = rig.wait_for(&id, state, |s| s["state"] == state).await;
        assert!(end.get("terminal").is_none(), "{end}");
        if code == "3" {
            assert!(end["failure_reason"]
                .as_str()
                .unwrap()
                .contains("exited with code 3"));
        }
        let (c, _) = rig.claim_error(&id, json!({"take_over": true})).await;
        assert_eq!(c, CONFLICT, "nothing to start");
    }
}

#[tokio::test]
async fn codex_conversation_missing_is_not_resumed_blindly() {
    let mut rig = rig().await;
    let s = rig
        .scratch(json!({"agent": "codex", "first_prompt": "the task"}))
        .await;
    let id = id_of(&s);
    let yard = rig.yard(&id).await;
    rig.event(&id, "UserPromptSubmit", json!({"session_id": "conv-9"}))
        .await;
    rig.event(&id, "Stop", json!({"session_id": "conv-9"}))
        .await;
    codex_conversation(&rig, "conv-9");
    yard.close_terminal();
    yard.ended().await;
    let yard = rig.yard(&id).await;
    assert!(has_pair(&yard.launch().argv, "resume", "conv-9"));
    yard.close_terminal();
    yard.ended().await;

    std::fs::remove_dir_all(codex_conversations(&rig)).unwrap();
    codex_conversation(&rig, "another-one");
    let (code, why) = rig.claim_error(&id, json!({})).await;
    assert_eq!(code, CONFLICT);
    assert!(
        why.contains("conversation is gone") && why.contains("start_over"),
        "{why}"
    );
    assert_eq!(rig.session(&id).await["state"], "failed");
}

#[tokio::test]
async fn an_agent_that_was_never_told_anything_starts_afresh() {
    // Its CLI started and reported so, but there is no conversation to resume.
    let mut rig = rig().await;
    let s = rig.scratch(json!({})).await;
    let id = id_of(&s);
    let yard = rig.yard(&id).await;
    rig.event(&id, "SessionStart", json!({"source": "startup"}))
        .await;
    yard.close_terminal();
    yard.ended().await;
    until("the CLI wrote its file", || {
        rig.conversation_files().exists()
    })
    .await;
    std::fs::remove_dir_all(rig.conversation_files()).unwrap();
    let launch = rig.yard(&id).await.launch();
    assert!(
        has_pair(&launch.argv, "--session-id", &id),
        "{:?}",
        launch.argv
    );
}

// ---- quitting and coming back ----

#[tokio::test]
async fn quitting_stops_every_agent_and_the_next_start_brings_them_back() {
    let mut rig = rig().await;
    let app = rig.app("app-1", None).await;
    let busy = rig
        .scratch(json!({"name": "busy", "first_prompt": "x"}))
        .await;
    let idle = rig
        .scratch(json!({"name": "idle", "first_prompt": "x"}))
        .await;
    let (b, i) = (id_of(&busy), id_of(&idle));
    for id in [&b, &i] {
        app.hosts(id).await;
        rig.event(id, "UserPromptSubmit", json!({"prompt": "x"}))
            .await;
    }
    rig.event(&i, "Stop", json!({})).await;
    app.quit();
    let s = rig
        .wait_for(&b, "interrupted", |s| s.get("interruption").is_some())
        .await;
    assert_eq!(s["interruption"]["cause"], "app_quit");
    assert_eq!(s["waiting_reason"], "interrupted");
    rig.wait_for(&i, "stopped", |s| s.get("interruption").is_some())
        .await;
    // The app that quits is not given its agents back while it is still there.
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(app.wanted().len(), 2);
    assert!(rig.session(&b).await.get("terminal").is_none());
    drop(app);

    let app = rig.app("app-2", Some(&i)).await;
    app.hosts(&b).await;
    app.hosts(&i).await;
    assert_eq!(app.wanted()[0], i, "the one on screen comes first");
    for id in [&b, &i] {
        let launch = app.with_yard(id, |y| y.launch());
        assert!(has_pair(&launch.argv, "--resume", id));
        assert_eq!(
            prompt_of(&launch.argv),
            None,
            "nothing is continued by itself"
        );
    }
    let s = rig.wait_terminal(&b, "live").await;
    assert_eq!(s["waiting_reason"], "interrupted");
    assert!(s.get("interruption").is_none(), "cleared by the start: {s}");
    assert_ne!(rig.session(&i).await["waiting_reason"], "interrupted");

    assert_eq!(
        rig.err("sessions.continue", json!({"id": i})).await.0,
        CONFLICT
    );
    let s = rig.ok("sessions.continue", json!({"id": b})).await;
    assert_eq!(s["state"], "running");
    until("restarted in the same terminal", || {
        app.with_yard(&b, |y| y.starts()) == 2
    })
    .await;
    let launch = app.with_yard(&b, |y| y.launch());
    assert_eq!(
        prompt_of(&launch.argv),
        Some("You were interrupted. Check what is already done, then continue.")
    );
}

#[tokio::test]
async fn agents_come_back_two_at_a_time() {
    let mut rig = rig().await;
    let mut ids = Vec::new();
    for n in 0..4 {
        let s = rig
            .scratch(json!({"name": n.to_string(), "first_prompt": "x"}))
            .await;
        let id = id_of(&s);
        let yard = rig.yard(&id).await;
        rig.event(&id, "Stop", json!({})).await;
        yard.close_terminal();
        yard.ended().await;
        ids.push(id);
    }
    let app = rig.app("app", None).await;
    until("two are asked for", || app.wanted().len() == 2).await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let first = app.wanted();
    assert_eq!(first.len(), 2, "{first:?}");
    app.hosts(&first[0]).await;
    rig.event(&first[0], "SessionStart", json!({"source": "resume"}))
        .await;
    until("one more", || app.wanted().len() == 3).await;
}

#[tokio::test]
async fn a_closed_terminal_is_not_opened_again_in_the_same_app_but_in_another() {
    let mut rig = rig().await;
    let app = rig.app("app-1", None).await;
    let s = rig.scratch(json!({"first_prompt": "x"})).await;
    let id = id_of(&s);
    app.hosts(&id).await;
    rig.event(&id, "Stop", json!({})).await;
    app.with_yard(&id, |y| y.close_terminal());
    let s = rig
        .wait_for(&id, "closed", |s| s.get("interruption").is_some())
        .await;
    assert_eq!(s["interruption"]["cause"], "terminal_closed");
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(app.wanted().len(), 1);
    // The owner opens it.
    app.show(&id);
    until("it is opened again", || app.wanted().len() == 2).await;
    until("and hosted", || app.yards.lock().unwrap().len() == 2).await;
    rig.event(&id, "Stop", json!({})).await;
    let other = rig.app("app-2", None).await;
    app.with_yard(&id, |y| y.close_terminal());
    until("the other app takes it", || other.wanted() == [id.clone()]).await;
}

#[tokio::test]
async fn an_agent_nobody_used_for_days_sleeps_until_start_is_pressed() {
    let mut rig = rig().await;
    let s = rig.scratch(json!({"first_prompt": "x"})).await;
    let id = id_of(&s);
    let yard = rig.yard(&id).await;
    rig.event(&id, "Stop", json!({})).await;
    yard.close_terminal();
    yard.ended().await;
    rig.stop_core().await;
    {
        let store = rig.store();
        let mut old = store.get_session(&id).unwrap().unwrap();
        assert_ne!(old.state, SessionState::Failed);
        old.created_at -= chrono::Duration::days(5);
        old.last_event_at = Some(old.created_at + chrono::Duration::days(1));
        store.upsert_session(&old).unwrap();
    }
    rig.start_core().await;
    let app = rig.app("app", None).await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(app.wanted().is_empty(), "asleep");
    // Selecting it shows its page, with Start.
    app.show(&id);
    tokio::time::sleep(Duration::from_millis(2500)).await;
    assert!(app.wanted().is_empty(), "looking at it does not start it");
    assert!(rig.session(&id).await.get("terminal").is_none());
    // Start: the app opens a terminal for it, unasked.
    let started = Yard::claim(&rig.cfg, &id, json!({"client_id": "app"}))
        .await
        .unwrap();
    assert!(started.launch().argv.contains(&"--resume".to_string()));
    rig.wait_terminal(&id, "live").await;
}

#[tokio::test]
async fn an_agent_whose_terminal_keeps_dying_is_given_up_on() {
    let mut rig = rig().await;
    let s = rig.scratch(json!({"first_prompt": "x"})).await;
    let id = id_of(&s);
    let app = rig.app("app", Some(&id)).await;
    let mut seen = 0;
    for _ in 0..400 {
        let now = rig.session(&id).await;
        if now["state"] == "failed" {
            assert!(
                now["failure_reason"]
                    .as_str()
                    .unwrap()
                    .contains("keeps stopping"),
                "{now}"
            );
            assert!((2..=5).contains(&seen), "{seen} starts");
            return;
        }
        let hosted = app.yards.lock().unwrap().len();
        if hosted > seen {
            seen = hosted;
            rig.event(&id, "Stop", json!({})).await;
            app.with_yard(&id, |y| y.close_terminal());
            // Only once Core knows that it was closed: then the owner opens it again.
            until("the run is over", || {
                app.with_yard(&id, |y| !y.causes.lock().unwrap().is_empty())
            })
            .await;
            rig.wait_terminal(&id, "none").await;
            app.show(&id);
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("started for ever: {seen}");
}

/// The stop did not work, so nothing was done with it: the agent is as open as before.
#[tokio::test]
async fn an_agent_that_did_not_stop_in_time_is_not_taken_for_stopped_later() {
    let mut rig = rig().await;
    let s = rig.scratch(json!({"first_prompt": "x"})).await;
    let id = id_of(&s);
    let yard = rig.yard(&id).await;
    yard.ignore_core();
    let (code, _) = rig.err("sessions.discard", json!({"id": id})).await;
    assert_eq!(code, CONFLICT);
    assert_ne!(rig.session(&id).await["state"], "done");
    // Later its terminal is closed: it is cut off like any other, and comes back.
    yard.close_terminal();
    yard.ended().await;
    let now = rig
        .wait_for(&id, "interrupted", |s| s.get("interruption").is_some())
        .await;
    assert_eq!(now["interruption"]["cause"], "terminal_closed", "{now}");
}

#[tokio::test]
async fn an_agent_that_does_not_stop_is_not_finished() {
    let mut rig = rig().await;
    let s = rig.scratch(json!({"first_prompt": "x"})).await;
    let id = id_of(&s);
    let yard = rig.yard(&id).await;
    yard.ignore_core();
    let (code, why) = rig
        .err("sessions.finish", json!({"id": id, "steps": {}}))
        .await;
    assert_eq!(code, CONFLICT);
    assert!(why.contains("still running"), "{why}");
    let now = rig.session(&id).await;
    assert_ne!(now["state"], "done", "{now}");
    assert_eq!(now["terminal"], "elsewhere", "{now}");
    assert!(now["ended_at"].is_null(), "{now}");
}

#[tokio::test]
async fn finishing_stops_the_agent_first_and_one_that_does_not_stop_keeps_its_folder() {
    let mut rig = rig().await;
    let s = rig.scratch(json!({"first_prompt": "x"})).await;
    let id = id_of(&s);
    let yard = rig.yard(&id).await;
    yard.ignore_core();
    let (code, why) = rig.err("sessions.discard", json!({"id": id})).await;
    assert_eq!(code, CONFLICT);
    assert!(why.contains("still running"), "{why}");
    assert!(Path::new(s["path"].as_str().unwrap()).exists());
    yard.close_terminal();
    yard.ended().await;
    rig.ok("sessions.discard", json!({"id": id})).await;
    assert!(!Path::new(s["path"].as_str().unwrap()).exists());
    let s = rig.session(&id).await;
    assert_eq!(s["state"], "done");
    assert!(
        s.get("terminal").is_none() && s.get("interruption").is_none(),
        "{s}"
    );
    assert!(!rig.cfg.data_dir.join(format!("runs/{id}.json")).exists());

    let s = rig.scratch(json!({"first_prompt": "x"})).await;
    let id = id_of(&s);
    let yard = rig.yard(&id).await;
    rig.ok("sessions.finish", json!({"id": id, "steps": {}}))
        .await;
    assert_eq!(yard.ended().await, "stopped");
}

#[tokio::test]
async fn an_agent_that_may_still_run_is_not_removed_from_the_list() {
    let mut rig = rig().await;
    let s = rig.scratch(json!({"first_prompt": "x"})).await;
    let id = id_of(&s);
    let yard = rig.yard(&id).await;
    // The list says it ended, but its process is there.
    let store = rig.store();
    let mut stored = store.get_session(&id).unwrap().unwrap();
    stored.state = switchyard_proto::SessionState::Failed;
    store.upsert_session(&stored).unwrap();
    let r = rig.ok("sessions.remove", json!({"ids": [id]})).await;
    assert_eq!(r["removed"], json!([]), "{r}");
    assert!(r["kept"][0]["reason"]
        .as_str()
        .unwrap()
        .contains("still running"));

    yard.close_terminal();
    yard.ended().await;
    let r = rig.ok("sessions.remove", json!({"ids": [id]})).await;
    assert_eq!(r["removed"], json!([id]), "{r}");
    assert!(!rig.cfg.data_dir.join(format!("runs/{id}.json")).exists());
    assert_eq!(
        rig.claim_error(&id, json!({})).await.0,
        error_code::NOT_FOUND
    );
}

async fn working(rig: &mut Rig, agent: &str) -> (String, Yard) {
    let s = rig
        .scratch(json!({"agent": agent, "first_prompt": "x"}))
        .await;
    let id = id_of(&s);
    let yard = rig.yard(&id).await;
    if agent == "codex" {
        codex_conversation(rig, "conv-1");
    }
    rig.event(
        &id,
        "UserPromptSubmit",
        json!({"prompt": "x", "session_id": "conv-1"}),
    )
    .await;
    (id, yard)
}

// ---- state of an agent that comes back ----

#[tokio::test]
async fn a_started_agent_with_nothing_to_do_waits_for_the_owner() {
    let mut rig = rig().await;
    // A fresh one without a prompt.
    let id = id_of(&rig.scratch(json!({})).await);
    let _yard = rig.yard(&id).await;
    rig.event(
        &id,
        "SessionStart",
        json!({"source": "startup", "session_id": "c"}),
    )
    .await;
    let s = rig.session(&id).await;
    assert_eq!(s["waiting_reason"], "question", "{s}");
    // One that was cut off keeps its Continue when its CLI is back.
    let (id, yard) = working(&mut rig, "claude").await;
    yard.close_terminal();
    yard.ended().await;
    let yard = rig.yard(&id).await;
    rig.event(
        &id,
        "SessionStart",
        json!({"source": "resume", "session_id": "c"}),
    )
    .await;
    assert_eq!(rig.session(&id).await["waiting_reason"], "interrupted");
    rig.ok("sessions.continue", json!({"id": id})).await;
    yard.start_number(2).await;
    rig.event(
        &id,
        "SessionStart",
        json!({"source": "resume", "session_id": "c"}),
    )
    .await;
    assert_eq!(rig.session(&id).await["state"], "running");
    // Between two runs it is still an agent whose hooks are the only source of its state.
    let settings =
        std::fs::read_to_string(private(&rig, &id).join("claude-settings.json")).unwrap();
    assert!(settings.contains("Notification"), "{settings}");
}

/// The app takes every agent that wants a terminal, so nothing may offer one that is being ended.
#[tokio::test]
async fn an_agent_the_owner_ends_is_not_brought_back_meanwhile() {
    let mut rig = rig().await;
    let app = rig.app("app", None).await;
    for round in 0..12 {
        let id = id_of(&rig.scratch(json!({"first_prompt": "x"})).await);
        app.hosts(&id).await;
        rig.event(&id, "Stop", json!({})).await;
        let (method, params) = if round % 2 == 0 {
            ("sessions.discard", json!({"id": id}))
        } else {
            let steps = json!({"open_draft_pr": false, "comment_back": false,
                               "export_transcript": false, "remove_worktree": false});
            ("sessions.finish", json!({"id": id, "steps": steps}))
        };
        rig.ok(method, params).await;
        assert_eq!(rig.session(&id).await["state"], "done", "{method}");
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(rig.session(&id).await["state"], "done", "{method}, later");
        assert_eq!(app.wanted().iter().filter(|w| **w == id).count(), 1);
    }
}

// ---- every way to lose a run, for everything an agent can be doing ----

async fn all_come_back_after(cause: &str) {
    let mut rig = rig().await;
    let app = rig.app("before", None).await;
    let mut agents = Vec::new();
    for doing in DOING {
        let s = rig.scratch(created_for(doing)).await;
        let id = id_of(&s);
        app.hosts(&id).await;
        rig.make_it(&id, doing).await;
        if doing == "unused" {
            // Claude writes nothing before the first prompt.
            let file = rig.conversation_files().join(format!("fake/{id}.jsonl"));
            std::fs::remove_file(file).unwrap();
        }
        agents.push((doing, id, s));
    }
    let mut left = Vec::new();
    match cause {
        "app_quit" => app.quit(),
        "update" => app.stop_for_update(),
        "terminal_closed" => {
            // The app closed the terminals and is still there: it is not given them back at once.
            for (_, id, _) in &agents {
                app.with_yard(id, |y| y.close_terminal());
            }
        }
        // A crash or a reboot that takes everything along.
        _ => {
            for (_, id, _) in &agents {
                let yard = {
                    let mut yards = app.yards.lock().unwrap();
                    let at = yards.iter().position(|(of, _)| of == id).unwrap();
                    yards.remove(at).1
                };
                left.push(yard.vanish().await);
            }
        }
    }
    if cause == "unknown" {
        drop(app);
        rig.stop_core().await;
        left.clear();
        rig.start_core().await;
    } else {
        for (_, id, _) in &agents {
            rig.wait_for(id, "over", |s| s.get("interruption").is_some())
                .await;
        }
        drop(app);
    }
    for (doing, id, _) in &agents {
        rig.wait_for(id, "over", |s| s.get("interruption").is_some())
            .await;
        rig.check_cut_off(id, doing, cause, false).await;
    }
    let app = rig.app("after", None).await;
    let mut to_come: Vec<_> = agents.iter().collect();
    while !to_come.is_empty() {
        let mut waiting = Vec::new();
        for agent in to_come {
            let (doing, id, s) = agent;
            let is_back = app.yards.lock().unwrap().iter().any(|(of, _)| of == id);
            if !is_back {
                waiting.push(agent);
                continue;
            }
            rig.event(id, "SessionStart", json!({})).await;
            rig.check_cut_off(id, doing, cause, true).await;
            let argv = file(s, "argv.log");
            assert_eq!(
                argv.contains("--resume"),
                *doing != "unused",
                "{doing}: {argv}"
            );
        }
        to_come = waiting;
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test]
async fn every_agent_comes_back_after_the_app_quit() {
    all_come_back_after("app_quit").await;
}

#[tokio::test]
async fn every_agent_comes_back_after_its_terminal_closed() {
    all_come_back_after("terminal_closed").await;
}

#[tokio::test]
async fn every_agent_comes_back_after_an_update() {
    all_come_back_after("update").await;
}

#[tokio::test]
async fn every_agent_comes_back_after_a_reboot() {
    all_come_back_after("unknown").await;
}

/// Core alone crashed: `yard run` finds the new one, and nothing was interrupted.
#[tokio::test]
async fn a_core_crash_changes_nothing_for_any_agent() {
    let mut rig = rig().await;
    let app = rig.app("app", None).await;
    let mut agents = Vec::new();
    for doing in DOING {
        let id = id_of(&rig.scratch(created_for(doing)).await);
        app.hosts(&id).await;
        rig.make_it(&id, doing).await;
        let (launch, pid) = app.with_yard(&id, |y| (y.launch(), *y.pid.lock().unwrap()));
        agents.push((id, launch, pid));
    }
    let mut before = Vec::new();
    for (id, ..) in &agents {
        before.push(rig.session(id).await);
    }
    rig.stop_core().await;
    rig.start_core().await;
    let mut connections = Vec::new();
    for (id, launch, pid) in &agents {
        let mut yard = Client::connect(&rig.cfg.socket_path).await;
        let adopt = json!({"session_id": id, "run_id": launch.run_id, "generation": launch.generation,
                           "pid": pid, "pgid": pid, "process_start_time": start_time(*pid)});
        let r = yard.call(1, "runs.adopt", adopt).await;
        assert!(r.get("error").is_none(), "{r}");
        connections.push(yard);
    }
    // Longer than the time in which a run can be adopted.
    tokio::time::sleep(Duration::from_millis(1500)).await;
    for ((id, ..), was) in agents.iter().zip(before) {
        let now = rig.session(id).await;
        for field in ["state", "waiting_reason", "terminal", "interruption"] {
            assert_eq!(now[field], was[field], "{field}: {now}");
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The first start after an update from a version that ran agents in tmux. With real tmux servers
// in temporary folders; skipped where tmux is not installed.
// ---------------------------------------------------------------------------------------------

struct OldServer(PathBuf);

impl OldServer {
    /// The private server of an earlier Core on this data folder.
    fn of(rig: &Rig) -> Option<OldServer> {
        let found = Command::new("tmux").arg("-V").output();
        if !found.is_ok_and(|o| o.status.success()) {
            eprintln!("skipped: tmux is not installed");
            return None;
        }
        let socket = rig.cfg.data_dir.join("tmux/server.sock");
        std::fs::create_dir_all(socket.parent().unwrap()).unwrap();
        Some(OldServer(socket))
    }

    fn tmux(&self, args: &[&str]) {
        let mut c = Command::new("tmux");
        c.arg("-S")
            .arg(&self.0)
            .args(["-f", "/dev/null"])
            .args(args);
        switchyard_proto::process::close_inherited_fds(&mut c);
        assert!(c.status().unwrap().success());
    }
}

impl Drop for OldServer {
    fn drop(&mut self) {
        let _ = Command::new("tmux")
            .arg("-S")
            .arg(&self.0)
            .arg("kill-server")
            .stderr(Stdio::null())
            .status();
    }
}

/// A session that worked with this Core, as an earlier version left it: no run was recorded, and
/// its agent had a socket named after the session alone.
async fn old_session(rig: &mut Rig) -> (Value, String, PathBuf) {
    let s = rig.scratch(json!({"first_prompt": "x"})).await;
    let id = id_of(&s);
    let yard = rig.yard(&id).await;
    rig.event(&id, "Stop", json!({})).await;
    rig.stop_core().await;
    drop(yard);
    std::fs::remove_file(rig.cfg.data_dir.join(format!("runs/{id}.json"))).unwrap();
    let store = rig.store();
    let mut old = store.get_session(&id).unwrap().unwrap();
    old.tmux_target = format!("sy-{id}");
    old.terminal = switchyard_proto::TerminalStatus::None;
    old.interruption = None;
    store.upsert_session(&old).unwrap();
    let short: String = id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(16)
        .collect();
    std::fs::create_dir_all(&rig.cfg.agent_socket_dir).unwrap();
    let socket = rig.cfg.agent_socket_dir.join(format!("{short}.sock"));
    (s, id, socket)
}

/// An agent as an earlier version started it (see `leftover`).
fn old_agent(id: &str, socket: &Path, pid_file: &Path) -> Command {
    let mut c = Command::new(std::env::current_exe().unwrap());
    c.args(["--ignored", "--exact", "leftover"])
        .env("SWITCHYARD_SESSION_ID", id)
        .env("SWITCHYARD_SOCKET", socket)
        .env("LEFTOVER_PID_FILE", pid_file)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    c
}

async fn pid_in(file: &Path) -> i32 {
    until("the old agent works", || file.exists()).await;
    std::fs::read_to_string(file).unwrap().parse().unwrap()
}

#[tokio::test]
async fn first_start_after_update_ends_tmux_agents_and_marks_update() {
    let mut rig = rig().await;
    let Some(server) = OldServer::of(&rig) else {
        return;
    };
    let (s, id, socket) = old_session(&mut rig).await;
    let pid_file = rig.root.join("old-pid");
    let exe = std::env::current_exe().unwrap();
    server.tmux(&[
        "new-session",
        "-d",
        "-s",
        &format!("sy-{id}"),
        "-e",
        &format!("SWITCHYARD_SESSION_ID={id}"),
        "-e",
        &format!("SWITCHYARD_SOCKET={}", socket.display()),
        "-e",
        &format!("LEFTOVER_PID_FILE={}", pid_file.display()),
        &format!("'{}' --ignored --exact leftover", exe.display()),
    ]);
    let old = pid_in(&pid_file).await;
    assert!(is_there(old));

    rig.start_core().await;
    assert!(!is_there(old), "ended before Core serves anybody");
    let now = rig.session(&id).await;
    assert_eq!(now["interruption"]["cause"], "update", "{now}");
    assert_eq!(now["tmux_target"], "");
    assert!(now["failure_reason"].is_null(), "{now}");
    let app = rig.app("window", None).await;
    app.hosts(&id).await;
    assert!(file(&s, "argv.log").contains("--resume"));
}

#[tokio::test]
async fn an_old_agent_that_may_still_run_is_continued_only_by_the_owner() {
    let mut rig = rig().await;
    let (s, id, socket) = old_session(&mut rig).await;
    // It left the server, which is gone: nobody can say that this process is ours to end.
    let pid_file = rig.root.join("old-pid");
    let mut old = Cli(old_agent(&id, &socket, &pid_file).spawn().unwrap());
    pid_in(&pid_file).await;

    // Also after another start of Core.
    for _ in 0..2 {
        rig.start_core().await;
        let app = rig.app("window", None).await;
        let now = rig.session(&id).await;
        assert_eq!(now["state"], "waiting_on_me", "{now}");
        assert_eq!(now["waiting_reason"], "interrupted");
        let why = now["failure_reason"].as_str().unwrap();
        assert!(why.contains("may still run"), "{why}");
        let (code, message) = rig.claim_error(&id, json!({})).await;
        assert_eq!(code, -32005);
        assert!(message.contains("may still run"), "{message}");
        tokio::time::sleep(Duration::from_millis(600)).await;
        assert!(app.wanted().is_empty(), "nothing starts by itself");
        assert!(old.is_running(), "and nothing is ended on a guess");
        rig.stop_core().await;
    }
    assert!(!file(&s, "argv.log").contains("--resume"));

    old.end();
    rig.start_core().await;
    let app = rig.app("window", None).await;
    app.hosts(&id).await;
    assert!(file(&s, "argv.log").contains("--resume"));
    assert!(rig.session(&id).await["failure_reason"].is_null());
}

#[tokio::test]
async fn the_owner_can_continue_an_agent_whose_old_one_may_still_run() {
    let mut rig = rig().await;
    let (s, id, socket) = old_session(&mut rig).await;
    let pid_file = rig.root.join("old-pid");
    let _old = Cli(old_agent(&id, &socket, &pid_file).spawn().unwrap());
    pid_in(&pid_file).await;
    rig.start_core().await;
    let app = rig.app("window", None).await;
    rig.ok("sessions.continue", json!({"id": id})).await;
    app.hosts(&id).await;
    assert!(file(&s, "argv.log").contains("--resume"));
    let now = rig.session(&id).await;
    assert!(now["failure_reason"].is_null(), "{now}");
    assert_eq!(now["tmux_target"], "");
}

/// Going back to this version after a later one: what it cannot read stays in the database, and
/// everything else works.
#[tokio::test]
async fn core_starts_with_documents_of_a_later_version_and_leaves_them() {
    let mut rig = rig().await;
    let mut ids = Vec::new();
    for _ in 0..2 {
        let s = rig.scratch(json!({"first_prompt": "x"})).await;
        ids.push(id_of(&s));
    }
    rig.stop_core().await;
    {
        let store = rig.store();
        for sql in [
            format!(
                "UPDATE sessions SET data = json_set(data, '$.waiting_reason', 'from_the_future')
                 WHERE id = '{}' RETURNING 'done'",
                ids[0]
            ),
            "UPDATE settings SET data = json_set(data, '$.poll_interval_seconds', 'sometimes') RETURNING 'done'".into(),
        ] {
            assert_eq!(store.raw_text(&sql).unwrap(), "done");
        }
    }
    rig.start_core().await;
    let listed = rig.ok("sessions.list", json!({})).await;
    let listed: Vec<&str> = listed
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["id"].as_str().unwrap())
        .collect();
    assert_eq!(listed, [ids[1].as_str()]);
    rig.stop_core().await;
    let store = rig.store();
    for (table, value) in [("sessions", "from_the_future"), ("settings", "sometimes")] {
        let kept = store
            .raw_text(&format!("SELECT group_concat(data) FROM {table}"))
            .unwrap();
        assert!(kept.contains(value), "{table}");
    }
}

// ---- a restart whose launch comes later (a switch of the engine) ----

fn engine(rig: &Rig) -> Arc<switchyard_core::engine::Engine> {
    rig.core.as_ref().unwrap().engine.clone()
}

/// Long enough for the loop to have brought an agent back if it was going to.
async fn a_while() {
    tokio::time::sleep(Duration::from_millis(1500)).await;
}

/// An agent in an app's terminal, in the middle of a turn.
async fn hosted_and_working(rig: &mut Rig) -> (String, App) {
    let app = rig.app("app-1", None).await;
    let s = rig.scratch(json!({"first_prompt": "work"})).await;
    let id = id_of(&s);
    app.hosts(&id).await;
    rig.wait_terminal(&id, "live").await;
    rig.event(&id, "UserPromptSubmit", json!({"prompt": "work"}))
        .await;
    (id, app)
}

/// An agent that was cut off, with no terminal and no app to bring it back.
async fn cut_off(rig: &mut Rig) -> String {
    let s = rig.scratch(json!({"first_prompt": "work"})).await;
    let id = id_of(&s);
    let yard = rig.yard(&id).await;
    rig.event(&id, "UserPromptSubmit", json!({"prompt": "work"}))
        .await;
    yard.close_terminal();
    yard.ended().await;
    rig.wait_for(&id, "interrupted", |s| s.get("interruption").is_some())
        .await;
    id
}

#[tokio::test]
async fn the_terminal_stays_and_gets_the_later_launch() {
    let mut rig = rig().await;
    let s = rig.scratch(json!({"first_prompt": "work"})).await;
    let id = id_of(&s);
    let yard = rig.yard(&id).await;
    let engine = engine(&rig);
    let switch = engine.switch_for_test(&id).unwrap();
    switch.stop().await.unwrap();
    assert_eq!(*yard.causes.lock().unwrap(), ["restart"]);
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(yard.is_live(), "{:?}", yard.refused.lock().unwrap());
    assert_eq!(yard.starts(), 1, "nothing starts before the new launch");
    assert_eq!(rig.session(&id).await["terminal"], "elsewhere");
    switch.offer().await;
    drop(switch);
    let launch = yard.start_number(2).await;
    assert!(has_pair(&launch.argv, "--resume", &id), "{:?}", launch.argv);
    rig.wait_terminal(&id, "elsewhere").await;
    assert!(yard.is_live());
}

#[tokio::test]
async fn without_a_live_run_the_offer_waits_for_a_terminal() {
    let mut rig = rig().await;
    let s = rig.scratch(json!({"first_prompt": "work"})).await;
    let id = id_of(&s);
    let engine = engine(&rig);
    let switch = engine.switch_for_test(&id).unwrap();
    switch.stop().await.unwrap();
    // The launch of the engine that is left is taken back.
    rig.wait_terminal(&id, "none").await;
    // A terminal that was asked for before: it waits for the new one.
    let (cfg, session) = (rig.cfg.clone(), id.clone());
    let early = tokio::spawn(async move { Yard::claim(&cfg, &session, json!({})).await });
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(!early.is_finished(), "answered before there is a launch");
    switch.offer().await;
    drop(switch);
    let yard = early.await.unwrap().unwrap();
    assert!(yard.launch().generation > 1, "{:?}", yard.launch());
}

#[tokio::test]
async fn an_agent_left_stopped_is_not_brought_back_until_the_owner_acts() {
    let mut rig = rig().await;
    let id = cut_off(&mut rig).await;
    let engine = engine(&rig);
    engine.switch_for_test(&id).unwrap().leave_stopped();
    let app = rig.app("app-1", Some(&id)).await;
    a_while().await;
    assert_eq!(app.wanted(), Vec::<String>::new());
    let (code, why) = rig.claim_error(&id, json!({})).await;
    assert_eq!(code, CONFLICT);
    assert!(why.contains("left stopped"), "{why}");
    rig.ok("sessions.continue", json!({"id": id})).await;
    app.hosts(&id).await;
}

#[tokio::test]
async fn also_after_a_restart_of_core() {
    let mut rig = rig().await;
    let id = cut_off(&mut rig).await;
    engine(&rig).switch_for_test(&id).unwrap().leave_stopped();
    rig.stop_core().await;
    rig.start_core().await;
    let app = rig.app("app-1", Some(&id)).await;
    a_while().await;
    assert_eq!(app.wanted(), Vec::<String>::new());
    let (code, why) = rig.claim_error(&id, json!({})).await;
    assert_eq!(code, CONFLICT);
    assert!(why.contains("left stopped"), "{why}");
}

#[tokio::test]
async fn a_retry_while_a_switch_runs_is_refused() {
    let mut rig = rig().await;
    let s = rig.scratch(json!({"first_prompt": "work"})).await;
    let id = id_of(&s);
    let store = rig.store();
    let mut stored = store.get_session(&id).unwrap().unwrap();
    stored.state = SessionState::Failed;
    store.upsert_session(&stored).unwrap();
    let engine = engine(&rig);
    let switch = engine.switch_for_test(&id).unwrap();
    let (code, why) = rig.err("sessions.retry", json!({"id": id})).await;
    assert_eq!(code, CONFLICT);
    assert!(why.contains("busy"), "{why}");
    drop(switch);
    let s = rig.ok("sessions.retry", json!({"id": id})).await;
    assert_eq!(s["state"], "running", "{s}");
}

#[tokio::test]
async fn quitting_during_the_wait_stops_everything() {
    let mut rig = rig().await;
    let (id, app) = hosted_and_working(&mut rig).await;
    let engine = engine(&rig);
    let switch = engine.switch_for_test(&id).unwrap();
    switch.stop().await.unwrap();
    assert_eq!(
        app.with_yard(&id, |y| y.causes.lock().unwrap().clone()),
        ["restart"]
    );
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(app.with_yard(&id, |y| y.is_live()), "it waits");
    app.quit();
    until("the waiting terminal is told", || {
        app.with_yard(&id, |y| !y.is_live())
    })
    .await;
    switch.offer().await;
    drop(switch);
    a_while().await;
    assert_eq!(app.with_yard(&id, |y| y.starts()), 1);
    assert_eq!(app.wanted().len(), 1, "the app that quits is not asked");
}

#[tokio::test]
async fn a_switch_that_ends_without_an_offer_starts_nothing_in_the_waiting_terminal() {
    let mut rig = rig().await;
    // The claim of the terminal comes while the session is held, or after.
    for held in [Duration::from_millis(500), Duration::ZERO] {
        let s = rig.scratch(json!({"first_prompt": "work"})).await;
        let id = id_of(&s);
        let yard = rig.yard(&id).await;
        let engine = engine(&rig);
        let switch = engine.switch_for_test(&id).unwrap();
        switch.stop().await.unwrap();
        tokio::time::sleep(held).await;
        drop(switch);
        assert_eq!(yard.ended().await, "restart");
        assert_eq!(yard.starts(), 1);
        assert_eq!(yard.refused.lock().unwrap().as_ref().unwrap().0, CONFLICT);
        rig.wait_terminal(&id, "none").await;
    }
}

#[tokio::test]
async fn during_the_wait_the_agent_is_not_interrupted_and_no_other_terminal_is_asked_for() {
    let mut rig = rig().await;
    let (id, app) = hosted_and_working(&mut rig).await;
    let engine = engine(&rig);
    let switch = engine.switch_for_test(&id).unwrap();
    switch.stop().await.unwrap();
    a_while().await;
    assert_eq!(
        app.with_yard(&id, |y| y.causes.lock().unwrap().clone()),
        ["restart"]
    );
    assert_eq!(app.with_yard(&id, |y| y.starts()), 1);
    let now = rig.session(&id).await;
    assert!(now.get("interruption").is_none(), "{now}");
    assert_eq!(now["state"], "running", "{now}");
    assert_eq!(now["terminal"], "live", "{now}");
    assert_eq!(app.wanted().len(), 1);
    switch.offer().await;
    drop(switch);
    until("the same terminal goes on", || {
        app.with_yard(&id, |y| y.starts()) == 2
    })
    .await;
    assert_eq!(app.wanted().len(), 1);
}

#[tokio::test]
async fn a_switch_whose_agent_does_not_stop_leaves_it_as_it_was() {
    let mut rig = rig().await;
    let s = rig.scratch(json!({"first_prompt": "work"})).await;
    let id = id_of(&s);
    let yard = rig.yard(&id).await;
    yard.ignore_core();
    let engine = engine(&rig);
    let switch = engine.switch_for_test(&id).unwrap();
    let why = switch.stop().await.unwrap_err().message;
    assert!(why.contains("still running"), "{why}");
    drop(switch);
    assert!(yard.is_live());
    assert_eq!(rig.session(&id).await["terminal"], "elsewhere");
    // Its end is judged as any other.
    yard.close_terminal();
    yard.ended().await;
    let now = rig
        .wait_for(&id, "interrupted", |s| s.get("interruption").is_some())
        .await;
    assert_eq!(now["interruption"]["cause"], "terminal_closed", "{now}");
    // And it is not left stopped.
    let app = rig.app("app-1", Some(&id)).await;
    app.hosts(&id).await;
}

#[tokio::test]
async fn a_restart_of_core_during_the_wait_leaves_the_old_engine_stopped() {
    let mut rig = rig().await;
    let (id, app) = hosted_and_working(&mut rig).await;
    rig.event(&id, "Stop", json!({})).await;
    let engine = engine(&rig);
    let switch = engine.switch_for_test(&id).unwrap();
    switch.stop().await.unwrap();
    rig.stop_core().await;
    drop(app);
    rig.start_core().await;
    let app = rig.app("app-2", Some(&id)).await;
    a_while().await;
    assert_eq!(app.wanted(), Vec::<String>::new());
    let now = rig.session(&id).await;
    assert_eq!(now["state"], "waiting_on_me", "{now}");
    assert_eq!(now["waiting_reason"], "interrupted", "{now}");
    let (code, why) = rig.claim_error(&id, json!({})).await;
    assert_eq!(code, CONFLICT);
    assert!(why.contains("left stopped"), "{why}");
    rig.ok("sessions.continue", json!({"id": id})).await;
    app.hosts(&id).await;
    drop(switch);
}

/// An idle agent whose terminal was told to stop and has not reported yet when Core goes away.
/// With `vanish` its `yard run` goes first, and the CLI is given back.
async fn core_restarted_while_stopping(rig: &mut Rig, vanish: bool) -> (String, Yard, Option<Cli>) {
    let s = rig.scratch(json!({"first_prompt": "work"})).await;
    let id = id_of(&s);
    let yard = rig.yard(&id).await;
    rig.event(&id, "Stop", json!({})).await;
    yard.ignore_core();
    let engine = engine(rig);
    let switch = engine.switch_for_test(&id).unwrap();
    // Given up half way, as by a Core that ends.
    let half = tokio::time::timeout(Duration::from_millis(500), switch.stop()).await;
    assert!(half.is_err(), "{half:?}");
    let cli = match vanish {
        true => Some(yard.vanish().await),
        false => None,
    };
    rig.stop_core().await;
    rig.start_core().await;
    (id, yard, cli)
}

#[tokio::test]
async fn an_agent_stopped_for_a_switch_that_core_forgot_offers_continue() {
    let mut rig = rig().await;
    let (id, yard, _) = core_restarted_while_stopping(&mut rig, false).await;
    let run_id = yard.launch().run_id;
    rig.ok(
        "runs.exited",
        json!({"session_id": id, "run_id": run_id, "cause": "restart"}),
    )
    .await;
    let now = rig.session(&id).await;
    assert_eq!(now["state"], "waiting_on_me", "{now}");
    assert_eq!(now["waiting_reason"], "interrupted", "{now}");
}

#[tokio::test]
async fn an_agent_adopted_after_a_restart_of_core_is_not_left_stopped() {
    let mut rig = rig().await;
    let (id, yard, cli) = core_restarted_while_stopping(&mut rig, true).await;
    let launch = yard.launch();
    let cli = cli.unwrap();
    let mut conn = Client::connect(&rig.cfg.socket_path).await;
    let adopt = json!({"session_id": id, "run_id": launch.run_id,
        "generation": launch.generation, "pid": cli.pid(), "pgid": cli.pid(),
        "process_start_time": start_time(cli.pid())});
    let r = conn.call(1, "runs.adopt", adopt).await;
    assert!(r.get("error").is_none(), "{r}");
    let exited = json!({"session_id": id, "run_id": launch.run_id, "cause": "exited",
        "exit_code": 0});
    conn.call(2, "runs.exited", exited).await;
    assert_eq!(rig.session(&id).await["state"], "done");
}

#[tokio::test]
async fn continue_during_a_switch_changes_nothing() {
    let mut rig = rig().await;
    let id = cut_off(&mut rig).await;
    let engine = engine(&rig);
    let switch = engine.switch_for_test(&id).unwrap();
    switch.stop().await.unwrap();
    let asked = rig.err("sessions.continue", json!({"id": id}));
    let (code, why) = tokio::time::timeout(Duration::from_secs(5), asked)
        .await
        .expect("answered at once");
    assert_eq!(code, CONFLICT);
    assert!(why.contains("busy"), "{why}");
    drop(switch);
    let (_, why) = rig.claim_error(&id, json!({})).await;
    assert!(why.contains("left stopped"), "{why}");
    assert_eq!(rig.session(&id).await["waiting_reason"], "interrupted");
}

/// `yard run` by hand, with a process of this test as its CLI. It has reported its start.
async fn by_hand(rig: &Rig, id: &str) -> (Client, Value, std::process::Child) {
    let mut conn = Client::connect(&rig.cfg.socket_path).await;
    let launch = conn.call(1, "runs.claim", json!({"session_id": id})).await["result"].clone();
    let cli = Command::new("sleep").arg("60").spawn().unwrap();
    let started = json!({"run_id": launch["run_id"], "pid": cli.id(), "pgid": cli.id(),
        "process_start_time": start_time(cli.id())});
    let r = conn.call(2, "runs.started", started).await;
    assert!(r.get("error").is_none(), "{r}");
    (conn, launch, cli)
}

#[tokio::test]
async fn a_terminal_that_is_about_to_claim_keeps_its_place() {
    let mut rig = rig().await;
    let s = rig.scratch(json!({"first_prompt": "work"})).await;
    let id = id_of(&s);
    let (mut conn, launch, mut cli) = by_hand(&rig, &id).await;
    let app = rig.app("app-1", None).await;
    let engine = engine(&rig);
    let switch = engine.switch_for_test(&id).unwrap();
    // A restart of before: its terminal has reported the end and not claimed yet.
    switch.offer().await;
    let exited = json!({"session_id": id, "run_id": launch["run_id"], "cause": "restart"});
    conn.call(3, "runs.exited", exited).await;
    switch.stop().await.unwrap();
    switch.offer().await;
    drop(switch);
    a_while().await;
    assert_eq!(app.wanted(), Vec::<String>::new());
    let r = conn.call(4, "runs.claim", json!({"session_id": id})).await;
    assert!(r.get("error").is_none(), "{r}");
    let _ = cli.kill();
    let _ = cli.wait();
}

#[tokio::test]
async fn a_terminal_that_is_adopted_during_a_switch_keeps_its_place() {
    let mut rig = rig().await;
    let s = rig.scratch(json!({"first_prompt": "work"})).await;
    let id = id_of(&s);
    let (mut conn, launch, mut cli) = by_hand(&rig, &id).await;
    let engine = engine(&rig);
    let switch = engine.switch_for_test(&id).unwrap();
    let mut stop = Box::pin(switch.stop());
    tokio::select! {
        _ = &mut stop => panic!("returned before the terminal was told"),
        told = conn.recv_forever() => assert_eq!(told.unwrap()["method"], "restart"),
    }
    drop(conn);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let mut conn = Client::connect(&rig.cfg.socket_path).await;
    let adopt = json!({"session_id": id, "run_id": launch["run_id"],
        "generation": launch["generation"], "pid": cli.id(), "pgid": cli.id(),
        "process_start_time": start_time(cli.id())});
    conn.send(3, "runs.adopt", adopt).await;
    let exited = json!({"session_id": id, "run_id": launch["run_id"], "cause": "restart"});
    conn.call(4, "runs.exited", exited).await;
    stop.await.unwrap();
    assert_eq!(rig.session(&id).await["terminal"], "elsewhere");
    let _ = cli.kill();
    let _ = cli.wait();
}

static A_PROCESS_STAYS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[tokio::test]
async fn a_switch_says_when_a_process_of_the_old_engine_does_not_end() {
    use switchyard_proto::sweep::{Killed, Outcome};
    let mut rig = rig_with(|c| {
        c.sweep = |session, _| {
            let stays = A_PROCESS_STAYS.load(std::sync::atomic::Ordering::SeqCst);
            Ok(stays
                .then(|| Killed {
                    pid: 1,
                    session_id: session.to_string(),
                    outcome: Outcome::Survived,
                })
                .into_iter()
                .collect())
        }
    })
    .await;
    let s = rig.scratch(json!({"first_prompt": "work"})).await;
    let id = id_of(&s);
    let _yard = rig.yard(&id).await;
    let engine = engine(&rig);
    let switch = engine.switch_for_test(&id).unwrap();
    A_PROCESS_STAYS.store(true, std::sync::atomic::Ordering::SeqCst);
    // Also on a second try, which finds no run any more.
    for _ in 0..2 {
        let why = switch.stop().await.unwrap_err().message;
        assert!(why.contains("does not end"), "{why}");
    }
    A_PROCESS_STAYS.store(false, std::sync::atomic::Ordering::SeqCst);
    switch.stop().await.unwrap();
}

#[tokio::test]
async fn a_stop_after_core_forgot_a_switch_still_offers_continue() {
    for how in ["quit", "take over"] {
        let mut rig = rig().await;
        let (id, _yard, _) = core_restarted_while_stopping(&mut rig, false).await;
        if how == "quit" {
            rig.ok("runs.stop_all", json!({"reason": "app_quit"})).await;
        } else {
            rig.claim_error(&id, json!({"take_over": true})).await;
        }
        let now = rig
            .wait_for(&id, "interrupted", |s| s.get("interruption").is_some())
            .await;
        assert_eq!(now["waiting_reason"], "interrupted", "{how}: {now}");
    }
}

/// As while the loop resumes the agent: whoever holds it, it is not a switch.
#[tokio::test]
async fn continue_waits_for_whatever_else_holds_the_agent() {
    let mut rig = rig().await;
    let id = cut_off(&mut rig).await;
    let engine = engine(&rig);
    let held = engine.switch_for_test(&id).unwrap();
    let mut owner = Client::connect(&rig.cfg.socket_path).await;
    owner.send(1, "sessions.continue", json!({"id": id})).await;
    let early = tokio::time::timeout(Duration::from_millis(500), owner.recv_forever()).await;
    assert!(early.is_err(), "{early:?}");
    drop(held);
    let answer = owner.recv_forever().await.unwrap();
    assert!(answer.get("error").is_none(), "{answer}");
}
